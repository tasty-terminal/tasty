//! 명시적으로 대상이 필요한 경로 입력에서만 Windows Shell 바로가기를 읽는다.

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[cfg(windows)]
// reason: std에는 Shell 바로가기 판독 API가 없다. COM 호출과 수명 관리를 이 모듈에 가둔다.
#[allow(
    unsafe_code,
    reason = "Shell link COM calls are confined to this module"
)]
mod windows;

#[derive(Debug, PartialEq, Eq)]
pub enum ShortcutTarget {
    NotShortcut,
    /// 인수·작업 폴더·아이콘을 제외한 최종 대상. 용도에 맞는지는 호출처가 판정한다.
    Target(PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ShortcutError {
    NotAbsolute,
    LinkMissing,
    Denied,
    Corrupt,
    NoPathTarget,
    TargetMissing(PathBuf),
    TooLong,
    Loop,
    TooManyLinks,
    Io(ErrorKind),
    Busy,
    WorkerLost,
}

impl fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAbsolute => "shortcut path is not absolute",
            Self::LinkMissing => "shortcut does not exist",
            Self::Denied => "shortcut or target access denied",
            Self::Corrupt => "invalid shell link",
            Self::NoPathTarget => "shortcut has no filesystem target",
            Self::TargetMissing(_) => "shortcut target does not exist",
            Self::TooLong => "shortcut or target path may be truncated",
            Self::Loop => "shortcut cycle",
            Self::TooManyLinks => "shortcut chain exceeds the limit",
            Self::Io(kind) => return write!(f, "shortcut I/O failed: {kind}"),
            Self::Busy => "too many pending shortcut reads",
            Self::WorkerLost => "shortcut worker unavailable",
        })
    }
}

impl std::error::Error for ShortcutError {}

/// 확장자만 검사한다. 파일에 접근하지 않는다.
pub fn is_shortcut_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

/// 호출처 기준으로 절대화한 경로를 worker에서 읽는다. Windows 밖에서는 파일에 접근하지 않는다.
pub fn shortcut_target(path: &Path) -> Result<ShortcutTarget, ShortcutError> {
    crate::loop_thread::assert_may_wait("shortcut target read");
    #[cfg(windows)]
    {
        follow_chain(path, windows::is_regular_file, windows::read_one)
    }
    #[cfg(not(windows))]
    {
        let _ = path; // 다른 OS에서는 이름과 무관하게 Shell 바로가기로 다루지 않는다.
        Ok(ShortcutTarget::NotShortcut)
    }
}

#[cfg(any(windows, test))]
fn is_shell_link_header(header: &[u8]) -> bool {
    // ShellLinkHeader의 HeaderSize와 LinkCLSID(리틀 엔디언).
    header.len() >= 76
        && header.starts_with(&[
            0x4c, 0, 0, 0, 1, 0x14, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
        ])
}

#[cfg(any(windows, test))]
const MAX_SHORTCUT_HOPS: usize = 8;

#[cfg(any(windows, test))]
fn follow_chain(
    path: &Path,
    is_regular_file: impl Fn(&Path) -> Result<bool, ShortcutError>,
    mut read_one: impl FnMut(&Path) -> Result<PathBuf, ShortcutError>,
) -> Result<ShortcutTarget, ShortcutError> {
    if !path.is_absolute() {
        return Err(ShortcutError::NotAbsolute);
    }
    if !is_shortcut_name(path) {
        return Ok(ShortcutTarget::NotShortcut);
    }

    let mut visited = Vec::new();
    let mut current = path.to_owned();
    loop {
        // 대상이 일반 파일인지 보는 한 번의 조회로 존재 확인과 다음 링크 판정을 겸한다.
        let regular = match is_regular_file(&current) {
            Err(ShortcutError::LinkMissing) if !visited.is_empty() => {
                return Err(ShortcutError::TargetMissing(current));
            }
            result => result?,
        };
        if !regular || !is_shortcut_name(&current) {
            return Ok(if visited.is_empty() {
                ShortcutTarget::NotShortcut
            } else {
                ShortcutTarget::Target(current)
            });
        }

        let key = match current.to_str() {
            Some(name) => PathBuf::from(name.to_lowercase()),
            None => current.as_os_str().to_ascii_lowercase().into(),
        };
        if visited.contains(&key) {
            return Err(ShortcutError::Loop);
        }
        if visited.len() == MAX_SHORTCUT_HOPS {
            return Err(ShortcutError::TooManyLinks);
        }
        visited.push(key);
        current = read_one(&current)?;
    }
}

/// 한 번의 요청. 취소하거나 편집하면 버릴 수 있다. 진행 중인 파일 접근은 기다리지 않는다.
/// 결과를 적용하기 전에 호출처가 요청 세대와 입력 원문을 다시 확인한다.
#[must_use]
pub struct ShortcutRead {
    receiver: Option<Receiver<Result<ShortcutTarget, ShortcutError>>>,
}

impl ShortcutRead {
    /// 대기하지 않는다. 결과는 한 번만 반환한다.
    pub fn poll(&mut self) -> Option<Result<ShortcutTarget, ShortcutError>> {
        let result = match self.receiver.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(ShortcutError::WorkerLost),
        };
        self.receiver = None;
        Some(result)
    }
}

const MAX_READS: usize = 4;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct ReadSlot;

impl Drop for ReadSlot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 메인 루프에서 사용자가 입력을 확정했을 때 요청한다. 시작하지 못하면 즉시 poll할 수 있다.
/// 시작한 worker는 결과를 보낸 뒤 한 번 깨운다. 응답 없는 공유 폴더 때문에 종료를 기다리지 않는다.
pub fn read_shortcut_target(path: PathBuf, wake: impl FnOnce() + Send + 'static) -> ShortcutRead {
    read_with(path, shortcut_target, wake)
}

fn read_with(
    path: PathBuf,
    work: impl FnOnce(&Path) -> Result<ShortcutTarget, ShortcutError>
    + Send
    + std::panic::UnwindSafe
    + 'static,
    wake: impl FnOnce() + Send + 'static,
) -> ShortcutRead {
    let (sender, receiver) = channel();
    let request = ShortcutRead {
        receiver: Some(receiver),
    };
    if ACTIVE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < MAX_READS).then_some(n + 1)
        })
        .is_err()
    {
        sender
            .send(Err(ShortcutError::Busy))
            .expect("request still owns the receiver");
        return request;
    }
    let slot = ReadSlot;
    let started = std::thread::Builder::new()
        .name("shortcut-read".into())
        .spawn(move || {
            let result =
                std::panic::catch_unwind(|| work(&path)).unwrap_or(Err(ShortcutError::WorkerLost));
            drop(slot);
            // 편집·취소로 수신자가 사라졌어도 완료 통지는 한 번 보낸다.
            sender.send(result).ok();
            wake();
        });
    if started.is_err() {
        // 시작 실패 시 클로저와 함께 slot과 송신자가 사라져 poll이 WorkerLost를 반환한다.
        tracing::debug!("shortcut worker could not start");
    }
    request
}

#[cfg(test)]
mod tests;
