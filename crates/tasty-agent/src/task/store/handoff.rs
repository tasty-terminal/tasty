use super::super::input_wait::Handoff;
use super::super::{Task, TaskId, TaskState};
use super::{TaskStore, WorkspaceId};
use crate::{AgentError, Result};

#[derive(Debug)]
pub enum HandoffOutcome {
    Changed(Box<Task>),
    Already,
    NotWaiting,
    WaitClosed,
}

impl TaskStore<'_> {
    /// 답이나 취소가 앞섰으면 그 결과를 유지한다. 첫 넘김만 이유를 기록한다.
    pub fn hand_over_input(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        wait_id: &str,
        handoff: Handoff,
        now_ms: u64,
    ) -> Result<HandoffOutcome> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        let Some(wait) = task
            .attempt
            .as_mut()
            .and_then(|a| {
                a.input_wait
                    .iter_mut()
                    .chain(a.remote_waits.values_mut().filter_map(|q| q.wait.as_mut()))
                    .find(|w| w.wait_id == wait_id)
            })
            .filter(|_| matches!(task.state, TaskState::Running))
        else {
            return Ok(match super::wait_status(&task, wait_id) {
                super::WaitStatus::Closed(_) => HandoffOutcome::WaitClosed,
                _ => HandoffOutcome::NotWaiting,
            });
        };
        if wait.handoff.is_some() {
            return Ok(HandoffOutcome::Already);
        }
        wait.handoff = Some(handoff);
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(HandoffOutcome::Changed(Box::new(task)))
    }
}
