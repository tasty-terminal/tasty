//! Run 자식 프로세스 묶음. 취소하면 직접 자식뿐 아니라 그 자식이 만든 프로세스까지 끝낸다.
//!
//! 묶는 규칙은 후처리 실행과 같다. Unix 는 자식을 새 프로세스 그룹의 리더로 만들어 그룹 전체에
//! SIGKILL 을 보내고, Windows 는 자식을 job 에 넣어 job 을 끝낸다. 다른 점은 Run 이 호스트가
//! 다시 시작해도 계속 실행된다는 것이다. 그래서 호스트 수명에 묶지 않으며(Linux PDEATHSIG 없음)
//! Windows job 은 닫혀도 안의 프로세스를 끝내지 않는다.
//!
//! Run 의 끝과 취소 때 끝내는 범위는 다르다. 같은 호스트에서 시작한 Run 은 리더가 끝나고 두 출력
//! 파이프가 EOF 일 때 끝난다(watcher). 출력을 닫고 남은 그룹 구성원(데몬)은 Run 이 아니다.
//! 취소는 Run 이 끝나기 전이면 리더가 이미 끝났어도 그룹 전체를 끝내고, 그룹이 빈 것을 확인한 뒤에
//! 점유를 놓는다([`has_ended`]).
//!
//! 끝낼 대상은 저장한 PID 와 시작 시각으로 같은 프로세스임을 확인한 뒤에만 정한다. 그룹 id 는
//! 리더의 PID 이고, 리더나 그룹 구성원이 하나라도 남아 있는 동안 그 id 는 새 프로세스에 쓰이지
//! 않는다. 리더가 끝난 뒤에는 이 호스트의 watcher 가 아직 출력을 기다리는 Run([`adopt`] 부터
//! [`forget`] 까지)과 끝난 것을 확인하지 못한 전처리·후처리([`watch`] 부터 [`unwatch`] 까지)에만, 리더의 PID 가
//! 비어 있는 것을 확인하고 그룹 신호를 보낸다. 출력을 쥔 프로세스가 그룹을 떠나 그룹이 비고 그 id 가
//! 다시 쓰이는 경우(PID 가 한 바퀴 돈 뒤)는 막지 않는다. 확인과 신호 사이에 리더가 끝나고 PID 가
//! 다시 쓰이는 짧은 틈도 막지 않는다.
//!
//! 재시작 뒤 넘겨받은 Run 은 출력을 볼 수 없어 리더의 끝을 Run 의 끝으로 본다. 리더가 살아 있을 때
//! 취소하면 그룹 전체를 끝내고 그룹이 빈 것을 확인한다. Windows 는 그룹이 없어 job 으로 묶는다.
//! job 이름은 PID 와 시작 시각에서 정하고 job 핸들을 리더 프로세스에도 넣어, 리더가 사는 동안은
//! 호스트가 다시 시작해도 job 을 다시 열 수 있다. 다시 연 job 이 저장한 프로세스를 담고 있을 때만
//! 끝내고, job 이 빈 것을 확인한다. 열지 못하면(이름 없는 job, 그 job 에 저장한 프로세스가 없음)
//! 직접 자식만 끝내고 리더의 종료만 확인한다(손자는 남을 수 있다). 확인과 종료는 시작 시각을 비교한
//! 같은 프로세스 핸들로 한다. 시작 시각이 없는 기록은 [`terminate`] 가 신호를 보내지
//! 않는다. job 에 넣기 전에 자식이 만든
//! 프로세스는 job 에 들지 않는다.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use std::process::Command;

use tasty_agent::platform::process_start::{self, StartLookup};

/// 시험용: 정한 PID 의 시작 시각을 읽지 못하게 한다.
#[cfg(all(test, unix))]
pub(crate) mod lookup_faults {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    use super::StartLookup;

    static LEFT: LazyLock<Mutex<HashMap<u32, (u32, StartLookup)>>> =
        LazyLock::new(Default::default);

    /// 앞으로 `times` 번의 조회를 읽기 실패로 돌려준다.
    pub(crate) fn fail(pid: u32, times: u32) {
        LEFT.lock()
            .unwrap()
            .insert(pid, (times, StartLookup::Unreadable));
    }

    /// 앞으로 `times` 번의 조회를 권한 거절로 돌려준다.
    pub(crate) fn deny(pid: u32, times: u32) {
        LEFT.lock()
            .unwrap()
            .insert(pid, (times, StartLookup::Denied));
    }

    /// 아직 실패시키지 않은 조회 수.
    pub(crate) fn left(pid: u32) -> u32 {
        LEFT.lock().unwrap().get(&pid).map_or(0, |(left, _)| *left)
    }

    pub(super) fn take(pid: u32) -> Option<StartLookup> {
        let mut faults = LEFT.lock().unwrap();
        let (left, fault) = faults.get_mut(&pid)?;
        *left = left.checked_sub(1)?;
        Some(*fault)
    }
}

fn lookup(pid: u32) -> StartLookup {
    #[cfg(all(test, unix))]
    if let Some(fault) = lookup_faults::take(pid) {
        return fault;
    }
    process_start::lookup(pid)
}

/// 자식을 새 프로세스 그룹의 리더로 실행하게 한다(Unix).
pub(crate) fn configure(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _unused = cmd;
}

