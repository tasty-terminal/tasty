//! 원격 dialer가 읽는 연결 레코드(`tasty-net-identity` `ConnectionRecord`)의 경로·게시·읽기.
//!
//! 레코드는 숫자 포트 파일 옆의 별도 파일이다. 경로는 포트 파일 경로에 [`RECORD_SUFFIX`]를 붙인
//! 것이라 기본은 `~/.tasty/tasty.port.record-v2`, `--port-file P`면 `P.record-v2`다. 숫자 포트
//! 파일(`tasty.port`·`tasty port`)은 로컬 IPC와 옛 dialer를 위해 그대로 둔다.
//!
//! 토큰은 레코드 파일과 `tasty port --record`의 stdout에만 나간다. 로그와 오류에는 싣지 않는다
//! (`ConnectionToken`의 `Debug`·`Display`도 값을 가린다).

use std::path::{Path, PathBuf};

pub use tasty_net_identity::{
    ConnectionRecord, ConnectionToken, IdentityError, ParsedRecord, RecordPublication,
    RetireOutcome,
};

/// 포트 파일 경로 뒤에 붙여 레코드 경로를 만드는 접미사. 판이 바뀌면 이름을 바꿔 옛 dialer가
/// 새 형식을 숫자로 잘못 읽지 않게 한다.
pub const RECORD_SUFFIX: &str = ".record-v2";

/// `tasty port --record`가 받는 인자 이름. 원격 발견이 subcommand 모드에서 넘긴다.
pub const RECORD_FLAG: &str = "--record";

/// 레코드 파일 하나의 최대 크기. 레코드는 100바이트 남짓이다. 더 크면 레코드가 아니다.
const MAX_RECORD_BYTES: u64 = 4096;

/// 포트 파일 경로에 대응하는 레코드 경로.
pub fn record_path_for(port_file: &Path) -> PathBuf {
    let mut path = port_file.as_os_str().to_owned();
    path.push(RECORD_SUFFIX);
    PathBuf::from(path)
}

/// 원격 데이터 폴더 안의 관례 레코드 파일 이름(`tasty.port.record-v2`).
pub fn record_file_name(port_file_name: &str) -> String {
    format!("{port_file_name}{RECORD_SUFFIX}")
}

/// 인스턴스 하나의 연결 신원: 시작 때 발급한 토큰과 불투명 인스턴스 ID. 인스턴스가 살아 있는
/// 동안 바뀌지 않는다.
#[derive(Clone)]
pub struct InstanceIdentity {
    token: ConnectionToken,
    instance_id: String,
}

impl std::fmt::Debug for InstanceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceIdentity")
            .field("token", &self.token)
            .field("instance_id", &self.instance_id)
            .finish()
    }
}

impl InstanceIdentity {
    /// 새 토큰(OS 난수 32바이트)을 만든다. 인스턴스 ID는 이 프로세스의 것(`system.info`·handshake와
    /// 같은 값, [`crate::instance::instance_id`])이다.
    pub fn issue() -> Result<Self, tasty_net_identity::RandomError> {
        let token = ConnectionToken::issue()?;
        let instance_id = crate::instance::instance_id().to_string();
        Ok(Self { token, instance_id })
    }

    pub fn token(&self) -> &ConnectionToken {
        &self.token
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    /// 이 신원과 포트로 만든 레코드.
    pub fn record(&self, port: u16) -> ConnectionRecord {
        ConnectionRecord {
            port,
            token: self.token.clone(),
            instance_id: self.instance_id.clone(),
        }
    }
}

/// 게시한 레코드와 그 신원. 인스턴스가 끝날 때 [`PublishedRecord::retire`]로 자기 게시분만 지운다.
#[derive(Debug)]
pub struct PublishedRecord {
    identity: InstanceIdentity,
    publication: RecordPublication,
}

impl PublishedRecord {
    /// 레코드를 `path`에 게시한다. 권한·잠금·교체는 `ConnectionRecord::publish`가 맡는다.
    pub fn publish(
        identity: InstanceIdentity,
        port: u16,
        path: &Path,
    ) -> Result<Self, IdentityError> {
        let publication = identity.record(port).publish(path)?;
        Ok(Self {
            identity,
            publication,
        })
    }

