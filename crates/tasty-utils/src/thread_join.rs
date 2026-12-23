//! Joins a worker during shutdown without waiting past a limit.
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(2);

/// How long an owner that is dropped at exit waits for its worker.
pub const EXIT_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinEnd {
    Joined,
    Panicked,
    /// The thread still runs. Its handle is dropped, and the process exit ends the thread.
    TimedOut,
}

/// Waits for `thread` until `deadline`. A worker can be inside a read that never returns.
pub fn join_until(thread: JoinHandle<()>, deadline: Instant) -> JoinEnd {
    while !thread.is_finished() {
        if Instant::now() >= deadline {
            return JoinEnd::TimedOut;
        }
        crate::time::sleep(POLL);
    }
    match thread.join() {
        Ok(()) => JoinEnd::Joined,
        Err(_) => JoinEnd::Panicked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_never_ends_is_left_and_the_others_are_joined() {
        let soon = || Instant::now() + Duration::from_secs(10);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let stuck = std::thread::spawn(move || {
            held.recv().ok();
        });
        assert_eq!(join_until(stuck, Instant::now()), JoinEnd::TimedOut);
        drop(release);
        assert_eq!(
            join_until(std::thread::spawn(|| {}), soon()),
            JoinEnd::Joined
        );
        let panics = std::thread::spawn(|| panic!("expected"));
        assert_eq!(join_until(panics, soon()), JoinEnd::Panicked);
    }
}
