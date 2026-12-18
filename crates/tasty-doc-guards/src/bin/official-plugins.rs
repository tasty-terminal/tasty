//! 공식 플러그인 잠금 파일(`official-plugins.lock.toml`)을 만들고 읽는다.
//! 셸·PowerShell 스크립트가 TOML을 직접 읽지 않도록 이 도구가 잠금 파일을 줄 단위 출력으로 바꾼다.
//! 네트워크는 쓰지 않는다. 내려받기는 호출하는 스크립트(`scripts/fetch-official-plugins.sh`)가 한다.
//!
//! ```text
//! official-plugins generate --meta <release-meta.toml> --tsv <plugins-<p>.tsv>... --out <lock>
//! official-plugins check [--lock <lock>]
//! official-plugins plan --platform <p> [--all] [--lock <lock>]
//! official-plugins verify --dir <받은 폴더> --platform <p> [--all] [--lock <lock>]
//! official-plugins unpack --dir <받은 폴더> --out <스테이징 폴더> --platform <p> [--all] [--bundle-check] [--lock <lock>]
//! official-plugins presigned --dir <푼 폴더>
//! official-plugins resolve --releases <목록> --candidates <후보 폴더> --out <폴더> [--root <체크아웃>]
//!                          [--repository <owner/name>] [--floor <하한 표>]
//! official-plugins floor-sources --tasty-releases <목록> --target <X.Y.Z>
//! official-plugins floor --tasty-releases <목록> --target <X.Y.Z> --sources <폴더> --out <하한 표>
//! ```
//!
//! `resolve`·`floor-sources`·`floor`는 공식 플러그인 해석의 오프라인 단계다(`scripts/resolve-official-plugins.sh`가
//! 부른다). 목록은 `태그\tdraft\tprerelease` 줄, 하한 표는 `id\t판` 줄이다. `resolve`는 먼저 BUILTINS id마다 `builtin\t<id>`를,
//! 다음에 후보마다 `candidate\t<태그>\tok\t<해석 잠금>` 또는 `candidate\t<태그>\tineligible\t<조건>\t<사유>` 한 줄을 내고,
//! 통과한 후보마다 `<out>/<태그>/official-plugins.lock.toml`(번들 집합만)과 그 후보를 고를 때의 누적 하한 표
//! `<out>/<태그>/floor.tsv`를 쓴다. 통과 후보가 있으면 0, 없으면 1이다. `floor-sources`는 하한 출처를
//! `legacy\t<태그>`(전환 전 판 태그 커밋의 잠금 파일) 또는 `resolution\t<태그>`(직전 판 감사 묶음) 줄로 내고,
//! 목표 판보다 높은 공개 정식 판이 있으면 1이다. `floor`는 `<sources>/<태그>.lock.toml`·
//! `<sources>/<태그>.resolution.txt`에서 누적 하한 표를 계산하고, 직전 판 기록이 없거나 읽히지 않으면 1이다.
//!
//! `--lock`을 생략하면 현재 디렉터리의 `official-plugins.lock.toml`을 읽는다.
//! `--all`이 없으면 `bundle = true` 플러그인만 다룬다.
//! `plan`은 플러그인마다 `id\tversion\tfile\turl\tsha256` 한 줄을 출력한다.
//! `unpack`은 먼저 `verify`와 같은 대조를 하고, 시스템 `tar`로 풀어 `<out>/<id>/`에 둔다.
//! 이미 있는 `<out>/<id>/`는 새것으로 바꾼다. `<out>`에 이번 계획에 없는 항목이 있으면 이름을 대고
//! 실패하며 지우지 않는다. 스테이징 폴더는 매번 비우거나 새로 만든다.
//! 풀기 전에 아카이브 목록을 읽어 `<id>/` 밖의 이름, 절대 경로, `..` 구성요소, 일반 파일·디렉터리가
//! 아닌 항목, 링크(종류 문자 `l`·`h` 또는 줄 끝의 링크 표기)를 거부한다. 아카이브의 최상위는 `<id>/` 하나여야 하고,
//! 그 아래 `tasty-plugin.toml`과 실행 파일이 있어야 하며, 매니페스트의 id·version이 잠금 파일과
//! 같아야 한다. 그 밖의 파일(언어 파일, 고지 파일 등)은 목록을 고정하지 않는다.
//! 실행 파일의 실행 비트는 이 도구가 unix에서 돌고 `--platform`이 `linux-*`·`macos-*`일 때만 본다
//! (`windows-*` 대상의 실행 파일은 모드를 보지 않는다). `--bundle-check`를 주면 매니페스트의 최상위
//! `bundle`(없으면 true)이 잠금 파일의 `bundle`과 같아야 한다.
//! `presigned`는 폴더 아래 일반 파일 가운데 이름이 ASCII 대소문자를 무시하고 `.sig`로 끝나는 것을 찾는다.
//! 종료코드(공식 플러그인 해석의 단계별 계약, docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절):
//! 0은 통과, 1은 검사 실패(형식·완비·해시 불일치·구조·매니페스트 대조·서명 파일), 2는 인자 오류와
//! 인자로 준 잠금·메타 파일을 읽지 못함, 3은 환경 오류(받은 파일·폴더 읽기 오류, `tar`를 실행하지 못함,
//! 풀기·쓰기 실패), 4는 `verify`에서 아직 받지 않은 파일만 있음이다.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::official_plugins::{
    LOCK_FILE, Lock, PlanItem, check, generate, manifest_top_level_bundle, manifest_top_level_str,
    parse_lock, plan, render,
};
use tasty_doc_guards::sha256::sha256_hex;

