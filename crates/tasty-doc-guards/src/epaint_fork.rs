//! 공식 플러그인 계약 (e)축의 epaint 대조.
//!
//! 본체는 epaint를 egui 포크의 고정 커밋에서 받는다. 공식 플러그인도 같은 포크로 빌드하고, 그 빌드가 쓴
//! `crates/epaint`의 Git 트리 id를 릴리스 메타에 남긴다. [`ACTIVE`]는 `Cargo.lock`의 epaint 출처 하나를 그
//! 트리 id에 잇는다. [`compare`]는 그 출처의 포크 커밋에서 트리 id를 읽어 행과 같은지, epaint의 매니페스트가
//! 값을 물려받는 루트 `Cargo.toml`이 대조를 마친 것인지 본다. epaint의 소스·매니페스트·빌드 스크립트는 모두
//! 그 트리에 들어 있다.
//!
//! 행을 바꾸는 조건과 절차는 docs/dev-guide/plugin-packaging.md 의 "계약 호환 가드" 절이다.

use crate::local_path::LocalPathExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 포크 저장소 URL. `Cargo.lock` 출처의 앞부분이다.
pub const FORK_URL: &str = "https://github.com/tasty-terminal/egui-fix.git";

/// 포크 저장소 Git 디렉터리를 직접 주는 환경 변수. 작업 트리 루트도 받는다.
pub const FORK_GIT_ENV: &str = "TASTY_EPAINT_FORK_GIT";

/// `Cargo.lock` 출처 하나와 그 포크 커밋의 epaint 트리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkRow {
    /// `Cargo.lock` epaint 항목의 `version`.
    pub version: &'static str,
    /// `Cargo.lock` epaint 항목의 `source` 전체.
    pub source: &'static str,
    /// 포크 커밋의 `crates/epaint` 트리 id. 잠금 파일의 `epaint_patch_tree`와 비교한다.
    /// 이름은 epaint 사본을 저장소에 두던 때의 것이다. 공식 플러그인의 릴리스 스크립트가 이 이름으로 값을 읽는다.
    pub vendor_tree: &'static str,
    /// 포크 커밋의 루트 `Cargo.toml` blob id. workspace 상속의 출처다.
    pub root_manifest: &'static str,
}

/// 지금 고른 행. 포크 rev를 바꾸면 이 행을 통째로 바꾼다.
pub const ACTIVE: ForkRow = ForkRow {
    version: "0.37.0",
    source: "git+https://github.com/tasty-terminal/egui-fix.git?rev=544c8e3a52f1e845b716cfaa4409dfb8f5c57c96#544c8e3a52f1e845b716cfaa4409dfb8f5c57c96",
    vendor_tree: "efff144026f9c6be4b0c541fb56ab02d970ac58d",
    root_manifest: "399748f7415474adc5f93cddd92dcd5c1b4d7f37",
};

/// 포크 epaint가 workspace 경로로 가리키다 레지스트리로 돌린 crate와 대조한 값(name, version, source, checksum).
pub const COMMON_CRATES: [(&str, &str, &str, &str); 3] = [
    (
        "emath",
        "0.37.0",
        "registry+https://github.com/rust-lang/crates.io-index",
        "e73ce90f54750be8672c02be0743fe47530e6f251e066f0ee2869b59eb297af5",
    ),
    (
        "ecolor",
        "0.37.0",
        "registry+https://github.com/rust-lang/crates.io-index",
        "31bcbef0d4263a63eb32c4834e5d711613035ce1333468e107d928923e21e6e2",
    ),
    (
        "epaint_default_fonts",
        "0.37.0",
        "registry+https://github.com/rust-lang/crates.io-index",
        "cfc1cc505827f4c23eedc297975a0fd038268d41293f389dd8ff3b574aefab19",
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

/// 공식 플러그인 잠금의 `epaint_patch_tree`가 행의 epaint 트리인지 본다.
pub fn release_link(release_tree: &str, tree: &str) -> Result<(), String> {
    if release_tree == tree {
        Ok(())
    } else {
        Err(format!(
            "공식 플러그인 잠금의 epaint_patch_tree {release_tree} 가 행의 epaint 트리 {tree} 와 다르다"
        ))
    }
}

/// Git 트리의 한 항목. `path`는 그 트리 기준 이름이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub oid: String,
    pub path: String,
}

/// 포크 커밋의 객체를 읽는 곳.
pub trait ForkObjects {
    /// `path` 바로 아래 항목. 조회 실패는 오류다.
    fn list(&self, path: &str) -> Result<Vec<Entry>, String>;
}

/// 행과 포크 커밋을 대조해 epaint 트리 id를 돌려준다.
pub fn compare(row: &ForkRow, fork: &dyn ForkObjects) -> Result<String, String> {
    let tree = entry_id(&fork.list("crates")?, "epaint", "040000")?;
    if tree != row.vendor_tree {
        return Err(format!(
            "포크 crates/epaint 의 트리({tree})가 행({})과 다르다",
            row.vendor_tree
        ));
    }
    let root = entry_id(&fork.list("")?, "Cargo.toml", "100644")?;
    if root != row.root_manifest {
        return Err(format!(
            "포크 루트 Cargo.toml({root})이 대조한 매니페스트({})와 다르다",
            row.root_manifest
        ));
    }
    Ok(tree)
}

fn entry_id(entries: &[Entry], name: &str, mode: &str) -> Result<String, String> {
    entries
        .iter()
        .find(|e| e.path == name && e.mode == mode)
        .map(|e| e.oid.clone())
        .ok_or_else(|| format!("포크에 {name}({mode}) 가 없다"))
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
    fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
        let raw = self.git(&["ls-tree", "-z", &format!("{}:{path}", self.sha)])?;
        raw.split(|b| *b == 0)
            .filter(|r| !r.is_empty())
            .map(parse_z_entry)
            .collect()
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
