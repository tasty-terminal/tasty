//! 네트워크의 새 작업을 이 머신이 접수하는 문.
//!
//! 임시 거부가 켜져 있으면 닫혀 있다. 문을 지나는 것과 닫는 것을 잠금 하나로 정하므로, 닫은 뒤에 지나는 것은 없다.
//! 닫기 전에 지난 것은 접수가 정해질 때까지 [`Accepting`]을 쥐고, 닫은 쪽은 [`Intake::settle`]로 그것을 기다린다.
//! 접수를 오래 정하는 쪽은 [`Accepting::declined_within`]으로 닫힌 것을 바로 알고, 시작하지 않은 것을 거둔다.
//! 상태는 메모리에만 있고 처음에는 언제나 열려 있다.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// 임시 거부로 받지 않은 까닭. 가능 여부의 답과 제출의 답이 함께 쓴다.
pub const DECLINES_NEW: &str = "this machine takes no new network work for now (decline-new is on)";

#[derive(Default)]
struct State {
    declines: bool,
    /// 문을 지났고 접수가 아직 정해지지 않은 제출의 수.
    accepting: usize,
}

#[derive(Default)]
pub struct Intake {
    state: Mutex<State>,
    changed: Condvar,
}

/// 새 작업 하나의 접수를 정하는 중이라는 표지. 버려지면 정한 것이다.
pub struct Accepting(Arc<Intake>);

impl Drop for Accepting {
    fn drop(&mut self) {
        self.0.lock().accepting -= 1;
        self.0.changed.notify_all();
    }
}

impl Accepting {
    /// 임시 거부가 켜져 있는가. 꺼져 있으면 켜질 때까지 `up_to`만큼 기다린다.
    pub fn declined_within(&self, up_to: Duration) -> bool {
        let waited = self
            .0
            .changed
            .wait_timeout_while(self.0.lock(), up_to, |state| !state.declines);
        waited.unwrap_or_else(PoisonError::into_inner).0.declines
    }
}

impl Intake {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 새 작업 하나를 접수하기 시작한다. 임시 거부가 켜져 있으면 없다.
    pub fn accept(self: &Arc<Self>) -> Option<Accepting> {
        let mut state = self.lock();
        if state.declines {
            return None;
        }
        state.accepting += 1;
        Some(Accepting(Arc::clone(self)))
    }

    /// 임시 거부를 켜거나 끈다. 기다리지 않는다.
    pub fn decline(&self, on: bool) {
        self.lock().declines = on;
        self.changed.notify_all();
    }

    pub fn declines(&self) -> bool {
        self.lock().declines
    }

    /// 임시 거부를 켜기 전에 접수하기 시작한 것이 모두 정해질 때까지 기다린다. 그 사이에 꺼지면 바로 돌아온다.
    /// 반환: 기다림이 끝난 그 순간에 켜져 있는가. 참이면 그때 접수 중이던 것이 없다.
    pub fn settle(&self) -> bool {
        let mut state = self.lock();
        while state.declines && state.accepting > 0 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.declines
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn it_starts_open_and_takes_nothing_while_it_declines() {
        let intake = Arc::new(Intake::default());
        assert!(!intake.declines());
        assert!(intake.accept().is_some());
        intake.decline(true);
        assert!(intake.declines());
        assert!(intake.accept().is_none());
        intake.settle();
        intake.decline(false);
        assert!(intake.accept().is_some());
    }

    #[test]
    fn settling_waits_for_what_was_being_accepted_or_for_the_end_of_declining() {
        for turned_off in [false, true] {
            let intake = Arc::new(Intake::default());
            let accepting = intake.accept().expect("open");
            intake.decline(true);
            let done = Arc::new(AtomicBool::new(false));
            let waiting = std::thread::spawn({
                let (intake, done) = (Arc::clone(&intake), Arc::clone(&done));
                move || {
                    intake.settle();
                    done.store(true, Ordering::SeqCst);
                }
            });
            assert!(!done.load(Ordering::SeqCst));
            if turned_off {
                intake.decline(false);
                waiting.join().expect("settled");
                drop(accepting);
            } else {
                drop(accepting);
                waiting.join().expect("settled");
            }
            assert!(done.load(Ordering::SeqCst));
        }
    }

    /// 접수를 정하는 쪽은 켜는 즉시 깨어난다.
    #[test]
    fn what_is_being_accepted_learns_of_the_decline_at_once() {
        let intake = Arc::new(Intake::default());
        let accepting = intake.accept().expect("open");
        assert!(!accepting.declined_within(Duration::ZERO));
        let waiting =
            std::thread::spawn(move || accepting.declined_within(Duration::from_secs(600)));
        intake.decline(true);
        assert!(waiting.join().expect("woken"));
        assert!(intake.settle());
    }

    /// 기다리는 사이에 껐다가 다시 켜도, 접수 중인 것이 남아 있으면 켜졌다고 답하지 않는다.
    #[test]
    fn it_is_not_settled_as_declining_while_something_is_being_accepted() {
        let intake = Arc::new(Intake::default());
        let accepting = intake.accept().expect("open");
        let done = AtomicBool::new(false);
        let settled_on = std::thread::scope(|scope| {
            let waiting: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let mut settled_on = 0;
                        while !done.load(Ordering::SeqCst) {
                            settled_on += usize::from(intake.settle());
                        }
                        settled_on
                    })
                })
                .collect();
            for _ in 0..50_000 {
                intake.decline(true);
                intake.decline(false);
            }
            done.store(true, Ordering::SeqCst);
            let each = waiting.into_iter().map(|one| one.join().expect("settled"));
            each.sum::<usize>()
        });
        assert_eq!(settled_on, 0);
        drop(accepting);
        intake.decline(true);
        assert!(intake.settle());
    }

    /// 접수와 켜기가 겹쳐도, 켜기를 기다린 뒤에 접수되는 것은 없다.
    #[test]
    fn nothing_is_accepted_after_a_settled_decline() {
        for _ in 0..200 {
            let intake = Arc::new(Intake::default());
            let accepted = AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        while let Some(accepting) = intake.accept() {
                            accepted.fetch_add(1, Ordering::SeqCst);
                            drop(accepting);
                        }
                    });
                }
                intake.decline(true);
                intake.settle();
                let before = accepted.load(Ordering::SeqCst);
                std::thread::yield_now();
                assert_eq!(accepted.load(Ordering::SeqCst), before);
            });
        }
    }
}