#[path = "official-plugins/resolve_cmd.rs"]
mod resolve_cmd;

const USAGE: &str = "usage: official-plugins <generate|check|plan|verify|unpack|presigned> [options]\n\
  generate --meta <release-meta.toml> --tsv <tsv>... --out <lock>\n\
  check [--lock <lock>]\n\
  plan --platform <p> [--all] [--lock <lock>]\n\
  verify --dir <dir> --platform <p> [--all] [--lock <lock>]\n\
  unpack --dir <dir> --out <out> --platform <p> [--all] [--bundle-check] [--lock <lock>]\n\
  presigned --dir <dir>\n\
  resolve --releases <list> --candidates <dir> --out <dir> [--root <dir>] [--repository <r>] [--floor <tsv>]\n\
  floor-sources --tasty-releases <list> --target <X.Y.Z>\n\
  floor --tasty-releases <list> --target <X.Y.Z> --sources <dir> --out <tsv>";

/// 검사 실패(후보 결함).
const DEFECT: u8 = 1;
/// 환경 오류.
const ENV: u8 = 3;
/// `verify`에서 아직 받지 않은 파일만 있음.
const NOT_FETCHED: u8 = 4;

/// 판정 전에 끝나는 오류. `code`가 2면 인자 오류이고 사용법을 함께 보인다.
struct Stop {
    code: u8,
    msg: String,
}

/// 인자 오류(종료코드 2).
fn usage(msg: String) -> Stop {
    Stop { code: 2, msg }
}

/// 환경 오류(종료코드 3).
fn env_error(msg: String) -> Stop {
    Stop { code: ENV, msg }
}

#[derive(Default)]
struct Args {
    lock: Option<PathBuf>,
    meta: Option<PathBuf>,
    tsvs: Vec<PathBuf>,
    out: Option<PathBuf>,
    dir: Option<PathBuf>,
    platform: Option<String>,
    all: bool,
    bundle_check: bool,
    releases: Option<PathBuf>,
    candidates: Option<PathBuf>,
    root: Option<PathBuf>,
    repository: Option<String>,
    floor: Option<PathBuf>,
    tasty_releases: Option<PathBuf>,
    target: Option<String>,
    sources: Option<PathBuf>,
}

fn parse_args(rest: &[String]) -> Result<Args, Stop> {
    let mut args = Args::default();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} 뒤에 값이 없다")))
        };
        match flag.as_str() {
            "--lock" => args.lock = Some(PathBuf::from(value()?)),
            "--meta" => args.meta = Some(PathBuf::from(value()?)),
            "--tsv" => args.tsvs.push(PathBuf::from(value()?)),
            "--out" => args.out = Some(PathBuf::from(value()?)),
            "--dir" => args.dir = Some(PathBuf::from(value()?)),
            "--platform" => args.platform = Some(value()?),
            "--all" => args.all = true,
            "--bundle-check" => args.bundle_check = true,
            "--releases" => args.releases = Some(PathBuf::from(value()?)),
            "--candidates" => args.candidates = Some(PathBuf::from(value()?)),
            "--root" => args.root = Some(PathBuf::from(value()?)),
            "--repository" => args.repository = Some(value()?),
            "--floor" => args.floor = Some(PathBuf::from(value()?)),
            "--tasty-releases" => args.tasty_releases = Some(PathBuf::from(value()?)),
            "--target" => args.target = Some(value()?),
            "--sources" => args.sources = Some(PathBuf::from(value()?)),
            other => return Err(usage(format!("모르는 인자: {other}"))),
        }
    }
    Ok(args)
}

fn read(path: &Path) -> Result<String, Stop> {
    std::fs::read_to_string(path)
        .map_err(|e| usage(format!("{}를 읽지 못했다: {e}", path.display())))
}

fn required<'a, T>(value: &'a Option<T>, flag: &str) -> Result<&'a T, Stop> {
    value
        .as_ref()
        .ok_or_else(|| usage(format!("{flag}가 필요하다")))
}

