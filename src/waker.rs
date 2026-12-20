//! PTY 출력 등 비동기 이벤트에서 사용하는 waker 타입을 재수출한다.

pub use tasty_terminal::waker_factory::SharedWakerFactory;
pub use tasty_terminal::waker_factory::WakerFactory;

use std::sync::atomic::AtomicBool;
use std::sync::{MutexGuard, PoisonError};

/// Coalesce PTY notices independently of the event loop that owns their drain.
pub(crate) struct TerminalWakes<F> {
    notify: F,
    default_gate: std::sync::Arc<AtomicBool>,
    targeted_gates: std::sync::Mutex<std::collections::HashMap<u32, std::sync::Arc<AtomicBool>>>,
    poison_reported: AtomicBool,
}

impl<F: Fn(Option<u32>) + Clone + Send + Sync + 'static> TerminalWakes<F> {
    pub(crate) fn new(notify: F) -> Self {
        Self {
            notify,
            default_gate: Default::default(),
            targeted_gates: Default::default(),
            poison_reported: AtomicBool::new(false),
        }
    }

    fn targeted(
        &self,
    ) -> MutexGuard<'_, std::collections::HashMap<u32, std::sync::Arc<AtomicBool>>> {
        recover_gate_lock(
            self.targeted_gates.lock(),
            "terminal wake gates",
            &self.poison_reported,
        )
    }

    fn waker(
        &self,
        surface: Option<u32>,
        gate: std::sync::Arc<AtomicBool>,
    ) -> tasty_terminal::Waker {
        let notify = self.notify.clone();
        std::sync::Arc::new(move || {
            if !gate.swap(true, std::sync::atomic::Ordering::AcqRel) {
                notify(surface);
            }
        })
    }
}

impl<F: Fn(Option<u32>) + Clone + Send + Sync + 'static> WakerFactory for TerminalWakes<F> {
    fn make_targeted_waker(&self, surface: u32) -> tasty_terminal::Waker {
        let gate = self.targeted().entry(surface).or_default().clone();
        self.waker(Some(surface), gate)
    }
    fn make_default_waker(&self) -> tasty_terminal::Waker {
        self.waker(None, self.default_gate.clone())
    }
    fn note_drained(&self, surface: Option<u32>) {
        use std::sync::atomic::Ordering::Release;
        match surface {
            Some(id) => {
                if let Some(gate) = self.targeted().get(&id) {
                    gate.store(false, Release);
                }
            }
            None => {
                self.default_gate.store(false, Release);
                for gate in self.targeted().values() {
                    gate.store(false, Release);
                }
            }
        }
    }
    fn note_default_drained(&self) {
        self.default_gate
            .store(false, std::sync::atomic::Ordering::Release);
    }
    fn forget_surface(&self, surface: u32) {
        self.targeted().remove(&surface);
    }
}

/// poison된 게이트 맵을 복구하고 처음 한 번만 보고한다.
/// 맵 조회·삽입·삭제 실패가 호출 스레드의 추가 패닉으로 이어지지 않게 한다.
/// [락 poison 처리](../docs/dev-guide/error-handling.md)를 따른다.
pub(crate) fn recover_gate_lock<'a, T>(
    acquired: Result<MutexGuard<'a, T>, PoisonError<MutexGuard<'a, T>>>,
    what: &'static str,
    reported: &AtomicBool,
) -> MutexGuard<'a, T> {
    crate::poison::recover_mutex(acquired, what, reported)
}

#[cfg(test)]
// 시험에서는 의도적으로 무시한 join 결과를 별도 단언으로 검사한다.
#[allow(clippy::let_underscore_must_use)]
mod poison_tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_poisoned_gate_map_is_recovered_with_its_contents_intact() {
        let gates: Arc<Mutex<HashMap<u32, u8>>> = Arc::new(Mutex::new(HashMap::new()));
        gates.lock().expect("fresh mutex").insert(7, 42);

        let held = Arc::clone(&gates);
        let joined = std::thread::spawn(move || {
            let _guard = held.lock().expect("fresh mutex");
            panic!("holder thread dies while holding the gate map");
        })
        .join();
        assert!(joined.is_err(), "그 스레드는 패닉했어야 한다");
        assert!(gates.lock().is_err(), "락이 poison 됐어야 한다");

        let reported = AtomicBool::new(false);
        let guard = recover_gate_lock(gates.lock(), "test gates", &reported);
        assert_eq!(guard.get(&7), Some(&42), "맵 내용은 살아 있어야 한다");
        assert!(reported.load(Ordering::Relaxed), "첫 회는 보고돼야 한다");
    }

    #[test]
    fn repeated_recovery_reports_only_once() {
        let gates: Arc<Mutex<u8>> = Arc::new(Mutex::new(1));
        let held = Arc::clone(&gates);
        // panic으로 poison만 만들고 join 결과는 무시한다.
        let _ = std::thread::spawn(move || {
            let _guard = held.lock().expect("fresh mutex");
            panic!("poison it");
        })
        .join();

        let reported = AtomicBool::new(false);
        drop(recover_gate_lock(gates.lock(), "test gates", &reported));
        assert!(reported.load(Ordering::Relaxed));
        let before = reported.swap(true, Ordering::Relaxed);
        assert!(before, "두 번째 호출은 보고 분기를 건너뛴다");
    }
    #[test]
    fn a_poisoned_gate_map_does_not_take_the_factory_down() {
        let factory = Arc::new(TerminalWakes::new(|_| {}));
        let _first = factory.make_targeted_waker(11);
        let held = Arc::clone(&factory);
        let joined = std::thread::spawn(move || {
            let _guard = held.targeted_gates.lock().expect("fresh mutex");
            panic!("a thread dies while holding the gate map");
        })
        .join();
        assert!(joined.is_err(), "그 스레드는 패닉했어야 한다");
        assert!(factory.targeted_gates.lock().is_err(), "poison 됐어야 한다");

        let _second = factory.make_targeted_waker(12);
        factory.note_drained(Some(11));
        factory.forget_surface(11);

        let gates = factory
            .targeted_gates
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        assert!(
            gates.contains_key(&12),
            "poison 이후에도 게이트 등록이 된다"
        );
        assert!(
            !gates.contains_key(&11),
            "poison 이후에도 게이트 정리가 된다"
        );
    }
}