static WATCHED_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 이 호스트가 시작했고 watcher 가 아직 끝(리더 종료와 출력 EOF)을 보지 못한 Run. 러너가 멈춰도
/// watcher 는 계속 기다리므로 러너 밖(러너가 꺼진 동안의 취소)에서도 본다.
fn with_watched<R>(f: impl FnOnce(&mut HashSet<(u32, u64)>) -> R) -> R {
    static WATCHED: OnceLock<Mutex<HashSet<(u32, u64)>>> = OnceLock::new();
    let mut guard = tasty_utils::poison::recover_mutex(
        WATCHED.get_or_init(Default::default).lock(),
        "agent run watched groups",
        &WATCHED_POISON_REPORTED,
    );
    f(&mut guard)
}

/// 시작한 자식을 묶음에 넣고(Windows job) watcher 가 끝을 볼 때까지 이 호스트의 Run 으로 둔다.
/// 시작 시각을 돌려준다.
pub(crate) fn adopt(pid: u32) -> Option<u64> {
    // job 이름이 시작 시각을 쓰므로 먼저 읽는다.
    let started_at = process_start::start_time(pid);
    #[cfg(windows)]
    jobs::adopt(pid, started_at);
    if let Some(t) = started_at {
        with_watched(|w| w.insert((pid, t)));
    }
    started_at
}

#[cfg(test)]
thread_local! {
    /// 시험용: 이 스레드에서 [`watch`] 하고 아직 [`unwatch`] 하지 않은 수.
    pub(crate) static WATCHES: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// 이 호스트가 시작한 다른 묶음(전처리·후처리)도 [`unwatch`] 할 때까지 리더가 끝난 뒤의 [`terminate`] 대상으로
/// 둔다. job 은 만들지 않는다.
pub(crate) fn watch(pid: u32, started_at: u64) {
    with_watched(|w| w.insert((pid, started_at)));
    #[cfg(test)]
    WATCHES.set(WATCHES.get() + 1);
}

pub(crate) fn unwatch(pid: u32, started_at: u64) {
    with_watched(|w| w.remove(&(pid, started_at)));
    #[cfg(test)]
    WATCHES.set(WATCHES.get() - 1);
}

/// Run 이 끝나(리더 종료와 출력 EOF) 묶음을 더 쓰지 않는다. Windows job 을 닫지만 남은 프로세스는
/// 끝내지 않는다.
pub(crate) fn forget(pid: u32) {
    #[cfg(windows)]
    jobs::forget(pid);
    with_watched(|w| w.retain(|(p, _)| *p != pid));
}

/// 저장한 PID·시작 시각의 프로세스를 본 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Liveness {
    /// 같은 프로세스가 살아 있다. 회수 전 종료 상태(좀비)도 살아 있다고 본다.
    Running,
    /// 그 프로세스가 없거나 그 PID 를 다른 프로세스가 쓴다.
    Ended,
    /// 시작 시각을 읽지 못해 판정하지 못했다. 끝난 것으로 보지 않고 다시 판정해야 한다.
    Unknown,
}

/// 저장한 PID·시작 시각의 프로세스가 아직 살아 있는가. 조회할 권한이 없으면 [`terminate`] 처럼 다른 프로세스로
/// 본다. 시작 시각이 없는 기록은 PID 의 생존만 본다.
pub(crate) fn liveness(pid: u32, started_at: Option<u64>) -> Liveness {
    let running = match started_at {
        Some(t) => match lookup(pid) {
            StartLookup::Started(now) => now == t,
            StartLookup::Gone | StartLookup::Denied => false,
            StartLookup::Unreadable => return Liveness::Unknown,
        },
        None => process_start::is_same_process(pid, None),
    };
    if running {
        Liveness::Running
    } else {
        Liveness::Ended
    }
}

/// [`terminate`] 의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Termination {
    /// 묶음에 신호를 보냈다.
    Signalled,
    /// 끝낼 것이 없다. 리더가 없거나 그 PID 를 다른 프로세스가 쓰고, 이 호스트가 기다리는 묶음도 아니다.
    NothingToEnd,
    /// 리더의 시작 시각을 읽지 못해 신호를 보낼지 판정하지 못했다. 호출자가 다시 불러야 한다.
    Undecided,
}

/// 같은 프로세스가 살아 있거나, 리더는 끝났지만 이 호스트의 watcher 가 아직 출력을 기다리는
/// Run 이면 묶음 전체를 끝낸다. 리더는 한 번만 찾고 그 결과로 판정한다.
///
/// 시작 시각이 없는 기록(시작 시각을 남기기 전의 handle)은 같은 프로세스인지 확인할 수 없어
/// 신호를 보내지 않는다. 다른 프로세스를 끝내는 것보다 남겨 두는 편이 안전하다. 그 PID 를 다른 프로세스가
/// 쓸 때도 보내지 않는다.
///
/// 조회할 권한이 없다는 답은 다른 프로세스가 그 PID 를 쓰는 것으로 본다. 관리자 권한의 호스트가 띄운 프로세스를
/// 일반 권한으로 다시 켠 호스트가 정리할 때도 같은 답이라, 그때는 남은 프로세스를 두고 점유를 놓는다.
pub(crate) fn terminate(pid: u32, started_at: Option<u64>) -> Termination {
    let Some(t) = started_at else {
        return Termination::NothingToEnd;
    };
    let leader = lookup(pid);
    if leader == StartLookup::Started(t) {
        imp::terminate(pid, t);
        return Termination::Signalled;
    }
    if with_watched(|w| w.contains(&(pid, t)))
        && imp::is_left_by_leader(leader)
        && imp::terminate_group(pid)
    {
        return Termination::Signalled;
    }
    match leader {
        StartLookup::Unreadable => Termination::Undecided,
        StartLookup::Started(_) | StartLookup::Gone | StartLookup::Denied => {
            Termination::NothingToEnd
        }
    }
}

