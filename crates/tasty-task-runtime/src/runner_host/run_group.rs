//! 자식 프로세스 묶음. 끝낼 때 직접 자식뿐 아니라 그 자식이 만든 프로세스까지 끝낸다.
//!
//! Unix 는 자식을 새 프로세스 그룹의 리더로 만들어 그룹 전체에 SIGKILL 을 보낸다. Windows 에는 그룹이 없다.
//! Run 은 감독이 만든 job 으로 끝내고([`super::supervised::recover`]), 전처리·후처리는 실행하는 동안 그 실행기의
//! job 으로 끝낸다. 여기서는 저장한 프로세스 하나만 끝낸다(손자는 남을 수 있다).
//!
//! 여기의 [`terminate`]·[`has_ended`] 는 전처리·후처리의 판정이다. 끝낼 대상은 저장한 PID 와 시작 시각으로 같은
//! 프로세스임을 확인한 뒤에만 정한다. 그룹 id 는 리더의 PID 이고, 리더나 그룹 구성원이 하나라도 남아 있는 동안 그
//! id 는 새 프로세스에 쓰이지 않는다. 리더가 끝난 뒤에는 이 호스트가 끝난 것을 확인하지 못한 묶음([`watch`] 부터
//! [`unwatch`] 까지)에만, 리더의 PID 가 비어 있는 것을 확인하고 그룹 신호를 보낸다. 확인과 신호 사이에 리더가
//! 끝나고 PID 가 다시 쓰이는 짧은 틈은 막지 않는다. 시작 시각이 없는 기록에는 신호를 보내지 않는다.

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

/// PID 의 프로세스를 찾는다.
pub(super) fn lookup(pid: u32) -> StartLookup {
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

/// 이 호스트가 시작했고 아직 끝난 것을 확인하지 못한 묶음. 러너 밖(러너가 꺼진 동안의 취소)에서도 본다.
fn with_watched<R>(f: impl FnOnce(&mut HashSet<(u32, u64)>) -> R) -> R {
    static WATCHED: OnceLock<Mutex<HashSet<(u32, u64)>>> = OnceLock::new();
    let mut guard = tasty_utils::poison::recover_mutex(
        WATCHED.get_or_init(Default::default).lock(),
        "agent run watched groups",
        &WATCHED_POISON_REPORTED,
    );
    f(&mut guard)
}

#[cfg(test)]
thread_local! {
    /// 시험용: 이 스레드에서 [`watch`] 하고 아직 [`unwatch`] 하지 않은 수.
    pub(crate) static WATCHES: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// 이 호스트가 시작한 묶음(전처리·후처리)을 [`unwatch`] 할 때까지 리더가 끝난 뒤의 [`terminate`] 대상으로 둔다.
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

/// 리더가 끝난 그룹에 구성원(좀비 포함)이 남아 있는가. 판정할 수 없으면(권한 거절 포함) 없다(`None`).
#[cfg(unix)]
pub(super) fn group_has_members(leader: u32) -> Option<bool> {
    imp::has_members(leader)
}

/// `member` 가 `leader` 가 이끈 그룹에 있는가.
#[cfg(unix)]
pub(super) fn leads(leader: u32, member: u32) -> bool {
    imp::leads(leader, member)
}

/// 그룹 전체를 끝낸다. 보냈으면 `true`. 부르는 쪽이 그룹의 주인을 먼저 확인한다.
#[cfg(not(windows))]
pub(super) fn end_group(leader: u32) -> bool {
    imp::terminate_group(leader)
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

/// 같은 프로세스가 살아 있거나, 리더는 끝났지만 이 호스트가 아직 지켜보는 묶음이면 묶음 전체를 끝낸다. 리더는
/// 한 번만 찾고 그 결과로 판정한다.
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

    pub(super) fn has_members(leader: u32) -> Option<bool> {
        // PID 로 쓸 수 없는 값이면 그런 그룹도 없다.
        let Some(pgid) = pgid(leader) else {
            return Some(false);
        };
        // SAFETY: 신호 0 은 보내지 않고 대상만 확인한다.
        if unsafe { libc::kill(-pgid, 0) } == 0 {
            return Some(true);
        }
        (std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)).then_some(false)
    }

    pub(super) fn leads(leader: u32, member: u32) -> bool {
        let (Some(leader), Some(member)) = (pgid(leader), pgid(member)) else {
            return false;
        };
        // SAFETY: getpgid 는 메모리를 건드리지 않는다. 실패하면 -1 이라 어느 PID 와도 다르다.
        unsafe { libc::getpgid(member) == leader }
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
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

    use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess,
    };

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

    pub(super) fn terminate(pid: u32, started_at: u64) {
        // 확인과 종료에 같은 핸들을 쓴다. 그 핸들을 쥔 동안 PID 는 다른 프로세스에 쓰이지 않는다.
        let Some(process) = open_same_process(pid, started_at) else {
            return;
        };
        // SAFETY: process 는 PROCESS_TERMINATE 로 연 유효한 핸들이다.
        if unsafe { TerminateProcess(process.as_raw_handle() as HANDLE, 1) } == 0 {
            tracing::warn!("terminate pid {pid}: {}", std::io::Error::last_os_error());
        }
    }

    /// 저장한 PID·시작 시각의 프로세스를 끝낼 수 있게 연다. 시작 시각이 다르거나(그 사이 끝나고
    /// PID 가 다시 쓰였다) 열지 못하면 `None` 이고, 그때는 아무것도 끝내지 않는다.
    fn open_same_process(pid: u32, started_at: u64) -> Option<OwnedHandle> {
        // SAFETY: 실패하면 NULL 이고 아래에서 검사한다.
        let raw = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if raw.is_null() {
            return None;
        }
        // SAFETY: raw 는 방금 연 유효·단독 소유 핸들이다. drop 때 CloseHandle 한다.
        let process = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };
        (start_time_of(&process) == Some(started_at)).then_some(process)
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
