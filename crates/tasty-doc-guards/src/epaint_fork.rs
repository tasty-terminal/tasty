//! 공식 플러그인 계약 (e)축의 epaint 대조.
//!
//! 본체는 epaint를 egui 포크의 고정 커밋에서 받고, 잠금 파일이 가리키는 공식 플러그인 릴리스는 이 저장소에
//! 있던 epaint 사본(vendor 트리)으로 빌드됐다. [`ACTIVE`]는 `Cargo.lock`의 epaint 출처 하나를 그 사본의
//! 트리 id에 잇는다. [`compare`]는 그 출처의 포크 커밋에서 `crates/epaint/src`를 Git 객체로 읽어, 표지 줄만
//! 되돌리면 사본과 바이트가 같은지, 빌드 입력(매니페스트 두 개, 빌드 스크립트 없음)이 대조를 마친 값인지 본다.
//! 사본 트리는 목록 픽스처에서 트리 id를 다시 계산해 고정하므로 이 저장소의 이력이 필요 없다.
//!
//! 행을 바꾸는 조건과 절차는 docs/dev-guide/plugin-packaging.md 의 "계약 호환 가드" 절이다.

use crate::local_path::LocalPathExt as _;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 포크 저장소 URL. `Cargo.lock` 출처의 앞부분이다.
pub const FORK_URL: &str = "https://github.com/tasty-terminal/egui-fix.git";

/// 포크 저장소 Git 디렉터리를 직접 주는 환경 변수. 작업 트리 루트도 받는다.
pub const FORK_GIT_ENV: &str = "TASTY_EPAINT_FORK_GIT";

/// 포크 파일에 넣은 표지 줄의 본문. 주석 접두 뒤에 한 칸을 두고 온다.
pub const MARKER: &str = "Tasty patch: not part of upstream.";

/// 사본에 있던 표지. 포크 표지 줄과 다음 줄을 이 표지 한 줄로 되돌린다.
pub const OLD_MARKER: &str = "tasty patch: ";

/// `Cargo.lock` 출처 하나와 그것이 대신하는 사본 트리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkRow {
    /// `Cargo.lock` epaint 항목의 `version`.
    pub version: &'static str,
    /// `Cargo.lock` epaint 항목의 `source` 전체.
    pub source: &'static str,
    /// 같은 패치를 담은 사본의 트리 id. 잠금 파일의 `epaint_patch_tree`와 비교한다.
    pub vendor_tree: &'static str,
    /// 사본 트리의 `git ls-tree -r` 목록.
    pub vendor_listing: &'static str,
    /// 포크 커밋의 epaint 크레이트 매니페스트(`Cargo.toml`) blob id. 빌드 입력을 대조한 값이다.
    pub epaint_manifest: &'static str,
    /// 포크 커밋의 루트 `Cargo.toml` blob id. workspace 상속의 출처다.
    pub root_manifest: &'static str,
    /// 되돌릴 표지 수.
    pub markers: usize,
}

/// 지금 고른 행. 포크 rev를 바꾸면 이 행을 통째로 바꾼다.
pub const ACTIVE: ForkRow = ForkRow {
    version: "0.31.1",
    source: "git+https://github.com/tasty-terminal/egui-fix.git?rev=10b7a48bd137497e5c8d9c275b276136f6b8228c#10b7a48bd137497e5c8d9c275b276136f6b8228c",
    vendor_tree: "06bada4c7459a837904e9a5d99edb816c18d1739",
    vendor_listing: include_str!("epaint_fork/epaint-tree-06bada4c.txt"),
    epaint_manifest: "7201888728dfb12b26ccb322bfdcddacb938984f",
    root_manifest: "3e4449cd74fe5c3b1103e8775f142416a5c38394",
    markers: 15,
};

