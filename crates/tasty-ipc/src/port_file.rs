//! 데이터 루트의 tasty.port 조회와 저장. 기본 루트는 debug/release에 따라 구분한다.

mod identity;

use tasty_utils::local_path::LocalPathExt as _;

use std::path::{Path, PathBuf};

use anyhow::Result;

use tasty_utils::path::tasty_home;

/// 포트 조회 실패 조건. 소비자가 번역하며 Display의 기본 영어는 CLI 카탈로그와 맞춘다.
#[derive(Debug, thiserror::Error)]
pub enum PortFileError {
    /// tasty home 을 확정하지 못해 포트 파일 경로 자체를 만들 수 없다.
    #[error("Could not determine config directory")]
    HomeUnresolved,
    #[error("--port-file '{}' cannot be read as a path. The command was not run.", .path.display())]
    InvalidPath { path: PathBuf },
    /// 지정한 포트 파일이 없다. 인스턴스 미실행이나 다른 데이터 루트를 확인한다.
    #[error("No running tasty instance found (port file not found at {})", .path.display())]
    NotFound {
        /// 실제로 찾아본 경로. 홈이 갈릴 때(`TASTY_HOME`) 사용자가 대조하는 값이라
        /// 문구를 만드는 쪽에 그대로 넘긴다.
        path: PathBuf,
    },
    /// 파일은 있으나 포트 번호로 읽히지 않는다.
    #[error("Invalid port file contents")]
    Invalid,
}

/// Port file 경로 (`tasty_home()/tasty.port`).
///
/// debug/release 격리는 루트(`tasty_home()`)가 담당한다 — debug 빌드는
/// `~/.tasty-debug/tasty.port`, release 는 `~/.tasty/tasty.port`. 루트가 갈리므로
/// 파일명 접미사(`-debug`)는 두지 않는다.
pub fn port_file_path() -> Option<PathBuf> {
    tasty_home().map(|dir| dir.join_local("tasty.port"))
}

/// 기본 port file 에서 포트 읽기 — CLI 클라이언트가 사용.
pub fn read_port_file() -> Result<u16, PortFileError> {
    read_port_file_from(None)
}

/// 지정 경로가 있으면 그 경로, 없으면 기본 port file 경로.
pub fn resolve_port_file_path(port_file: Option<&str>) -> Result<PathBuf, PortFileError> {
    match port_file {
        Some(p) => custom_path_from_launch(Path::new(p)),
        None => port_file_path().ok_or(PortFileError::HomeUnresolved),
    }
}

/// Keep the name beside which the record is written, even when the number file is a link.
fn custom_path_from_launch(path: &Path) -> Result<PathBuf, PortFileError> {
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    tasty_utils::path_resolve::resolve_native_path(path).map_err(|_| PortFileError::InvalidPath {
        path: path.to_owned(),
    })
}

/// 지정 경로 (또는 기본) 의 port file 에서 포트 읽기.
pub fn read_port_file_from(port_file: Option<&str>) -> Result<u16, PortFileError> {
    let path = resolve_port_file_path(port_file)?;
    let contents = std::fs::read_to_string(&path)
        .map_err(|_| PortFileError::NotFound { path: path.clone() })?;
    contents
        .trim()
        .parse::<u16>()
        .map_err(|_| PortFileError::Invalid)
}

/// port file이 있는 폴더의 인스턴스 파일로 그 포트를 쓴 인스턴스가 끝났는지 본다. 기본 port
/// file은 홈에 있으므로 홈의 인스턴스 파일을 읽는다. 다른 폴더를 지정했고 그 폴더에 인스턴스 파일이
/// 없으면 판별하지 않는다.
pub fn port_owner(port_file_path: &Path, port: u16) -> crate::instance_file::PortOwner {
    match port_file_path.parent() {
        Some(dir) => crate::instance_file::port_owner_in(dir, port),
        None => crate::instance_file::PortOwner::Unknown,
    }
}

/// Completed lifecycle publication. This is not a queued save receipt.
#[derive(Debug)]
pub struct PortFilePublication {
    path: PathBuf,
    target: PathBuf,
    contents: String,
    identity: Option<identity::PinnedFile>,
}

