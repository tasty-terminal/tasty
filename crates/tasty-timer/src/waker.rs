//! 다음 타이머 시각을 기다렸다가 호스트를 깨우는 전용 스레드.
//! 시각이 없으면 등록·종료 알림을 기다리고, 갱신되면 Condvar로 대기를 다시 계산한다.
//! 창이 없는 상태에서도 이벤트 루프의 WaitUntil에만 의존하지 않도록 분리한다.
//! 실제 실행 시각은 스레드 스케줄링의 영향을 받는다. 통합 방법은 docs/dev-guide/timer-hub.md 참조.

use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

#[derive(Debug)]
struct State {
    /// 다음에 호스트를 깨울 시각. `None` = 깨울 이유 없음(무기한 park).
    deadline: Option<Instant>,
    stopped: bool,
}

#[derive(Debug)]
struct TimerWaker {
    state: Mutex<State>,
    cv: Condvar,
    // All acquisitions of this state share one report, including Condvar reacquisition.
    poison_reported: AtomicBool,
}

impl TimerWaker {
    fn set_deadline(&self, at: Option<Instant>) {
        let mut st = self.lock();
        if st.deadline == at {
            return;
        }
        st.deadline = at;
        drop(st);
        self.cv.notify_all();
    }

    fn stop(&self) {
        let mut st = self.lock();
        st.stopped = true;
        drop(st);
        self.cv.notify_all();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A holder panicked. Only deadline/stopped assignments happen under this lock;
        // the fire callback runs outside it. Keep the state and report the first recovery.
        tasty_utils::poison::recover_mutex(
            self.state.lock(),
            "timer waker state",
            &self.poison_reported,
        )
    }
}

/// waker 스레드 핸들. drop 되면 스레드에 정지를 알린다(join 하지 않는다 — 종료
/// 경로에서 최대 한 번의 `Condvar` 깨우기만 남는다).
#[derive(Debug)]
pub struct TimerWakerHandle {
    waker: Arc<TimerWaker>,
}

impl TimerWakerHandle {
    /// 다음에 호스트를 깨울 시각을 갱신한다. 매 프레임 말미에
    /// `hub.next_deadline()` 을 그대로 넘기면 된다(같은 값이면 no-op).
    pub fn set_deadline(&self, at: Option<Instant>) {
        self.waker.set_deadline(at);
    }
}

impl Drop for TimerWakerHandle {
    fn drop(&mut self) {
        self.waker.stop();
    }
}

/// 데드라인 waker 스레드를 띄운다.
///
/// `fire` 는 데드라인에 도달할 때마다 waker 스레드에서 호출된다 — 호스트 이벤트
/// 루프를 깨우기만 하는 얇은 클로저여야 한다(실제 타이머 실행은 메인 스레드의
/// `drain_due`). `false` 를 반환하면(= 수신 측이 사라졌다) 스레드가 종료한다.
pub fn spawn_timer_waker(mut fire: impl FnMut() -> bool + Send + 'static) -> TimerWakerHandle {
    let waker = Arc::new(TimerWaker {
        state: Mutex::new(State {
            deadline: None,
            stopped: false,
        }),
        cv: Condvar::new(),
        poison_reported: AtomicBool::new(false),
    });
    let thread_waker = Arc::clone(&waker);
    let spawned = std::thread::Builder::new()
        .name("tasty-timer-waker".to_string())
        .spawn(move || {
            while wait_for_deadline(&thread_waker) {
                if !fire() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        // 스레드 생성 실패를 기록한다. 주기 작업은 호스트가 다른 이유로 깨어날 때 처리할 수 있다.
        tracing::error!("timer waker thread spawn failed: {e}");
    }
    TimerWakerHandle { waker }
}

/// 다음 데드라인까지 park 한다. `true` = 데드라인 도달(발화해야 함),
/// `false` = 정지 요청.
fn wait_for_deadline(waker: &TimerWaker) -> bool {
    wait_for_deadline_with_state(waker, waker.lock())
}

fn wait_for_deadline_with_state(
    waker: &TimerWaker,
    mut st: std::sync::MutexGuard<'_, State>,
) -> bool {
    loop {
        if st.stopped {
            return false;
        }
        match st.deadline {
            // 깨울 이유가 없다 — 등록이 생길 때까지 무기한 park(idle wakeup 0).
            None => {
                st = waker.cv.wait(st).unwrap_or_else(|poisoned| {
                    tasty_utils::poison::recover_poisoned(
                        poisoned,
                        "timer waker state",
                        &waker.poison_reported,
                    )
                });
            }
            Some(at) => {
                let now = Instant::now();
                if at <= now {
                    // 발화. 다음 데드라인은 메인 루프가 프레임 말미에 다시 알려준다 —
                    // 여기서 비워두지 않으면 같은 데드라인으로 즉시 재발화해 spin 한다.
                    st.deadline = None;
                    return true;
                }
                let (next, _) = waker
                    .cv
                    .wait_timeout(st, at - now)
                    .unwrap_or_else(|poisoned| {
                        tasty_utils::poison::recover_poisoned(
                            poisoned,
                            "timer waker state",
                            &waker.poison_reported,
                        )
                    });
                st = next;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// 데드라인이 설정되면 그 시각에 fire 가 호출된다.
    #[test]
    fn fires_at_the_deadline() {
        let (tx, rx) = mpsc::channel();
        let handle = spawn_timer_waker(move || tx.send(()).is_ok());
        handle.set_deadline(Some(Instant::now() + Duration::from_millis(20)));
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "데드라인이 지났는데 waker 가 깨우지 않았다"
        );
    }

    /// 데드라인이 없으면 park 한 채 아무것도 발화하지 않는다(idle wakeup 0).
    #[test]
    fn idle_hub_never_fires() {
        let (tx, rx) = mpsc::channel();
        let _handle = spawn_timer_waker(move || tx.send(()).is_ok());
        assert!(
            rx.recv_timeout(Duration::from_millis(120)).is_err(),
            "등록된 타이머가 없는데 waker 가 깨웠다"
        );
    }

    /// 더 이른 데드라인으로 갱신하면 기존 park 를 중단하고 앞당겨 깨운다.
    #[test]
    fn earlier_deadline_preempts_the_current_wait() {
        let (tx, rx) = mpsc::channel();
        let handle = spawn_timer_waker(move || tx.send(()).is_ok());
        handle.set_deadline(Some(Instant::now() + Duration::from_secs(30)));
        handle.set_deadline(Some(Instant::now() + Duration::from_millis(20)));
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "앞당긴 데드라인이 반영되지 않았다"
        );
    }

    /// fire 가 false 를 반환하면(수신 측 소멸) 스레드가 종료한다.
    #[test]
    fn stops_when_fire_reports_a_dead_receiver() {
        let (tx, rx) = mpsc::channel();
        let handle = spawn_timer_waker(move || tx.send(()).is_ok());
        handle.set_deadline(Some(Instant::now() + Duration::from_millis(10)));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        drop(rx);
        // 수신 측이 사라진 뒤의 데드라인은 한 번 발화하고 스레드를 끝낸다.
        handle.set_deadline(Some(Instant::now() + Duration::from_millis(10)));
    }
}

#[cfg(test)]
#[path = "tests/waker_poison_tests.rs"]
mod poison_tests;
