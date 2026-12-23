//! 취소된 task 가, 러너가 그 취소를 보기 전에 재시도된 경우.

use serde_json::json;

use super::*;
use crate::task::placed;
use crate::task::runs::{echo, run_of};

/// 자원을 놓으라는 요청을 적고 시작은 미룬다.
#[derive(Default)]
struct Recording {
    released: Vec<TaskId>,
    dispatched: Vec<TaskId>,
}

impl TaskExecutor for Recording {
    fn dispatch(&mut self, task: &Task) -> DispatchOutcome {
        self.dispatched.push(task.id.clone());
        DispatchOutcome::Deferred
    }
    fn poll(&mut self, _h: &DispatchHandle) -> PollOutcome {
        PollOutcome::Active
    }
    fn release_permit(&mut self, task_id: &TaskId) {
        self.released.push(task_id.clone());
    }
}

fn task(state: TaskState) -> Task {
    Task {
        state,
        ..run_of("t", echo(), serde_json::Value::Null)
    }
}

fn placed_handle() -> DispatchHandle {
    DispatchHandle::PolledDispatch {
        workspace_id: 1,
        poll_method: placed::RUN_METHOD.into(),
        poll_params: json!({}),
        state_field: "state".into(),
        terminal_states: vec![],
        failure_states: vec![],
        interval_ms: 250,
        deadline_ms: None,
    }
}

/// 옛 회차를 놓아야 실행기가 그 회차를 정리하고 재시도한 회차를 시작할 수 있다. handle 의 종류와 관계없다.
#[test]
fn a_task_retried_before_its_cancel_was_seen_lets_the_earlier_attempt_go() {
    let handles = [
        placed_handle(),
        DispatchHandle::ShellProcess { pid: 1 },
        DispatchHandle::PostprocessPending {
            run: 1,
            not_before_ms: 0,
        },
    ];
    for handle in handles {
        let mut runner = RunnerLoop::new(Recording::default());
        runner.running.insert("t".into(), handle.clone());
        for _ in 0..2 {
            let tasks = [task(TaskState::Ready)];
            runner.tick(1, 10, &tasks, |_, _, _, _| Ok(()), |_, _, _, _| Ok(()));
        }
        assert_eq!(runner.executor.released, ["t"], "{handle:?}");
        assert!(runner.running.is_empty(), "{handle:?}");
        assert_eq!(runner.executor.dispatched.len(), 2, "{handle:?}");
    }
}
