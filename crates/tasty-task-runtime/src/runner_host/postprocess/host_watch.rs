//! 호스트가 끝나면 후처리 프로세스 그룹 전체를 끝내는 감시자(Linux·macOS).
//!
//! 감시자는 `/bin/sh` 한 줄이며 리더의 그룹에 들어간다. stdin 은 쓰기 끝을 호스트만 쥐는 통로다
//! ([`channel`]). 감시자는 신호 무시를 세운 뒤 stdout(읽는 끝을 호스트만 쥐는 통로)에 준비 표지를
//! 쓰고, 호스트는 그 표지를 받은 뒤에만 리더의 문을 연다. 호스트가 어떻게 끝나든 쓰기 끝이 닫혀
//! EOF 가 오면 자기 그룹에 SIGTERM 을 보내고, 유예 뒤
//! SIGKILL 을 보낸다(자기도 끝난다). 호스트가 실행을 정리할 때는 줄 하나를 써서 신호 없이 끝나게
//! 한다. 신호 대상은 숫자 그룹 id 가 아니라 자기 그룹(`kill 0`)이고, 감시자가 그룹에 남아 있는
//! 동안 그 id 는 다른 프로세스에 쓰이지 않는다.
//!
//! 리더는 감시자가 그룹에 들어가 준비를 마친 뒤에야 명령을 exec 한다([`spawn_watched`]). 그 전에
//! 호스트가 끝나면 리더는 exec 하지 않고 끝난다. 그래서 감시 없이 실행되는 순간이 없고, 명령이 처음
//! 보낸 그룹 신호도 감시자가 무시한다.
//!
//! 셸을 쓰는 이유: 호스트 산출물(GUI·headless·시험 바이너리)마다 진입점이 달라 숨은 서브커맨드를
//! 둘 수 없고, exec 하지 않는 fork 는 호스트의 모든 fd 를 쥔 채 남는다. exec 한 셸은 CLOEXEC 로
//! 호스트 fd 를 갖지 않는다. 반대로 호스트가 만든 통로의 쓰기 끝이 다른 자식에게 exec 뒤까지
//! 새면 EOF 가 오지 않으므로, 쓰기 끝은 만들 때부터 CLOEXEC 여야 한다([`channel`]).
//!
//! 유예 타이머는 PATH 에 기대지 않고 `/bin/sleep` 을 부른다(Linux·macOS 모두 있다). 그것이 없거나
//! 실행되지 않으면 유예 없이 바로 SIGKILL 한다. 감시자는 환경을 비운 채 실행하며, 나머지는 셸
//! 내장 명령(`trap`·`read`·`kill`)이다.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "macos")]
use tasty_utils::local_path::LocalPathExt as _;

/// 감시자를 실행하는 셸. 없으면 Linux 는 호출자가 리더만 호스트 수명에 묶고, macOS 는 묶지 않는다.
const SHELL: &str = "/bin/sh";

/// SIGTERM 뒤 SIGKILL 까지 기다리는 시간(초). 같은 뜻(그룹 SIGTERM 뒤 SIGKILL 까지)으로 쓰는
/// 공식 플러그인 codex helper 의 `STOP_GRACE`(`tasty_reaper::terminate_process_group` 에 넘기는
/// 5초)와 맞췄다. 그룹 종료 뒤 파이프 EOF 를 기다리는 `KILL_DRAIN_GRACE` 와는 뜻이 다르다.
const GRACE_SECS: u64 = 5;

/// 기본 동작이 종료나 정지인 신호 가운데 Linux 와 macOS 의 `/bin/sh`(dash·bash·busybox)가 모두 이름을
/// 아는 것.
const COMMON_IGNORED: &str = "HUP INT QUIT ILL TRAP ABRT BUS FPE USR1 SEGV USR2 PIPE ALRM TERM TSTP TTIN TTOU XCPU XFSZ VTALRM PROF SYS IO";

