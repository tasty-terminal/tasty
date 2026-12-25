//! 같은 이름이 있으면 실패하는 새 파일 게시. 임시 파일에 모두 쓴 뒤 이름을 한 번에 붙인다. 존재 검사와 게시가
//! 한 연산이라 그 사이에 다른 프로세스가 만든 파일을 덮지 않는다. 링크는 끊겼더라도 이름을 차지한 것으로 본다.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use rustix::io::Errno;

/// 임시 파일에 이름을 붙이려 한 결과. 이름이 이미 있는 것을 비롯한 그 밖의 실패는 오류로 돌려준다.
#[derive(Debug)]
pub(super) enum Published {
    Done,
    /// 이 파일 시스템에는 이름이 있으면 실패하는 게시 연산이 없다. 마지막 연산의 오류를 담는다.
    #[cfg_attr(
        windows,
        allow(
            dead_code,
            reason = "MoveFileExW without the replace flag works on every Windows file system"
        )
    )]
    Unsupported(io::Error),
}

/// 새 파일을 읽을 수 있는 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// 폴더의 기본값. Unix는 umask, Windows는 폴더의 ACL을 따른다.
    Folder,
    /// 소유자만. Unix는 0600, Windows는 지금 사용자만 허용하는 보호된 DACL이다.
    Owner,
}

/// `path`에 `bytes`를 담은 새 파일을 만든다. 내용을 디스크에 내린 뒤 이름을 붙인다. 이름이 이미 있으면
/// [`io::ErrorKind::AlreadyExists`]이고 그 파일은 그대로다.
pub fn create_new(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    NewFile::open(path, access)?.publish(bytes)
}

/// [`create_new`]를 두 단계로 나눈 것. 열지 못한 것과 연 뒤에 쓰지 못한 것을 가려야 할 때 쓴다. 이름을 붙이기 전에
/// 버리면 임시 파일을 지운다.
pub struct NewFile {
    path: PathBuf,
    temp: PathBuf,
    /// 임시 파일이 남아 있으면 있다.
    file: Option<File>,
}

impl NewFile {
    /// 쓸 파일을 연다. 아직 `path`에는 아무것도 없다.
    pub fn open(path: &Path, access: Access) -> io::Result<Self> {
        let temp = super::temp_path(path)?;
        let file = create_temp(&temp, access)?;
        Ok(Self {
            path: path.to_owned(),
            temp,
            file: Some(file),
        })
    }

    /// 내용을 쓰고 디스크에 내린 뒤 이름을 붙인다. 실패는 [`create_new`]와 같다.
    pub fn publish(self, bytes: &[u8]) -> io::Result<()> {
        super::metrics::measure(super::metrics::Kind::Replace, bytes.len(), || {
            let write = |file: &mut File| super::write_temp(file, bytes, true);
            match self.publish_with(write, publish)? {
                Published::Done => Ok(()),
                Published::Unsupported(error) => Err(error),
            }
        })
    }

    fn publish_with(
        mut self,
        write: impl FnOnce(&mut File) -> io::Result<()>,
        publish: impl FnOnce(&Path, &Path) -> io::Result<Published>,
    ) -> io::Result<Published> {
        let mut file = self.file.take().expect("an unpublished file is open");
        let result = write(&mut file).and_then(|()| {
            drop(file);
            publish(&self.temp, &self.path)
        });
        if !matches!(result, Ok(Published::Done)) {
            super::remove_temp(&self.temp);
        }
        result
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            super::remove_temp(&self.temp);
        }
    }
}

/// [`create_new`]와 같지만, 그 게시 연산이 없는 파일 시스템(macOS의 FAT32·exFAT 등)에서는 `path`를 직접
/// 만들어 쓴다. 이때도 있던 파일은 덮지 않고 쓰지 못하면 만든 파일을 지운다. 다만 쓰는 도중 프로세스가
/// 끝나면 덜 쓴 파일이 남을 수 있으므로, 덜 쓴 파일을 읽으면 안 되는 곳에는 [`create_new`]를 쓴다.
/// 직접 만드는 파일도 처음부터 `access`의 권한이다.
pub fn create_new_or_in_place(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    super::metrics::measure(super::metrics::Kind::Replace, bytes.len(), || {
        let write = |file: &mut File| super::write_temp(file, bytes, true);
        create_or_in_place_with(path, access, write, publish)
    })
}

pub(super) fn create_or_in_place_with(
    path: &Path,
    access: Access,
    write: impl Fn(&mut File) -> io::Result<()>,
    publish: impl FnOnce(&Path, &Path) -> io::Result<Published>,
) -> io::Result<()> {
    match create_with(path, access, &write, publish)? {
        Published::Done => Ok(()),
        Published::Unsupported(_) => create_in_place(path, access, write),
    }
}

