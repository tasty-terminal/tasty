//! 시험이 두 스레드의 순서를 정하는 자리. 시험 빌드에만 있다. 시험이 어떤 노드의 한 자리를 잡아 두면 그
//! 자리에 닿은 스레드가 시험이 놓아 줄 때까지 기다린다.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::NetworkNodes;
use crate::service::lock;

#[derive(Default)]
pub(crate) struct Gate {
    /// `(스레드가 닿았다, 시험이 놓았다)`.
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

static HELD: Mutex<BTreeMap<(PathBuf, &'static str), Arc<Gate>>> = Mutex::new(BTreeMap::new());

const LIMIT: Duration = Duration::from_secs(30);

/// 그 노드의 `point`를 잡아 둔다. 다음에 그 자리에 닿는 스레드 하나가 기다린다.
pub(crate) fn hold(service: &NetworkNodes, point: &'static str) -> Arc<Gate> {
    let gate = Arc::new(Gate::default());
    let dir = service.dir().expect("dir");
    lock(&HELD).insert((dir, point), Arc::clone(&gate));
    gate
}

/// 제품 코드가 `point`에 닿았다. 시험이 잡아 둔 자리면 놓아 줄 때까지 기다린다.
pub(crate) fn reach(service: &NetworkNodes, point: &'static str) {
    let Ok(dir) = service.dir() else {
        return;
    };
    let Some(gate) = lock(&HELD).remove(&(dir, point)) else {
        return;
    };
    let mut state = lock(&gate.state);
    state.0 = true;
    gate.changed.notify_all();
    while !state.1 {
        let (next, waited) = gate
            .changed
            .wait_timeout(state, LIMIT)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state = next;
        assert!(
            !waited.timed_out() || state.1,
            "the test did not let {point} go"
        );
    }
}

impl Gate {
    /// 스레드가 이 자리에 닿을 때까지 기다린다.
    pub(crate) fn wait_reached(&self) {
        let mut state = lock(&self.state);
        while !state.0 {
            let (next, waited) = self
                .changed
                .wait_timeout(state, LIMIT)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = next;
            assert!(
                !waited.timed_out() || state.0,
                "no thread reached the point"
            );
        }
    }

    /// 기다리는 스레드를 놓아 준다.
    pub(crate) fn release(&self) {
        lock(&self.state).1 = true;
        self.changed.notify_all();
    }
}