impl PortFilePublication {
    /// Try the participant lock once; contention or an unknown/replaced generation is preserved.
    /// Nonparticipating writers can still race the final check/unlink.
    pub fn cleanup_if_owned(&self) -> std::io::Result<bool> {
        use tasty_utils::file_replace;
        let Some(_lock) = file_replace::try_lock(&self.path)? else {
            return Ok(false);
        };
        let Some(identity) = &self.identity else {
            return Ok(false);
        };
        if file_replace::resolve_link(&self.path)? != self.target {
            return Ok(false);
        }
        // Reject nonregular replacements before open (a FIFO open could wait for a peer).
        match std::fs::metadata(&self.path) {
            Ok(meta) if !meta.is_file() => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() || !identity.matches(&file)? {
            return Ok(false);
        }
        if !has_contents(&file, &self.contents)? {
            return Ok(false);
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// Publish only after a complete atomic replacement; unreadable originals are preserved.
/// New Unix files are 0600. Existing metadata and live symlinks use the common replacement policy.
pub fn publish_port_file_to(port: u16, custom_path: Option<&Path>) -> Result<PortFilePublication> {
    let prepared = prepare_publication(custom_path)?;
    publish_observed(port, prepared, RecordStep::None, || Ok(()), |()| {})
        .map(|(publication, ())| publication)
}

/// [`publish_port_file_to`]와 같되, 포트 파일의 게시 잠금을 쥔 채 `before`를 실행한 뒤 숫자를 쓴다.
/// 호스트는 `before`에서 옆 연결 레코드를 게시한다. 같은 포트 파일 경로를 쓰는 두 인스턴스의 게시가
/// 이 잠금으로 줄을 서므로 레코드와 숫자 파일이 서로 다른 인스턴스를 가리킨 채 둘 다 성공하지 않는다.
/// `before`가 오류면 숫자를 쓰지 않고 그 오류를 돌려준다. 숫자를 쓰지 못하면 같은 잠금을 쥔 채
/// `undo`에 `before`의 결과를 넘겨 되돌리게 한 뒤 오류를 돌려준다. 잠금을 놓은 뒤 되돌리면 그사이 게시한
/// 다른 인스턴스의 레코드를 덮을 수 있다. 숫자 파일의 실제 대상이 옆 레코드 파일이거나 옆 레코드가 숫자
/// 파일을 가리키는 링크이면 두 게시 잠금이 같은 파일이라 레코드 게시가 이 잠금을 기다려 멈추므로,
/// `before`를 실행하기 전에 거절한다.
pub fn publish_port_file_with<T>(
    port: u16,
    custom_path: Option<&Path>,
    before: impl FnOnce() -> Result<T>,
    undo: impl FnOnce(T),
) -> Result<(PortFilePublication, T)> {
    let prepared = prepare_publication(custom_path)?;
    publish_observed(port, prepared, RecordStep::Beside, before, undo)
}

/// 숫자 게시 잠금 안에서 옆 연결 레코드를 다루는지. 다루면 레코드 게시 잠금이 숫자 게시 잠금과 같은 파일인
/// 경로를 먼저 거절한다. 숫자만 쓰는 게시는 레코드 잠금을 잡지 않으므로 거절하지 않는다.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordStep {
    None,
    Beside,
}

struct PreparedPublication {
    path: PathBuf,
    target: PathBuf,
    observed: tasty_utils::file_replace::Fingerprint,
}

fn prepare_publication(custom_path: Option<&Path>) -> Result<PreparedPublication> {
    use tasty_utils::file_replace::{self, Fingerprint};
    let path = custom_path
        .map(custom_path_from_launch)
        .transpose()?
        .or_else(port_file_path)
        .ok_or(PortFileError::HomeUnresolved)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let target = file_replace::resolve_link(&path)?;
    // Check the resolved destination before observing or replacing an existing file.
    if let Some(home) = tasty_home()
        && same_publication_location(
            &target,
            &home.join_local(tasty_net_identity::DEVICE_KEY_FILE),
        )?
    {
        anyhow::bail!("port file must not replace the device key");
    }
    match std::fs::metadata(&target) {
        Ok(meta) if !meta.is_file() => anyhow::bail!("port file is not a regular file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let observed = Fingerprint::read(&target)?;
    Ok(PreparedPublication {
        path,
        target,
        observed,
    })
}

fn publish_observed<T>(
    port: u16,
    prepared: PreparedPublication,
    record_step: RecordStep,
    before: impl FnOnce() -> Result<T>,
    undo: impl FnOnce(T),
) -> Result<(PortFilePublication, T)> {
    use tasty_utils::file_replace::{self, Fingerprint};
    let PreparedPublication {
        path,
        target,
        observed,
    } = prepared;
    let locked = (|| -> Result<_> {
        let lock = file_replace::lock(&path)?;
        if file_replace::resolve_link(&path)? != target || Fingerprint::read(&target)? != observed {
            anyhow::bail!("port file changed while preparing publication");
        }
        // 두 게시 잠금은 각 경로의 링크를 따른 대상 옆에 정해지므로, 그 대상이 같은 위치(대소문자를 구분하지
        // 않는 볼륨의 대소문자 차이 포함)면 같은 잠금이다. 레코드가 숫자 파일을 가리키는 링크여도 같다.
        // 같은지 판정하지 못하면 레코드 단계가 자기 잠금을 기다릴 수 있으므로 통과시키지 않고 오류로 끝낸다.
        // 레코드 자리가 잠금이 따라갈 수 없는 링크면 그 잠금은 열리지 않으므로 레코드 단계에 맡긴다.
        let record = crate::connection_record::record_path_for(&path);
        if record_step == RecordStep::Beside && same_publication_location(&target, &record)? {
            anyhow::bail!(
                "port file {} and its connection record {} lead to the same file",
                path.display(),
                record.display()
            );
        }
        Ok(lock)
    })();
    let _lock = locked?;
    let done = before()?;
    match write_locked(port, path, target) {
        Ok(publication) => Ok((publication, done)),
        Err(error) => {
            undo(done);
            Err(error)
        }
    }
}

/// 숫자 게시 대상 `a`와 레코드 경로 `b`가 같은 위치인지. 상대 경로는 OS가 그 문자열을 여는 기준
/// (`path_resolve::resolve_os_path`, 실행 폴더 기준이고 `~`를 펴지 않음)으로 절대화한 뒤
/// `path_resolve::same_location`으로 비교한다. 풀거나 비교하지 못하면 오류다. 다만 `b`가 고리를 이룬 링크처럼
/// 잠금이 따라갈 수 없는 자리면 그 잠금은 열리지 않아 기다릴 일이 없으므로 같지 않다고 본다.
fn same_publication_location(a: &Path, b: &Path) -> Result<bool> {
    use anyhow::Context;
    use tasty_utils::path_resolve;
    if tasty_utils::file_replace::resolve_link(b).is_err() {
        return Ok(false);
    }
    let absolute = |path: &Path| -> Result<PathBuf> {
        if path.is_absolute() {
            return Ok(path.to_path_buf());
        }
        let text = path
            .to_str()
            .with_context(|| format!("{} is not a UTF-8 path", path.display()))?;
        path_resolve::resolve_os_path(text)
            .with_context(|| format!("{} could not be resolved", path.display()))
    };
    let (a, b) = (absolute(a)?, absolute(b)?);
    path_resolve::same_location(&a, &b).with_context(|| {
        format!(
            "could not tell whether {} and {} are the same file",
            a.display(),
            b.display()
        )
    })
}

/// 게시 잠금을 쥔 채 숫자를 쓰고 정리용 신원을 잡는다.
fn write_locked(port: u16, path: PathBuf, target: PathBuf) -> Result<PortFilePublication> {
    use tasty_utils::file_replace::{self, Options};
    let bytes = port.to_string();
    file_replace::replace_with(
        &path,
        bytes.as_bytes(),
        Options {
            new_mode: Some(0o600),
            sync: false,
        },
    )?;
    // Capture while the publication lock is held; the open file pins this generation's ID.
    // Unknown identity disables deletion, never startup discovery or the numeric wire format.
    let identity = match identity::PinnedFile::open(&path, &bytes) {
        Ok(identity) => Some(identity),
        Err(error) => {
            tracing::warn!(%error, "port published without cleanup identity; preserving it on teardown");
            None
        }
    };
    tracing::info!(path = %path.display(), "published port file");
    Ok(PortFilePublication {
        path,
        target,
        contents: bytes,
        identity,
    })
}

fn has_contents(file: &std::fs::File, expected: &str) -> std::io::Result<bool> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes == expected.as_bytes())
}

/// Blocking startup barrier. Returning Ok means the complete port is observable by discovery.
pub fn write_port_file_to(port: u16, custom_path: Option<&Path>) -> Result<()> {
    publish_port_file_to(port, custom_path).map(|_| ())
}

#[cfg(test)]
#[path = "port_file/tests.rs"]
mod tests;
