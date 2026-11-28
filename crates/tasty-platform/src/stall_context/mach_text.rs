//! macOS `thread_info`·`getpriority`·`getrusage`가 돌려준 값을 hang 보고서 줄로 바꾸는 순수 함수.
//! OS 호출은 `macos.rs`가 하고, 이 파일은 값만 받아 어느 OS에서든 시험할 수 있다.

use std::path::Path;
use std::time::Duration;

/// `timeval`의 초·마이크로초. 음수는 0으로 본다.
pub(super) fn timeval_duration(sec: i64, usec: i64) -> Duration {
    Duration::from_secs(sec.max(0) as u64) + Duration::from_micros(usec.max(0) as u64)
}

fn run_state_label(state: i32) -> &'static str {
    match state {
        1 => "running",
        2 => "stopped",
        3 => "waiting",
        4 => "uninterruptible",
        5 => "halted",
        _ => "unknown",
    }
}

/// `pth_run_state`와 `pth_flags`로 만든 `Main thread state` 값.
pub(super) fn thread_state(run_state: i32, flags: i32) -> String {
    let mut state = run_state_label(run_state).to_string();
    // TH_FLAGS_SWAPPED = 1, TH_FLAGS_IDLE = 2 (mach/thread_info.h).
    if flags & 1 != 0 {
        state.push_str(", swapped");
    }
    if flags & 2 != 0 {
        state.push_str(", idle");
    }
    state
}

/// 메인 스레드의 현재·기본·최대 우선순위(`pth_curpri`·`pth_priority`·`pth_maxpriority`).
pub(super) struct Priorities {
    pub current: i32,
    pub base: i32,
    pub max: i32,
}

/// `Scheduling` 값. 프로세스 nice와 darwinbg 여부는 읽지 못했으면 그 이유를 적는다.
pub(super) fn scheduling(
    priorities: &Priorities,
    nice: Result<i32, String>,
    background: Result<bool, String>,
) -> String {
    let nice = nice.map_or_else(|e| format!("unavailable ({e})"), |n| n.to_string());
    let background = background.map_or_else(|e| format!("unavailable ({e})"), |b| b.to_string());
    format!(
        "main thread priority {} (base {}, max {}), process nice {nice}, darwinbg {background}",
        priorities.current, priorities.base, priorities.max
    )
}

/// `Stack sample` 값. 표본 자식을 거둘 스레드에 넘겼으면 파일과 로드 주소를 적고, 못 넘겼으면
/// 그 이유로 unavailable 이 된다(자식은 호출자가 이미 끝내고 거뒀다).
pub(super) fn stack_sample_line(
    out: &Path,
    reaper: Result<(), String>,
    load_address: impl FnOnce() -> String,
) -> Result<String, String> {
    reaper.map(|()| format!("{} (2 s, started; {})", out.display(), load_address()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_idle_thread_names_its_state_and_flags() {
        assert_eq!(thread_state(3, 2), "waiting, idle");
        assert_eq!(thread_state(1, 0), "running");
        assert_eq!(thread_state(4, 3), "uninterruptible, swapped, idle");
        assert_eq!(thread_state(9, 0), "unknown");
    }

    #[test]
    fn scheduling_lists_priorities_nice_and_darwinbg() {
        let priorities = Priorities {
            current: 4,
            base: 46,
            max: 63,
        };
        assert_eq!(
            scheduling(&priorities, Ok(0), Ok(false)),
            "main thread priority 4 (base 46, max 63), process nice 0, darwinbg false"
        );
        assert_eq!(
            scheduling(&priorities, Err("getpriority: errno 3".into()), Ok(true)),
            "main thread priority 4 (base 46, max 63), process nice unavailable (getpriority: errno 3), darwinbg true"
        );
    }

    #[test]
    fn a_sample_without_its_reaper_is_unavailable_with_the_reason() {
        let out = Path::new("/tmp/hang-1.sample.txt");
        let load = || "load address 0x1000, slide 0x0".to_string();
        assert_eq!(
            stack_sample_line(out, Ok(()), load),
            Ok("/tmp/hang-1.sample.txt (2 s, started; load address 0x1000, slide 0x0)".to_string())
        );
        assert_eq!(
            stack_sample_line(out, Err("sample reaper did not start: busy".into()), load),
            Err("sample reaper did not start: busy".to_string())
        );
    }

    #[test]
    fn a_negative_timeval_part_counts_as_zero() {
        assert_eq!(timeval_duration(2, 500_000), Duration::from_millis(2500));
        assert_eq!(timeval_duration(-1, 300), Duration::from_micros(300));
        assert_eq!(timeval_duration(1, -5), Duration::from_secs(1));
    }
}