/// [`terminate`] 로 끝낸 묶음이 모두 끝났는가. 리더가 끝나고 그룹에 남은 구성원이 없을 때다. 리더를 읽지
/// 못했으면 끝난 것으로 보지 않는다. 조회할 권한이 없으면 [`terminate`] 처럼 다른 프로세스로 본다. 리더는 한 번만
/// 찾고 그 결과로 리더와 그룹을 함께 판정한다.
pub(crate) fn has_ended(pid: u32, started_at: Option<u64>) -> bool {
    let leader = started_at.map(|t| (t, lookup(pid)));
    let leader_ended = match leader {
        Some((t, StartLookup::Started(now))) => now != t,
        Some((_, StartLookup::Gone | StartLookup::Denied)) => true,
        Some((_, StartLookup::Unreadable)) => false,
        None => !process_start::is_same_process(pid, None),
    };
    leader_ended && !imp::group_alive(pid, leader)
}

#[cfg(unix)]
mod imp {
    use super::StartLookup;

    /// 리더의 PID 를 찾은 결과로 볼 때 그 id 의 그룹이 아직 저장한 묶음의 것인가.
    pub(super) fn is_left_by_leader(leader: StartLookup) -> bool {
        leader == StartLookup::Gone
    }

    fn pgid(pid: u32) -> Option<libc::pid_t> {
        libc::pid_t::try_from(pid).ok().filter(|p| *p > 0)
    }

