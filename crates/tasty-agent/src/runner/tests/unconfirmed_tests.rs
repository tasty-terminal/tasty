//! 맡은 머신에서 확인하지 못한 회차를 다음 회차로 넘기는 tick.

use std::cell::RefCell;

use super::*;
use crate::task::UnconfirmedCause;
use crate::task::runs::{echo, run_of};

/// 늘 확인하지 못했다고 답하고, 회차를 다시 여는 답은 `answers` 에서 차례로 낸다.
#[derive(Default)]
struct Unconfirmed {
    answers: RefCell<Vec<Result<()>>>,
    asked: Vec<UnconfirmedCause>,
    released: Vec<TaskId>,
}

impl TaskExecutor for Unconfirmed {
    fn dispatch(&mut self, _task: &Task) -> DispatchOutcome {
        DispatchOutcome::Deferred
    }
    fn poll(&mut self, _h: &DispatchHandle) -> PollOutcome {
        PollOutcome::Unconfirmed(UnconfirmedRun {
            device_id: "d1".into(),
            machine: "mini".into(),
            cause: UnconfirmedCause::NoRecord,
        })
    }
    fn release_permit(&mut self, task_id: &TaskId) {
        self.released.push(task_id.clone());
    }
    fn reopen_unconfirmed(&mut self, _task: &Task, run: &UnconfirmedRun, _now: u64) -> Result<()> {
        self.asked.push(run.cause);
        self.answers.borrow_mut().remove(0)
    }
}

/// 답을 `answers` 로 하고 tick 을 그 수만큼 돌린다. 끝을 보고하면 실패한다.
fn run(answers: Vec<Result<()>>) -> RunnerLoop<Unconfirmed> {
    let ticks = answers.len();
    let mut runner = RunnerLoop::new(Unconfirmed {
        answers: RefCell::new(answers),
        ..Unconfirmed::default()
    });
    let pid = DispatchHandle::ShellProcess { pid: 1 };
    runner.running.insert("t".into(), pid);
    let task = Task {
        state: TaskState::Running,
        ..run_of("t", echo(), serde_json::Value::Null)
    };
    for _ in 0..ticks {
        runner.tick(
            1,
            10,
            std::slice::from_ref(&task),
            |_, _, _, _| Ok(()),
            |_, _, c, _| panic!("an unconfirmed run is not an end: {c:?}"),
        );
    }
    runner
}

#[test]
fn an_unconfirmed_run_is_let_go_without_ending_the_task() {
    let runner = run(vec![Ok(())]);
    assert_eq!(runner.executor.asked, [UnconfirmedCause::NoRecord]);
    assert_eq!(runner.executor.released, ["t"]);
    assert!(runner.running.is_empty());
}

#[test]
fn an_unconfirmed_run_that_cannot_be_recorded_is_watched_until_it_is() {
    let unrecorded = || Err(AgentError::InvalidArgument("the store is busy".into()));
    let waiting = run(vec![unrecorded(), unrecorded()]);
    assert_eq!(waiting.executor.asked.len(), 2);
    assert!(waiting.executor.released.is_empty());
    assert!(waiting.running.contains_key("t"));

    let recorded = run(vec![unrecorded(), Ok(())]);
    assert_eq!(recorded.executor.released, ["t"]);
    assert!(recorded.running.is_empty());
}

/// 그 사이 취소되면 다른 종결처럼 놓는다.
#[test]
fn an_unconfirmed_run_of_an_ended_task_is_let_go() {
    let runner = run(vec![Err(AgentError::InvalidTransition {
        from: "cancelled".into(),
        to: "ready".into(),
    })]);
    assert_eq!(runner.executor.released, ["t"]);
    assert!(runner.running.is_empty());
}
