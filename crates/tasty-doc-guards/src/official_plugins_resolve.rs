//! 공식 플러그인 해석의 오프라인 판정: 후보 Release마다 걸러내기와 적격 조건 1~8, 하한을 본다.
//!
//! 네트워크는 쓰지 않는다. `scripts/resolve-official-plugins.sh`가 공개 Release 목록·자산 명부·태그 커밋·
//! 메타·TSV를 후보 폴더에 받아 두고 이 판정을 부른 뒤, 통과한 후보부터 조건 9(5플랫폼 실물)를 본다.
//! 규칙과 결과 분류는 docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절이 정본이다.
//!
//! 후보 폴더(`<candidates>/<tag>/`): `assets.tsv`(자산마다 `이름\tdigest`), `tag-commit`(태그가 가리키는
//! 커밋 한 줄), 자산 명부에 있는 `release-meta.toml`·`plugins-<p>.tsv`. 태그가 `vX.Y.Z`가 아닌 Release는
//! 후보가 아니어서 폴더를 만들지 않는다.
//!
//! 메타는 번들하지 않는 표의 내용이 무엇이어도 막지 않도록 값을 풀지 않은 채 표 머리와 키 줄로만 먼저
//! 나누고, 제외가 확정되지 않은 표의 값만 푼다.

use crate::local_path::LocalPathExt as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::official_plugins::{
    Artifact, HostContract, Lock, PLATFORMS, Plugin, Release, SCHEMA, TSV_HEADER, artifact_url,
    check, contract_mismatches, is_hex, is_semver_core, parse_string,
};

/// 해석이 고르는 플러그인 레포.
pub const DEFAULT_REPOSITORY: &str = "tasty-terminal/tasty-official-plugins";

/// 감사 묶음에서 하한을 읽기 시작하는 Tasty 판(해석기로 번들을 고른 첫 판의 아래 경계). 0.18.0까지의 판은
/// 태그 커밋의 `official-plugins.lock.toml`을 그대로 번들했고 감사 묶음이 없으므로 그 잠금에서 계산한다.
pub const RESOLUTION_SINCE: (u64, u64, u64) = (0, 18, 1);

/// `vX.Y.Z`(앞자리 0 없는 10진 숫자 셋)이면 숫자 셋을 돌려준다.
pub fn release_tag_version(tag: &str) -> Option<(u64, u64, u64)> {
    parse_version(tag.strip_prefix('v')?)
}

/// `X.Y.Z`(앞자리 0 없는 10진 숫자 셋).
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = text.split('.').collect();
    let [a, b, c] = parts[..] else {
        return None;
    };
    let num = |p: &str| {
        let ok = !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p == "0" || !p.starts_with('0'));
        ok.then(|| p.parse::<u64>().ok()).flatten()
    };
    Some((num(a)?, num(b)?, num(c)?))
}

/// 공개 Release 목록 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedRelease {
    pub tag: String,
    pub draft: bool,
    pub prerelease: bool,
}

/// `태그\tdraft\tprerelease`(값은 `true`·`false`) 줄들을 읽는다.
pub fn parse_release_list(text: &str) -> Result<Vec<ListedRelease>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let flag = |v: &str| match v {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!("{}행: true·false가 아니다: {other}", i + 1)),
        };
        let [tag, draft, prerelease] = cols[..] else {
            return Err(format!("{}행: 열이 3개가 아니다: {line}", i + 1));
        };
        out.push(ListedRelease {
            tag: tag.to_string(),
            draft: flag(draft)?,
            prerelease: flag(prerelease)?,
        });
    }
    Ok(out)
}

/// 판정할 후보: 공개(draft 아님)이고 태그가 `vX.Y.Z`인 Release를 숫자 높은 순으로. pre-release·Latest는 가리지 않는다.
pub fn candidate_order(list: &[ListedRelease]) -> Vec<String> {
    let mut tags: Vec<((u64, u64, u64), String)> = list
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Some((release_tag_version(&r.tag)?, r.tag.clone())))
        .collect();
    tags.sort();
    tags.dedup();
    tags.into_iter().rev().map(|(_, t)| t).collect()
}

/// 후보 하나의 판정. `condition`은 처음 실패한 조건 번호(1~8), 걸러내기는 4, 하한은 `"floor"`다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Ok(Box<Lock>),
    Ineligible {
        condition: &'static str,
        reason: String,
    },
}

