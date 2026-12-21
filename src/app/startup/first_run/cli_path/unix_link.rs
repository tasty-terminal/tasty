//! macOS·Linux의 CLI PATH 등록: `~/.local/bin/tasty` 링크와 동의 뒤 셸 rc 끝 한 줄.
//! 링크는 기준 진입점을 가리키고, 같은 링크·같은 줄이 이미 있으면 아무것도 하지 않는다.
//! 다른 파일이나 다른 대상 링크는 덮지 않는다. rc는 끝에 덧붙이기만 하고 기존 내용을 고치지 않는다.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use super::{CliPathStatus, PathConsent, first_on_path, same_file};
use crate::app::startup::first_run::wizard::ExternalEffect;

/// Tasty가 rc에 더한 줄을 알아보는 꼬리표. 같은 줄이 있으면 다시 더하지 않는다.
const RC_LINE_TAG: &str = "# added by Tasty";

/// rc 파일의 문법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RcSyntax {
    /// bash·zsh.
    Posix,
    Fish,
}

impl RcSyntax {
    /// rc에 더할 한 줄. `$HOME`은 셸이 펼친다.
    pub(crate) fn path_line(self) -> String {
        match self {
            Self::Posix => format!("export PATH=\"$HOME/.local/bin:$PATH\" {RC_LINE_TAG}"),
            Self::Fish => format!("set -gx PATH $HOME/.local/bin $PATH {RC_LINE_TAG}"),
        }
    }
}

/// 대상 셸의 rc 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RcTarget {
    pub(crate) path: PathBuf,
    pub(crate) syntax: RcSyntax,
}

/// 셸 rc 위치를 정하는 데 쓰는 환경 값.
#[derive(Debug, Clone, Default)]
pub(crate) struct RcEnv {
    pub(crate) zdotdir: Option<OsString>,
    pub(crate) xdg_config_home: Option<OsString>,
}

impl RcEnv {
    pub(crate) fn from_process() -> Self {
        Self {
            zdotdir: std::env::var_os("ZDOTDIR"),
            xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
        }
    }
}

