//! 보조 채널의 Unix 소켓 파일 수명. bind한 소켓 파일은 [`BoundSocket`]이 소유해 초기화 실패 반환에서도
//! 지우고, 죽은 프로세스가 남긴 소켓 파일은 [`spawn_orphan_reclaim_once`]가 별도 스레드에서 지운다.

use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// 보조 채널 소켓 파일 이름의 앞뒤. 이름은 `tasty-handle-<pid>-<nanos 16진>-<seq>.sock`이다.
pub(super) const SOCKET_PREFIX: &str = "tasty-handle-";
pub(super) const SOCKET_SUFFIX: &str = ".sock";

/// bind한 소켓 파일. drop될 때 지운다. bind 직후 만들어 수락 스레드 시작 같은 뒤 단계가 실패해도 남지 않게 한다.
pub(super) struct BoundSocket {
    path: PathBuf,
}

impl BoundSocket {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for BoundSocket {
    fn drop(&mut self) {
        // listener thread는 process exit과 함께 사라진다.
        // NotFound는 race(테스트가 직접 정리한 경우 등)에서 정상.
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::trace!(
                "handle socket {} drop unlink failed: {e}",
                self.path.display()
            );
        }
    }
}

/// 소켓 파일 주인 프로세스의 생존 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Liveness {
    Alive,
    Exited,
    /// 판정할 수 없다. 지우지 않는다.
    Unknown,
}

/// 고아 회수 한 번의 결과.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReclaimReport {
    pub(super) removed: usize,
    pub(super) kept_alive: usize,
    pub(super) kept_unknown: usize,
    pub(super) failed: usize,
}

/// 프로세스마다 한 번, 임시 폴더의 고아 소켓 파일 회수를 별도 스레드에서 시작한다. 큰 임시 폴더가 bind를
/// 늦추지 않게 기다리지 않는다.
pub(super) fn spawn_orphan_reclaim_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("plugin-handle-reclaim".into())
            .spawn(|| {
                // 이유: 다른 프로세스와 공유하는 임시 폴더다. 주인이 확실히 끝난 이름만 지운다.
                let dir = std::env::temp_dir();
                let report = reclaim_in(&dir, process_liveness);
                if report != ReclaimReport::default() {
                    tracing::info!(?report, "plugin handle socket orphan reclaim");
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("plugin handle socket orphan reclaim not started: {e}");
        }
    });
}

/// `dir`의 보조 채널 소켓 파일 가운데 소켓 형식이고 이 사용자 소유이며 주인 프로세스가 끝났다고 확정된 것만
/// 지운다. 이 프로세스의 것은 살아 있는 것으로 본다.
pub(super) fn reclaim_in(dir: &Path, liveness: impl Fn(u32) -> Liveness) -> ReclaimReport {
    let mut report = ReclaimReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::debug!(
                "plugin handle socket reclaim: cannot list {}: {e}",
                dir.display()
            );
            return report;
        }
    };
    let own = std::process::id();
    // SAFETY: geteuid는 실패하지 않고 상태를 바꾸지 않는다.
    let uid = unsafe { libc::geteuid() };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(owner_pid) else {
            continue;
        };
        // 같은 이름의 일반 파일·링크·폴더는 보조 채널 소켓이 아니다. 남의 소켓도 건드리지 않는다.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.file_type().is_socket() || meta.uid() != uid {
            continue;
        }
        let state = if pid == own {
            Liveness::Alive
        } else {
            liveness(pid)
        };
        match state {
            Liveness::Alive => report.kept_alive += 1,
            Liveness::Unknown => report.kept_unknown += 1,
            Liveness::Exited => match std::fs::remove_file(entry.path()) {
                Ok(()) => report.removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    report.failed += 1;
                    tracing::warn!(
                        "plugin handle socket reclaim: cannot remove {}: {e}",
                        entry.path().display()
                    );
                }
            },
        }
    }
    report
}