/// 포크 epaint가 workspace 경로로 가리키다 레지스트리로 돌린 crate와 대조한 값(name, version, source, checksum).
pub const COMMON_CRATES: [(&str, &str, &str, &str); 3] = [
    (
        "emath",
        "0.31.1",
        "registry+https://github.com/rust-lang/crates.io-index",
        "9e4cadcff7a5353ba72b7fea76bf2122b5ebdbc68e8155aa56dfdea90083fe1b",
    ),
    (
        "ecolor",
        "0.31.1",
        "registry+https://github.com/rust-lang/crates.io-index",
        "bc4feb366740ded31a004a0e4452fbf84e80ef432ecf8314c485210229672fd1",
    ),
    (
        "epaint_default_fonts",
        "0.31.1",
        "registry+https://github.com/rust-lang/crates.io-index",
        "fc7e7a64c02cf7a5b51e745a9e45f60660a286f151c238b9d397b3e923f5082f",
    ),
];

/// 행을 바꿀 때 덧붙이는 안내.
pub const ROW_HINT: &str = "epaint 출처를 바꾸면 tasty-doc-guards 의 epaint_fork::ACTIVE 행과 \
그 대조 시험을 함께 바꾼다(docs/dev-guide/plugin-packaging.md 의 \"계약 호환 가드\" 절).";

/// `Cargo.lock`의 `[[package]]` 하나에서 읽은 값.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockPackage {
    pub name: String,
    pub version: Option<String>,
    pub source: Option<String>,
    pub checksum: Option<String>,
}

/// `Cargo.lock`의 `[[package]]` 블록마다 `name`·`version`·`source`·`checksum`을 읽는다.
/// Cargo 가 생성한 형식(`[[package]]` 머리 줄, 한 줄에 `키 = "값"` 하나)을 전제하며, 사람이 다르게 쓴 TOML 은 판독 대상이 아니다.
pub fn lock_packages(cargo_lock: &str) -> Vec<LockPackage> {
    let mut out: Vec<LockPackage> = Vec::new();
    let mut in_package = false;
    for line in cargo_lock.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[[package]]";
            if in_package {
                out.push(LockPackage::default());
            }
            continue;
        }
        let (Some(p), true) = (out.last_mut(), in_package) else {
            continue;
        };
        let Some((k, v)) = t.split_once(" = ") else {
            continue;
        };
        let v = v.trim_matches('"').to_string();
        match k {
            "name" => p.name = v,
            "version" => p.version = Some(v),
            "source" => p.source = Some(v),
            "checksum" => p.checksum = Some(v),
            _ => {}
        }
    }
    out
}

/// 이름이 `name`인 유일한 항목.
fn only<'a>(packages: &'a [LockPackage], name: &str) -> Result<&'a LockPackage, String> {
    let hits: Vec<&LockPackage> = packages.iter().filter(|p| p.name == name).collect();
    match hits[..] {
        [one] => Ok(one),
        _ => Err(format!(
            "Cargo.lock 의 {name} 항목이 {}개다(1개여야 한다)",
            hits.len()
        )),
    }
}

/// 출처 `git+<FORK_URL>?rev=<sha>#<sha>`에서 sha를 읽는다.
pub fn fork_sha(source: &str) -> Result<String, String> {
    let rest = source
        .strip_prefix("git+")
        .ok_or_else(|| format!("epaint 출처가 git 이 아니다: {source}"))?;
    let rest = rest
        .strip_prefix(FORK_URL)
        .ok_or_else(|| format!("epaint 출처의 저장소가 {FORK_URL} 가 아니다: {source}"))?;
    let (rev, resolved) = rest
        .strip_prefix("?rev=")
        .and_then(|r| r.split_once('#'))
        .ok_or_else(|| format!("epaint 출처에 ?rev=…#… 가 없다: {source}"))?;
    let is_sha = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if rev != resolved || !is_sha(rev) {
        return Err(format!(
            "epaint 출처의 rev 와 해석한 커밋이 같은 40자리 sha 가 아니다: {source}"
        ));
    }
    Ok(rev.to_string())
}

