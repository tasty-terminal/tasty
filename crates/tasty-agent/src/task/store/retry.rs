//! 끝난 실행의 retry.

use super::super::{Task, TaskId, TaskState};
use super::{TaskStore, WorkspaceId};
use crate::{AgentError, Result};

impl TaskStore<'_> {
    /// 새 회차를 열 수 있게 실행을 `ready` 로 되돌린다. 실패·취소·결과 불명인 실행만 된다. 입력과 요소의
    /// 출처는 요청한 그대로다.
    pub fn retry(&mut self, workspace_id: WorkspaceId, id: &TaskId, now_ms: u64) -> Result<Task> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        match &task.state {
            TaskState::Failed { .. } | TaskState::Cancelled | TaskState::Unknown { .. } => {}
            other => {
                return Err(AgentError::InvalidTransition {
                    from: other.name().to_string(),
                    to: "ready (retry)".to_string(),
                });
            }
        }
        self.settle_report_block(&task, now_ms)?;
        if let Some(a) = task.attempt.as_mut() {
            a.clock = Some(super::super::timing::Clock::new(now_ms));
        }
        task.state = TaskState::Ready;
        task.started_at = None;
        task.finished_at = None;
        task.result = None;
        task.typed_result = None;
        task.input_snapshot = None;
        task.accepted = None;
        task.run.retried = true;
        self.put(&task)?;
        Ok(task)
    }
}