    pub fn identity(&self) -> &InstanceIdentity {
        &self.identity
    }

    pub fn path(&self) -> &Path {
        self.publication.path()
    }

    /// 경로의 파일이 자기 게시분일 때만 지운다. 새 인스턴스가 교체했으면 그대로 둔다.
    pub fn retire(self) -> Result<RetireOutcome, IdentityError> {
        self.publication.retire()
    }
}

/// 새 인스턴스가 게시하는 동안 경로의 이전 레코드를 같은 폴더의 숨은 이름으로 옮겨 둔 것.
/// 숫자 포트 파일까지 쓰면 [`RecordAside::discard`]로 지우고, 숫자 포트 파일을 쓰지 못하면
/// [`RecordAside::restore`]로 되돌린다. 이름만 바꿔 옮기므로 되돌린 파일은 이전 인스턴스의 파일 ID를
/// 그대로 가져, 그 인스턴스가 끝날 때의 정리가 자기 게시분으로 알아본다.
#[derive(Debug)]
pub struct RecordAside {
    path: PathBuf,
    aside: Option<PathBuf>,
}

impl RecordAside {
    /// `path`의 레코드를 레코드 게시 잠금 아래서 옮겨 둔다. 없거나 일반 파일이 아니면(폴더·링크 등,
    /// [`read_record`]가 레코드로 읽지 않는 것) 건드리지 않고 옮긴 것 없이 성공한다.
    pub fn take(path: &Path) -> std::io::Result<Self> {
        let _lock = tasty_utils::file_replace::lock(path)?;
        let untouched = Self {
            path: path.to_path_buf(),
            aside: None,
        };
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => return Ok(untouched),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(untouched),
            Err(error) => return Err(error),
        }
        let name = path.file_name().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "record path has no file name",
            )
        })?;
        let mut hidden = std::ffi::OsString::from(".");
        hidden.push(name);
        hidden.push(format!(".{}.aside", std::process::id()));
        let aside = path.with_file_name(hidden);
        let aside = match std::fs::rename(path, &aside) {
            Ok(()) => Some(aside),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self {
            path: path.to_path_buf(),
            aside,
        })
    }

    /// 옮겨 둔 레코드를 원래 경로에 되돌린다. 그 자리에 있는 파일은 교체한다.
    pub fn restore(self) -> std::io::Result<()> {
        let Some(aside) = self.aside else {
            return Ok(());
        };
        let _lock = tasty_utils::file_replace::lock(&self.path)?;
        std::fs::rename(aside, &self.path)
    }

    /// 옮겨 둔 레코드를 지운다.
    pub fn discard(self) -> std::io::Result<()> {
        match self.aside {
            Some(aside) => std::fs::remove_file(aside),
            None => Ok(()),
        }
    }
}

/// 로컬 레코드 파일 읽기 실패. 파일 내용은 담지 않는다(토큰이 들어 있을 수 있다).
#[derive(Debug, thiserror::Error)]
pub enum RecordReadError {
    /// 레코드 파일이 없다.
    #[error("connection record not found at {}", .path.display())]
    NotFound { path: PathBuf },
    /// 링크이거나, 일반 파일이 아니거나, 다른 사용자 소유이거나, 권한이 0600보다 넓다(Windows는
    /// 현재 사용자만 허용하는 보호된 DACL이 아니다).
    #[error("connection record at {} is not a private regular file", .path.display())]
    Unsafe { path: PathBuf },
    /// 열거나 읽지 못했다.
    #[error("connection record at {} could not be read: {kind}", .path.display())]
    Io {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    /// 레코드로 읽히지 않는다(숫자 포트만 있는 파일 포함).
    #[error("connection record at {} is not a record", .path.display())]
    Invalid { path: PathBuf },
}

/// `record`를 라이브러리 게시(`ConnectionRecord::publish`)로 써도 부모 폴더 권한이 그대로인지.
/// 게시는 기존 부모를 비밀 폴더 계약으로 좁힌다(Unix: 그룹·기타 비트를 지우고 빠진 소유자 비트를
/// 더한다, tasty-net-identity `secret_file::prepare_dir`). 부모가 현재 사용자 소유의 일반 폴더이고 그룹·
/// 기타 비트가 없고 소유자 rwx가 모두 있을 때만 바꿀 것이 없어 참이다. 사용자가 고른 포트 파일 경로의
/// 폴더를 바꾸지 않으려는 호스트가 게시 전에 본다. Windows 게시는 폴더를 바꾸지 않아 늘 참이다.
pub fn publish_keeps_parent_mode(record: &Path) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let parent = record
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let meta = std::fs::symlink_metadata(parent)?;
        let mode = meta.mode() & 0o7777;
        Ok(meta.is_dir()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && mode & 0o077 == 0
            && mode & 0o700 == 0o700)
    }
    #[cfg(not(unix))]
    {
        // Windows 게시는 폴더를 바꾸지 않으므로 경로를 볼 것이 없다.
        let _ = record;
        Ok(true)
    }
}