fn ineligible(condition: &'static str, reason: impl Into<String>) -> Verdict {
    Verdict::Ineligible {
        condition,
        reason: reason.into(),
    }
}

/// 체크아웃에서 읽은 판정 기준.
#[derive(Debug, Clone)]
pub struct Host {
    pub repository: String,
    pub contract: HostContract,
    /// `Cargo.lock` epaint 출처로 고른 계약 행의 epaint 트리.
    pub epaint_tree: String,
    pub builtins: BTreeSet<String>,
    /// id → 누적 하한 판.
    pub floor: BTreeMap<String, String>,
}

/// 후보 폴더 하나의 입력.
pub struct CandidateFiles {
    /// 자산 이름 → digest(빈 문자열이면 digest 없음).
    pub assets: BTreeMap<String, String>,
    pub tag_commit: String,
    /// 받은 메타 바이트. UTF-8이 아니면 판독 불가(조건 4)다.
    pub meta: Option<Vec<u8>>,
    /// 플랫폼 → TSV 바이트. 자산 명부에 없는 플랫폼은 빠진다. 행마다 id(첫 탭 앞)만 먼저 읽고,
    /// 제외한 id의 행은 나머지 바이트를 해석하지 않는다.
    pub tsvs: BTreeMap<String, Vec<u8>>,
}

/// 메타의 키 줄 하나: 행 번호, 키, 값 원문.
type Pair = (usize, String, String);

/// 메타 TOML을 값을 풀지 않고 나눈 결과.
#[derive(Default)]
struct RawMeta {
    root: Vec<Pair>,
    release: Option<Vec<Pair>>,
    plugins: Vec<(usize, Vec<Pair>)>,
}

/// 1단계: 표 머리와 `key = value` 줄로 나눈다. 값은 원문 그대로 둔다. `[[plugin.…]]`·`[plugin.…]`
/// 아래 줄은 그 플러그인 표에 속하지만 해석은 쓰지 않으므로 버린다.
fn split_meta(text: &str) -> Result<RawMeta, String> {
    enum At {
        Root,
        Release,
        Plugin,
        PluginSub,
    }
    let mut doc = RawMeta::default();
    let mut at = At::Root;
    for (idx, line) in text.lines().enumerate() {
        let n = idx + 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(body) = t.strip_prefix('[') {
            let (name, tail) = if let Some(rest) = body.strip_prefix('[') {
                rest.split_once("]]")
                    .ok_or_else(|| format!("{n}행: 표 머리를 읽지 못했다"))?
            } else {
                body.split_once(']')
                    .ok_or_else(|| format!("{n}행: 표 머리를 읽지 못했다"))?
            };
            let tail = tail.trim();
            if !(tail.is_empty() || tail.starts_with('#')) {
                return Err(format!("{n}행: 표 머리 뒤에 읽을 수 없는 내용이 있다"));
            }
            let array = t.starts_with("[[");
            at = match (name.trim(), array) {
                ("plugin", true) => {
                    doc.plugins.push((n, Vec::new()));
                    At::Plugin
                }
                ("release", false) if doc.release.is_none() => {
                    doc.release = Some(Vec::new());
                    At::Release
                }
                (sub, _) if sub.starts_with("plugin.") && !doc.plugins.is_empty() => At::PluginSub,
                (other, _) => return Err(format!("{n}행: 모르는 표 머리 {other}")),
            };
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            return Err(format!("{n}행: 표 머리도 key = value도 아니다"));
        };
        let entry = (n, key.trim().to_string(), value.trim().to_string());
        match at {
            At::Root => doc.root.push(entry),
            At::Release => doc.release.as_mut().expect("release").push(entry),
            At::Plugin => doc.plugins.last_mut().expect("plugin").1.push(entry),
            At::PluginSub => {}
        }
    }
    Ok(doc)
}

fn one<'a>(pairs: &'a [Pair], key: &str) -> Result<Option<&'a str>, String> {
    let hits: Vec<&Pair> = pairs.iter().filter(|(_, k, _)| k == key).collect();
    match hits[..] {
        [] => Ok(None),
        [(_, _, v)] => Ok(Some(v.as_str())),
        [_, (n, _, _), ..] => Err(format!("{n}행: 키 {key}가 같은 표에서 두 번 나왔다")),
    }
}