/// 감시자가 무시하는 신호. 후처리가 자기 그룹에 보낸 신호(감시자 자신의 TERM 도 그룹 신호다)에
/// 감시자가 먼저 끝나지 않게 하기 위해서다. Linux 는 공통 목록에 SIGPWR·SIGSTKFLT 와 실시간 신호
/// (SIGRTMIN~SIGRTMAX, glibc 에서 34~64)를 더한다. dash 는 STKFLT 라는 이름을 모르고, 모르는 이름을
/// 만나면 그 뒤를 세우지 않으므로 공통 목록 밖은 번호로 넘긴다. glibc 가 스레드 구현에 쓰는 32·33 은
/// 넣지 않는다. macOS 는 SIGEMT 를 더한다. 그 OS 에 없는 이름은 섞지 않는다(macOS `/bin/sh` 는 특수
/// 내장 명령의 오류로 끝날 수 있다). SIGKILL·SIGSTOP 은 막을 수 없다.
#[cfg(target_os = "linux")]
fn ignored() -> String {
    use std::fmt::Write as _;
    let mut list = format!("{COMMON_IGNORED} {} {}", libc::SIGPWR, libc::SIGSTKFLT);
    for signal in libc::SIGRTMIN()..=libc::SIGRTMAX() {
        // String 에 쓰는 것은 실패하지 않는다.
        write!(list, " {signal}").expect("write to a String");
    }
    list
}

#[cfg(target_os = "macos")]
fn ignored() -> String {
    format!("{COMMON_IGNORED} EMT")
}

/// 신호 무시를 세운 뒤 준비 표지(빈 줄)를 stdout 에 쓴다. 무시를 세우지 못하면(모르는 이름) 표지
/// 없이 끝난다. 줄을 읽으면 해제, EOF 면 호스트가 끝났다. 무시할 신호 목록은 `$2` 로 받는다.
const SCRIPT: &str = "trap '' $2 || exit 1; echo; if read -r _; then exit 0; fi; kill -s TERM 0; /bin/sleep \"$1\"; kill -s KILL 0";

/// 감시자를 띄울 셸이 있는가.
pub(super) fn available() -> bool {
    std::path::Path::new(SHELL).is_file()
}