/// `Cargo.lock`의 epaint 항목으로 행을 고른다. 행에 없는 출처는 거절한다.
pub fn select_row(cargo_lock: &str) -> Result<ForkRow, String> {
    let packages = lock_packages(cargo_lock);
    let epaint = only(&packages, "epaint")?;
    let source = epaint
        .source
        .as_deref()
        .ok_or("Cargo.lock 의 epaint 에 source 가 없다(경로 의존은 계약 행이 없다)")?;
    fork_sha(source)?;
    let version = epaint.version.as_deref().unwrap_or_default();
    if version != ACTIVE.version || source != ACTIVE.source {
        return Err(format!(
            "Cargo.lock 의 epaint({version}, {source})가 계약 행({}, {})과 다르다. {ROW_HINT}",
            ACTIVE.version, ACTIVE.source
        ));
    }
    Ok(ACTIVE)
}

/// 공통 crate가 대조한 값 그대로이고 쓰이지 않은 patch 기록이 없는지 본다.
pub fn common_crate_problems(cargo_lock: &str) -> Vec<String> {
    let packages = lock_packages(cargo_lock);
    let mut out = Vec::new();
    for (name, version, source, checksum) in COMMON_CRATES {
        match only(&packages, name) {
            Ok(p) => {
                let got = (
                    p.version.as_deref(),
                    p.source.as_deref(),
                    p.checksum.as_deref(),
                );
                if got != (Some(version), Some(source), Some(checksum)) {
                    out.push(format!("공통 crate {name} 가 대조한 값과 다르다: {got:?}"));
                }
            }
            Err(e) => out.push(e),
        }
    }
    if cargo_lock.lines().any(|l| l.trim() == "[[patch.unused]]") {
        out.push("Cargo.lock 에 쓰이지 않은 [patch] 기록([[patch.unused]])이 있다".to_string());
    }
    out
}

/// 공식 플러그인 잠금의 `epaint_patch_tree`가 행이 잇는 사본 트리인지 본다.
pub fn release_link(release_tree: &str, tree: &str) -> Result<(), String> {
    if release_tree == tree {
        Ok(())
    } else {
        Err(format!(
            "공식 플러그인 잠금의 epaint_patch_tree {release_tree} 가 행이 잇는 사본 트리 {tree} 와 다르다"
        ))
    }
}

/// Git 트리 목록의 한 항목. `path`는 목록 기준 상대 경로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub oid: String,
    pub path: String,
}

/// `git ls-tree -r` 텍스트 목록을 읽는다. 인용 경로·모드와 type 불일치·중복·충돌·범위 밖 경로를 거절한다.
pub fn parse_listing(text: &str) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let entry = parse_listing_line(line).map_err(|e| format!("목록 {}행: {e}", n + 1))?;
        out.push(entry);
    }
    check_paths(&out)?;
    Ok(out)
}

fn parse_listing_line(line: &str) -> Result<Entry, String> {
    if line.contains('\r') {
        return Err("CR 바이트가 있다".to_string());
    }
    let (meta, path) = line.split_once('\t').ok_or("탭이 없다")?;
    let fields: Vec<&str> = meta.split(' ').collect();
    let [mode, kind, oid] = fields[..] else {
        return Err(format!("mode type id 세 칸이 아니다: {meta}"));
    };
    if !matches!((mode, kind), ("100644" | "100755", "blob")) {
        return Err(format!("일반 파일 blob 이 아니다: {mode} {kind}"));
    }
    if oid.len() != 40 || !oid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(format!("object id 가 40자리 소문자 16진이 아니다: {oid}"));
    }
    if path.starts_with('"') {
        return Err(format!("인용된 경로는 받지 않는다: {path}"));
    }
    Ok(Entry {
        mode: mode.to_string(),
        oid: oid.to_string(),
        path: path.to_string(),
    })
}

fn check_paths(entries: &[Entry]) -> Result<(), String> {
    let mut files = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for e in entries {
        let parts: Vec<&str> = e.path.split('/').collect();
        if parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
        {
            return Err(format!("범위 밖이거나 빈 경로 성분: {}", e.path));
        }
        if !files.insert(e.path.clone()) {
            return Err(format!("중복 경로: {}", e.path));
        }
        for k in 1..parts.len() {
            dirs.insert(parts[..k].join("/"));
        }
    }
    match files.intersection(&dirs).next() {
        Some(p) => Err(format!("파일과 폴더가 같은 경로다: {p}")),
        None => Ok(()),
    }
}

