//! 사용자 설정 파일을 원자적으로 교체하고 Tasty writer끼리 읽기-변경-교체를 직렬화한다.
//!
//! - [`replace`]: 같은 디렉터리의 고유 임시 파일에 쓰고 대상 이름으로 바꾼다. 다른 프로세스는 옛
//!   내용이나 새 내용 중 하나만 본다. 실패하면 원본은 그대로이고 임시 파일은 지운다.
//!   교체 성공은 전원 장애에서의 내구성 보장이 아니다(`sync`를 켠 경우만 내용을 디스크에 내린다).
//! - [`create_new`]: 새 파일만 만든다. 같은 이름이 있으면 실패하고 있던 파일은 그대로다.
//!   [`create_new_or_in_place`]는 그런 게시 연산이 없는 파일 시스템에서 대상을 직접 만들어 쓴다.
//! - 대상이 symlink면 링크를 따라가 실제 파일을 교체한다. 링크는 남는다. 끊긴 링크는 오류다.
//! - 기존 파일에 쓰기 권한이 있는지 먼저 확인하고, payload를 쓰기 전에 접근 권한을 옮긴다.
//!   Unix는 owner/group과 mode를 보존하고 Linux는 xattr/ACL, macOS는 ACL/xattr를 옮긴다.
//!   Windows는 원본 owner/group/DACL과 mandatory integrity label을 임시 파일 생성에 사용한다.
//!   내용 쓰기 전에 실제 label도 비교하며, 보존 실패면 원본을 교체하지 않는다.
//!   새 파일은 `new_mode`(Unix) 또는 기본 권한으로 만든다. 있던 파일의 넓은 권한을 물려받으면 안 되는
//!   비밀은 [`replace_private`]를 쓴다.
//! - [`lock`]: `<파일>.lock` 옆 파일에 배타 잠금을 잡는다. 교체되는 대상 inode가 아니라 고정된 잠금
//!   파일을 쓰므로 교체 뒤에도 같은 잠금이다. 참여하지 않는 외부 편집기는 막지 못한다.
//! - [`Fingerprint`]: 길이와 내용 해시. 읽은 뒤 교체 직전까지 외부 변경을 확인할 때 쓴다. 마지막
//!   확인과 교체 사이의 변경(TOCTOU)까지 막지는 않는다.

mod metrics;

use crate::local_path::LocalPathExt as _;
use crate::save_error::SaveError;

pub use metrics::{
    FILE_OPERATION_BOUNDS_US, FileOperationAttempt, FileOperationMetrics, FileOperationScope,
    FileOperationSnapshot, OperationSnapshot, observe_operations, observe_replacement,
};

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// symlink를 따라가는 최대 단계.
const MAX_LINKS: usize = 40;

#[cfg_attr(
    any(windows, target_os = "macos"),
    allow(
        unsafe_code,
        reason = "native access-control APIs preserve the original file security before replacement bytes are written"
    )
)]
mod metadata;

#[cfg_attr(
    windows,
    allow(
        unsafe_code,
        reason = "std has no rename that fails when the name exists; this module calls MoveFileExW without the replace flag"
    )
)]
mod new_file;

pub use new_file::{Access, NewFile, create_new, create_new_or_in_place};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 교체 선택 사항.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// 대상이 없을 때 새 파일의 Unix 권한. None이면 umask를 따른 기본 권한이다. 임시 파일도 처음부터
    /// 이 권한으로 만든다(비밀 값이 기본 권한으로 잠시라도 노출되지 않게).
    pub new_mode: Option<u32>,
    /// 교체 전에 임시 파일 내용을 디스크에 내린다.
    pub sync: bool,
}

/// `path`를 `bytes`로 원자적으로 교체한다. 기본 선택 사항을 쓴다.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_with(path, bytes, Options::default())
}

/// `path`를 `bytes`로 원자적으로 교체한다.
pub fn replace_with(path: &Path, bytes: &[u8], options: Options) -> io::Result<()> {
    metrics::measure(metrics::Kind::Replace, bytes.len(), || {
        replace_using(path, options, |file| write_temp(file, bytes, options.sync))
    })
}