/// `cmd` 를 새 그룹의 리더로 띄우고 그 그룹에 감시자를 넣는다. 호출자가 `process_group(0)` 을
/// 설정해야 한다. 리더는 감시자가 그룹에 들어가 준비 표지를 보낸 뒤에 exec 하며, 감시자를 띄우지
/// 못하거나 표지가 오지 않으면 명령을 실행하지 않고 실패한다.
///
/// std 의 spawn 은 자식이 exec 할 때까지 돌아오지 않으므로 별도 스레드에서 부른다. 리더는 exec 전에
/// 자기 PID 를 알리고(그룹은 이미 만들어졌다) 호스트가 문을 열 때까지 기다린다. 기다리는 동안
/// 호스트가 끝나면 리더도 끝난다([`HostExit`]).
pub(super) fn spawn_watched(mut cmd: Command) -> io::Result<(Child, HostWatch)> {
    let (mut info_r, info_w) = io::pipe()?;
    let (gate_r, mut gate_w) = io::pipe()?;
    let parent = std::process::id();
    let fds = [
        info_r.as_raw_fd(),
        info_w.as_raw_fd(),
        gate_r.as_raw_fd(),
        gate_w.as_raw_fd(),
    ];
    // SAFETY: 클로저는 fork 뒤 exec 전 자식에서 실행된다. [`wait_for_watch`] 는 시스템 호출
    // (close·getpid·getppid·write·read 와 Linux 의 prctl, macOS 의 kqueue·kevent)만 부르고 할당하지 않는다.
    unsafe {
        cmd.pre_exec(move || wait_for_watch(fds, parent));
    }
    let spawner = std::thread::Builder::new()
        .name("agent-postprocess-spawn".into())
        .spawn(move || {
            let spawned = cmd.spawn();
            // 자식이 PID 를 쓰기 전에 끝났으면 PID 0 을 알린다. EOF 에 기대지 않는다: macOS 는
            // 파이프를 만든 뒤에 CLOEXEC 를 세우므로 그 사이 동시에 fork 한 다른 자식이 쓰기 끝을
            // exec 뒤까지 쥘 수 있다. spawn 이 성공했으면 자식이 이미 PID 를 썼다.
            if spawned.is_err()
                && let Err(e) = (&info_w).write_all(&0i32.to_ne_bytes())
            {
                tracing::debug!("postprocess spawn report: {e}");
            }
            drop((info_w, gate_r));
            spawned
        })?;
    let mut pid = [0u8; 4];
    let watch = match info_r.read_exact(&mut pid) {
        // 0 이나 EOF 면 자식이 exec 전 준비에서 실패했다. 그 오류는 spawn 이 돌려준다.
        Ok(()) => match i32::from_ne_bytes(pid) {
            0 => Ok(None),
            pgid => {
                #[cfg(test)]
                if let Some(hold) = GATE_HOLD.take() {
                    hold(pgid, gate_w.as_raw_fd());
                }
                HostWatch::start(pgid).map(Some)
            }
        },
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    };
    // 1 이면 연다. 그 밖의 값이나 EOF 면 자식은 exec 하지 않고 실패한다. 실패 값을 보내면 동시에
    // 시작한 다른 자식이 쓰기 끝을 쥐고 있어도 EOF 를 기다리지 않는다.
    let gate = u8::from(matches!(&watch, Ok(Some(_))));
    if let Err(e) = gate_w.write_all(&[gate]) {
        tracing::warn!("postprocess spawn gate: {e}");
    }
    drop(gate_w);
    let spawned = spawner
        .join()
        .map_err(|_| io::Error::other("the postprocess spawn thread panicked"))?;
    match (spawned, watch) {
        (Ok(child), Ok(Some(watch))) => Ok((child, watch)),
        (spawned, Err(e)) => {
            if let Ok(mut child) = spawned {
                // 문을 열지 않았으므로 오지 않는 경우다. 남기지 않는다.
                #[cfg(test)]
                UNWATCHED_EXECS.set(UNWATCHED_EXECS.get() + 1);
                end_child(&mut child);
            }
            Err(io::Error::new(e.kind(), format!("host exit watch: {e}")))
        }
        (Err(e), Ok(_)) => Err(e),
        (Ok(mut child), Ok(None)) => {
            end_child(&mut child);
            Err(io::Error::other("the child did not report its pid"))
        }
    }
}

/// 시험용 [`GATE_HOLD`] 훅(리더 PID, 문의 쓰기 끝).
#[cfg(test)]
pub(super) type GateHold = Box<dyn FnOnce(i32, RawFd)>;

#[cfg(test)]
thread_local! {
    /// 시험용: 감시자 없이 exec 까지 간 자식 수. spawn 이 자식을 돌려줬다는 것은 exec 했다는 뜻이다.
    /// 이 스레드에서 부른 [`spawn_watched`] 만 센다.
    pub(super) static UNWATCHED_EXECS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// 시험용: 리더가 PID 를 알린 뒤, 문을 열기 전에 한 번 부른다(리더 PID, 문의 쓰기 끝).
    pub(super) static GATE_HOLD: std::cell::Cell<Option<GateHold>> =
        const { std::cell::Cell::new(None) };
}

/// 감시 없이 시작된 자식을 끝내고 회수한다. 이미 끝났으면 회수만 한다.
fn end_child(child: &mut Child) {
    if let Err(e) = child.kill()
        && e.kind() != io::ErrorKind::InvalidInput
    {
        tracing::warn!("postprocess kill unwatched pid {}: {e}", child.id());
    }
    if let Err(e) = child.wait() {
        tracing::warn!("postprocess reap unwatched pid {}: {e}", child.id());
    }
}