/// 원문 값이 큰따옴표 문자열 하나(뒤에 주석만)이면 푼다.
fn string_value(raw: &str) -> Option<String> {
    let (s, tail) = parse_string(raw.strip_prefix('"')?, 0).ok()?;
    let tail = tail.trim();
    (tail.is_empty() || tail.starts_with('#')).then_some(s)
}

fn bool_value(raw: &str) -> Option<bool> {
    match raw.split('#').next().unwrap_or("").trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn int_value(raw: &str) -> Option<i64> {
    raw.split('#').next().unwrap_or("").trim().parse().ok()
}

/// `[release]`를 푼다. 키 집합은 잠금 파일과 같아야 한다.
fn read_release(pairs: &[Pair]) -> Result<Release, String> {
    const KEYS: [&str; 9] = [
        "repository",
        "tag",
        "commit",
        "tasty_rev",
        "host_api_version",
        "protocol_version",
        "manifest_version",
        "epaint_version",
        "epaint_patch_tree",
    ];
    if let Some((n, k, _)) = pairs.iter().find(|(_, k, _)| !KEYS.contains(&k.as_str())) {
        return Err(format!("{n}행: [release]에 모르는 키 {k}"));
    }
    let s = |key: &str| -> Result<String, String> {
        one(pairs, key)?
            .and_then(string_value)
            .ok_or_else(|| format!("release.{key}가 없거나 문자열이 아니다"))
    };
    Ok(Release {
        repository: s("repository")?,
        tag: s("tag")?,
        commit: s("commit")?,
        tasty_rev: s("tasty_rev")?,
        host_api_version: s("host_api_version")?,
        protocol_version: s("protocol_version")?,
        manifest_version: one(pairs, "manifest_version")?
            .and_then(int_value)
            .ok_or("release.manifest_version이 없거나 정수가 아니다")?,
        epaint_version: s("epaint_version")?,
        epaint_patch_tree: s("epaint_patch_tree")?,
    })
}

/// 걸러내기 결과.
struct Filtered {
    release: Release,
    /// 번들 대상 id → version.
    bundled: BTreeMap<String, String>,
}

/// 걸러내기 1~4단계와 조건 2·3. 실패는 (조건, 사유)다.
fn filter_meta(text: &str, tag: &str, host: &Host) -> Result<Filtered, (&'static str, String)> {
    let doc = split_meta(text).map_err(|e| ("4", format!("메타 판독 불가: {e}")))?;
    let release_pairs = doc
        .release
        .as_deref()
        .ok_or(("2", "메타에 [release]가 없다".to_string()))?;
    let release = read_release(release_pairs).map_err(|e| ("2", format!("메타 판독 불가: {e}")))?;
    match one(&doc.root, "schema").ok().flatten().and_then(int_value) {
        Some(SCHEMA) => {}
        other => return Err(("2", format!("메타 schema가 {SCHEMA}이 아니다: {other:?}"))),
    }
    if release.repository != host.repository || release.tag != tag {
        return Err((
            "2",
            format!(
                "메타 repository·tag({}, {})가 이 Release({}, {tag})와 다르다",
                release.repository, release.tag, host.repository
            ),
        ));
    }
    // 2단계: 표마다 id만 먼저 읽는다.
    let mut tables: Vec<(String, &[Pair])> = Vec::new();
    for (line, pairs) in &doc.plugins {
        let id = one(pairs, "id")
            .ok()
            .flatten()
            .and_then(string_value)
            .filter(|id| !id.is_empty())
            .ok_or(("4", format!("id 식별 불가: {line}행의 [[plugin]]")))?;
        tables.push((id, pairs));
    }
    let ids: BTreeSet<String> = tables.iter().map(|(id, _)| id.clone()).collect();
    let absent: Vec<&String> = host.builtins.difference(&ids).collect();
    if !absent.is_empty() {
        return Err(("3", format!("BUILTINS의 id가 메타에 없다: {absent:?}")));
    }
    // 3·4단계: BUILTINS 밖은 제외, 안은 bundle만 읽어 판정한다.
    let mut bundled = BTreeMap::new();
    for id in &host.builtins {
        let mine: Vec<&[Pair]> = tables
            .iter()
            .filter(|(t, _)| t == id)
            .map(|(_, p)| *p)
            .collect();
        let mut values = BTreeSet::new();
        for pairs in &mine {
            let v = one(pairs, "bundle")
                .ok()
                .flatten()
                .and_then(bool_value)
                .ok_or((
                    "4",
                    format!("번들 판정 불가: {id}의 bundle이 없거나 불리언이 아니다"),
                ))?;
            values.insert(v);
        }
        match (values.len(), values.first()) {
            (1, Some(false)) => continue,
            (1, Some(true)) if mine.len() == 1 => {}
            (1, Some(true)) => return Err(("4", format!("번들 항목 중복: {id}"))),
            _ => return Err(("4", format!("번들 판정 충돌: {id}"))),
        }
        let pairs = mine[0];
        const PLUGIN_KEYS: [&str; 3] = ["id", "version", "bundle"];
        if let Some((n, k, _)) = pairs
            .iter()
            .find(|(_, k, _)| !PLUGIN_KEYS.contains(&k.as_str()))
        {
            return Err(("4", format!("{id}: {n}행의 모르는 키 {k}")));
        }
        let version = one(pairs, "version")
            .ok()
            .flatten()
            .and_then(string_value)
            .filter(|v| is_semver_core(v))
            .ok_or((
                "4",
                format!("{id}: version이 없거나 MAJOR.MINOR.PATCH가 아니다"),
            ))?;
        bundled.insert(id.clone(), version);
    }
    Ok(Filtered { release, bundled })
}

/// id → 플랫폼 → (file, sha256).
type Rows = BTreeMap<String, BTreeMap<String, (String, String)>>;

/// 5단계와 조건 5: 번들 대상 id의 행만 판정한다.
fn read_rows(
    tsvs: &BTreeMap<String, Vec<u8>>,
    f: &Filtered,
) -> Result<Rows, (&'static str, String)> {
    let mut rows = Rows::new();
    for (platform, bytes) in tsvs {
        // 줄은 바이트로 나눈다(`str::lines`와 같이 끝의 `\r`은 뗀다).
        let mut lines = bytes
            .split(|b| *b == b'\n')
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
        if lines.next() != Some(TSV_HEADER.as_bytes()) {
            return Err((
                "5",
                format!("plugins-{platform}.tsv 머리줄이 {TSV_HEADER:?}가 아니다"),
            ));
        }
        for (idx, raw) in lines.enumerate() {
            if raw.is_empty() {
                continue;
            }
            let raw_id = raw.split(|b| *b == b'\t').next().unwrap_or_default();
            let id = match std::str::from_utf8(raw_id) {
                Ok(id) if !id.is_empty() => id,
                _ => {
                    return Err((
                        "4",
                        format!("TSV 행 id 식별 불가: plugins-{platform}.tsv {}행", idx + 2),
                    ));
                }
            };
            let Some(version) = f.bundled.get(id) else {
                // 제외가 확정된 id이거나 메타에 없는 id의 행은 버린다. 나머지 바이트는 보지 않는다.
                continue;
            };
            let Ok(line) = std::str::from_utf8(raw) else {
                return Err((
                    "5",
                    format!(
                        "plugins-{platform}.tsv {}행: {id} 행이 UTF-8이 아니다",
                        idx + 2
                    ),
                ));
            };
            let cols: Vec<&str> = line.split('\t').collect();
            let [_, v, p, file, sha] = cols[..] else {
                return Err((
                    "5",
                    format!("plugins-{platform}.tsv {}행: 열이 5개가 아니다", idx + 2),
                ));
            };
            if v != version || p != platform {
                return Err((
                    "5",
                    format!(
                        "plugins-{platform}.tsv {}행: {id} {v} {p}가 메타 판 {version}·플랫폼 {platform}과 다르다",
                        idx + 2
                    ),
                ));
            }
            if !is_hex(sha, 64) {
                return Err((
                    "5",
                    format!("plugins-{platform}.tsv: {id} sha256이 64자리 소문자 hex가 아니다"),
                ));
            }
            let slot = rows.entry(id.to_string()).or_default();
            if slot
                .insert(p.to_string(), (file.to_string(), sha.to_string()))
                .is_some()
            {
                return Err(("5", format!("plugins-{platform}.tsv: {id}가 두 번 나왔다")));
            }
        }
    }
    for id in f.bundled.keys() {
        let have = rows.get(id).map(|m| m.len()).unwrap_or(0);
        if have != PLATFORMS.len() {
            return Err((
                "5",
                format!("{id}가 다섯 플랫폼 TSV에 하나씩 있지 않다({have}개)"),
            ));
        }
    }
    Ok(rows)
}

/// 후보 하나를 조건 1~8과 하한으로 판정한다. 통과하면 번들 집합만 담은 해석 잠금을 돌려준다.
pub fn judge(tag: &str, files: &CandidateFiles, host: &Host) -> Verdict {
    // 조건 1: 메타와 TSV 5개가 자산 명부에 있다.
    let mut missing = Vec::new();
    if !files.assets.contains_key("release-meta.toml") || files.meta.is_none() {
        missing.push("release-meta.toml".to_string());
    }
    for p in PLATFORMS {
        let name = format!("plugins-{p}.tsv");
        if !files.assets.contains_key(&name) || !files.tsvs.contains_key(p) {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return ineligible("1", format!("자산 명부에 없다: {missing:?}"));
    }
    let Ok(meta) = std::str::from_utf8(files.meta.as_deref().unwrap_or_default()) else {
        return ineligible("4", "메타 판독 불가: UTF-8이 아니다");
    };
    let f = match filter_meta(meta, tag, host) {
        Ok(f) => f,
        Err((c, r)) => return ineligible(c, r),
    };
    if f.bundled.is_empty() {
        return ineligible("4", "번들 집합이 비었다");
    }
    let rows = match read_rows(&files.tsvs, &f) {
        Ok(rows) => rows,
        Err((c, r)) => return ineligible(c, r),
    };
    let mut lock = Lock {
        schema: SCHEMA,
        release: f.release.clone(),
        plugins: Vec::new(),
    };
    for (id, version) in &f.bundled {
        let artifacts = PLATFORMS
            .iter()
            .map(|p| {
                let (file, sha) = rows[id][*p].clone();
                Artifact {
                    platform: p.to_string(),
                    url: artifact_url(&lock.release, &file),
                    file,
                    sha256: sha,
                }
            })
            .collect();
        lock.plugins.push(Plugin {
            id: id.clone(),
            version: version.clone(),
            bundle: true,
            artifacts,
        });
    }
    let problems = check(&lock);
    if !problems.is_empty() {
        return ineligible("5", problems.join("; "));
    }
    // 조건 6: 번들 자산의 GitHub digest와 TSV sha256, 메타 commit과 태그 커밋.
    for p in &lock.plugins {
        for a in &p.artifacts {
            match files.assets.get(&a.file) {
                None => return ineligible("6", format!("자산 명부에 {}가 없다", a.file)),
                Some(d) if *d != format!("sha256:{}", a.sha256) => {
                    return ineligible(
                        "6",
                        format!(
                            "{}의 digest {d:?}가 TSV sha256 {}와 다르다",
                            a.file, a.sha256
                        ),
                    );
                }
                Some(_) => {}
            }
        }
    }
    if lock.release.commit != files.tag_commit {
        return ineligible(
            "6",
            format!(
                "메타 commit {}가 태그 커밋 {}와 다르다",
                lock.release.commit, files.tag_commit
            ),
        );
    }
    // 조건 7·8: 계약 (a)~(d)축과 (e)축.
    let m = contract_mismatches(&lock.release, &host.contract);
    if !m.is_empty() {
        return ineligible("7", format!("계약 축 불일치: {}", m.join("; ")));
    }
    if lock.release.epaint_patch_tree != host.epaint_tree {
        return ineligible(
            "8",
            format!(
                "(e)축: 메타 epaint_patch_tree {}가 계약 행의 epaint 트리 {}와 다르다",
                lock.release.epaint_patch_tree, host.epaint_tree
            ),
        );
    }
    // 하한: 번들 id마다 이번 판 ≥ 누적 하한.
    for p in &lock.plugins {
        if let Some(min) = host.floor.get(&p.id)
            && parse_version(&p.version) < parse_version(min)
        {
            return ineligible(
                "floor",
                format!("{} {}가 누적 하한 {min}보다 낮다", p.id, p.version),
            );
        }
    }
    Verdict::Ok(Box::new(lock))
}

/// 누적 하한 표에 잠금의 번들 항목을 더한다(id마다 더 높은 판).
pub fn merge_floor(floor: &mut BTreeMap<String, String>, lock: &Lock) {
    for p in lock.plugins.iter().filter(|p| p.bundle) {
        let keep = floor
            .get(&p.id)
            .is_some_and(|old| parse_version(old) >= parse_version(&p.version));
        if !keep {
            floor.insert(p.id.clone(), p.version.clone());
        }
    }
}

/// 하한을 어디서 읽을지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloorSources {
    /// 아래쪽 공개 정식 판이 없다.
    None,
    /// 전환 전 판: 이 태그들(오름차순) 커밋의 잠금 파일에서 계산한다.
    Legacy(Vec<String>),
    /// 직전 공개 정식 판의 감사 묶음.
    Resolution(String),
}

/// Tasty 공개 정식 판(draft·pre-release 아님, 태그 `vX.Y.Z`)에서 하한 출처를 정한다.
/// 목표 판보다 높은 공개 정식 판이 있으면 역순 게시라 실패한다(계산 규칙이 아직 없다).
pub fn floor_sources(list: &[ListedRelease], target: &str) -> Result<FloorSources, String> {
    let target_v =
        parse_version(target).ok_or_else(|| format!("목표 판 {target}이 X.Y.Z가 아니다"))?;
    let formal: Vec<((u64, u64, u64), String)> = list
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Some((release_tag_version(&r.tag)?, r.tag.clone())))
        .collect();
    let upper: Vec<&String> = formal
        .iter()
        .filter(|(v, _)| *v > target_v)
        .map(|(_, t)| t)
        .collect();
    if !upper.is_empty() {
        return Err(format!(
            "역순 게시 미지원: 목표 판 {target}보다 높은 공개 정식 판이 있다 {upper:?}"
        ));
    }
    let mut lower: Vec<((u64, u64, u64), String)> =
        formal.into_iter().filter(|(v, _)| *v < target_v).collect();
    lower.sort();
    lower.dedup();
    let Some((prev, prev_tag)) = lower.last().cloned() else {
        return Ok(FloorSources::None);
    };
    if prev < RESOLUTION_SINCE {
        Ok(FloorSources::Legacy(
            lower.into_iter().map(|(_, t)| t).collect(),
        ))
    } else {
        Ok(FloorSources::Resolution(prev_tag))
    }
}

