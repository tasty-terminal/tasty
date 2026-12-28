//! 회차를 시작한다는 표시. 프로세스를 띄우거나 요청을 보내기 전에 handle 자리에 적는다.
//!
//! 실행 handle 은 시작한 뒤에야 저장할 수 있다. 그 사이에 호스트가 꺼지면 남은 기록만으로는 시작한 적이 없는
//! 것과 가릴 수 없다. 표시가 있으면 다음 시작이 그 회차를 다시 실행하지 않고 시작했는지 모르는 것으로 끝낸다.
//! 표시도 handle 도 없는 `ready` task 는 시작한 적이 없다.
//!
//! 시작하면 실제 handle 이 표시를 덮고, 시작하지 못했으면 점유를 돌려줄 때 handle 처럼 지운다.

use serde_json::{Value, json};
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::{Completion, RUN_START_UNKNOWN};
use tasty_agent::{ReducerStrategy, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::holdings::{is_placed, put_handle};
use super::{HostExecutor, dispatch_attempt, handle_value};

/// 표시의 `kind`. [`DispatchHandle`] 에는 없는 이름이다.
const STARTING: &str = "starting";

/// 저장된 handle 이 시작 표시인가.
pub(crate) fn is_start_mark(handle: &Value) -> bool {
    handle["kind"] == STARTING
}

/// 이 task 의 회차를 시작하면 이 머신 안팎에 되돌릴 수 없는 일이 생기는가. 다른 머신에 맡기는 task 는 맡길 곳을
/// 따로 저장한 뒤에만 제출하므로 빠진다.
fn starts_something(task: &Task) -> bool {
    task.contract.preprocess.is_some()
        || match &task.command {
            TaskCommand::Run { .. } | TaskCommand::Agent { .. } => true,
            TaskCommand::Custom { .. } => !is_placed(task),
            // 셸은 무엇이든 할 수 있다. 나머지 전략은 값만 계산한다.
            TaskCommand::Reduce { strategy, .. } => {
                matches!(strategy, ReducerStrategy::Custom { .. })
            }
            TaskCommand::WaitBarrier { .. } | TaskCommand::HumanInput { .. } => false,
        }
}

/// `ready` 인 task 에 남은 handle 이 다음 회차의 것인가. 그러면 그 회차는 시작했을 수 있다. 앞 회차의 handle 은
/// 이미 끝난 회차의 것이라 해당하지 않는다.
pub(crate) fn may_have_started(task: &Task, handle_attempt: Option<&str>) -> bool {
    task.state == TaskState::Ready
        && starts_something(task)
        && handle_attempt == Some(dispatch_attempt(task).as_str())
}

/// 시작했는지 모르는 회차의 결과 불명 사유.
pub(crate) fn start_unknown() -> String {
    format!(
        "{RUN_START_UNKNOWN}: the host exited while the attempt was being started, and it is not started again by itself"
    )
}

/// 시작했을 수 있는 `ready` task 를 그 회차의 결과 불명으로 끝낸다. 회차를 남겨야 다시 시도한 회차가 다른 id 를
/// 갖는다.
pub(crate) fn end_as_unknown(
    mem: &mut dyn MemoryStorage,
    ws: u32,
    task: &Task,
    now_ms: u64,
) -> tasty_agent::Result<Task> {
    let mut store = TaskStore::new(mem, HOST_OWNER);
    let started = store.set_state(ws, &task.id, TaskState::Running, now_ms)?;
    if started.state != TaskState::Running {
        return Ok(started);
    }
    let attempt = started.attempt.as_ref().map(|a| a.id.clone());
    let lost = Completion::lost(attempt, start_unknown());
    Ok(store.complete(ws, &task.id, lost, now_ms)?.task)
}

/// 표시를 읽은 자리에 두는 handle. 이 값으로 회차를 이어 가지 않는다.
pub(crate) fn unknown_handle() -> DispatchHandle {
    DispatchHandle::ImmediateFail(start_unknown())
}

/// 시작하려는 회차. 저장하는 단위에서 task 를 다시 읽어 아직 그 회차를 시작하는 중인지 본다.
///
/// 러너가 시작하는 `ready` task 가 그 사이 `running` 이 되면 다음 회차의 id 가 달라진다. 취소 뒤 재시도까지 저장돼
/// 다시 열린 `ready` 는 회차 id 가 같을 수 있어 다시 연 횟수로 가린다.
#[derive(Debug, Clone)]
pub(super) struct Opening {
    attempt: String,
    reopened: u32,
}

impl Opening {
    pub(super) fn of(task: &Task) -> Self {
        Self {
            attempt: dispatch_attempt(task),
            reopened: task.run.reopened,
        }
    }

    /// 이 회차를 아직 시작하지 않았고 시작해도 되는가.
    fn is_next(&self, now: &Task) -> bool {
        matches!(now.state, TaskState::Ready | TaskState::Running)
            && dispatch_attempt(now) == self.attempt
            && now.run.reopened == self.reopened
    }

    /// 이 회차가 아직 열려 있는가. 시작하는 중이거나 이미 `running` 으로 적혔다(전처리 뒤, 늦은 저장).
    pub(super) fn holds(&self, now: &Task) -> bool {
        let runs = matches!(now.state, TaskState::Running)
            && now.run.reopened == self.reopened
            && now.attempt.as_ref().is_some_and(|a| a.id == self.attempt);
        runs || self.is_next(now)
    }
}

impl HostExecutor {
    /// 회차를 시작한다고 적고 시작해도 되는지(`true`) 답한다. 적지 못했으면 시작하지 않아야 한다. 저장됐는지
    /// 모를 수 있으므로 그때도 지울 것으로 둔다.
    ///
    /// 같은 저장 단위에서 task 를 다시 읽는다. 그 사이 끝났거나 다른 회차가 됐으면 적지 않고 `false` 다. 그래서
    /// 표시보다 먼저 저장된 취소는 아무것도 띄우지 않고, 나중에 저장된 취소는 표시를 본다([`Opening`]).
    pub(super) fn mark_starting(&mut self, task: &Task) -> tasty_agent::Result<bool> {
        if !starts_something(task) {
            return Ok(true);
        }
        let (ws, id) = (task.workspace_id, task.id.clone());
        let opening = Opening::of(task);
        let mark = handle_value(json!({ "kind": STARTING }), Some(&opening.attempt));
        self.held_handles.insert(id.clone(), ws);
        let marked = self
            .ctx
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                let now = TaskStore::new(mem, HOST_OWNER).get(ws, &id)?;
                let startable = now.is_some_and(|now| opening.is_next(&now));
                if startable {
                    put_handle(mem, ws, &id, &mark)?;
                }
                Ok(startable)
            })?;
        if !marked {
            self.held_handles.remove(&task.id);
        }
        Ok(marked)
    }
}

#[cfg(test)]
#[path = "tests/starting_tests.rs"]
mod tests;