/// 자식(fork 뒤 exec 전)에서 PID 를 알리고 호스트가 문을 열기를 기다린다. 문이 닫히거나 열지 않는
/// 값이 오거나, 기다리는 동안 호스트가 끝나면 실패한다.
fn wait_for_watch([info_r, info_w, gate_r, gate_w]: [RawFd; 4], parent: u32) -> io::Result<()> {
    // SAFETY: 이 자식이 물려받은 fd 를 닫는다. 정수 인자만 넘긴다.
    unsafe { libc::close(info_r) };
    // SAFETY: 위와 같다.
    unsafe { libc::close(gate_w) };
    let host = HostExit::watch(parent)?;
    // SAFETY: getpid 는 실패하지 않는다.
    let pid = unsafe { libc::getpid() }.to_ne_bytes();
    let mut done = 0;
    while done < pid.len() {
        // SAFETY: pid 는 유효한 지역 배열이고 남은 길이만 쓴다.
        let n = unsafe { libc::write(info_w, pid[done..].as_ptr().cast(), pid.len() - done) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(e);
        }
        done += n as usize;
    }
    // SAFETY: 위와 같다.
    unsafe { libc::close(info_w) };
    host.wait_readable(gate_r)?;
    let mut byte = 0u8;
    loop {
        // SAFETY: byte 는 유효한 지역 변수이고 한 바이트만 읽는다.
        let n = unsafe { libc::read(gate_r, (&raw mut byte).cast(), 1) };
        if n == 1 && byte == 1 {
            break;
        }
        if n < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(io::Error::from_raw_os_error(libc::ECANCELED));
    }
    // SAFETY: 위와 같다.
    unsafe { libc::close(gate_r) };
    host.release()
}

/// 문을 기다리는 동안 호스트가 끝나면 자식도 끝나게 한다. 동시에 시작한 다른 자식이 exec 전이라
/// 문의 쓰기 끝을 쥐고 있으면 EOF 가 오지 않기 때문이다. Linux 는 부모 사망 신호(SIGKILL)를
/// 쓴다. spawn 스레드가 끝나도 오지만 그 스레드는 문이 열리거나 닫힌 뒤에야 끝난다.
#[cfg(target_os = "linux")]
struct HostExit;

#[cfg(target_os = "linux")]
impl HostExit {
    fn watch(parent: u32) -> io::Result<Self> {
        // SAFETY: prctl(2) 은 옵션 뒤에 unsigned long 네 개를 받는 가변 인자 함수다. 네 슬롯을 모두
        // 그 폭으로 채워 넘기고(쓰지 않는 슬롯은 0), 포인터는 넘기지 않는다.
        if unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // 설정 전에 부모가 이미 끝났으면 신호가 오지 않는다.
        // SAFETY: getppid 는 실패하지 않는다.
        if u32::try_from(unsafe { libc::getppid() }).ok() != Some(parent) {
            return Err(io::Error::from_raw_os_error(libc::ECANCELED));
        }
        Ok(Self)
    }

    /// 신호가 기다림을 끝내므로 따로 기다리지 않는다.
    fn wait_readable(&self, _fd: RawFd) -> io::Result<()> {
        Ok(())
    }