/// 감사 묶음 `resolution.txt`의 누적 하한 표(`floor\t<id>\t<판>` 줄)를 읽는다. 머리 줄 `resolution\t1`이 있어야 한다.
pub fn floor_from_resolution(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut lines = text.lines();
    if lines.next() != Some("resolution\t1") {
        return Err("resolution.txt 첫 줄이 `resolution\\t1`이 아니다".to_string());
    }
    let mut floor = BTreeMap::new();
    for line in lines {
        let Some(rest) = line.strip_prefix("floor\t") else {
            continue;
        };
        let Some((id, version)) = rest.split_once('\t') else {
            return Err(format!("floor 줄을 읽지 못했다: {line}"));
        };
        if parse_version(version).is_none() || id.is_empty() {
            return Err(format!("floor 줄을 읽지 못했다: {line}"));
        }
        if floor.insert(id.to_string(), version.to_string()).is_some() {
            return Err(format!("floor 줄의 id가 두 번 나왔다: {id}"));
        }
    }
    // 정상 기록은 고른 번들 집합(비지 않음)이 들어간 누적 하한 표를 적는다. 표가 없으면 잘린 기록이다.
    if floor.is_empty() {
        return Err("resolution.txt에 floor 줄이 없다(잘린 기록)".to_string());
    }
    Ok(floor)
}

