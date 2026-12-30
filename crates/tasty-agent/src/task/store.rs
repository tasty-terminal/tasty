//! `TaskStore` — 실행 기록의 읽기·쓰기와 상태 전이.
//!
//! 이 파일은 레코드 하나의 읽기·쓰기와 취소를 둔다. 나머지는 책임별 하위 모듈에 있다. 만들기와
//! 목록은 `runs`, 상태 전이는 `transition`, retry 는 `retry`, 결과 보고는 `complete`, 후처리 보고는
//! `postprocess`, 입력 대기는 `input_wait`, agent 세션 연결은 `agent` 다.
//!
//! 빌려 쓰는 형태다. 호스트가 memory 를 쥔 상태에서 잠시 감싸 부른다.

use tasty_memory::{MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp};
use tasty_utils::id::WorkspaceId;

use super::contract::{FailureStage, Provenance, TaskFailure, TypedResult};
use super::record_limit;
use super::{Task, TaskId, TaskResult, TaskState, contract, task_run};
use crate::{AgentError, Result};

pub struct TaskStore<'a> {
    mem: &'a mut dyn MemoryStorage,
    owner: String,
}

impl<'a> TaskStore<'a> {
    /// `owner`는 memory의 owner 필드로 들어간다. 호스트는 보통 `"_host"`를 쓴다.
    pub fn new(mem: &'a mut dyn MemoryStorage, owner: impl Into<String>) -> Self {
        Self {
            mem,
            owner: owner.into(),
        }
    }

    /// memory 값 상한에 맞춘 결과 전 레코드 상한([`record_limit::limit_for`]).
    pub fn record_limit(&self) -> usize {
        record_limit::limit_for(self.mem.config().entry_max_bytes)
    }

    /// 기록 하나를 쓴다. 끝난 상태로 처음 쓰면 종결 알림을 같은 묶음으로 남긴다.
    pub fn put(&mut self, task: &Task) -> Result<()> {
        let scope = Scope::Global;
        let (key, value) = (task_run::run_key(&task.id)?, task_run::encode(task)?);
        if task.state.is_terminal()
            && self
                .get(task.workspace_id, &task.id)?
                .is_none_or(|old| !old.state.is_terminal())
        {
            let revision = self.revision(task.workspace_id, &task.id)?.unwrap_or(0) + 1;
            return super::terminal::put_terminal(
                self.mem,
                &self.owner,
                &scope,
                key,
                value,
                task,
                revision,
            );
        }
        let record = WriteOp::Put {
            owner: self.owner.clone(),
            scope,
            key,
            value: MemoryValue::Json(value),
            opts: PutOpts::default(),
        };
        self.apply_all(&[record, summary::put_op(&self.owner, task)?])
    }

    /// 단건 조회.
    pub fn get(&self, workspace_id: WorkspaceId, id: &TaskId) -> Result<Option<Task>> {
        Self::read_record(self.mem, workspace_id, id).map(|row| row.map(|(task, _)| task))
    }

    /// Read a validated task and its revision without requiring mutable storage access. A task
    /// designated for another workspace is not found here.
    pub fn read_record(
        mem: &dyn MemoryStorage,
        workspace_id: WorkspaceId,
        id: &TaskId,
    ) -> Result<Option<(Task, u64)>> {
        Ok(Self::locate(mem, id)?.filter(|(task, _)| task.workspace_id == workspace_id))
    }

    /// id 만으로 task 와 revision 을 찾는다. 기록은 workspace 밖에 있고 task 는 실행할 workspace 를
    /// 속성으로 가진다.
    pub fn locate(mem: &dyn MemoryStorage, id: &TaskId) -> Result<Option<(Task, u64)>> {
        task_run::read(mem, id)
    }

    /// 레코드 revision. task 를 담은 memory 키의 version 이며 쓸 때마다 커진다. 사건을 받은 쪽이
    /// 다시 읽은 레코드가 그 사건 이후의 것인지 비교할 때 쓴다. 레코드가 없으면 `None`.
    pub fn revision(&self, workspace_id: WorkspaceId, id: &TaskId) -> Result<Option<u64>> {
        Ok(Self::read_record(self.mem, workspace_id, id)?.map(|(_, revision)| revision))
    }

    /// 기록과 그 실행의 report 를 지운다. 다른 workspace 의 실행이거나 없으면 아무 일도 하지 않는다.
    pub fn delete(&mut self, workspace_id: WorkspaceId, id: &TaskId) -> Result<()> {
        let Some(task) = self.get(workspace_id, id)? else {
            return Ok(());
        };
        self.delete_report_blocks(&task)?;
        self.delete_run_record(&task)
    }

    /// 사용자가 명시적으로 cancel.
    pub fn cancel(&mut self, workspace_id: WorkspaceId, id: &TaskId, now_ms: u64) -> Result<Task> {
        let task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        if task.state.is_terminal() {
            return Err(AgentError::AlreadyTerminal(task.state.name().to_string()));
        }
        self.set_state(workspace_id, id, TaskState::Cancelled, now_ms)
    }
}