    /// 명령은 호스트 수명에 직접 묶지 않는다(감시자가 그룹을 끝낸다).
    fn release(self) -> io::Result<()> {
        // SAFETY: 위와 같다. 신호 번호 0 은 해제다.
        if unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// macOS 는 부모 사망 신호가 없어 kqueue 로 부모 종료(`NOTE_EXIT`)와 문을 함께 기다린다.
///
/// fork 뒤 exec 전(멀티스레드 호스트의 자식)에서 불러도 되는 근거: libSystem 의 `kqueue`·`kevent` 는
/// libsystem_kernel 이 XNU `syscalls.master`(362 `kqueue`, 363 `kevent`)에서 만든 시스템 호출 stub
/// 이다. 사용자 공간에서 할당하거나 락을 잡지 않고 커널로 들어간다. `close`·`getppid` 도 같은
/// stub 이다. kqueue fd 는 fork 로 물려받지 않으므로 자식에서 새로 만든다. 이 근거는 XNU 소스의
/// 구성에 기댄 것이고 POSIX 의 async-signal-safe 목록에 있는 함수는 아니다.
#[cfg(target_os = "macos")]
struct HostExit {
    kq: RawFd,
}

#[cfg(target_os = "macos")]
impl HostExit {
    const PARENT: usize = 1;
    const GATE: usize = 2;

    fn watch(parent: u32) -> io::Result<Self> {
        // SAFETY: 인자 없는 시스템 호출 stub 이다(fork 뒤 근거는 [`HostExit`]).
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err(io::Error::last_os_error());
        }
        let change = libc::kevent {
            ident: parent as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: Self::PARENT as *mut libc::c_void,
        };
        Self::register(kq, &change)?;
        // 등록 전에 부모가 이미 끝났으면(launchd 가 부모가 된다) 알림이 오지 않는다.
        // SAFETY: getppid 는 실패하지 않는다.
        if u32::try_from(unsafe { libc::getppid() }).ok() != Some(parent) {
            return Err(io::Error::from_raw_os_error(libc::ECANCELED));
        }
        Ok(Self { kq })
    }

    fn register(kq: RawFd, change: &libc::kevent) -> io::Result<()> {
        // SAFETY: change 는 유효한 kevent 하나이고 받는 목록은 비었다. 시스템 호출 stub 이다(fork 뒤
        // 근거는 [`HostExit`]).
        let rc = unsafe { libc::kevent(kq, change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `fd` 가 읽을 수 있게 될 때까지 기다린다. 그 전에 부모가 끝나면 실패한다.
    fn wait_readable(&self, fd: RawFd) -> io::Result<()> {
        let change = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: Self::GATE as *mut libc::c_void,
        };
        Self::register(self.kq, &change)?;
        let mut event = change;
        loop {
            // SAFETY: event 는 유효한 kevent 하나다. 바꿀 목록은 비었고 시한 없이 기다린다. 시스템 호출
            // stub 이다(fork 뒤 근거는 [`HostExit`]).
            let n = unsafe {
                libc::kevent(
                    self.kq,
                    std::ptr::null(),
                    0,
                    &mut event,
                    1,
                    std::ptr::null(),
                )
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(e);
            }
            if n == 1 {
                return if event.udata as usize == Self::GATE {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(libc::ECANCELED))
                };
            }
        }
    }

    fn release(self) -> io::Result<()> {
        // SAFETY: 이 자식이 만든 kqueue fd 를 닫는다.
        unsafe { libc::close(self.kq) };
        Ok(())
    }
}

/// 감시자와 호스트 사이의 단방향 통로(읽는 끝, 쓰는 끝). 두 끝 모두 만들 때부터 CLOEXEC 다. 감시자
/// 몫이 아닌 끝이 다른 자식에게 새지 않아야 EOF 가 온다. Linux 는 `pipe2(O_CLOEXEC)` 로 만드는 std
/// 파이프를 쓴다.
#[cfg(target_os = "linux")]
fn channel() -> io::Result<(File, File)> {
    use std::os::fd::OwnedFd;
    let (read, write) = io::pipe()?;
    Ok((
        File::from(OwnedFd::from(read)),
        File::from(OwnedFd::from(write)),
    ))
}

/// macOS 는 `pipe2` 가 없어 std 파이프가 `pipe()` 뒤에 fd 마다 CLOEXEC 를 세운다. 그 사이 다른
/// 스레드가 fork 하면 쓰기 끝이 exec 뒤까지 샌다. 그래서 개인 임시 폴더의 FIFO 를 `open`
/// (std 는 늘 `O_CLOEXEC` 를 함께 넘긴다)으로 양쪽 열고 이름은 바로 지운다. 읽는 끝을 먼저
/// `O_NONBLOCK` 으로 열어야 쓰는 끝 `open` 이 막히지 않는다. 읽는 쪽이 기다리도록 그 뒤
/// `O_NONBLOCK` 을 끈다.
///
/// 폴더 이름은 PID 와 이 프로세스의 일련번호다. 같은 PID 를 쓰던 앞선 호스트가 만들던 도중에 죽어
/// 폴더를 남겼으면 다음 번호로 다시 만든다([`CHANNEL_DIR_ATTEMPTS`] 번까지). 남은 폴더는 남의
/// 것일 수 있어 지우지 않는다.
#[cfg(target_os = "macos")]
fn channel() -> io::Result<(File, File)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;

    let dir = channel_dir()?;
    let fifo = dir.join_local("release");
    let opened = std::ffi::CString::new(fifo.as_os_str().as_bytes())
        .map_err(io::Error::other)
        .and_then(|path| {
            // SAFETY: path 는 NUL 로 끝나는 유효한 C 문자열이다.
            if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let read = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo)?;
            let write = std::fs::OpenOptions::new().write(true).open(&fifo)?;
            blocking(&read)?;
            Ok((read, write))
        });
    if let Err(e) = std::fs::remove_file(&fifo)
        && e.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!("postprocess host watch fifo {}: {e}", fifo.display());
    }
    if let Err(e) = std::fs::remove_dir(&dir) {
        tracing::warn!("postprocess host watch dir {}: {e}", dir.display());
    }
    opened
}