/// Replace with the existing destination's security, or the source's security for a new
/// destination. This preserves owner/mode/ACL before writing payload, including on Windows.
/// The caller owns source/destination locks and conflict checks; files form no transaction.
pub fn replace_preserving(path: &Path, bytes: &[u8], metadata_source: &Path) -> io::Result<()> {
    metrics::measure(metrics::Kind::Replace, bytes.len(), || {
        let write = |file: &mut File| write_temp(file, bytes, false);
        replace_using_source(
            path,
            Options::default(),
            Some(metadata_source),
            false,
            write,
        )
    })
}

/// Remove one user file or symlink, observing the actual syscall only in an installed scope.
/// A NotFound result remains a failed syscall even if a caller treats absence as achieved.
/// Replacement's own temporary-file cleanup is not a user-file deletion operation.
pub fn remove(path: &Path) -> io::Result<()> {
    metrics::measure(metrics::Kind::Delete, 0, || fs::remove_file(path))
}

/// `path`를 `bytes`로 원자적으로 교체하되 새 파일의 권한으로 바꾼다. Unix에서는 소유자만 읽고 쓰고(0600), Windows에서는 폴더의
/// ACL을 물려받는다. 있던 파일의 mode, 소유자, ACL, 확장 속성은 옮기지 않는다. 내용은 처음부터 그 권한인 임시 파일에만 쓰므로
/// 넓은 권한이던 파일에는 놓이지 않는다. 권한은 파일을 만들 때만 정하고 따로 바꾸지 않아, Unix 권한이 없는 파일 시스템에서도
/// 그것 때문에 실패하지 않는다. 내용을 디스크에 내린 뒤 바꾼다.
pub fn replace_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    metrics::measure(metrics::Kind::Replace, bytes.len(), || {
        replace_private_using(path, |file| write_temp(file, bytes, true))
    })
}

fn replace_private_using(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let options = Options {
        new_mode: Some(0o600),
        sync: true,
    };
    replace_using_source(path, options, None, true, write)
}

fn replace_using(
    path: &Path,
    options: Options,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    replace_using_source(path, options, None, false, write)
}

/// `fresh`면 있던 파일은 쓸 수 있는지만 확인하고, 권한은 새 파일처럼 정한다.
fn replace_using_source(
    path: &Path,
    _options: Options,
    metadata_source: Option<&Path>,
    fresh: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let target = resolve_link(path)?;
    let permissions = match metadata_source {
        None => target.clone(),
        Some(source) => match fs::metadata(&target) {
            Ok(_) => target.clone(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => resolve_link(source)?,
            Err(error) => return Err(error),
        },
    };
    let existing = match fs::metadata(&permissions) {
        Ok(meta) => {
            // Rename permissions are directory permissions; preserve the old write access check.
            let file = OpenOptions::new().write(true).open(&permissions)?;
            Some((file, meta))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && metadata_source.is_none() => None,
        Err(e) => return Err(e),
    };
    let temp = temp_path(&target)?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        existing
            .as_ref()
            .filter(|_| !fresh)
            .map(|(_, meta)| meta.permissions().mode() & 0o600)
            .or(_options.new_mode)
    };
    #[cfg(not(any(unix, windows)))]
    let mode = _options.new_mode;
    #[cfg(windows)]
    let mut file = metadata::create(&temp, &permissions, existing.is_some() && !fresh)?;
    #[cfg(not(windows))]
    let mut file = create_temp(&temp, mode)?;
    let result = (|| {
        if let Some((source, meta)) = existing.as_ref().filter(|_| !fresh) {
            metadata::preserve(source, &file, meta)?;
        }
        write(&mut file)?;
        drop(file);
        fs::rename(&temp, &target)
    })();
    if result.is_err() {
        remove_temp(&temp);
    }
    result
}

fn remove_temp(temp: &Path) {
    if let Err(e) = fs::remove_file(temp)
        && e.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(temp = %temp.display(), error = %e, "could not remove a temporary file");
    }
}

fn write_temp(file: &mut File, bytes: &[u8], sync: bool) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()?;
    if sync {
        file.sync_all()?;
    }
    Ok(())
}

