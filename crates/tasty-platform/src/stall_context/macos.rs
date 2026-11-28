//! macOS 수집: 프로세스 값은 getrusage·getloadavg·getpriority, 메인 스레드 값은 thread_info.
//! 스택 표본은 /usr/bin/sample 로 남긴다. 배포본도 함수 이름 표가 남아 표본에 함수 이름이 나온다.
//! 보고서에는 실행 파일의 로드 주소를 함께 적어, 이름 표에 없어 주소로만 나오는 프레임을 같은 빌드와 대조한다.

use super::mach_text::{self, Priorities};
use super::{Counters, CpuTimes, ThreadState};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

pub(super) const STACK_SAMPLE_SUPPORTED: bool = true;

static MAIN_THREAD_PORT: OnceLock<libc::mach_port_t> = OnceLock::new();

pub(super) fn remember_main_thread() {
    // SAFETY: pthread_self 는 호출 스레드의 핸들을 돌려줄 뿐 상태를 바꾸지 않는다.
    let thread = unsafe { libc::pthread_self() };
    // SAFETY: thread 는 살아 있는 호출 스레드의 핸들이다. 포트 이름은 프로세스 수명 동안 유효하다.
    let port = unsafe { libc::pthread_mach_thread_np(thread) };
    MAIN_THREAD_PORT.get_or_init(|| port);
}

fn main_thread_info() -> Result<libc::thread_extended_info, String> {
    let port = *MAIN_THREAD_PORT.get().ok_or("main thread not recorded")?;
    let mut info = std::mem::MaybeUninit::<libc::thread_extended_info>::zeroed();
    let mut count = libc::THREAD_EXTENDED_INFO_COUNT;
    // SAFETY: info 는 thread_extended_info 크기의 쓰기 가능한 메모리이고 count 가 그 크기(정수 단위)다.
    let kr = unsafe {
        libc::thread_info(
            port,
            libc::THREAD_EXTENDED_INFO as libc::thread_flavor_t,
            info.as_mut_ptr().cast(),
            &mut count,
        )
    };
    if kr != libc::KERN_SUCCESS {
        return Err(format!("thread_info: kern_return {kr}"));
    }
    // SAFETY: 0 으로 채운 구조체도 유효한 값이고 thread_info 가 성공해 값을 채웠다.
    Ok(unsafe { info.assume_init() })
}

