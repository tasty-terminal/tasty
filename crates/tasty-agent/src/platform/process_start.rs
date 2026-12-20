//! 프로세스 시작 시각. PID 는 프로세스가 끝나면 다른 프로세스에 다시 쓰일 수 있어, 저장한 PID 가
//! 같은 프로세스를 가리키는지 PID 와 시작 시각을 함께 비교해 확인한다.
//!
//! 단위는 플랫폼마다 다르며 같은 플랫폼에서 비교하는 데만 쓴다. Linux 는 부팅 이후 clock tick 이라
//! 재부팅 사이의 비교는 보장하지 않는다.

/// 시작 시각을 찾은 결과. 프로세스가 없다는 답과 읽지 못했다는 답을 가른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartLookup {
    /// 프로세스가 있고 시작 시각을 읽었다.
    Started(u64),
    /// 그 PID 의 프로세스가 없다.
    Gone,
    /// 프로세스가 있지만 조회할 권한이 없다(Linux·Windows). 그 프로세스가 사는 동안 다시 물어도 보통 같다.
    Denied,
    /// 있는지 없는지 판정할 수 없다(읽기 실패·지원하지 않는 플랫폼).
    Unreadable,
}

/// PID 의 프로세스 시작 시각을 찾는다.
pub fn lookup(pid: u32) -> StartLookup {
    imp::lookup(pid)
}

/// PID 의 프로세스 시작 시각. 프로세스가 없거나 읽을 수 없으면 None.
pub fn start_time(pid: u32) -> Option<u64> {
    match lookup(pid) {
        StartLookup::Started(t) => Some(t),
        StartLookup::Gone | StartLookup::Denied | StartLookup::Unreadable => None,
    }
}

/// 저장한 PID·시작 시각이 지금도 같은 프로세스를 가리키는가. 시작 시각을 저장하지 않은 옛
/// 기록은 PID 생존만 본다.
pub fn is_same_process(pid: u32, started_at: Option<u64>) -> bool {
    match started_at {
        Some(t) => start_time(pid) == Some(t),
        None => super::process_alive::is_alive(pid),
    }
}

/// [`is_same_process`] 와 같되 판정할 수 없으면 `None` 이다. 읽기 실패를 끝난 것으로 보지 않는다.
pub fn same_process_checked(pid: u32, started_at: Option<u64>) -> Option<bool> {
    match started_at {
        Some(t) => same_start(lookup(pid), t),
        None => Some(super::process_alive::is_alive(pid)),
    }
}