/// 잠금 파일을 읽고 검사한다. 형식·완비 문제가 있으면 출력하고 1로 끝낸다.
fn load_lock(args: &Args) -> Result<Result<Lock, ExitCode>, Stop> {
    let path = args
        .lock
        .clone()
        .unwrap_or_else(|| PathBuf::from(LOCK_FILE));
    let text = read(&path)?;
    let lock = match parse_lock(&text) {
        Ok(lock) => lock,
        Err(errors) => {
            report(&path, &errors);
            return Ok(Err(ExitCode::from(1)));
        }
    };
    let problems = check(&lock);
    if !problems.is_empty() {
        report(&path, &problems);
        return Ok(Err(ExitCode::from(1)));
    }
    Ok(Ok(lock))
}

fn report(path: &Path, problems: &[String]) {
    eprintln!(
        "[official-plugins] {}: 문제 {}건",
        path.display(),
        problems.len()
    );
    for p in problems {
        eprintln!("  {p}");
    }
}

fn cmd_generate(args: &Args) -> Result<ExitCode, Stop> {
    let meta = read(required(&args.meta, "--meta")?)?;
    let out = required(&args.out, "--out")?;
    if args.tsvs.is_empty() {
        return Err(usage("--tsv가 하나 이상 필요하다".into()));
    }
    let mut tsvs = Vec::new();
    for path in &args.tsvs {
        tsvs.push((path.display().to_string(), read(path)?));
    }
    match generate(&meta, &tsvs) {
        Ok(lock) => {
            std::fs::write(out, render(&lock))
                .map_err(|e| env_error(format!("{}에 쓰지 못했다: {e}", out.display())))?;
            let artifacts: usize = lock.plugins.iter().map(|p| p.artifacts.len()).sum();
            eprintln!(
                "[official-plugins] {} {}: 플러그인 {} · 산출물 {} → {}",
                lock.release.repository,
                lock.release.tag,
                lock.plugins.len(),
                artifacts,
                out.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(errors) => {
            report(Path::new("generate"), &errors);
            Ok(ExitCode::from(1))
        }
    }
}

fn planned(args: &Args, lock: &Lock) -> Result<Vec<PlanItem>, Stop> {
    let platform = required(&args.platform, "--platform")?;
    plan(lock, platform, args.all).map_err(usage)
}

/// 받은 파일 하나의 대조 결과 가운데 통과가 아닌 것.
enum Problem {
    /// 읽은 바이트의 해시가 다르다(후보 결함, 받기 캐시에서는 다시 받을 대상).
    Mismatch(String),
    /// 파일이 없다(아직 받지 않음).
    Missing(String),
    /// 없음이 아닌 읽기 오류(환경).
    Unreadable(String),
}

impl Problem {
    fn line(&self) -> &str {
        match self {
            Problem::Mismatch(l) | Problem::Missing(l) | Problem::Unreadable(l) => l,
        }
    }
}

/// 받은 폴더의 파일을 잠금 파일의 SHA-256과 대조한다. 문제 줄마다 파일 이름을 담는다.
/// 받기 스크립트가 `missing: `·`sha256 mismatch: ` 줄에서 다시 받을 파일 이름을 읽는다.
fn verify_items(dir: &Path, items: &[PlanItem]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for item in items {
        let path = dir.join_local(&item.file);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let got = sha256_hex(&bytes);
                if got != item.sha256 {
                    problems.push(Problem::Mismatch(format!(
                        "sha256 mismatch: {} (expected {}, got {got})",
                        item.file, item.sha256
                    )));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                problems.push(Problem::Missing(format!("missing: {} ({e})", item.file)));
            }
            Err(e) => problems.push(Problem::Unreadable(format!(
                "unreadable: {} ({e})",
                item.file
            ))),
        }
    }
    problems
}

/// 읽기 오류가 하나라도 있으면 3, 해시 불일치가 있으면 1, 없음만 있으면 4다.
fn verify_code(problems: &[Problem]) -> u8 {
    if problems.iter().any(|p| matches!(p, Problem::Unreadable(_))) {
        ENV
    } else if problems.iter().any(|p| matches!(p, Problem::Mismatch(_))) {
        DEFECT
    } else {
        NOT_FETCHED
    }
}

fn report_problems(path: &Path, problems: &[Problem]) {
    let lines: Vec<String> = problems.iter().map(|p| p.line().to_string()).collect();
    report(path, &lines);
}

fn cmd_verify(args: &Args, lock: &Lock) -> Result<ExitCode, Stop> {
    let dir = required(&args.dir, "--dir")?;
    let items = planned(args, lock)?;
    let problems = verify_items(dir, &items);
    if problems.is_empty() {
        eprintln!("[official-plugins] verified {} file(s)", items.len());
        Ok(ExitCode::SUCCESS)
    } else {
        report_problems(dir, &problems);
        Ok(ExitCode::from(verify_code(&problems)))
    }
}

/// 이 러너에서 대상 플랫폼 실행 파일의 실행 비트를 볼지. unix 러너이고 대상이 `linux-*`·`macos-*`일 때만 본다.
fn checks_exec_bit(platform: &str) -> bool {
    cfg!(unix) && (platform.starts_with("linux-") || platform.starts_with("macos-"))
}

/// 푼 결과 검사가 후보 결함(1)인지 환경 오류(3)인지.
enum Unpacked {
    Defects(Vec<String>),
    Env(String),
}

/// 압축을 푼 `<tmp>/<id>/`의 구조와 매니페스트 id·version(`bundle_check`면 `bundle`도)을 확인한다.
fn check_unpacked(tmp: &Path, item: &PlanItem, platform: &str, bundle_check: bool) -> Unpacked {
    let mut problems = Vec::new();
    match std::fs::read_dir(tmp) {
        Ok(entries) => {
            // 항목 하나라도 읽지 못하면 구조를 판정할 수 없으므로 환경 오류다.
            let names: Result<Vec<String>, std::io::Error> = entries
                .map(|e| e.map(|e| e.file_name().to_string_lossy().to_string()))
                .collect();
            let names = match names {
                Ok(names) => names,
                Err(e) => {
                    return Unpacked::Env(format!("{}: 푼 폴더를 읽지 못했다: {e}", item.file));
                }
            };
            if names != [item.id.clone()] {
                problems.push(format!(
                    "{}: 최상위 항목이 {}/ 하나가 아니다: {names:?}",
                    item.file, item.id
                ));
                return Unpacked::Defects(problems);
            }
        }
        Err(e) => {
            return Unpacked::Env(format!("{}: 푼 폴더를 읽지 못했다: {e}", item.file));
        }
    }
    let root = tmp.join_local(&item.id);
    // 링크를 따라가지 않는다. 풀기 전 목록 검사가 링크를 거부하지만, 풀린 결과도 다시 확인한다.
    let mut links = Vec::new();
    if let Err(e) = find_links(&root, &mut links) {
        return Unpacked::Env(format!("{}: 푼 폴더를 읽지 못했다: {e}", item.file));
    }
    if !links.is_empty() {
        problems.push(format!("{}: 푼 결과에 링크가 있다: {links:?}", item.file));
        return Unpacked::Defects(problems);
    }
    let exe = root.join_local(&item.executable);
    // 없음(NotFound)·일반 파일 아님은 결함, 그 밖의 읽기 오류는 환경 오류다.
    let exe_meta = match std::fs::symlink_metadata(&exe) {
        Ok(m) => Some(m).filter(|m| m.is_file()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Unpacked::Env(format!(
                "{}: 실행 파일 {} 을 읽지 못했다: {e}",
                item.file, item.executable
            ));
        }
    };
    if exe_meta.is_none() {
        problems.push(format!(
            "{}: 실행 파일 {} 이 없다",
            item.file, item.executable
        ));
    }
    if checks_exec_bit(platform) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(meta) = &exe_meta
                && meta.permissions().mode() & 0o111 == 0
            {
                problems.push(format!(
                    "{}: {} 에 실행 권한이 없다",
                    item.file, item.executable
                ));
            }
        }
    }
    let manifest = root.join_local("tasty-plugin.toml");
    let manifest_text = match std::fs::symlink_metadata(&manifest) {
        Ok(m) if m.is_file() => std::fs::read_to_string(&manifest),
        Ok(_) => Err(std::io::Error::other("일반 파일이 아니다")),
        Err(e) => Err(e),
    };
    match manifest_text {
        Ok(text) => {
            for (key, want) in [("id", &item.id), ("version", &item.version)] {
                let got = manifest_top_level_str(&text, key);
                if got.as_deref() != Some(want.as_str()) {
                    problems.push(format!(
                        "{}: tasty-plugin.toml {key} = {got:?}, 잠금 파일은 {want}",
                        item.file
                    ));
                }
            }
            if bundle_check {
                let got = manifest_top_level_bundle(&text);
                if got != Some(item.bundle) {
                    problems.push(format!(
                        "{}: 매니페스트와 메타의 번들 판정 불일치 (tasty-plugin.toml bundle = {got:?}, 잠금 파일은 {})",
                        item.file, item.bundle
                    ));
                }
            }
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::Other
            ) =>
        {
            problems.push(format!("{}: tasty-plugin.toml 이 없다 ({e})", item.file))
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => problems.push(format!(
            "{}: tasty-plugin.toml 이 UTF-8 이 아니다 ({e})",
            item.file
        )),
        Err(e) => {
            return Unpacked::Env(format!(
                "{}: tasty-plugin.toml 을 읽지 못했다 ({e})",
                item.file
            ));
        }
    }
    Unpacked::Defects(problems)
}