/// 레코드 파일을 권한 계약대로 열어 읽는다. Unix는 링크를 따르지 않고 열어, 연 핸들로 일반 파일·
/// 소유자(유효 uid)·권한(그룹·기타 비트 없음)을 본다. Windows는 재분석 지점을 따르지 않고 열어, 연
/// 핸들로 재분석 지점·일반 파일 아님을 거절하고 소유자(현재 사용자 SID)와 DACL(보호됨, 현재 사용자의
/// FullControl 항목 하나)을 본다. tasty-network에 공개 reader가 생기면 그쪽을 쓴다(NEEDS-REPO R5).
pub fn read_record(path: &Path) -> Result<ConnectionRecord, RecordReadError> {
    let text = read_private(path)?;
    match ConnectionRecord::parse(&text) {
        Ok(ParsedRecord::Record(record)) => Ok(record),
        Ok(ParsedRecord::LegacyPort(_)) | Err(_) => Err(RecordReadError::Invalid {
            path: path.to_path_buf(),
        }),
    }
}

fn read_private(path: &Path) -> Result<String, RecordReadError> {
    use std::io::Read;
    let io = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => RecordReadError::NotFound {
            path: path.to_path_buf(),
        },
        kind => RecordReadError::Io {
            path: path.to_path_buf(),
            kind,
        },
    };
    let unsafe_file = || RecordReadError::Unsafe {
        path: path.to_path_buf(),
    };
    let file = open_private(path).map_err(|e| {
        if is_link_refusal(&e) {
            unsafe_file()
        } else {
            io(e)
        }
    })?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() || !owned_and_private(&file, &meta) {
        return Err(unsafe_file());
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(RecordReadError::Invalid {
            path: path.to_path_buf(),
        });
    }
    String::from_utf8(bytes).map_err(|_| RecordReadError::Invalid {
        path: path.to_path_buf(),
    })
}

#[cfg(unix)]
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // 링크를 따르지 않고, FIFO에서 상대를 기다리지 않는다.
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
}

#[cfg(unix)]
fn is_link_refusal(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}

#[cfg(unix)]
fn owned_and_private(_file: &std::fs::File, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0
}

#[cfg(windows)]
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    use tasty_utils::windows_private_file as private;
    let file = private::open_without_following(path)?;
    let meta = file.metadata()?;
    if private::is_reparse_point(&meta) || !meta.is_file() {
        return Err(std::io::Error::other(LinkRefused));
    }
    Ok(file)
}

/// 연 핸들의 소유자가 현재 사용자이고 다른 주체에 권한이 없는지. 검사 자체가 실패해도 거절한다.
#[cfg(windows)]
fn owned_and_private(file: &std::fs::File, _meta: &std::fs::Metadata) -> bool {
    tasty_utils::windows_private_file::is_owned_and_private(file).unwrap_or_else(|error| {
        tracing::debug!(%error, "the security of a connection record could not be read");
        false
    })
}

/// Windows에서 연 핸들이 재분석 지점이거나 일반 파일이 아니어서 거절했다는 표지.
#[cfg(windows)]
#[derive(Debug)]
struct LinkRefused;

#[cfg(windows)]
impl std::fmt::Display for LinkRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a regular file")
    }
}

#[cfg(windows)]
impl std::error::Error for LinkRefused {}

#[cfg(windows)]
fn is_link_refusal(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<LinkRefused>())
}

#[cfg(test)]
#[path = "connection_record/tests.rs"]
mod tests;