/// `tasty-handle-<pid>-<16진>-<seq>.sock`의 pid. 다른 이름은 None이다.
pub(super) fn owner_pid(name: &str) -> Option<u32> {
    let fields = name
        .strip_prefix(SOCKET_PREFIX)?
        .strip_suffix(SOCKET_SUFFIX)?;
    let mut parts = fields.split('-');
    let pid = parts.next()?;
    let nanos = parts.next()?;
    let seq = parts.next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let hex = !nanos.is_empty() && nanos.bytes().all(|b| b.is_ascii_hexdigit());
    if parts.next().is_some() || !digits(pid) || !hex || !digits(seq) {
        return None;
    }
    pid.parse().ok()
}

/// `kill(pid, 0)`: 성공이나 EPERM은 살아 있음, ESRCH만 끝남, 그 밖은 판정 불명이다.
pub(super) fn process_liveness(pid: u32) -> Liveness {
    let Ok(raw) = libc::pid_t::try_from(pid) else {
        return Liveness::Unknown;
    };
    if raw <= 0 {
        return Liveness::Unknown;
    }
    // SAFETY: 신호 0은 존재와 권한만 확인하고 아무것도 보내지 않는다.
    if unsafe { libc::kill(raw, 0) } == 0 {
        return Liveness::Alive;
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Liveness::Exited,
        Some(libc::EPERM) => Liveness::Alive,
        _ => Liveness::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const DEAD: u32 = 4_000_001;
    const UNKNOWN: u32 = 4_000_002;

    fn name(pid: u32) -> String {
        format!("{SOCKET_PREFIX}{pid}-1a2b-0{SOCKET_SUFFIX}")
    }

    fn fake_liveness(pid: u32) -> Liveness {
        match pid {
            DEAD => Liveness::Exited,
            UNKNOWN => Liveness::Unknown,
            _ => Liveness::Alive,
        }
    }

    #[test]
    fn only_sockets_of_exited_owners_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let bind = |file: &str| UnixListener::bind(dir.path().join(file)).unwrap();
        let _dead = bind(&name(DEAD));
        let _unknown = bind(&name(UNKNOWN));
        let _own = bind(&name(std::process::id()));
        let _other_prefix = bind(&format!("other-{DEAD}-1a2b-0{SOCKET_SUFFIX}"));
        // 이름은 같지만 소켓이 아닌 파일은 두어야 한다.
        let plain = format!("{SOCKET_PREFIX}{DEAD}-1a2b-1{SOCKET_SUFFIX}");
        std::fs::write(dir.path().join(&plain), "x").unwrap();

        let report = reclaim_in(dir.path(), fake_liveness);

        assert_eq!(
            report,
            ReclaimReport {
                removed: 1,
                kept_alive: 1,
                kept_unknown: 1,
                failed: 0
            }
        );
        assert!(!dir.path().join(name(DEAD)).exists());
        for kept in [
            name(UNKNOWN),
            name(std::process::id()),
            format!("other-{DEAD}-1a2b-0{SOCKET_SUFFIX}"),
            plain,
        ] {
            assert!(dir.path().join(&kept).exists(), "{kept}는 남아야 한다");
        }
    }

    #[test]
    fn owner_pid_reads_only_the_bind_name_shape() {
        assert_eq!(owner_pid("tasty-handle-123-ab12-7.sock"), Some(123));
        for bad in [
            "tasty-handle-123-ab12.sock",
            "tasty-handle-123-ab12-7-8.sock",
            "tasty-handle-x-ab12-7.sock",
            "tasty-handle-123-zz-7.sock",
            "tasty-handle-123-ab12-7.sock.tmp",
            "tasty-handle--ab12-7.sock",
        ] {
            assert_eq!(owner_pid(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_reaped_child_is_exited_and_this_process_is_alive() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // 회수한 pid가 곧바로 재사용되면 살아 있다고 나올 수 있으나, 그때도 끝났다고 잘못 판정하지는 않는다.
        assert_ne!(process_liveness(pid), Liveness::Unknown);
        assert_eq!(process_liveness(std::process::id()), Liveness::Alive);
        assert_eq!(process_liveness(0), Liveness::Unknown);
    }

    #[test]
    fn a_bound_socket_is_removed_when_its_owner_drops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name(std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let owner = BoundSocket::new(path.clone());
        // bind 뒤 단계가 실패해 HandleListener를 만들기 전에 반환하는 경우와 같다.
        drop(owner);
        drop(listener);
        assert!(!path.exists());
    }
}