/// 통로 폴더 이름의 일련번호.
#[cfg(target_os = "macos")]
static CHANNEL_DIR_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 이미 있는 이름을 만났을 때 다음 번호로 다시 만드는 횟수(처음 시도 포함).
#[cfg(target_os = "macos")]
const CHANNEL_DIR_ATTEMPTS: u32 = 16;

#[cfg(all(test, target_os = "macos"))]
thread_local! {
    /// 시험용: 이 스레드가 다음에 만드는 통로 폴더의 첫 번호. 한 번 쓰면 비운다.
    static CHANNEL_DIR_FIRST: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(target_os = "macos")]
fn channel_dir_name(n: u64) -> std::path::PathBuf {
    std::env::temp_dir().join_local(format!(
        "tasty-postprocess-watch-{}-{n}",
        std::process::id()
    ))
}

/// 개인 임시 폴더(0700)를 새로 만든다. 이미 있는 이름이면 다음 번호로 다시 만든다.
#[cfg(target_os = "macos")]
fn channel_dir() -> io::Result<std::path::PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::Ordering;

    let mut attempt = 1;
    loop {
        let n = CHANNEL_DIR_NEXT.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        let n = CHANNEL_DIR_FIRST.take().unwrap_or(n);
        let dir = channel_dir_name(n);
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists && attempt < CHANNEL_DIR_ATTEMPTS =>
            {
                tracing::debug!("postprocess host watch dir {} is taken: {e}", dir.display());
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// `file` 의 `O_NONBLOCK` 을 끈다.
#[cfg(target_os = "macos")]
fn blocking(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: fd 는 file 이 쥔 유효한 fd 다. 상태 플래그만 읽는다.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 위와 같다. 상태 플래그에서 O_NONBLOCK 만 끈다.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod macos_channel_tests {
    use super::*;

    /// 같은 PID 의 앞선 호스트가 남긴 폴더가 첫 이름을 차지하고 있어도 새 통로를 만들고, 남은 폴더는
    /// 지우지 않는다.
    #[test]
    fn a_left_behind_watch_folder_does_not_stop_a_new_channel() {
        use std::sync::atomic::Ordering;
        // 이 시험만 쓰는 번호를 받아 그 이름에 폴더를 남기고, 통로가 그 번호부터 만들게 한다. 다른
        // 시험이 같은 번호를 쓰지 않으므로 첫 시도는 반드시 충돌한다.
        let reserved = CHANNEL_DIR_NEXT.fetch_add(1, Ordering::Relaxed);
        let taken = channel_dir_name(reserved);
        let created = std::fs::create_dir(&taken);
        /// 이 시험이 만든 폴더를 끝에서(`channel()`이 panic해도) 지운다. 이름은 제품 함수가 정해 tempfile을 쓸 수 없다.
        struct RemoveTaken<'a>(&'a std::path::Path, bool);
        impl Drop for RemoveTaken<'_> {
            fn drop(&mut self) {
                if self.1
                    && let Err(e) = std::fs::remove_dir(self.0)
                {
                    tracing::warn!("remove test dir {}: {e}", self.0.display());
                }
            }
        }
        let remove_taken = RemoveTaken(&taken, created.is_ok());
        CHANNEL_DIR_FIRST.set(Some(reserved));
        let made = channel();
        let first_used = CHANNEL_DIR_FIRST.take().is_none();
        let left = taken.is_dir();
        drop(remove_taken);
        assert!(
            created.is_ok(),
            "could not take {}: {created:?}",
            taken.display()
        );
        assert!(first_used, "the channel did not start from the taken name");
        assert!(
            made.is_ok(),
            "a taken folder name stopped the channel: {made:?}"
        );
        assert!(left, "the left-behind folder was removed");
    }
}

/// 그룹 하나의 감시자. 버리면 신호 없이 끝내고 회수한다.
pub(super) struct HostWatch {
    child: Child,
    release: Option<File>,
}

impl HostWatch {
    /// `pgid` 그룹에 감시자를 넣는다. 그룹의 리더를 아직 회수하지 않았어야 한다.
    pub(super) fn start(pgid: i32) -> io::Result<Self> {
        Self::start_ignoring(pgid, &ignored())
    }

    /// [`HostWatch::start`] 와 같고 무시할 신호 목록만 받는다. 시험이 모르는 이름으로 trap 실패를 본다.
    pub(super) fn start_ignoring(pgid: i32, ignored: &str) -> io::Result<Self> {
        let mut cmd = Command::new(SHELL);
        cmd.args(["-c", SCRIPT, "tasty-postprocess-watch"])
            .arg(GRACE_SECS.to_string())
            .arg(ignored)
            .env_clear()
            .current_dir("/")
            .stderr(Stdio::null())
            .process_group(pgid);
        let (stdin, release) = channel()?;
        let (mut ready, ready_w) = channel()?;
        cmd.stdin(Stdio::from(stdin)).stdout(Stdio::from(ready_w));
        let child = cmd.spawn()?;
        // 감시자 몫인 두 끝의 호스트 사본을 닫는다. 그래야 감시자가 표지 없이 끝나면 EOF 가 온다.
        drop(cmd);
        let watch = Self {
            child,
            release: Some(release),
        };
        // 표지는 신호 무시를 세운 뒤에 온다. 그 전에 끝났으면 감시자로 쓸 수 없다(버리면 회수한다).
        let mut mark = [0u8; 1];
        match ready.read_exact(&mut mark) {
            Ok(()) if mark == *b"\n" => Ok(watch),
            Ok(()) => Err(io::Error::other(
                "the host exit watch sent an unknown ready mark",
            )),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(io::Error::other(
                "the host exit watch ended before it was ready",
            )),
            Err(e) => Err(e),
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }

    /// 시험용: 해제 줄 없이 쓰기 끝을 닫는다. 감시자에게는 호스트가 끝난 것과 같다.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn abandon(&mut self) {
        self.release.take();
    }
}

impl Drop for HostWatch {
    fn drop(&mut self) {
        // 이미 그룹 신호로 끝났으면 쓰기가 실패할 뿐이다. 줄이 EOF 보다 먼저 읽힌다.
        if let Some(mut pipe) = self.release.take()
            && let Err(e) = pipe.write_all(b"\n")
            && e.kind() != io::ErrorKind::BrokenPipe
        {
            tracing::debug!("postprocess host watch release: {e}");
        }
        if let Err(e) = self.child.wait() {
            tracing::warn!("postprocess host watch reap pid {}: {e}", self.child.id());
        }
    }
}
