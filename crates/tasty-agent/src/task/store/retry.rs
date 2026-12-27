//! 실행을 `ready` 로 되돌려 다음 회차를 열 수 있게 한다.

use super::super::{Task, TaskId, TaskState, UnconfirmedAttempt, UnconfirmedRun};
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
        back_to_ready(&mut task, now_ms);
        task.run.retried = true;
        task.run.reopened = task.run.reopened.saturating_add(1);
        self.put(&task)?;
        Ok(task)
    }

    /// 맡은 머신에서 확인하지 못했거나 멈춘 회차 `attempt_id` 를 실패로 적고 실행을 `ready` 로 되돌린다. 한 번의 쓰기다.
    /// 실행이 `running` 이고 지금 회차가 그 회차일 때만 된다. 요청한 요소의 출처는 [`Self::retry`] 와 달리 그대로
    /// 쓸 수 있으므로 다시 연 표시를 남기지 않는다.
    pub fn reopen_unconfirmed(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        attempt_id: &str,
        run: &UnconfirmedRun,
        now_ms: u64,
    ) -> Result<Task> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        let failed = match &task.attempt {
            Some(attempt) if attempt.id == attempt_id && task.state == TaskState::Running => {
                UnconfirmedAttempt {
                    attempt_id: attempt.id.clone(),
                    number: attempt.number,
                    started_at: attempt.started_at,
                    finished_at: now_ms,
                    reason: run.cause.reason().to_string(),
                    cause: run.cause,
                    device_id: run.device_id.clone(),
                    machine: run.machine.clone(),
                }
            }
            _ => {
                return Err(AgentError::InvalidTransition {
                    from: task.state.name().to_string(),
                    to: format!("ready ({})", run.cause.reason()),
                });
            }
        };
        // 앞 회차의 report 에는 실패로 남는다.
        task.state = TaskState::Failed {
            error: format!(
                "{}: {} on {} ({})",
                run.cause.reason(),
                run.cause.as_str(),
                run.machine,
                run.device_id
            ),
        };
        task.finished_at = Some(now_ms);
        self.settle_report_block(&task, now_ms)?;
        back_to_ready(&mut task, now_ms);
        task.unconfirmed.push(failed);
        self.put(&task)?;
        Ok(task)
    }
}

/// 회차의 결과를 지우고 다음 회차를 기다리게 한다. 입력과 요소의 출처는 요청한 그대로다.
fn back_to_ready(task: &mut Task, now_ms: u64) {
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
}
