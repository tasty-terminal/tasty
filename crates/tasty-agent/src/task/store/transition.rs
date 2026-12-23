//! 상태 전이.

use super::super::input_wait::{self, WaitClosed};
use super::super::record_limit;
use super::super::{Task, TaskId, TaskState, is_valid_transition};
use super::{TaskStore, WorkspaceId, settle_typed_terminal};
use crate::{AgentError, Result};

impl TaskStore<'_> {
    /// 실행의 상태를 바꾼다. 규칙은 [`TaskState`] 에 있다.
    pub fn set_state(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        new_state: TaskState,
        now_ms: u64,
    ) -> Result<Task> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        if !is_valid_transition(&task.state, &new_state) {
            return Err(AgentError::InvalidTransition {
                from: task.state.name().to_string(),
                to: new_state.name().to_string(),
            });
        }
        if matches!(new_state, TaskState::Running)
            && let Err(detail) = record_limit::check(&task, "the definition", self.record_limit())
        {
            return self.refuse_to_start(task, &detail, now_ms);
        }
        let new_state = settle_typed_terminal(&mut task, new_state);
        if matches!(new_state, TaskState::Running) {
            task.started_at = Some(now_ms);
            task.attempt = Some(super::super::attempt::next_attempt(&task, now_ms));
        }
        if new_state.is_terminal() {
            task.finished_at = Some(now_ms);
            super::super::postprocess::close_phase(&mut task);
        }
        // Running 을 떠나는 쓰기가 열린 입력 대기를 닫는다.
        if !matches!(new_state, TaskState::Running)
            && let Some(attempt) = task.attempt.as_mut()
        {
            let otherwise = match new_state {
                TaskState::Cancelled => WaitClosed::Cancelled,
                _ => WaitClosed::AttemptEnded,
            };
            input_wait::close_on_end(attempt, otherwise, now_ms);
        }
        task.state = new_state;
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(task)
    }

    /// 결과 전 상한을 넘는 기록을 시작하지 않고 실패로 끝낸다. 회차 기록과 결과를 붙이지 않고 고정된
    /// 짧은 사유를 상태에만 실어, memory 값 상한에 거의 닿은 레코드도 실패를 기록할 수 있게 한다.
    fn refuse_to_start(&mut self, mut task: Task, detail: &str, now_ms: u64) -> Result<Task> {
        tracing::warn!("{detail}");
        task.state = TaskState::Failed {
            error: record_limit::REFUSED_TO_START.to_string(),
        };
        task.finished_at = Some(now_ms);
        self.put(&task)?;
        Ok(task)
    }
}