fn create_in_place(
    path: &Path,
    access: Access,
    write: impl Fn(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = create_temp(path, access)?;
    let result = write(&mut file);
    drop(file);
    if result.is_err() {
        super::remove_temp(path);
    }
    result
}

/// 임시 파일에 쓰고 `publish`로 이름을 붙인다. 이름을 붙이지 못했으면 임시 파일은 남지 않는다.
pub(super) fn create_with(
    path: &Path,
    access: Access,
    write: impl Fn(&mut File) -> io::Result<()>,
    publish: impl FnOnce(&Path, &Path) -> io::Result<Published>,
) -> io::Result<Published> {
    NewFile::open(path, access)?.publish_with(write, publish)
}

#[cfg(not(windows))]
fn create_temp(temp: &Path, access: Access) -> io::Result<File> {
    super::create_temp(temp, (access == Access::Owner).then_some(0o600))
}

#[cfg(windows)]
fn create_temp(temp: &Path, access: Access) -> io::Result<File> {
    use crate::windows_private_file as private;
    if access == Access::Folder {
        return fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temp);
    }
    let file = private::create_private(temp)?;
    // 내용을 쓰기 전에 실제로 적용된 권한을 확인한다. ACL이 없는 파일 시스템은 여기서 거절된다.
    match private::is_owned_and_private(&file) {
        Ok(true) => Ok(file),
        other => {
            drop(file);
            super::remove_temp(temp);
            Err(other.err().unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the file system did not keep the file private to its owner",
                )
            }))
        }
    }
}

#[cfg(unix)]
pub(super) fn publish(temp: &Path, path: &Path) -> io::Result<Published> {
    publish_by(
        || rename_exclusive(temp, path),
        || link_then_unlink(temp, path),
    )
}

/// 배타적 rename, 링크 순서로 시도한다. 앞 연산을 지원하지 않을 때만 다음으로 넘어간다.
#[cfg(unix)]
pub(super) fn publish_by(
    rename: impl FnOnce() -> io::Result<()>,
    link: impl FnOnce() -> io::Result<()>,
) -> io::Result<Published> {
    match rename() {
        Ok(()) => return Ok(Published::Done),
        Err(error) if is_one_of(&error, RENAME_UNSUPPORTED) => {}
        Err(error) => return Err(error),
    }
    match link() {
        Ok(()) => Ok(Published::Done),
        Err(error) if is_one_of(&error, LINK_UNSUPPORTED) => Ok(Published::Unsupported(error)),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn is_one_of(error: &io::Error, list: &[Errno]) -> bool {
    Errno::from_io_error(error).is_some_and(|errno| list.contains(&errno))
}

/// 배타적 rename을 모르는 파일 시스템이나 커널의 오류. ENOTSUP과 EOPNOTSUPP는 Linux에서 같은 값이고
/// macOS에서 다른 값이다.
#[cfg(unix)]
const RENAME_UNSUPPORTED: &[Errno] = &[Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP];

/// 링크를 지원하지 않는 파일 시스템의 오류. Linux 커널은 EPERM을 돌려주고, FUSE 파일 시스템은 ENOSYS나
/// EOPNOTSUPP를 돌려줄 수 있다.
#[cfg(any(target_os = "linux", target_os = "android"))]
const LINK_UNSUPPORTED: &[Errno] = &[Errno::PERM, Errno::NOSYS, Errno::OPNOTSUPP];

/// 링크를 지원하지 않는 파일 시스템의 오류. macOS의 EPERM은 지원 여부가 아니라 거절이므로 넣지 않는다.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
const LINK_UNSUPPORTED: &[Errno] = &[Errno::NOTSUP, Errno::OPNOTSUPP];

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
fn rename_exclusive(temp: &Path, path: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, temp, CWD, path, RenameFlags::NOREPLACE)?)
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_os = "macos"))
))]
fn rename_exclusive(_temp: &Path, _path: &Path) -> io::Result<()> {
    Err(Errno::NOSYS.into())
}

/// 링크도 이름이 있으면 실패한다. 이름을 붙인 뒤 임시 이름을 지우지 못한 것은 게시의 실패가 아니다.
#[cfg(unix)]
pub(super) fn link_then_unlink(temp: &Path, path: &Path) -> io::Result<()> {
    fs::hard_link(temp, path)?;
    super::remove_temp(temp);
    Ok(())
}

#[cfg(windows)]
pub(super) fn publish(temp: &Path, path: &Path) -> io::Result<Published> {
    use crate::windows_private_file::wide_path;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (temp, path) = (wide_path(temp)?, wide_path(path)?);
    // MOVEFILE_REPLACE_EXISTING이 없으므로 이름이 있으면 실패한다.
    // SAFETY: both strings are NUL terminated and live through the call.
    if unsafe { MoveFileExW(temp.as_ptr(), path.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Published::Done)
}