/// 체크아웃 루트에서 판정 기준을 읽는다(계약 값, 계약 행 트리, BUILTINS). 하한은 비워 둔다.
pub fn read_host(root: &Path, repository: &str) -> Result<Host, String> {
    let contract = crate::official_plugins::read_host_contract(root)?;
    let cargo_lock = std::fs::read_to_string(root.join_local("Cargo.lock"))
        .map_err(|e| format!("Cargo.lock를 읽지 못했다: {e}"))?;
    let row = crate::epaint_fork::select_row(&cargo_lock)?;
    let builtin = std::fs::read_to_string(root.join_local(crate::builtin_source::BUILTIN_SRC))
        .map_err(|e| format!("{}를 읽지 못했다: {e}", crate::builtin_source::BUILTIN_SRC))?;
    let tables = crate::builtin_source::builtin_tables_in(&builtin);
    let [builtins] = &tables[..] else {
        return Err(format!(
            "BUILTINS 정의가 {}개다(하나여야 한다)",
            tables.len()
        ));
    };
    if builtins.is_empty() {
        return Err("BUILTINS가 비었다".to_string());
    }
    Ok(Host {
        repository: repository.to_string(),
        contract,
        epaint_tree: row.vendor_tree.to_string(),
        builtins: builtins.clone(),
        floor: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests;