    /// 그룹에 구성원(좀비 포함)이 남아 있는가. 구성원이 남은 동안 그 id 는 새 프로세스에 쓰이지 않으므로,
    /// 그 PID 의 프로세스가 저장한 것과 다르면(조회할 권한이 없을 때 포함) 그룹은 이미 비었고 지금의 그룹은
    /// 남의 것이다. `leader` 는 저장한 시작 시각과 그 PID 를 찾은 결과다.
    pub(super) fn group_alive(pid: u32, leader: Option<(u64, StartLookup)>) -> bool {
        let Some(pgid) = pgid(pid) else {
            return false;
        };
        match leader {
            Some((saved, StartLookup::Started(now))) if now != saved => return false,
            Some((_, StartLookup::Denied)) => return false,
            Some((_, StartLookup::Started(_) | StartLookup::Gone | StartLookup::Unreadable))
            | None => {}
        }
        // SAFETY: 신호 0 은 보내지 않고 대상만 확인한다.
        if unsafe { libc::kill(-pgid, 0) } == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// 리더가 끝난 그룹에 구성원이 남아 있으면 모두 끝낸다. 보냈으면 `true`.
    pub(super) fn terminate_group(pid: u32) -> bool {
        let Some(pgid) = pgid(pid) else {
            return false;
        };
        // SAFETY: kill(2) 은 메모리를 건드리지 않는다. 음수 pid 는 그 그룹의 모든 프로세스다.
        if unsafe { libc::kill(-pgid, libc::SIGKILL) } == 0 {
            return true;
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::ESRCH) {
            tracing::warn!("run kill group {pgid}: {e}");
        }
        false
    }

    pub(super) fn terminate(pid: u32, _started_at: u64) {
        let Ok(pgid) = libc::pid_t::try_from(pid) else {
            return;
        };
        if pgid <= 0 {
            return;
        }
        // SAFETY: kill(2) 은 메모리를 건드리지 않는다. 음수 pid 는 그 그룹의 모든 프로세스다.
        let rc = unsafe { libc::kill(-pgid, libc::SIGKILL) };
        if rc == 0 {
            return;
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::ESRCH) {
            tracing::warn!("run kill group {pgid}: {e}");
            return;
        }
        // 그룹 리더가 아니다(그룹을 만들기 전에 시작한 Run). 직접 자식만 끝낸다.
        // SAFETY: 위와 같다. 양수 pid 는 그 프로세스 하나다.
        if unsafe { libc::kill(pgid, libc::SIGKILL) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                tracing::warn!("run kill pid {pgid}: {e}");
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::TerminateProcess;

    use tasty_agent::platform::process_start::StartLookup;

    /// job 은 이 호스트가 쥔 핸들로 끝내므로 리더의 PID 가 다시 쓰여도 다른 프로세스에 닿지 않는다.
    pub(super) fn is_left_by_leader(_leader: StartLookup) -> bool {
        true
    }

    /// 재시작 뒤 다시 열어 끝낸 job 에 프로세스가 남아 있는가. 이 호스트가 만든 job 의 남은 구성원은
    /// 확인하지 않는다(job 종료가 구성원을 함께 끝낸다).
    pub(super) fn group_alive(pid: u32, leader: Option<(u64, StartLookup)>) -> bool {
        leader.is_some_and(|(t, _)| super::jobs::reopened_alive(pid, t))
    }

    /// 리더가 끝난 Run 의 job 이 남아 있으면 끝낸다.
    pub(super) fn terminate_group(pid: u32) -> bool {
        super::jobs::terminate(pid)
    }

    pub(super) fn terminate(pid: u32, started_at: u64) {
        if super::jobs::terminate(pid) {
            return;
        }
        // 확인과 종료에 같은 핸들을 쓴다. 그 핸들을 쥔 동안 PID 는 다른 프로세스에 쓰이지 않는다.
        let Some(process) = super::jobs::open_same_process(pid, started_at) else {
            return;
        };
        if super::jobs::reopen_and_terminate(pid, started_at, &process) {
            return;
        }
        // SAFETY: process 는 PROCESS_TERMINATE 로 연 유효한 핸들이다.
        if unsafe { TerminateProcess(process.as_raw_handle() as HANDLE, 1) } == 0 {
            tracing::warn!(
                "run terminate pid {pid}: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::StartLookup;

    pub(super) fn is_left_by_leader(_leader: StartLookup) -> bool {
        false
    }

    pub(super) fn group_alive(_pid: u32, _leader: Option<(u64, StartLookup)>) -> bool {
        false
    }

    pub(super) fn terminate_group(_pid: u32) -> bool {
        false
    }

    pub(super) fn terminate(_pid: u32, _started_at: u64) {}
}

/// Run 의 job. 이 호스트가 만든 job 은 러너가 멈췄다 다시 켜져도 같은 호스트 안에서는 남는다.
///
/// 시작 시각을 아는 Run 의 job 은 PID·시작 시각에서 정한 이름을 붙이고, job 핸들을 리더 프로세스에도
/// 복제해 둔다(리더는 그 값을 모른다). 리더가 사는 동안은 호스트가 끝나도 job 이 남아, 다시 시작한
/// 호스트가 이름으로 열 수 있다.
#[cfg(windows)]
mod jobs {
    use std::collections::HashMap;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{
        DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ALREADY_EXISTS, FILETIME, GetLastError,
        HANDLE, SetLastError,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        OpenJobObjectW, QueryInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::SystemServices::{JOB_OBJECT_QUERY, JOB_OBJECT_TERMINATE};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_DUP_HANDLE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    static POISON_REPORTED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static REOPENED_POISON_REPORTED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    /// 닫혀도 안의 프로세스를 끝내지 않는 job(KILL_ON_JOB_CLOSE 아님).
    struct Job(OwnedHandle);

    impl Job {
        fn raw(&self) -> HANDLE {
            self.0.as_raw_handle() as HANDLE
        }

        fn terminate(&self) -> std::io::Result<()> {
            // SAFETY: 자기 소유의 유효한 job 핸들이다.
            if unsafe { TerminateJobObject(self.raw(), 1) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }

        /// job 에 남은 프로세스 수.
        fn active_processes(&self) -> std::io::Result<u32> {
            // SAFETY: POD 구조체이며 all-zero 가 유효하다.
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: job 핸들은 JOB_OBJECT_QUERY 로 열었고 info 는 정보 클래스에 맞는 크기다.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.raw(),
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(info.ActiveProcesses)
        }
    }

    fn owned(raw: HANDLE) -> std::io::Result<OwnedHandle> {
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: raw 는 방금 연 유효·단독 소유 핸들이다. drop 때 CloseHandle 한다.
        Ok(unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) })
    }

    fn open_process(pid: u32, access: u32) -> std::io::Result<OwnedHandle> {
        // SAFETY: 실패하면 NULL 이며 owned 가 검사한다.
        owned(unsafe { OpenProcess(access, 0, pid) })
    }

    /// 다시 시작한 호스트가 같은 Run 의 job 을 찾는 이름.
    fn name(pid: u32, started_at: u64) -> Vec<u16> {
        format!("Local\\tasty-run-{pid}-{started_at}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }

    fn with<R>(f: impl FnOnce(&mut HashMap<u32, Job>) -> R) -> R {
        static JOBS: OnceLock<Mutex<HashMap<u32, Job>>> = OnceLock::new();
        let mut guard = tasty_utils::poison::recover_mutex(
            JOBS.get_or_init(Default::default).lock(),
            "agent run jobs",
            &POISON_REPORTED,
        );
        f(&mut guard)
    }

    /// 재시작 뒤 다시 열어 끝낸 job. 비었는지 확인할 때까지 둔다.
    fn with_reopened<R>(f: impl FnOnce(&mut HashMap<(u32, u64), Job>) -> R) -> R {
        static REOPENED: OnceLock<Mutex<HashMap<(u32, u64), Job>>> = OnceLock::new();
        let mut guard = tasty_utils::poison::recover_mutex(
            REOPENED.get_or_init(Default::default).lock(),
            "agent reopened run jobs",
            &REOPENED_POISON_REPORTED,
        );
        f(&mut guard)
    }

    /// 이름 붙은 job 을 만든다. 같은 이름이 이미 있었으면(남의 job 일 수 있다) `None`.
    fn create_named(pid: u32, started_at: u64) -> std::io::Result<Option<Job>> {
        let name = name(pid, started_at);
        // 같은 이름의 job 이 이미 있었는지는 성공한 호출 뒤 마지막 오류로만 알 수 있어 먼저 비운다.
        // SAFETY: 스레드의 마지막 오류 값만 바꾼다.
        unsafe { SetLastError(0) };
        // SAFETY: 기본 보안 속성, name 은 NUL 로 끝나는 유효한 UTF-16 이다.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), name.as_ptr()) };
        // SAFETY: 위 호출이 남긴 값을 바로 읽는다.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let job = Job(owned(raw)?);
        Ok((!existed).then_some(job))
    }

    fn create_anonymous() -> std::io::Result<Job> {
        // SAFETY: 기본 보안 속성의 이름 없는 job.
        Ok(Job(owned(unsafe {
            CreateJobObjectW(std::ptr::null(), std::ptr::null())
        })?))
    }

    /// 시작 시각을 알면 이름 붙은 job, 아니면(또는 이름을 쓸 수 없으면) 이름 없는 job. 이름을
    /// 붙였으면 `true`.
    fn create(pid: u32, started_at: Option<u64>) -> std::io::Result<(Job, bool)> {
        if let Some(t) = started_at {
            match create_named(pid, t) {
                Ok(Some(job)) => return Ok((job, true)),
                Ok(None) => tracing::warn!(
                    "run job name for pid {pid} is already taken; a restarted host stops only that process"
                ),
                Err(e) => tracing::warn!(
                    "run job name for pid {pid} could not be used; a restarted host stops only that process: {e}"
                ),
            }
        }
        Ok((create_anonymous()?, false))
    }

    /// 리더 프로세스에 job 핸들을 복제한다. 리더가 끝나면 함께 닫힌다.
    fn share_with(job: &Job, process: &OwnedHandle) -> std::io::Result<()> {
        let mut target: HANDLE = std::ptr::null_mut();
        // SAFETY: 자기 프로세스를 가리키는 의사 핸들을 돌려줄 뿐이다.
        let me = unsafe { GetCurrentProcess() };
        // SAFETY: 원본·대상 프로세스 핸들과 job 핸들이 모두 유효하다. 상속하지 않는 사본이다.
        let ok = unsafe {
            DuplicateHandle(
                me,
                job.raw(),
                process.as_raw_handle() as HANDLE,
                &mut target,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn adopt(pid: u32, started_at: Option<u64>) {
        let (job, named) = match create(pid, started_at) {
            Ok(job) => job,
            Err(e) => {
                tracing::warn!("run job create for pid {pid}: {e}");
                return;
            }
        };
        if let Err(e) = assign(&job, pid) {
            tracing::warn!("run job assign pid {pid}: {e}");
            return;
        }
        // 재시작 대비는 편입과 따로 한다. 실패해도 이 호스트의 job 은 그대로 쓴다.
        if named
            && let Err(e) = open_process(pid, PROCESS_DUP_HANDLE).and_then(|p| share_with(&job, &p))
        {
            tracing::warn!(
                "run job for pid {pid} is not kept for a host restart; a restarted host stops only that process: {e}"
            );
        }
        with(|jobs| jobs.insert(pid, job));
    }

    fn assign(job: &Job, pid: u32) -> std::io::Result<()> {
        let process = open_process(pid, PROCESS_SET_QUOTA | PROCESS_TERMINATE)?;
        // SAFETY: 두 핸들 모두 유효하다. process 는 PROCESS_SET_QUOTA | PROCESS_TERMINATE 로 열었다.
        if unsafe { AssignProcessToJobObject(job.raw(), process.as_raw_handle() as HANDLE) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn forget(pid: u32) {
        with(|jobs| jobs.remove(&pid));
    }

    /// 이 호스트가 만든 job 이 있으면 끝내고 `true`.
    pub(super) fn terminate(pid: u32) -> bool {
        with(|jobs| match jobs.get(&pid) {
            Some(job) => {
                if let Err(e) = job.terminate() {
                    tracing::warn!("run job terminate pid {pid}: {e}");
                }
                true
            }
            None => false,
        })
    }

    /// 저장한 PID·시작 시각의 프로세스를 끝낼 수 있게 연다. 시작 시각이 다르거나(그 사이 끝나고
    /// PID 가 다시 쓰였다) 열지 못하면 `None` 이고, 그때는 아무것도 끝내지 않는다.
    pub(super) fn open_same_process(pid: u32, started_at: u64) -> Option<OwnedHandle> {
        let process =
            open_process(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
        (start_time_of(&process) == Some(started_at)).then_some(process)
    }

    /// 다시 시작한 호스트에서 저장한 Run 의 job 을 이름으로 열어, `process` 가 든 job 이면 끝낸다.
    /// 끝냈으면 `true`. 확인할 job 은 끝내기 전에 같은 잠금 아래 등록해, 다른 정리 경로도 빈 것을
    /// 확인하게 한다. job 을 열지 못했거나 그 job 에 `process` 가 없으면 `false` 이고 호출자가 그
    /// 프로세스만 끝낸다.
    pub(super) fn reopen_and_terminate(pid: u32, started_at: u64, process: &OwnedHandle) -> bool {
        let job = match reopen(pid, started_at, process) {
            Ok(job) => job,
            Err(e) => {
                tracing::warn!(
                    "run job for pid {pid} could not be reopened after a host restart; stopping only that process: {e}"
                );
                return false;
            }
        };
        with_reopened(|jobs| {
            let key = (pid, started_at);
            // 이미 끝내기를 요청한 job 이면 그 확인 기록을 그대로 둔다.
            if jobs.contains_key(&key) {
                return true;
            }
            // 끝내기 전에 등록한다(같은 잠금 안이라 다른 경로는 등록된 기록을 본다).
            let job = jobs.entry(key).or_insert(job);
            match job.terminate() {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("run job terminate pid {pid} after a host restart: {e}");
                    jobs.remove(&key);
                    false
                }
            }
        })
    }

    /// 프로세스 핸들의 생성 시각(`process_start` 의 Windows 값과 같은 단위).
    fn start_time_of(process: &OwnedHandle) -> Option<u64> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: 유효한 프로세스 핸들이고 출력 버퍼는 지역 변수다.
        let ok = unsafe {
            GetProcessTimes(
                process.as_raw_handle() as HANDLE,
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        };
        (ok != 0)
            .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }

    /// 이름으로 job 을 열고 `process` 가 그 job 에 있는지 확인한다.
    fn reopen(pid: u32, started_at: u64, process: &OwnedHandle) -> std::io::Result<Job> {
        let name = name(pid, started_at);
        // SAFETY: name 은 NUL 로 끝나는 유효한 UTF-16 이다. 상속하지 않는 핸들을 연다.
        let job = Job(owned(unsafe {
            OpenJobObjectW(JOB_OBJECT_TERMINATE | JOB_OBJECT_QUERY, 0, name.as_ptr())
        })?);
        let mut in_job = 0;
        // SAFETY: 두 핸들 모두 유효하고 in_job 은 지역 변수다.
        if unsafe { IsProcessInJob(process.as_raw_handle() as HANDLE, job.raw(), &mut in_job) } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        if in_job == 0 {
            return Err(std::io::Error::other(
                "the stored run is not in the job with its name",
            ));
        }
        Ok(job)
    }

    /// 시험용: 이 Run 의 이름으로 `member` 만 든 job 을 만든다. 돌려준 값을 버리면 닫힌다.
    #[cfg(test)]
    pub(super) fn create_for_test(pid: u32, started_at: u64, member: u32) -> impl Drop {
        let job = create_named(pid, started_at)
            .expect("job")
            .expect("a new name");
        let process = open_process(member, PROCESS_SET_QUOTA | PROCESS_TERMINATE).expect("member");
        // SAFETY: 두 핸들 모두 유효하다.
        let assigned =
            unsafe { AssignProcessToJobObject(job.raw(), process.as_raw_handle() as HANDLE) };
        assert_ne!(assigned, 0);
        job.0
    }

    /// 시험용: 이 Run 의 이름으로 job 을 열어 `member` 를 넣는다.
    #[cfg(test)]
    pub(super) fn assign_by_name_for_test(pid: u32, started_at: u64, member: u32) {
        use windows_sys::Win32::System::SystemServices::JOB_OBJECT_ASSIGN_PROCESS;
        let name = name(pid, started_at);
        // SAFETY: name 은 NUL 로 끝나는 유효한 UTF-16 이다. 상속하지 않는 핸들을 연다.
        let job =
            Job(
                owned(unsafe { OpenJobObjectW(JOB_OBJECT_ASSIGN_PROCESS, 0, name.as_ptr()) })
                    .expect("the run job by name"),
            );
        assign(&job, member).expect("assign to the run job");
    }

    /// 시험용: 재시작한 호스트처럼 이 Run 의 job 을 이름으로 다시 열어 확인 표에 넣는다. 끝내지는
    /// 않는다(끝내기를 요청받은 job 에는 새 프로세스를 넣을 수 없다).
    #[cfg(test)]
    pub(super) fn reopen_for_test(pid: u32, started_at: u64) {
        let process = open_same_process(pid, started_at).expect("the run process");
        let job = reopen(pid, started_at, &process).expect("reopen the run job");
        with_reopened(|jobs| jobs.insert((pid, started_at), job));
    }

    /// 시험용: 확인 표에 남은 이 Run 의 job 을 닫는다(job 은 닫혀도 구성원을 끝내지 않는다).
    #[cfg(test)]
    pub(super) fn forget_reopened_for_test(pid: u32, started_at: u64) {
        with_reopened(|jobs| jobs.remove(&(pid, started_at)));
    }

    /// 다시 열어 끝낸 job 에 프로세스가 남아 있는가. 비었으면 핸들을 닫는다. 조회하지 못하면 남은
    /// 것으로 보고 다음 확인에서 다시 묻는다(빈 것을 확인하기 전에는 점유를 놓지 않는다).
    pub(super) fn reopened_alive(pid: u32, started_at: u64) -> bool {
        with_reopened(|jobs| {
            let Some(job) = jobs.get(&(pid, started_at)) else {
                return false;
            };
            match job.active_processes() {
                Ok(0) => {
                    jobs.remove(&(pid, started_at));
                    false
                }
                Ok(_) => true,
                Err(e) => {
                    tracing::warn!("run job query pid {pid}: {e}");
                    true
                }
            }
        })
    }
}

/// 재시작 뒤 job 다시 열기(Windows). 호스트 쪽 job 핸들을 닫아 재시작한 호스트를 흉내 낸다.
#[cfg(all(test, windows))]
mod windows_reopen_tests {
    use super::*;
    use std::time::{Duration, Instant};
    use tasty_utils::local_path::LocalPathExt as _;

    use tasty_agent::platform::process_alive::is_alive;

    fn gone_by(pid: u32, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
            !is_alive(pid)
        })
    }

    /// `go` 파일이 생기면 손자를 만들어 PID 를 파일에 적고 오래 기다리는 리더. 손자를 job 편입 뒤에
    /// 만들어, 시험이 spawn 과 편입 사이의 틈을 밟지 않게 한다.
    fn spawn_leader(pid_file: &std::path::Path, go: &std::path::Path) -> Owned {
        let script = format!(
            "while (-not (Test-Path '{}')) {{ Start-Sleep -Milliseconds 50 }}; \
             $p = Start-Process -PassThru -WindowStyle Hidden ping -ArgumentList '-n','300','127.0.0.1'; \
             Set-Content -NoNewline -Path '{}' -Value $p.Id; Start-Sleep 300",
            go.display(),
            pid_file.display()
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        configure(&mut cmd);
        Owned(cmd.spawn().unwrap())
    }

    fn read_pid(path: &std::path::Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut pid = None;
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
            pid = std::fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            pid.is_some()
        });
        pid.expect("grandchild pid")
    }

    /// 시험이 띄운 자식. 버려질 때(단언이 실패해 풀릴 때 포함) 끝내고 회수한다. 이미 끝났으면
    /// 회수만 한다. 정리 안에서는 단언하지 않는다.
    struct Owned(std::process::Child);

    impl Owned {
        fn id(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            if let Err(e) = self.0.kill()
                && !matches!(self.0.try_wait(), Ok(Some(_)))
            {
                tracing::warn!("could not stop test child {}: {e}", self.0.id());
            }
            if let Err(e) = self.0.wait() {
                tracing::warn!("could not reap test child {}: {e}", self.0.id());
            }
        }
    }

    /// 시험이 알게 된 손자. 버려질 때 같은 프로세스(저장한 시작 시각)가 남아 있으면 끝낸다.
    struct Stray {
        pid: u32,
        started_at: Option<u64>,
    }

    impl Drop for Stray {
        fn drop(&mut self) {
            if let Some(t) = self.started_at
                && liveness(self.pid, Some(t)) == Liveness::Running
            {
                imp::terminate(self.pid, t);
            }
        }
    }

    /// 이 호스트에 편입한 Run. 재시작을 흉내 내기([`Adopted::forget`]) 전에 버려지면(손자 PID 를
    /// 받기 전이나 편입과 재시작 사이에 실패한 경우) 원래 job 을 끝내 그 안의 손자·구성원까지
    /// 끝내고, 원래 job 표와 watcher 기록을 지운다. 리더보다 뒤에 만들어 리더를 회수하기 전에
    /// 버려지므로 그동안 PID 는 다른 프로세스에 쓰이지 않는다.
    struct Adopted {
        pid: u32,
        started_at: Option<u64>,
        armed: bool,
    }

    impl Adopted {
        fn new(pid: u32) -> Self {
            Self {
                pid,
                started_at: adopt(pid),
                armed: true,
            }
        }

        /// 재시작: 이 호스트가 쥔 job 핸들과 watcher 기록을 놓는다. 그 뒤로는 버려도 아무것도 하지
        /// 않는다.
        fn forget(&mut self) {
            self.armed = false;
            forget(self.pid);
        }
    }

    impl Drop for Adopted {
        fn drop(&mut self) {
            if self.armed {
                jobs::terminate(self.pid);
                forget(self.pid);
            }
        }
    }

    /// 다시 연 job 의 확인 기록. 버려질 때 표에 남아 있으면 닫는다(빈 것을 보기 전에 실패한 경우).
    struct ReopenedJob {
        pid: u32,
        started_at: u64,
    }

    impl Drop for ReopenedJob {
        fn drop(&mut self) {
            jobs::forget_reopened_for_test(self.pid, self.started_at);
        }
    }

    fn ping() -> Owned {
        Owned(
            Command::new("ping")
                .args(["-n", "300", "127.0.0.1"])
                .spawn()
                .unwrap(),
        )
    }

    /// 재시작한 호스트가 다시 연 job 을 끝내면 리더와 job 에 든 손자가 끝나고, job 이 빈 것을 본 뒤에
    /// 끝났다고 본다. 끝내기를 요청한 job 에는 새 구성원을 넣지 않는다.
    #[test]
    fn a_restarted_host_reopens_the_run_job_and_ends_the_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let (pid_file, go) = (
            dir.path().join_local("grandchild.pid"),
            dir.path().join_local("go"),
        );
        let leader = spawn_leader(&pid_file, &go);
        let pid = leader.id();
        let mut run = Adopted::new(pid);
        let started_at = run.started_at.expect("start time");
        std::fs::write(&go, "").unwrap();
        let grandchild = read_pid(&pid_file);
        let _stray = Stray {
            pid: grandchild,
            started_at: process_start::start_time(grandchild),
        };
        // 재시작: 이 호스트가 쥔 job 핸들과 watcher 기록이 사라진다. job 은 리더가 쥔 사본으로 남는다.
        run.forget();
        let _reopened = ReopenedJob { pid, started_at };
        let signalled = terminate(pid, Some(started_at));
        let leader_gone = gone_by(pid, Duration::from_secs(10));
        let grandchild_gone = gone_by(grandchild, Duration::from_secs(10));
        // 재시작한 호스트는 리더 핸들을 쥐지 않는다. 시험의 핸들을 놓고 제품의 리더 확인이 거짓이 될
        // 때까지 기다린 뒤에 끝을 본다.
        drop(leader);
        let deadline = Instant::now() + Duration::from_secs(10);
        let leader_ended =
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
                liveness(pid, Some(started_at)) == Liveness::Ended
            });
        let deadline = Instant::now() + Duration::from_secs(10);
        let ended =
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
                has_ended(pid, Some(started_at))
            });
        assert_eq!(signalled, Termination::Signalled);
        assert!(leader_gone, "leader {pid} survived");
        assert!(grandchild_gone, "grandchild {grandchild} survived");
        assert!(leader_ended, "the leader {pid} still reads as running");
        assert!(ended, "the reopened job never reported empty");
    }

    /// 재시작한 호스트가 다시 연 job 은 리더가 끝난 뒤에도 구성원이 남은 동안 끝나지 않았다고 보고,
    /// 마지막 구성원이 끝나 job 이 빈 뒤에 끝났다고 본다. 끝내기를 요청하지 않은 job 으로 본다.
    #[test]
    fn a_reopened_job_holds_the_run_until_its_last_member_ends() {
        let leader = ping();
        let pid = leader.id();
        let mut run = Adopted::new(pid);
        let started_at = run.started_at.expect("start time");
        let member = ping();
        jobs::assign_by_name_for_test(pid, started_at, member.id());
        // 재시작: 이 호스트의 job 핸들이 사라지고, 새 호스트가 이름으로 다시 열어 확인 표에 넣는다.
        run.forget();
        let _reopened = ReopenedJob { pid, started_at };
        jobs::reopen_for_test(pid, started_at);
        // 리더를 끝내고 회수해 핸들까지 놓는다. 그 뒤 제품의 리더 확인이 거짓이 될 때까지 기다린다.
        drop(leader);
        let deadline = Instant::now() + Duration::from_secs(10);
        let leader_ended =
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
                liveness(pid, Some(started_at)) == Liveness::Ended
            });
        let held = !has_ended(pid, Some(started_at));
        drop(member);
        let deadline = Instant::now() + Duration::from_secs(10);
        let ended =
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(50), |_| {
                has_ended(pid, Some(started_at))
            });
        assert!(leader_ended, "the leader {pid} still reads as running");
        assert!(
            held,
            "the run was reported ended while its job still had a process"
        );
        assert!(ended, "the reopened job never reported empty");
    }

    /// 같은 이름의 job 이 저장한 프로세스를 담고 있지 않으면 그 job 을 끝내지 않는다.
    #[test]
    fn a_job_with_the_name_but_without_the_run_is_left_alone() {
        let run = ping();
        let bystander = ping();
        let pid = run.id();
        let started_at = process_start::start_time(pid).expect("start time");
        // 이 Run 의 이름으로 다른 프로세스만 든 job 을 만든다(이 호스트의 job 표에는 넣지 않는다).
        let decoy = jobs::create_for_test(pid, started_at, bystander.id());
        let signalled = terminate(pid, Some(started_at));
        let run_gone = gone_by(pid, Duration::from_secs(10));
        tasty_utils::time::sleep(Duration::from_millis(500));
        let bystander_alive = is_alive(bystander.id());
        drop(decoy);
        drop(bystander);
        drop(run);
        assert_eq!(signalled, Termination::Signalled);
        assert!(run_gone, "the run itself is still stopped directly");
        assert!(bystander_alive, "a job with the run's name was terminated");
    }
}

#[cfg(all(test, unix))]
mod leader_tests {
    use tasty_agent::platform::process_start::StartLookup;

    /// 리더를 읽지 못했으면 없어진 것으로 보지 않는다.
    #[test]
    fn only_a_missing_leader_leaves_its_group_to_signal() {
        for (leader, left) in [
            (StartLookup::Gone, true),
            (StartLookup::Denied, false),
            (StartLookup::Unreadable, false),
            (StartLookup::Started(1), false),
        ] {
            assert_eq!(super::imp::is_left_by_leader(leader), left, "{leader:?}");
        }
    }

    /// 자기 그룹이 없는 프로세스(그룹을 만들기 전에 시작한 Run)는 묶음이 비어 보인다. 그때도 읽지 못한 것을
    /// 끝난 것으로 보지 않는다.
    #[test]
    fn a_process_that_cannot_be_read_has_not_ended() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id();
        let started_at = tasty_agent::platform::process_start::start_time(pid);
        super::lookup_faults::fail(pid, 1);
        let unread = super::has_ended(pid, started_at);
        let faults_left = super::lookup_faults::left(pid);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(started_at.is_some());
        assert_eq!(faults_left, 0);
        assert!(!unread, "읽지 못한 프로세스를 끝난 것으로 봤다");
        assert!(super::has_ended(pid, started_at));
    }

    /// 읽지 못한 것은 살아 있는 것도 끝난 것도 아니다. 거절은 다른 프로세스로 본다.
    #[test]
    fn a_process_that_cannot_be_read_is_neither_running_nor_ended() {
        use super::Liveness;
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id();
        let started_at = tasty_agent::platform::process_start::start_time(pid);
        let read = super::liveness(pid, started_at);
        super::lookup_faults::fail(pid, 1);
        let unread = super::liveness(pid, started_at);
        super::lookup_faults::deny(pid, 1);
        let refused = super::liveness(pid, started_at);
        let reused = super::liveness(pid, started_at.map(|t| t + 1));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(started_at.is_some());
        assert_eq!(read, Liveness::Running);
        assert_eq!(unread, Liveness::Unknown);
        assert_eq!(refused, Liveness::Ended);
        assert_eq!(reused, Liveness::Ended);
        assert_eq!(super::liveness(pid, started_at), Liveness::Ended);
    }

    /// 리더를 한 번만 조회해 판정한다. 두 번 조회하면 앞뒤 답이 달라 끝난 묶음을 끝나지 않은 것으로 볼 수 있다.
    #[test]
    fn the_end_of_a_group_is_judged_from_one_lookup() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let started_at = tasty_agent::platform::process_start::start_time(pid);
        super::lookup_faults::deny(pid, 1);
        let refused = super::has_ended(pid, started_at);
        let faults_left = super::lookup_faults::left(pid);
        let read = super::has_ended(pid, started_at);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(started_at.is_some());
        assert_eq!(faults_left, 0);
        assert!(refused, "거절된 조회 뒤에 다시 조회한 답을 썼다");
        assert!(!read);
    }
}