/// 링크를 따라간 실제 대상 경로. 대상이 없으면(새 파일) 마지막 경로를 그대로 돌려준다.
/// 링크가 가리키는 파일이 없으면 오류다.
pub fn resolve_link(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound && current == path => {
                return Ok(current);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    SaveError::new(
                        format!(
                            "{} is a link to {}, which does not exist",
                            path.display(),
                            current.display()
                        ),
                        "the file is a link to a file that does not exist",
                    ),
                ));
            }
            Err(e) => return Err(e),
        };
        if !meta.file_type().is_symlink() {
            return Ok(current);
        }
        let link = fs::read_link(&current)?;
        current = match current.parent() {
            Some(parent) if link.is_relative() => parent.join_local(link),
            _ => link,
        };
    }
    Err(io::Error::other(SaveError::new(
        format!("{} has too many levels of links", path.display()),
        "the file has too many levels of links",
    )))
}

fn temp_path(target: &Path) -> io::Result<PathBuf> {
    let name = target.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no file name", target.display()),
        )
    })?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut temp = std::ffi::OsString::from(".");
    temp.push(name);
    temp.push(format!(".{}.{seq}.tmp", std::process::id()));
    Ok(target.with_file_name(temp))
}

#[cfg(unix)]
fn create_temp(path: &Path, mode: Option<u32>) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    if let Some(mode) = mode {
        options.mode(mode);
    }
    options.open(path)
}

/// Windows에는 Unix 권한 비트가 없다. 새 파일은 상위 디렉터리의 ACL을 받는다.
#[cfg(not(any(unix, windows)))]
fn create_temp(path: &Path, _mode: Option<u32>) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// `<path>.lock` 파일의 배타 잠금. 놓으면(drop) 풀린다.
#[derive(Debug)]
pub struct WriteLock {
    _file: File,
}

// On Unix a concurrent fork may still hold a duplicate until exec. Closing our
// descriptor alone would then keep the lock beyond the caller's critical section.
#[cfg(unix)]
impl Drop for WriteLock {
    fn drop(&mut self) {
        if let Err(error) = self._file.unlock() {
            tracing::warn!(%error, "could not release the file replacement lock before close");
        }
    }
}

/// `path`의 쓰기 잠금을 잡는다. 다른 Tasty 프로세스가 쥐고 있으면 풀릴 때까지 기다린다.
/// 부팅의 첫 단계와 종료가 아니면 메인 루프에서 부르지 않는다.
pub fn lock(path: &Path) -> io::Result<WriteLock> {
    let file = open_lock_file(path)?;
    file.lock()?;
    Ok(WriteLock { _file: file })
}

/// Try the same participant lock once. Contention leaves the file untouched and returns None.
/// Filesystem open/resolve errors propagate; this does not promise zero-latency filesystem I/O.
pub fn try_lock(path: &Path) -> io::Result<Option<WriteLock>> {
    let file = open_lock_file(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(WriteLock { _file: file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// `path`의 잠금이 지키는 실제 파일. 두 경로의 값이 같으면 잠금 파일도 같으므로 한 프로세스가 둘을 함께
/// 잡으려 하면 끝나지 않는다. 잠금이나 파일을 만들지 않는다.
pub fn lock_target(path: &Path) -> io::Result<PathBuf> {
    let target = locked_file(path)?;
    // 대소문자를 구별하지 않는 파일 시스템에서 다르게 적은 이름도 같은 값이 되게 한다.
    match crate::path_resolve::canonical(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(target),
        other => other,
    }
}

fn locked_file(path: &Path) -> io::Result<PathBuf> {
    let target = resolve_link(path)?;
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    Ok(crate::path_resolve::canonical(parent)?.join_local(
        target
            .file_name()
            .ok_or_else(|| io::Error::other("file has no name"))?,
    ))
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    let mut name = locked_file(path)?.into_os_string();
    name.push(".lock");
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(PathBuf::from(name))
}

/// 파일 내용의 관측값. 없는 파일도 하나의 관측값이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fingerprint {
    Missing,
    Content { len: u64, hash: u64 },
}

impl Fingerprint {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self::Content {
            len: bytes.len() as u64,
            hash: hasher.finish(),
        }
    }

    /// 지금 파일의 관측값. 링크는 따라간다.
    pub fn read(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(Self::of_bytes(&bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::Missing),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests;