/// 셸 경로로 rc 파일을 정한다. bash는 macOS에서 로그인 셸이 읽는 프로필([`bash_login_profile`]), 그 밖에서
/// `~/.bashrc`, zsh는 `$ZDOTDIR/.zshrc`(없으면 `~/.zshrc`), fish는 `config.fish`다. 그 밖의 셸은 없다.
pub(crate) fn rc_target_for(shell: &str, home: &Path, env: &RcEnv) -> Option<RcTarget> {
    let name = Path::new(shell).file_name()?.to_str()?;
    let non_empty = |value: &Option<OsString>| {
        value
            .as_ref()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let (path, syntax) = match name {
        "bash" if cfg!(target_os = "macos") => (bash_login_profile(home), RcSyntax::Posix),
        "bash" => (home.join_local(".bashrc"), RcSyntax::Posix),
        "zsh" => (
            non_empty(&env.zdotdir)
                .unwrap_or_else(|| home.to_path_buf())
                .join_local(".zshrc"),
            RcSyntax::Posix,
        ),
        "fish" => (
            non_empty(&env.xdg_config_home)
                .unwrap_or_else(|| home.join_local(".config"))
                .join_local("fish")
                .join_local("config.fish"),
            RcSyntax::Fish,
        ),
        _ => return None,
    };
    Some(RcTarget { path, syntax })
}

/// bash 로그인 셸이 읽는 프로필. `~/.bash_profile` → `~/.bash_login` → `~/.profile` 중 처음 있는
/// 파일이고, 셋 다 없으면 `~/.bash_profile`이다. 다른 프로필을 쓰던 사용자에게 `~/.bash_profile`을 새로
/// 만들면 그 프로필을 더 읽지 않게 되므로 있는 파일에 덧붙인다. 순서는 Tasty bash wrapper와 같다.
pub(crate) fn bash_login_profile(home: &Path) -> PathBuf {
    const ORDER: [&str; 3] = [".bash_profile", ".bash_login", ".profile"];
    ORDER
        .iter()
        .map(|name| home.join_local(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| home.join_local(ORDER[0]))
}

/// 판정과 등록의 입력.
#[derive(Debug, Clone)]
pub(crate) struct LinkEnv {
    /// 기준 진입점([`super::entry_point_of`]).
    pub(crate) entry_point: PathBuf,
    /// 감지 PATH. 호스트 프로세스가 받은 값 그대로다.
    pub(crate) host_path: Option<OsString>,
    pub(crate) cwd: PathBuf,
    pub(crate) home: PathBuf,
    /// 대상 셸의 rc. 지원하지 않는 셸이면 없다.
    pub(crate) rc: Option<RcTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkState {
    Absent,
    Ours,
    Broken,
    Other,
}

impl LinkEnv {
    pub(crate) fn link_path(&self) -> PathBuf {
        self.link_dir().join_local("tasty")
    }

    fn link_dir(&self) -> PathBuf {
        self.home.join_local(".local").join_local("bin")
    }

    fn link_state(&self) -> Result<LinkState, String> {
        let link = self.link_path();
        let meta = match std::fs::symlink_metadata(&link) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LinkState::Absent),
            Err(e) => return Err(format!("{}: {e}", link.display())),
        };
        if !meta.file_type().is_symlink() {
            return Ok(LinkState::Other);
        }
        match std::fs::metadata(&link) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LinkState::Broken),
            Err(e) => return Err(format!("{}: {e}", link.display())),
        }
        Ok(if same_file(&link, &self.entry_point) {
            LinkState::Ours
        } else {
            LinkState::Other
        })
    }

    fn link_dir_on_path(&self) -> bool {
        let Some(path) = &self.host_path else {
            return false;
        };
        let dir = self.link_dir();
        std::env::split_paths(path).any(|entry| {
            let entry = if entry.is_absolute() {
                entry
            } else {
                self.cwd.join_local(entry)
            };
            entry == dir || same_file(&entry, &dir)
        })
    }

    /// Tasty가 더한 줄이 rc에 있는지. 바이트로 읽어 UTF-8이 아닌 rc에서도 같은 줄을 찾는다. rc가 없으면
    /// 없는 것이고, 그 밖의 읽기 오류는 경로를 넣어 돌려준다.
    fn rc_has_line(&self) -> Result<bool, String> {
        let Some(rc) = &self.rc else {
            return Ok(false);
        };
        let bytes = match std::fs::read(&rc.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("{}: {e}", rc.path.display())),
        };
        Ok(contains_line(&bytes, &rc.syntax.path_line()))
    }

    /// 지금 상태를 판정한다. 파일을 만들거나 고치지 않는다.
    pub(crate) fn detect(&self) -> CliPathStatus {
        let found = first_on_path(self.host_path.as_deref(), &self.cwd);
        if found
            .as_deref()
            .is_some_and(|found| same_file(found, &self.entry_point))
        {
            return CliPathStatus::AlreadyOnPath;
        }
        let link = match self.link_state() {
            Ok(link) => link,
            Err(reason) => return CliPathStatus::Failed(reason),
        };
        match link {
            LinkState::Broken => return CliPathStatus::BrokenLink,
            LinkState::Other => return CliPathStatus::Conflict(self.link_path()),
            LinkState::Absent | LinkState::Ours => {}
        }
        if let Some(found) = found {
            return CliPathStatus::OtherFirst(found);
        }
        if link != LinkState::Ours {
            return CliPathStatus::Unregistered;
        }
        match (self.rc_has_line(), &self.rc) {
            (Err(reason), _) => CliPathStatus::Failed(reason),
            (Ok(true), Some(rc)) => CliPathStatus::RcLineUnobserved(rc.path.clone()),
            (Ok(_), _) => CliPathStatus::LinkedNotOnPath,
        }
    }

    /// 링크를 만들고, 링크 폴더가 감지 PATH에 없으며 동의했으면 rc 끝에 한 줄 더한다.
    /// 일어난 외부 효과와 등록 뒤 상태를 돌려준다. 덮어써야 하는 경우는 아무것도 바꾸지 않는다.
    pub(crate) fn register(&self, consent: PathConsent) -> (Vec<ExternalEffect>, CliPathStatus) {
        let mut effects = Vec::new();
        match self.link_state() {
            Ok(LinkState::Absent) => match self.create_link() {
                Ok(()) => effects.push(ExternalEffect::CliPathLinked),
                Err(reason) => return (effects, CliPathStatus::Failed(reason)),
            },
            Ok(LinkState::Ours) => {}
            Ok(LinkState::Broken) => return (effects, CliPathStatus::BrokenLink),
            Ok(LinkState::Other) => return (effects, CliPathStatus::Conflict(self.link_path())),
            Err(reason) => return (effects, CliPathStatus::Failed(reason)),
        }
        if consent == PathConsent::Granted
            && !self.link_dir_on_path()
            && let Some(rc) = &self.rc
        {
            match append_line_once(&rc.path, &rc.syntax.path_line()) {
                Ok(true) => effects.push(ExternalEffect::RcLineAppended(rc.path.clone())),
                Ok(false) => {}
                Err(reason) => return (effects, CliPathStatus::Failed(reason)),
            }
        }
        (effects, self.detect())
    }

    fn create_link(&self) -> Result<(), String> {
        let dir = self.link_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let link = self.link_path();
        std::os::unix::fs::symlink(&self.entry_point, &link)
            .map_err(|e| format!("{}: {e}", link.display()))
    }
}