/// 내용의 Git object id. `git hash-object --stdin --no-filters`(쓰기 없음)로 계산한다.
pub fn hash_object(kind: &str, bytes: &[u8]) -> Result<String, String> {
    let mut child = isolated_git()
        .args(["hash-object", "--stdin", "--no-filters", "-t", kind])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git hash-object 를 실행하지 못했다: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("git hash-object 의 stdin 을 열지 못했다")?
        .write_all(bytes)
        .map_err(|e| format!("git hash-object 에 쓰지 못했다: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("git hash-object 가 끝나지 않았다: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git hash-object 실패: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 파일 목록으로 루트 트리 id를 다시 계산한다. 폴더는 이름 끝에 `/`가 있는 것처럼 정렬한다.
pub fn tree_id(entries: &[Entry]) -> Result<String, String> {
    let mut files: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut subdirs: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for e in entries {
        match e.path.split_once('/') {
            Some((dir, rest)) => subdirs.entry(dir.to_string()).or_default().push(Entry {
                path: rest.to_string(),
                ..e.clone()
            }),
            None => {
                files.insert(e.path.clone(), (e.mode.clone(), e.oid.clone()));
            }
        }
    }
    let mut items: Vec<(Vec<u8>, String, String)> = Vec::new();
    for (name, (mode, oid)) in files {
        items.push((name.clone().into_bytes(), mode, oid));
    }
    for (name, children) in subdirs {
        let mut key = name.clone().into_bytes();
        key.push(b'/');
        items.push((key, "40000".to_string(), tree_id(&children)?));
    }
    items.sort();
    let mut body = Vec::new();
    for (key, mode, oid) in items {
        let name = key.strip_suffix(b"/").unwrap_or(&key);
        body.extend_from_slice(mode.as_bytes());
        body.push(b' ');
        body.extend_from_slice(name);
        body.push(0);
        body.extend_from_slice(&hex_bytes(&oid)?);
    }
    hash_object("tree", &body)
}

fn hex_bytes(oid: &str) -> Result<Vec<u8>, String> {
    (0..oid.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(oid.get(i..i + 2).unwrap_or_default(), 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|e| format!("object id {oid} 를 읽지 못했다: {e}"))
}

/// 표지 줄과 다음 줄의 짝을 사본의 표지 한 줄로 되돌린다. 나머지 바이트는 그대로 둔다.
pub fn reverse_markers(bytes: &[u8]) -> Result<(Vec<u8>, usize), String> {
    let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut count = 0;
    let mut i = 0;
    while i < lines.len() {
        let Some(prefix) = marker_prefix(lines[i]) else {
            out.push(lines[i].to_vec());
            i += 1;
            continue;
        };
        let next = lines.get(i + 1).copied().unwrap_or_default();
        let body = next
            .strip_prefix(prefix)
            .and_then(|r| r.strip_prefix(b" "))
            .filter(|r| !r.is_empty())
            .ok_or_else(|| {
                format!(
                    "{}행의 표지 다음 줄이 같은 주석 접두의 설명이 아니다",
                    i + 1
                )
            })?;
        let mut line = prefix.to_vec();
        line.push(b' ');
        line.extend_from_slice(OLD_MARKER.as_bytes());
        line.extend_from_slice(body);
        out.push(line);
        count += 1;
        i += 2;
    }
    Ok((out.join(&b'\n'), count))
}

/// 표지 줄이면 주석 접두(들여쓰기와 `//`·`///`·`//!`)를 돌려준다.
fn marker_prefix(line: &[u8]) -> Option<&[u8]> {
    let body = line.strip_suffix(MARKER.as_bytes())?.strip_suffix(b" ")?;
    let indent = body.iter().take_while(|b| **b == b' ').count();
    let slashes = body.get(indent..)?;
    matches!(slashes, b"//" | b"///" | b"//!").then_some(body)
}

/// 포크 커밋의 객체를 읽는 곳.
pub trait ForkObjects {
    /// `path` 아래 항목(경로는 `path` 기준). `recursive`가 거짓이면 바로 아래 항목만 준다. 조회 실패는 오류다.
    fn list(&self, path: &str, recursive: bool) -> Result<Vec<Entry>, String>;
    /// blob 바이트.
    fn blob(&self, oid: &str) -> Result<Vec<u8>, String>;
}

/// 사본 목록과 포크 커밋을 대조해 사본 트리 id를 돌려준다.
pub fn compare(row: &ForkRow, fork: &dyn ForkObjects) -> Result<String, String> {
    let vendor = parse_listing(row.vendor_listing)?;
    let tree = tree_id(&vendor)?;
    if tree != row.vendor_tree {
        return Err(format!(
            "사본 목록의 트리 id {tree} 가 행의 {} 와 다르다",
            row.vendor_tree
        ));
    }
    compare_src(row, &vendor, fork)?;
    compare_build_inputs(row, fork)?;
    Ok(tree)
}

fn compare_src(row: &ForkRow, vendor: &[Entry], fork: &dyn ForkObjects) -> Result<(), String> {
    let want: BTreeMap<&str, &str> = vendor
        .iter()
        .filter_map(|e| Some((e.path.strip_prefix("src/")?, e.oid.as_str())))
        .collect();
    let mut got = BTreeMap::new();
    let mut markers = 0;
    for e in fork.list("crates/epaint/src", true)? {
        if e.mode != "100644" {
            return Err(format!(
                "포크 src 의 {} 가 일반 파일이 아니다({})",
                e.path, e.mode
            ));
        }
        let (bytes, n) =
            reverse_markers(&fork.blob(&e.oid)?).map_err(|m| format!("{}: {m}", e.path))?;
        markers += n;
        got.insert(e.path, hash_object("blob", &bytes)?);
    }
    if markers != row.markers {
        return Err(format!(
            "되돌린 표지가 {markers}개다(행은 {}개)",
            row.markers
        ));
    }
    let differ: Vec<String> = want
        .keys()
        .map(|k| k.to_string())
        .chain(got.keys().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| want.get(k.as_str()).copied() != got.get(k).map(String::as_str))
        .collect();
    if differ.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "표지를 되돌린 포크 src 가 사본과 다른 파일: {differ:?}"
        ))
    }
}

fn compare_build_inputs(row: &ForkRow, fork: &dyn ForkObjects) -> Result<(), String> {
    let crate_dir = fork.list("crates/epaint", false)?;
    let manifest = blob_of(&crate_dir, "Cargo.toml")?;
    if manifest != row.epaint_manifest {
        return Err(format!(
            "포크 crates/epaint/Cargo.toml({manifest})이 대조한 매니페스트({})와 다르다",
            row.epaint_manifest
        ));
    }
    if crate_dir.iter().any(|e| e.path == "build.rs") {
        return Err("포크 crates/epaint 에 build.rs 가 있다".to_string());
    }
    let root = blob_of(&fork.list("", false)?, "Cargo.toml")?;
    if root != row.root_manifest {
        return Err(format!(
            "포크 루트 Cargo.toml({root})이 대조한 매니페스트({})와 다르다",
            row.root_manifest
        ));
    }
    Ok(())
}

fn blob_of(entries: &[Entry], name: &str) -> Result<String, String> {
    entries
        .iter()
        .find(|e| e.path == name)
        .map(|e| e.oid.clone())
        .ok_or_else(|| format!("포크에 {name} 가 없다"))
}

/// 저장소 지정 변수를 지운 git. 환경 변수로 주는 추가 객체 디렉터리를 빼고, 대체 ref
/// (`refs/replace/*`)를 따르지 않아 잠금 SHA 가 가리키는 원본 객체를 읽으며, 지연 가져오기·
/// 네트워크 프로토콜·암호 입력을 막는다.
fn isolated_git() -> Command {
    let mut cmd = crate::git_env::command("git");
    cmd.env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

/// Git 디렉터리 하나의 포크 커밋.
pub struct GitFork {
    pub git_dir: PathBuf,
    pub sha: String,
}

impl GitFork {
    fn git(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let out = isolated_git()
            .arg("--git-dir")
            .arg(&self.git_dir)
            .args(args)
            .output()
            .map_err(|e| format!("git 을 실행하지 못했다: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git {args:?} 실패({}): {}",
                self.git_dir.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(out.stdout)
    }
}

impl ForkObjects for GitFork {
    fn list(&self, path: &str, recursive: bool) -> Result<Vec<Entry>, String> {
        let spec = format!("{}:{path}", self.sha);
        let mut args = vec!["ls-tree", "-z"];
        if recursive {
            args.push("-r");
        }
        args.push(&spec);
        let raw = self.git(&args)?;
        raw.split(|b| *b == 0)
            .filter(|r| !r.is_empty())
            .map(parse_z_entry)
            .collect()
    }

    fn blob(&self, oid: &str) -> Result<Vec<u8>, String> {
        self.git(&["cat-file", "blob", oid])
    }
}

fn parse_z_entry(raw: &[u8]) -> Result<Entry, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "UTF-8 이 아닌 경로".to_string())?;
    let (meta, path) = text.split_once('\t').ok_or("ls-tree 항목에 탭이 없다")?;
    let fields: Vec<&str> = meta.split(' ').collect();
    let [mode, _kind, oid] = fields[..] else {
        return Err(format!("ls-tree 항목을 읽지 못했다: {meta}"));
    };
    Ok(Entry {
        mode: mode.to_string(),
        oid: oid.to_string(),
        path: path.to_string(),
    })
}

/// `sha` 객체를 가진 Git 디렉터리를 찾는다. 환경 변수가 먼저이고, 없으면 Cargo 의 git 저장소다.
pub fn find_fork(sha: &str) -> Result<GitFork, String> {
    if let Some(given) = std::env::var_os(FORK_GIT_ENV) {
        let git_dir = resolve_git_dir(Path::new(&given))?;
        let fork = GitFork {
            git_dir,
            sha: sha.to_string(),
        };
        return has_commit(&fork).then_some(fork).ok_or_else(|| {
            format!(
                "{FORK_GIT_ENV}={} 에 커밋 {sha} 가 없다",
                given.to_string_lossy()
            )
        });
    }
    let db = cargo_home()?.join_local("git").join_local("db");
    let mut tried = Vec::new();
    for dir in std::fs::read_dir(&db).into_iter().flatten().flatten() {
        let path = dir.path();
        if !dir.file_name().to_string_lossy().starts_with("egui-") {
            continue;
        }
        let fork = GitFork {
            git_dir: path.clone(),
            sha: sha.to_string(),
        };
        if has_commit(&fork) {
            return Ok(fork);
        }
        tried.push(path.display().to_string());
    }
    Err(format!(
        "포크 커밋 {sha} 의 Git 객체를 찾지 못했다. {FORK_GIT_ENV} 에 포크 clone 을 주거나 \
cargo fetch 로 Cargo 의 git 저장소({})를 준비한다. 본 곳: {tried:?}",
        db.display()
    ))
}

fn has_commit(fork: &GitFork) -> bool {
    fork.git(&["cat-file", "-e", &format!("{}^{{tree}}", fork.sha)])
        .is_ok()
}

fn resolve_git_dir(given: &Path) -> Result<PathBuf, String> {
    let out = isolated_git()
        .arg("-C")
        .arg(given)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .map_err(|e| format!("git 을 실행하지 못했다: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{FORK_GIT_ENV}={} 가 Git 저장소가 아니다: {}",
            given.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

// reason: 호스트와 독립된 빌드 도구에서 Cargo 홈 규칙 사용
#[allow(
    clippy::disallowed_methods,
    reason = "호스트와 독립된 빌드 도구에서 Cargo 홈 규칙 사용"
)]
fn cargo_home() -> Result<PathBuf, String> {
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        return Ok(PathBuf::from(home));
    }
    std::env::home_dir()
        .map(|h| h.join(".cargo"))
        .ok_or_else(|| "CARGO_HOME 도 홈 디렉터리도 없다".to_string())
}

#[cfg(test)]
mod tests;