/// `root` 아래(자신 포함)의 심볼릭 링크를 따라가지 않고 모은다. 항목·폴더를 읽지 못하면 오류다(환경 오류로
/// 다룬다. 읽지 못한 곳에 링크가 있을 수 있으므로 건너뛰지 않는다).
fn find_links(root: &Path, links: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(root)?;
    if meta.file_type().is_symlink() {
        links.push(root.to_path_buf());
        return Ok(());
    }
    if meta.is_dir() {
        for entry in std::fs::read_dir(root)? {
            find_links(&entry?.path(), links)?;
        }
    }
    Ok(())
}

/// 쓰기 없는 목록을 읽는다. `tar`를 실행하지 못하면 `Err(Env)`, 실행했는데 실패하면 `Err(Defects)`다.
fn tar_list(archive_dir: &Path, item: &PlanItem, verbose: bool) -> Result<Vec<String>, Unpacked> {
    let flag = if verbose { "-tvzf" } else { "-tzf" };
    let out = Command::new("tar")
        .current_dir(archive_dir)
        .env("LC_ALL", "C")
        .arg(flag)
        .arg(&item.file)
        .output()
        .map_err(|e| Unpacked::Env(format!("{}: tar 를 실행하지 못했다: {e}", item.file)))?;
    if !out.status.success() {
        return Err(Unpacked::Defects(vec![format!(
            "{}: tar {flag} 실패 ({}): {}",
            item.file,
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )]));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

/// 이름이 `<id>` 또는 `<id>/...`이고, 절대 경로·드라이브 문자·`..` 구성요소가 없는지 본다.
fn entry_name_is_safe(name: &str, id: &str) -> bool {
    let bytes = name.as_bytes();
    if name.starts_with(['/', '\\']) || (bytes.len() >= 2 && bytes[1] == b':') {
        return false;
    }
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    parts.first() == Some(&id) && !parts.contains(&"..")
}

/// `-tv` 줄이 같은 순번 `-t` 이름으로 끝나고, 그 이름 바로 뒤에 링크 표기가 붙은 곳이 없는지 본다.
/// 링크 줄은 `<이름> link to <대상>`·`<이름> -> <대상>` 형식이라 대상이 이름과 같은 문자열로 끝나도
/// 앞쪽에 `<이름> link to `가 남아 걸린다. 표기는 공백 경계 뒤의 이름에 붙은 것만 찾으므로 소유자·그룹
/// 필드에 든 같은 문자열은 링크로 보지 않는다.
fn line_ends_with_name(line: &str, name: &str) -> bool {
    let Some(head) = line.strip_suffix(name) else {
        return false;
    };
    if !head.ends_with(' ') {
        return false;
    }
    // head 는 끝 공백을 포함한다. 대상이 이름과 같을 때도 `<이름> link to `가 온전히 남는다.
    ![" link to ", " -> "]
        .iter()
        .any(|mark| head.contains(&format!(" {name}{mark}")))
}

/// 풀기 전에 아카이브 항목을 검사한다. 공식 플러그인 아카이브에는 `<id>/` 아래의 일반 파일과
/// 디렉터리만 있다. 절대 경로, `..` 구성요소, 그 밖의 종류는 거부한다. 링크는 종류 문자(`l`·`h`)와,
/// 자세한 목록 줄이 이름 뒤에 링크 표기를 붙였는지로 거부한다.
fn check_entries(archive_dir: &Path, item: &PlanItem) -> Unpacked {
    let names = match tar_list(archive_dir, item, false) {
        Ok(names) => names,
        Err(e) => return e,
    };
    let long = match tar_list(archive_dir, item, true) {
        Ok(long) => long,
        Err(e) => return e,
    };
    if names.is_empty() || names.len() != long.len() {
        return Unpacked::Defects(vec![format!(
            "{}: 아카이브 목록을 읽지 못했다 (이름 {}줄, 자세한 목록 {}줄)",
            item.file,
            names.len(),
            long.len()
        )]);
    }
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, line) in names.iter().zip(&long) {
        if !seen.insert(name.trim_end_matches('/')) {
            problems.push(format!("{}: 중복 아카이브 항목: {name}", item.file));
        }
        if !entry_name_is_safe(name, &item.id) {
            problems.push(format!(
                "{}: 아카이브 항목이 안전하지 않다: {name}",
                item.file
            ));
        }
        // 종류 문자는 줄 첫 글자다. 정상 헤더라면 GNU tar와 bsdtar 모두 심볼릭 링크는 `l`, 하드 링크는
        // `h`로 시작한다. 이름 안의 ` -> `·` link to `는 일반 파일일 수 있어 종류 판정에 쓰지 않는다.
        if !matches!(line.chars().next(), Some('-' | 'd')) {
            problems.push(format!(
                "{}: 일반 파일·디렉터리가 아닌 항목: {name} ({line})",
                item.file
            ));
        } else if !line_ends_with_name(line, name) {
            // bsdtar는 mode 필드에 종류 비트가 든 하드 링크 헤더를 `-`로 보인다. 링크 줄은 이름 뒤에
            // ` link to <대상>`(하드)이나 ` -> <대상>`(심볼릭)이 붙으므로 줄이 이름으로 끝나는지 본다.
            problems.push(format!(
                "{}: 자세한 목록 줄이 항목 이름으로 끝나지 않는다(링크 표기): {name} ({line})",
                item.file
            ));
        }
    }
    Unpacked::Defects(problems)
}

fn extract(archive_dir: &Path, item: &PlanItem, tmp: &Path) -> Result<(), String> {
    // -f 에는 상대 이름을 준다. GNU tar 는 `C:` 처럼 콜론이 든 -f 인자를 원격 호스트로 읽는다.
    let out = Command::new("tar")
        .current_dir(archive_dir)
        .arg("-xzf")
        .arg(&item.file)
        .arg("-C")
        .arg(tmp)
        .output()
        .map_err(|e| format!("{}: tar 를 실행하지 못했다: {e}", item.file))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{}: tar 실패 ({}): {}",
            item.file,
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn io(what: &str, path: &Path, e: std::io::Error) -> Stop {
    env_error(format!("{what} {}: {e}", path.display()))
}

const TMP_NAME: &str = ".official-plugins-unpack";

// reason: 호스트 초기화와 무관한 독립 빌드 도구로 작업 폴더 기준을 보존
#[allow(
    clippy::disallowed_methods,
    reason = "호스트 초기화와 무관한 독립 빌드 도구로 작업 폴더 기준을 보존"
)]
fn absolute(path: &Path) -> Result<PathBuf, Stop> {
    std::path::absolute(path).map_err(|e| io("절대 경로로 바꾸지 못했다", path, e))
}

