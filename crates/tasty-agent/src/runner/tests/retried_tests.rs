//! 취소된 task 가, 러너가 그 취소를 보기 전에 재시도된 경우.

use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::task::workflow::placed;
use crate::task::{OnFailure, TaskCommand};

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
        id: "t".into(),
        workspace_id: 1,
        name: "t".into(),
        command: TaskCommand::Run {
            command: vec!["true".into()],
            workspace_id: 1,
            cwd: None as Option<PathBuf>,
        },
        depends_on: vec![],
        state,
        created_at: 0,
        started_at: None,
        finished_at: None,
        result: None,
        on_failure: OnFailure::default(),
        metadata: serde_json::Value::Null,
        reserved_for_fallback: false,
        created_by_surface: None,
        contract: None,
        typed_result: None,
        graph_id: None,
        input_snapshot: None,
        accepted: None,
        report_token: None,
        attempt: None,
        route: None,
        skip: None,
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
        for (state, dispatched) in [(TaskState::Ready, 1), (TaskState::Waiting, 0)] {
            let mut runner = RunnerLoop::new(Recording::default());
            runner.running.insert("t".into(), handle.clone());
            for _ in 0..2 {
                let tasks = [task(state.clone())];
                runner.tick(1, 10, &tasks, |_, _, _, _| Ok(()), |_, _, _, _| Ok(()));
            }
            assert_eq!(runner.executor.released, ["t"], "{state:?} {handle:?}");
            assert!(runner.running.is_empty(), "{state:?} {handle:?}");
            assert_eq!(
                runner.executor.dispatched.len(),
                dispatched * 2,
                "{state:?} {handle:?}"
            );
        }
    }
}