/// 찾은 결과를 저장한 시작 시각과 맞춰 본다.
pub fn same_start(found: StartLookup, started_at: u64) -> Option<bool> {
    match found {
        StartLookup::Started(t) => Some(t == started_at),
        StartLookup::Gone => Some(false),
        StartLookup::Denied | StartLookup::Unreadable => None,
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::StartLookup;

    /// `/proc/<pid>/stat`의 22번째 필드(부팅 이후 clock tick).
    pub(super) fn lookup(pid: u32) -> StartLookup {
        classify(std::fs::read_to_string(format!("/proc/{pid}/stat")))
    }

    /// 파일이 없거나(ENOENT) 읽는 사이에 프로세스가 끝났으면(ESRCH) 없는 것이고, EACCES·EPERM 은 권한
    /// 거절이다(`/proc` 를 `hidepid` 로 마운트한 환경). 그 밖의 실패와 읽었는데 모양이 다른 경우는 판정할 수 없다. 회수 전 종료 상태(좀비)는 stat 이 남아 있다.
    pub(super) fn classify(read: std::io::Result<String>) -> StartLookup {
        match read {
            Ok(stat) => {
                parse_start_time(&stat).map_or(StartLookup::Unreadable, StartLookup::Started)
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.raw_os_error() == Some(libc::ESRCH) =>
            {
                StartLookup::Gone
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => StartLookup::Denied,
            Err(_) => StartLookup::Unreadable,
        }
    }

    /// 2번째 필드(comm)는 공백·괄호를 담을 수 있으므로 마지막 `)` 뒤부터 센다.
    pub(super) fn parse_start_time(stat: &str) -> Option<u64> {
        let (_, rest) = stat.rsplit_once(')')?;
        rest.split_whitespace().nth(19)?.parse().ok()
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::StartLookup;

    /// `struct kinfo_proc`의 크기(arm64·x86_64 공통). libc 크레이트가 macOS 용 정의를 주지 않는다.
    const KINFO_PROC_SIZE: usize = 648;

    /// `sysctl(KERN_PROC_PID)`의 `kp_proc.p_starttime`(마이크로초). `proc_pidinfo(PROC_PIDTBSDINFO)`
    /// 와 같은 값이지만, 그것은 회수 전 종료 상태(좀비)와 다른 사용자의 프로세스에서 실패한다.
    pub(super) fn lookup(pid: u32) -> StartLookup {
        let Ok(pid) = libc::c_int::try_from(pid) else {
            return StartLookup::Gone;
        };
        let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
        // timeval 을 읽을 수 있게 8 바이트로 정렬한 버퍼.
        let mut buf = [0u64; KINFO_PROC_SIZE / 8];
        let mut len = KINFO_PROC_SIZE;
        // SAFETY: buf 는 len 바이트의 쓰기 가능한 버퍼이고 mib 는 길이 4 의 배열이다.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        // 없는 PID 는 성공하면서 0 바이트를 돌려준다.
        if rc == 0 && len == 0 {
            return StartLookup::Gone;
        }
        if rc != 0 || len != KINFO_PROC_SIZE {
            return StartLookup::Unreadable;
        }
        // SAFETY: kinfo_proc 의 맨 앞(kp_proc.p_un.p_starttime)이 struct timeval 이고 buf 는 그 정렬을
        // 만족한다.
        let start = unsafe { buf.as_ptr().cast::<libc::timeval>().read() };
        match (u64::try_from(start.tv_sec), u64::try_from(start.tv_usec)) {
            (Ok(sec), Ok(usec)) => StartLookup::Started(sec * 1_000_000 + usec),
            _ => StartLookup::Unreadable,
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, GetLastError,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
    };

    use super::StartLookup;

    /// 프로세스를 열지 못한 오류. 없는 PID 는 ERROR_INVALID_PARAMETER 다.
    pub(super) fn classify_open_error(err: u32) -> StartLookup {
        match err {
            ERROR_INVALID_PARAMETER => StartLookup::Gone,
            ERROR_ACCESS_DENIED => StartLookup::Denied,
            _ => StartLookup::Unreadable,
        }
    }

    /// `GetProcessTimes`의 생성 시각(100ns FILETIME).
    pub(super) fn lookup(pid: u32) -> StartLookup {
        // SAFETY: OpenProcess 는 실패하면 NULL 을 돌려준다. 그 경우 바로 마지막 오류를 본다.
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            // SAFETY: 인자 없는 스레드 지역 오류 조회다.
            let err = unsafe { GetLastError() };
            return classify_open_error(err);
        }
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: handle 은 위에서 연 유효한 핸들이고 출력 버퍼는 지역 변수다.
        let ok =
            unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
        // 다른 핸들이 남아 있으면 종료된 프로세스도 생성 시각을 돌려준다.
        // SAFETY: SYNCHRONIZE 권한으로 연 핸들을 닫기 전에 대기 없이 조회한다.
        let status = unsafe { WaitForSingleObject(handle, 0) };
        // SAFETY: 위 OpenProcess 의 NULL 이 아닌 핸들이다.
        unsafe {
            CloseHandle(handle);
        }
        match status {
            WAIT_OBJECT_0 => return StartLookup::Gone,
            WAIT_TIMEOUT if ok != 0 => {}
            _ => return StartLookup::Unreadable,
        }
        StartLookup::Started(
            (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
        )
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    pub(super) fn lookup(_pid: u32) -> super::StartLookup {
        super::StartLookup::Unreadable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_start_time_and_is_itself() {
        let pid = std::process::id();
        let t = start_time(pid).expect("own start time");
        assert!(is_same_process(pid, Some(t)));
        assert!(!is_same_process(pid, Some(t.wrapping_add(1))));
    }

    /// 회수 전 종료 상태(좀비)도 같은 프로세스로 보고, 회수한 뒤에는 없다고 본다.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_start_time_holds_until_the_process_is_reaped() {
        let mut child = std::process::Command::new("sleep")
            .arg("0.2")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let t = start_time(pid).expect("start time of the running child");
        tasty_utils::time::sleep(std::time::Duration::from_millis(600));
        assert_eq!(
            start_time(pid),
            Some(t),
            "zombie child keeps its start time"
        );
        child.wait().expect("reap");
        assert_eq!(start_time(pid), None);
    }

    /// 다른 사용자(root)의 프로세스도 읽는다.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_start_time_reads_another_users_process() {
        assert!(start_time(1).is_some(), "launchd start time");
    }

    #[test]
    fn a_stored_start_time_is_matched_against_each_lookup_outcome() {
        assert_eq!(same_start(StartLookup::Started(7), 7), Some(true));
        assert_eq!(same_start(StartLookup::Started(8), 7), Some(false));
        assert_eq!(same_start(StartLookup::Gone, 7), Some(false));
        assert_eq!(same_start(StartLookup::Denied, 7), None);
        assert_eq!(same_start(StartLookup::Unreadable, 7), None);
    }

    /// 실제 프로세스: 살아 있는 자신은 같고, 회수한 자식은 없다.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn the_checked_lookup_tells_a_live_process_from_a_reaped_one() {
        let me = std::process::id();
        let t = start_time(me).expect("own start time");
        assert_eq!(same_process_checked(me, Some(t)), Some(true));
        let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
            .args(if cfg!(windows) {
                &["/C", "exit"][..]
            } else {
                &[][..]
            })
            .spawn()
            .expect("spawn");
        let pid = child.id();
        child.wait().expect("reap");
        // Windows에서는 자식 핸들을 유지해 종료된 프로세스 객체를 다시 열 수 있게 한다.
        #[cfg(windows)]
        assert_eq!(lookup(pid), StartLookup::Gone);
        drop(child);
        assert_eq!(lookup(pid), StartLookup::Gone);
        assert_eq!(same_process_checked(pid, Some(t)), Some(false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_lookup_tells_a_missing_file_and_a_refusal_from_a_read_failure() {
        use std::io::{Error, ErrorKind};
        assert_eq!(
            imp::classify(Err(Error::from(ErrorKind::NotFound))),
            StartLookup::Gone
        );
        assert_eq!(
            imp::classify(Err(Error::from_raw_os_error(libc::ESRCH))),
            StartLookup::Gone
        );
        for refused in [libc::EACCES, libc::EPERM] {
            assert_eq!(
                imp::classify(Err(Error::from_raw_os_error(refused))),
                StartLookup::Denied
            );
        }
        for failed in [libc::EIO, libc::EMFILE] {
            assert_eq!(
                imp::classify(Err(Error::from_raw_os_error(failed))),
                StartLookup::Unreadable
            );
        }
        assert_eq!(imp::classify(Ok("garbage".into())), StartLookup::Unreadable);
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_open_error_tells_a_missing_process_and_a_refusal_from_a_failure() {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY,
        };
        for (err, found) in [
            (ERROR_INVALID_PARAMETER, StartLookup::Gone),
            (ERROR_ACCESS_DENIED, StartLookup::Denied),
            (ERROR_NOT_ENOUGH_MEMORY, StartLookup::Unreadable),
        ] {
            assert_eq!(imp::classify_open_error(err), found, "{err}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_start_time_skips_a_command_name_with_spaces_and_parens() {
        let mut fields = vec!["S".to_string()];
        fields.extend((4..=21).map(|n| n.to_string()));
        fields.push("987654".into());
        fields.push("0".into());
        let stat = format!("42 (we (ird) name) {}", fields.join(" "));
        assert_eq!(imp::parse_start_time(&stat), Some(987654));
    }
}