/// `<out>`에 이번 계획의 id와 작업 폴더가 아닌 항목이 있으면 그 이름을 돌려준다. 지우지 않는다.
fn unplanned_entries(out: &Path, items: &[PlanItem]) -> Result<Vec<String>, Stop> {
    let entries = match std::fs::read_dir(out) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io("폴더를 읽지 못했다", out, e)),
    };
    let mut stale = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| io("폴더를 읽지 못했다", out, e))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name != TMP_NAME && !items.iter().any(|i| i.id == name) {
            stale.push(name);
        }
    }
    stale.sort();
    Ok(stale)
}

fn cmd_unpack(args: &Args, lock: &Lock) -> Result<ExitCode, Stop> {
    // tar 는 받은 폴더를 현재 디렉터리로 삼아 실행하므로 경로를 처음에 절대 경로로 확정한다.
    let dir = absolute(required(&args.dir, "--dir")?)?;
    let out = absolute(required(&args.out, "--out")?)?;
    let platform = required(&args.platform, "--platform")?.clone();
    let dir = dir.as_path();
    let out = out.as_path();
    let items = planned(args, lock)?;
    let problems = verify_items(dir, &items);
    if !problems.is_empty() {
        report_problems(dir, &problems);
        // 풀기 전 대조에서는 없음도 후보 결함이다(받기 단계가 이미 받았어야 한다).
        let code = if verify_code(&problems) == ENV {
            ENV
        } else {
            DEFECT
        };
        return Ok(ExitCode::from(code));
    }
    let stale = unplanned_entries(out, &items)?;
    if !stale.is_empty() {
        let problems: Vec<String> = stale
            .iter()
            .map(|name| {
                format!("이번 계획에 없는 항목: {name} (스테이징 폴더는 매번 비우거나 새로 만든다)")
            })
            .collect();
        report(out, &problems);
        return Ok(ExitCode::from(DEFECT));
    }
    std::fs::create_dir_all(out).map_err(|e| io("폴더를 만들지 못했다", out, e))?;
    let tmp = out.join_local(TMP_NAME);
    let mut failures = Vec::new();
    for item in &items {
        match check_entries(dir, item) {
            Unpacked::Env(e) => return env_stop(out, &tmp, e),
            Unpacked::Defects(problems) if !problems.is_empty() => {
                failures.extend(problems);
                continue;
            }
            Unpacked::Defects(_) => {}
        }
        if tmp.exists() {
            std::fs::remove_dir_all(&tmp).map_err(|e| io("지우지 못했다", &tmp, e))?;
        }
        std::fs::create_dir_all(&tmp).map_err(|e| io("폴더를 만들지 못했다", &tmp, e))?;
        // 목록을 읽은 아카이브의 풀기(쓰기) 실패는 환경 오류다.
        if let Err(e) = extract(dir, item, &tmp) {
            return env_stop(out, &tmp, e);
        }
        match check_unpacked(&tmp, item, &platform, args.bundle_check) {
            Unpacked::Env(e) => return env_stop(out, &tmp, e),
            Unpacked::Defects(problems) if !problems.is_empty() => {
                failures.extend(problems);
                continue;
            }
            Unpacked::Defects(_) => {}
        }
        let dest = out.join_local(&item.id);
        if dest.exists() {
            std::fs::remove_dir_all(&dest).map_err(|e| io("지우지 못했다", &dest, e))?;
        }
        std::fs::rename(tmp.join_local(&item.id), &dest)
            .map_err(|e| io("옮기지 못했다", &dest, e))?;
        println!("staged\t{}\t{}", item.id, item.version);
    }
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp).map_err(|e| io("지우지 못했다", &tmp, e))?;
    }
    if failures.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        report(out, &failures);
        Ok(ExitCode::from(DEFECT))
    }
}