impl TaskStore<'_> {
    /// 실행 직전에 해석한 입력을 기록한다. 요청받은 값과 command 는 바꾸지 않는다.
    pub fn set_input_snapshot(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        snapshot: super::binding::InputSnapshot,
    ) -> Result<Task> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        task.input_snapshot = Some(snapshot);
        // 해석한 입력이 레코드를 상한 너머로 키우면 실행하지 않고 입력 단계 실패로 남긴다.
        // 그대로 두면 결과를 줄여도 레코드를 저장할 수 없다.
        if let Err(message) = record_limit::check(&task, "the resolved input", self.record_limit())
            && let Some(snap) = task.input_snapshot.as_mut()
        {
            snap.value = super::types::TypedValue::Null;
            snap.execution = Default::default();
            snap.failure = Some(TaskFailure {
                location: Some("/input".into()),
                ..TaskFailure::new(FailureStage::Input, message)
            });
        }
        self.put(&task)?;
        Ok(task)
    }

    /// custom 비동기 task 가 dispatch 때 받은 접수 응답을 저장한다. 결과를 확정할 때
    /// `raw.accepted` 로 싣는다. `retry` 가 지운다.
    pub fn set_accepted(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        accepted: super::contract::AcceptedResponse,
    ) -> Result<Task> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        task.accepted = Some(accepted);
        self.put(&task)?;
        Ok(task)
    }
}

mod agent;
mod complete;
#[cfg(test)]
pub(super) use complete::FAIL_COMPLETION_PUT;
mod handoff;
pub use handoff::HandoffOutcome;
mod input_wait;
pub use input_wait::{
    AnswerOutcome, AnswerRefusal, AnswerRequest, DeclareOutcome, DeclareRefusal, DeclareRequest,
    InputAnswer, WaitStatus, timeout_message, wait_status,
};
mod postprocess;
mod report;
mod retry;
mod runs;
pub(super) mod summary;
pub use summary::RunSummary;
mod transition;

/// 보고된 결과를 계약으로 확정해 기록한다.
fn record_result(task: &mut Task, result: TaskResult) {
    let mut typed = contract::finalize_result(task, &result);
    // 입력 해석에 실패해 실행하지 않았다면 실패 단계는 input 이다.
    if result.error.is_some()
        && let Some(failure) = task.input_snapshot.as_ref().and_then(|s| s.failure.clone())
    {
        typed.error = Some(failure);
    }
    task.result = Some(contract::project_untyped(&typed));
    task.typed_result = Some(typed);
    // 접수 응답은 결과의 raw 로 옮겼다. 같은 값을 두 곳에 두지 않는다.
    task.accepted = None;
}

/// 종결 전이를 결과와 맞춘다. 확정된 유효 출력이 없으면 성공으로 끝내지 않고 실패로 바꾼다. 실패로
/// 끝나는데 결과가 없으면 실패 사유를 결과로 남긴다.
fn settle_typed_terminal(task: &mut Task, requested: TaskState) -> TaskState {
    // 실패 결과로 바꿀 때도 접수 응답은 한 벌만 결과에 남긴다. 확정 전이면 task 에서 옮기고,
    // 이미 확정한 결과를 바꾸는 경우면 그 결과의 것을 이어받는다.
    let failure_result = |task: &mut Task, failure: TaskFailure| TypedResult {
        has_output: false,
        output: super::types::TypedValue::Null,
        raw: contract::RawResult {
            accepted: task.accepted.take().or_else(|| {
                task.typed_result
                    .as_ref()
                    .and_then(|t| t.raw.accepted.clone())
            }),
            ..Default::default()
        },
        error: Some(failure),
        provenance: Provenance {
            contract_version: task.contract.contract_version,
            kind: contract::command_kind(&task.command).to_string(),
            output_source: "none".to_string(),
        },
    };
    match requested {
        TaskState::Succeeded => {
            let failure = match &task.typed_result {
                Some(t) if t.has_output && t.error.is_none() => return TaskState::Succeeded,
                Some(t) => t.error.clone().unwrap_or_else(|| {
                    TaskFailure::new(FailureStage::OutputValidation, "no output was produced")
                }),
                None => {
                    let f = TaskFailure::new(
                        FailureStage::Persistence,
                        "no result was recorded before completion",
                    );
                    let typed = failure_result(task, f.clone());
                    task.result = Some(contract::project_untyped(&typed));
                    task.typed_result = Some(typed);
                    f
                }
            };
            TaskState::Failed {
                error: failure.message,
            }
        }
        TaskState::Failed { error } => {
            if task.typed_result.as_ref().is_none_or(|t| t.error.is_none()) {
                let typed = failure_result(
                    task,
                    TaskFailure::new(FailureStage::Execution, error.clone()),
                );
                task.result = Some(contract::project_untyped(&typed));
                task.typed_result = Some(typed);
            }
            TaskState::Failed { error }
        }
        other => other,
    }
}