fn rusage() -> Result<libc::rusage, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: usage 는 rusage 크기의 쓰기 가능한 메모리이고 getrusage 는 그 안에만 쓴다.
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if rc != 0 {
        return Err(format!("getrusage: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: 0 으로 채운 rusage 도 유효한 값이고 getrusage 가 성공해 값을 채웠다.
    Ok(unsafe { usage.assume_init() })
}

fn timeval(tv: libc::timeval) -> Duration {
    mach_text::timeval_duration(tv.tv_sec, i64::from(tv.tv_usec))
}

pub(super) fn cpu_times() -> Result<CpuTimes, String> {
    let usage = rusage()?;
    Ok(CpuTimes {
        user: timeval(usage.ru_utime),
        system: timeval(usage.ru_stime),
        main_thread: main_thread_info()
            .map(|i| Duration::from_nanos(i.pth_user_time + i.pth_system_time)),
    })
}

pub(super) fn load_average() -> Result<[f64; 3], String> {
    let mut values = [0.0f64; 3];
    // SAFETY: values 는 f64 세 개를 담을 수 있고 getloadavg 는 최대 nelem 개만 쓴다.
    let n = unsafe { libc::getloadavg(values.as_mut_ptr(), 3) };
    if n != 3 {
        return Err(format!("getloadavg returned {n}"));
    }
    Ok(values)
}

pub(super) fn counters() -> Result<Counters, String> {
    let usage = rusage()?;
    Ok(Counters {
        involuntary_context_switches: usage.ru_nivcsw.max(0) as u64,
        major_page_faults: usage.ru_majflt.max(0) as u64,
    })
}

pub(super) fn main_thread_state() -> Result<ThreadState, String> {
    let info = main_thread_info()?;
    Ok(ThreadState {
        state: mach_text::thread_state(info.pth_run_state, info.pth_flags),
        wait_channel: None,
    })
}

fn process_priority(which: libc::c_int) -> Result<libc::c_int, String> {
    // getpriority 는 정상 값으로도 -1 을 돌려주므로 errno 를 지우고 확인한다.
    // SAFETY: __error 는 호출 스레드의 errno 주소를 돌려준다.
    let errno = unsafe { libc::__error() };
    // SAFETY: errno 는 호출 스레드의 유효한 errno 주소다.
    unsafe { *errno = 0 };
    // SAFETY: getpriority 는 인자만 읽는다. who = 0 은 호출 프로세스다.
    let value = unsafe { libc::getpriority(which, 0) };
    // SAFETY: errno 는 호출 스레드의 유효한 errno 주소다.
    let error = unsafe { *errno };
    if value == -1 && error != 0 {
        return Err(format!("getpriority: errno {error}"));
    }
    Ok(value)
}

pub(super) fn scheduling() -> Result<String, String> {
    let info = main_thread_info()?;
    let priorities = Priorities {
        current: info.pth_curpri,
        base: info.pth_priority,
        max: info.pth_maxpriority,
    };
    let background =
        process_priority(libc::PRIO_DARWIN_PROCESS).map(|v| v & libc::PRIO_DARWIN_BG != 0);
    Ok(mach_text::scheduling(
        &priorities,
        process_priority(libc::PRIO_PROCESS),
        background,
    ))
}

/// 주 실행 파일의 로드 주소와 slide. `sample` 출력의 "Load Address" 와 같은 값이다.
#[allow(deprecated)] // reason: libc 가 dyld 함수를 mach2 로 옮기라고 표시했지만 같은 심볼이고 이 값만 필요하다.
fn image_load_address() -> String {
    // SAFETY: 이미지 0 은 주 실행 파일이며 프로세스 수명 동안 유효하다. 주소만 읽는다.
    let header = unsafe { libc::_dyld_get_image_header(0) };
    // SAFETY: 이미지 0 은 항상 있다. slide 값만 읽는다.
    let slide = unsafe { libc::_dyld_get_image_vmaddr_slide(0) };
    format!("load address {header:p}, slide {slide:#x}")
}

pub(super) fn start_stack_sample(out: &Path) -> Result<String, String> {
    let child = std::process::Command::new("/usr/bin/sample")
        .arg(std::process::id().to_string())
        .arg("2")
        .arg("-file")
        .arg(out)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn /usr/bin/sample: {e}"))?;
    // 기다리지 않는다. 끝난 자식을 거둘 스레드에 채널로 넘긴다. 스레드를 못 띄우면 자식이 아직
    // 이쪽에 있으므로 그 자리에서 끝내고 거둔다.
    let (handoff, receive) = std::sync::mpsc::channel::<std::process::Child>();
    let reaper = std::thread::Builder::new()
        .name("tasty-stall-sample".into())
        .spawn(move || {
            let Ok(mut child) = receive.recv() else {
                return;
            };
            match child.wait() {
                Ok(status) if !status.success() => {
                    tracing::warn!(target: "tasty::stall", %status, "hang stack sample exited with failure");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(target: "tasty::stall", %error, "hang stack sample wait failed")
                }
            }
        });
    let handed = match reaper {
        Ok(_) => handoff.send(child).map_err(|unsent| {
            (
                unsent.0,
                "sample reaper ended before taking the sample".to_string(),
            )
        }),
        Err(error) => Err((child, format!("sample reaper did not start: {error}"))),
    };
    let reaper = handed.map_err(|(mut child, reason)| {
        if let Err(error) = child.kill() {
            tracing::warn!(target: "tasty::stall", %error, "hang stack sample kill failed");
        }
        if let Err(error) = child.wait() {
            tracing::warn!(target: "tasty::stall", %error, "hang stack sample wait failed");
        }
        reason
    });
    mach_text::stack_sample_line(out, reaper, image_load_address)
}
