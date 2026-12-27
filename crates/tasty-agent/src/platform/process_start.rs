//! 저장한 PID 가 같은 프로세스를 가리키는지의 판정. 시작 시각 조회는 [`tasty_utils::process_start`] 다.

pub use tasty_utils::process_start::{StartLookup, lookup, same_start, start_time};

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
}
