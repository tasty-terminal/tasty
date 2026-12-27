//! 감독과 명령의 신호 처리, 부팅 식별자.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::process::Command;

/// 감독이 무시하는 신호. Tasty 나 터미널이 끝날 때 오는 신호로 감독이 먼저 끝나면 결과를 잃는다.
/// 취소는 그룹에 SIGKILL 을 보낸다.
const IGNORED: [libc::c_int; 4] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGPIPE];

/// 감독이 자기 프로세스 그룹의 리더인지 확인하고 신호를 무시한다. 리더가 아니면 실행을 취소할 때 그룹
/// 종료가 부모의 그룹까지 끝낸다.
pub(crate) fn prepare_supervisor() -> io::Result<()> {
    // SAFETY: 인자 0 은 자신을 가리키고 메모리를 건드리지 않는다.
    let group = unsafe { libc::getpgid(0) };
    if u32::try_from(group).ok() != Some(std::process::id()) {
        return Err(io::Error::other(
            "the supervisor must lead its own process group",
        ));
    }
    IGNORED
        .into_iter()
        .try_for_each(|signal| set_disposition(signal, libc::SIG_IGN))
}

/// 명령이 감독의 신호 무시를 물려받지 않게 한다.
pub(crate) fn prepare_command(command: &mut Command) {
    // SAFETY: restore_signals 는 fork 와 exec 사이에서 허용되는 신호 함수만 부르고 할당하지 않는다.
    unsafe { command.pre_exec(restore_signals) };
}

fn restore_signals() -> io::Result<()> {
    let mut unblocked = empty_set();
    for signal in IGNORED {
        set_disposition(signal, libc::SIG_DFL)?;
        // SAFETY: unblocked 는 초기화한 집합이고 signal 은 유효한 번호다.
        unsafe { libc::sigaddset(&mut unblocked, signal) };
    }
    // SAFETY: 초기화한 집합을 읽기만 하고 이전 값은 받지 않는다.
    if unsafe { libc::sigprocmask(libc::SIG_UNBLOCK, &unblocked, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn set_disposition(signal: libc::c_int, handler: libc::sighandler_t) -> io::Result<()> {
    // SAFETY: sigaction 은 POD 이고 all-zero 가 유효하다.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler;
    action.sa_mask = empty_set();
    // SAFETY: action 은 초기화했고 SIG_IGN·SIG_DFL 만 넣는다. 이전 값은 받지 않는다.
    if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn empty_set() -> libc::sigset_t {
    // SAFETY: sigset_t 는 정수나 정수 배열이라 all-zero 가 유효하다.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: set 은 쓸 수 있는 지역 변수다.
    unsafe { libc::sigemptyset(&mut set) };
    set
}

/// 이 부팅의 식별자. PID 와 시작 시각이 우연히 같은 다른 부팅의 프로세스를 가른다.
#[cfg(target_os = "linux")]
pub fn boot_identity() -> io::Result<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(id.trim().to_string())
}

/// 이 부팅의 식별자. PID 와 시작 시각이 우연히 같은 다른 부팅의 프로세스를 가른다.
#[cfg(target_os = "macos")]
pub fn boot_identity() -> io::Result<String> {
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    // SAFETY: 이름은 NUL 로 끝나고 buf 는 len 바이트의 쓰기 가능한 버퍼다. 값을 바꾸지 않는다.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let text = String::from_utf8_lossy(&buf[..len.min(buf.len())]);
    Ok(text.trim_end_matches('\0').to_string())
}

/// 이 부팅의 식별자. 이 OS 에서는 읽는 방법을 정하지 않았다.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn boot_identity() -> io::Result<String> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