/// 환경 오류로 멈춘다. 작업 폴더는 지우기를 시도하고, 지우지 못해도 원래 오류를 알린다.
fn env_stop(out: &Path, tmp: &Path, e: String) -> Result<ExitCode, Stop> {
    if tmp.exists()
        && let Err(rm) = std::fs::remove_dir_all(tmp)
    {
        eprintln!(
            "[official-plugins] {} 을 지우지 못했다: {rm}",
            tmp.display()
        );
    }
    report(out, &[e]);
    Ok(ExitCode::from(ENV))
}

/// 이름이 ASCII 대소문자를 무시하고 `.sig`로 끝나는지. Bash `find -iname '*.sig'`·PowerShell `-like "*.sig"`와 같은 판정이다.
fn is_signature_name(name: &std::ffi::OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".sig")
}

/// `dir` 아래(링크를 따라가지 않음) 일반 파일 가운데 서명 파일 이름을 모은다. 읽기 오류는 그대로 돌려준다.
fn find_signatures(dir: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            find_signatures(&entry.path(), found)?;
        } else if kind.is_file() && is_signature_name(&entry.file_name()) {
            found.push(entry.path());
        }
    }
    Ok(())
}

/// 패키징이 서명을 쓸 자리(`<dir>/<id>/tasty-plugin.toml.sig`)에 일반 파일이 아닌 항목(폴더 등)이 있는 것을
/// 모은다. 그 자리에는 서명을 쓰지 못한다(`sign-bundle.sh --dir`). 일반 파일은 `find_signatures`가 잡는다.
fn find_blocked_signature_paths(dir: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let sig = entry.path().join_local("tasty-plugin.toml.sig");
        match std::fs::symlink_metadata(&sig) {
            Ok(meta) if !meta.is_file() => found.push(sig),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// 받은 플러그인은 서명 없이 와야 한다. 서명 파일이 있거나 서명을 쓸 자리가 막혀 있으면 1, 폴더를 읽지
/// 못하면 3이다. 서명 파일 판정은 일반 파일만 보고(`scripts/lib/bundled-plugins.sh`·`scripts/sign-bundle.sh`·
/// `scripts/build-windows.ps1`의 이중 확인과 같은 규칙), 서명 자리의 폴더 등은 따로 본다.
fn cmd_presigned(args: &Args) -> Result<ExitCode, Stop> {
    let dir = required(&args.dir, "--dir")?;
    let mut found = Vec::new();
    find_signatures(dir, &mut found).map_err(|e| io("폴더를 읽지 못했다", dir, e))?;
    let mut blocked = Vec::new();
    find_blocked_signature_paths(dir, &mut blocked)
        .map_err(|e| io("폴더를 읽지 못했다", dir, e))?;
    if found.is_empty() && blocked.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    found.sort();
    blocked.sort();
    let lines: Vec<String> = found
        .iter()
        .map(|p| format!("presigned: {}", p.display()))
        .chain(
            blocked
                .iter()
                .map(|p| format!("signature path is not a regular file: {}", p.display())),
        )
        .collect();
    eprintln!("[official-plugins] fetched plugins must arrive unsigned:");
    report(dir, &lines);
    Ok(ExitCode::from(DEFECT))
}

fn run(argv: &[String]) -> Result<ExitCode, Stop> {
    let Some((cmd, rest)) = argv.split_first() else {
        return Err(usage("하위 명령이 없다".into()));
    };
    let args = parse_args(rest)?;
    match cmd.as_str() {
        "generate" => return cmd_generate(&args),
        "presigned" => return cmd_presigned(&args),
        "resolve" => return resolve_cmd::resolve(&args),
        "floor-sources" => return resolve_cmd::floor_sources(&args),
        "floor" => return resolve_cmd::floor(&args),
        _ => {}
    }
    let lock = match load_lock(&args)? {
        Ok(lock) => lock,
        Err(code) => return Ok(code),
    };
    match cmd.as_str() {
        "check" => {
            let artifacts: usize = lock.plugins.iter().map(|p| p.artifacts.len()).sum();
            eprintln!(
                "[official-plugins] {} {}: 플러그인 {} · 산출물 {} · 문제 0",
                lock.release.repository,
                lock.release.tag,
                lock.plugins.len(),
                artifacts
            );
            Ok(ExitCode::SUCCESS)
        }
        "plan" => {
            for item in planned(&args, &lock)? {
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    item.id, item.version, item.file, item.url, item.sha256
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "verify" => cmd_verify(&args, &lock),
        "unpack" => cmd_unpack(&args, &lock),
        other => Err(usage(format!("모르는 하위 명령: {other}"))),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(code) => code,
        Err(Stop { code: 2, msg }) => {
            eprintln!("[official-plugins] {msg}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Stop { code, msg }) => {
            eprintln!("[official-plugins] {msg}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::line_ends_with_name;
    #[cfg(unix)]
    use tasty_doc_guards::local_path::LocalPathExt as _;

    /// 푼 폴더 안을 읽지 못하면 링크 검사가 건너뛰지 않고 오류를 낸다(unpack은 이를 환경 오류 3으로 낸다).
    /// 권한을 무시하는 root 실행에서는 읽기가 성공하므로 판정하지 않는다.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_unpacked_folder_is_an_error_not_a_pass() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tasty_doc_guards::temp_scratch::Scratch::new("official-plugins-find-links");
        let locked = scratch
            .path()
            .join_local("com.tasty.alpha")
            .join_local("lang");
        std::fs::create_dir_all(&locked).expect("mkdir");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let readable_anyway = std::fs::read_dir(&locked).is_ok();
        let mut links = Vec::new();
        let result = super::find_links(&scratch.path().join_local("com.tasty.alpha"), &mut links);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755))
            .expect("chmod back");
        if !readable_anyway {
            assert!(result.is_err(), "읽지 못한 폴더를 통과시켰다: {links:?}");
        }
        assert!(
            super::find_links(&scratch.path().join_local("com.tasty.alpha"), &mut links).is_ok()
        );
    }

    #[test]
    fn listing_lines_must_end_with_the_entry_name() {
        let name = "com.tasty.alpha/hl";
        // 정상 줄(GNU tar, bsdtar).
        assert!(line_ends_with_name(
            "-rw-r--r-- u/g 2 2026-11-15 00:36 com.tasty.alpha/hl",
            name
        ));
        assert!(line_ends_with_name(
            "-rw-r--r--  0 0  0  2 Jan  1  1970 com.tasty.alpha/hl",
            name
        ));
        assert!(line_ends_with_name(
            "drwxr-xr-x  0 0  0  0 Jan  1  1970 com.tasty.alpha/",
            "com.tasty.alpha/"
        ));
        // 이름에 링크 표기가 든 일반 파일.
        assert!(line_ends_with_name(
            "-rw-r--r--  0 0  0  2 Jan  1  1970 com.tasty.alpha/lang/a link to b.toml",
            "com.tasty.alpha/lang/a link to b.toml"
        ));
        assert!(line_ends_with_name(
            "-rw-r--r-- u/g 1 2026-11-15 00:36 com.tasty.alpha/a -> b",
            "com.tasty.alpha/a -> b"
        ));
        // bsdtar가 `-`로 보인 하드 링크, 심볼릭 링크, 대상이 이름과 같은 문자열로 끝나는 링크.
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 0  0  0 Jan  1  1970 com.tasty.alpha/hl link to com.tasty.alpha/exe",
            name
        ));
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 0  0  0 Jan  1  1970 com.tasty.alpha/hl -> /bin/sh",
            name
        ));
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 0  0  0 Jan  1  1970 com.tasty.alpha/hl link to com.tasty.alpha/hl",
            name
        ));
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 0  0  0 Jan  1  1970 com.tasty.alpha/hl link to y com.tasty.alpha/hl",
            name
        ));
        assert!(!line_ends_with_name("com.tasty.alpha/hl", name));
    }

    #[test]
    fn owner_and_group_names_with_link_words_are_not_links() {
        let name = "com.tasty.alpha/file";
        // bsdtar는 uname·gname을 공백으로, GNU tar는 uname/gname으로 보인다.
        for line in [
            "-rw-r--r--  0 a link to b  wheel  2 Jan  1  1970 com.tasty.alpha/file",
            "-rw-r--r--  0 x -> y  wheel  2 Jan  1  1970 com.tasty.alpha/file",
            "-rw-r--r--  0 root  a link to b  2 Jan  1  1970 com.tasty.alpha/file",
            "-rw-r--r-- a link to b/x -> y 2 2026-11-15 00:36 com.tasty.alpha/file",
        ] {
            assert!(line_ends_with_name(line, name), "{line}");
        }
        // 같은 소유자 필드여도 이름 바로 뒤의 링크 표기는 걸린다.
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 a link to b  wheel  0 Jan  1  1970 com.tasty.alpha/file link to com.tasty.alpha/file",
            name
        ));
        assert!(!line_ends_with_name(
            "-rw-r--r--  0 x -> y  wheel  0 Jan  1  1970 com.tasty.alpha/file -> z com.tasty.alpha/file",
            name
        ));
    }
}