/// `bytes`의 줄 중 앞뒤 ASCII 공백을 뺀 값이 `line`인 줄이 있는지. UTF-8이 아니어도 된다.
fn contains_line(bytes: &[u8], line: &str) -> bool {
    bytes
        .split(|byte| *byte == b'\n')
        .any(|l| l.trim_ascii() == line.as_bytes())
}

/// `line`이 없을 때만 파일 끝에 덧붙이고, 덧붙였는지 돌려준다. 마지막 줄이 줄바꿈으로 끝나지 않으면
/// 줄바꿈을 먼저 넣는다. 확인과 덧붙임은 rc 자체에 거는 advisory 잠금 안에서 해서, 같은 rc에 동시에
/// 등록하는 다른 인스턴스(다른 `TASTY_HOME`)와 겹쳐도 줄은 하나다. 잠금 파일은 따로 만들지 않는다.
/// 잠금을 정해진 시간 안에 얻지 못하면 경로가 든 오류다.
fn append_line_once(path: &Path, line: &str) -> Result<bool, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    // 쓰기로 열기 전에 읽기만으로 확인한다. 줄이 이미 든 읽기 전용 rc를 다시 등록해도 실패로 만들지
    // 않기 위해서다. 없으면 아래에서 잠금을 잡고 다시 확인한다.
    match std::fs::read(path) {
        Ok(bytes) if contains_line(&bytes, line) => return Ok(false),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(e)),
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)
        .map_err(fail)?;
    let locked = tasty_event_store::retry_while_held(|| match file.try_lock() {
        Ok(()) => Ok(Some(())),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    })
    .map_err(fail)?;
    if locked.is_none() {
        return Err(format!(
            "{}: another registration holds the file lock",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(fail)?;
    if contains_line(&bytes, line) {
        return Ok(false);
    }
    let prefix = if bytes.last().is_some_and(|last| *last != b'\n') {
        "\n"
    } else {
        ""
    };
    file.write_all(format!("{prefix}{line}\n").as_bytes())
        .map_err(fail)?;
    Ok(true)
}

#[cfg(test)]
#[path = "tests/unix_link_tests.rs"]
mod tests;
