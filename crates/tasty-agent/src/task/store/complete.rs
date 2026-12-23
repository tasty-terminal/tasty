//! 실행 결과 보고를 한 번의 쓰기로 확정한다.
//!
//! 결과 확정(출력 검증 포함)과 종결 전이는 같은 레코드 쓰기다. 쓰기가 실패하면 상태도 결과도 바뀌지
//! 않는다.

use super::super::attempt::{Completion, CompletionOutcome, CompletionReceipt, CompletionRecord};
use super::super::input_wait::{self, WaitClosed};
use super::super::{Task, TaskId, TaskState};
use super::postprocess::PostprocessStep;
use super::{TaskStore, WorkspaceId, record_result, settle_typed_terminal};
use crate::{AgentError, CompletionRejection, Result};

#[cfg(test)]
thread_local! {
    /// 시험 전용: 다음 완료 쓰기를 실패시킨다.
    pub(crate) static FAIL_COMPLETION_PUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl TaskStore<'_> {
    /// 실행 결과를 보고한다. runner·훅·외부 보고·재시작 복구가 모두 이 경로를 쓴다.
    ///
    /// - 보고의 회차가 지금 회차와 다르면 거절한다(`stale_attempt`).
    /// - 이미 끝난 회차에 같은 보고가 오면 같은 결과를 돌려준다(`duplicate`). 다른 보고면
    ///   거절한다(`different_report`). 회차 지문이 없는 종결 실행도 거절한다(`already_terminal`).
    /// - Running 이 아니면 전이 오류다.
    pub fn complete(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        let requested = completion.outcome.state();
        let current = task.attempt.as_ref().map(|a| a.id.clone());
        if let Some(reported) = &completion.attempt_id
            && current.as_ref() != Some(reported)
        {
            return Err(rejected(
                &task,
                completion.attempt_id.clone(),
                CompletionRejection::StaleAttempt,
            ));
        }
        let mut completion = completion;
        task.record_process(&mut completion, now_ms);
        let digest = completion.digest();
        if task.state.is_terminal() {
            let done = task.attempt.as_ref().and_then(|a| a.completion.as_ref());
            return match done {
                Some(record) if record.digest == digest => Ok(CompletionReceipt {
                    task,
                    duplicate: true,
                }),
                Some(_) => Err(rejected(
                    &task,
                    completion.attempt_id.clone(),
                    CompletionRejection::DifferentReport,
                )),
                None => Err(rejected(
                    &task,
                    completion.attempt_id.clone(),
                    CompletionRejection::AlreadyTerminal,
                )),
            };
        }
        if !matches!(task.state, TaskState::Running) {
            return Err(transition_error(&task, &requested));
        }

        self.finish_running(task, completion, digest, now_ms)
    }

    /// Running 인 실행의 회차를 `completion` 으로 끝낸다. 호출자가 회차·상태 검사를 마쳤고,
    /// `task` 에 함께 쓸 변경(답으로 닫은 대기 등)을 이미 넣었을 수 있다. 열린 입력 대기는 이
    /// 쓰기가 닫는다.
    pub(super) fn finish_running(
        &mut self,
        mut task: Task,
        completion: Completion,
        digest: String,
        now_ms: u64,
    ) -> Result<CompletionReceipt> {
        let requested = completion.outcome.state();
        // 결과를 회수할 수 없으면 결과를 정하지 않고 Unknown 으로 둔다. 종결이 아니라 회차 지문도
        // 남기지 않는다(retry 가 새 회차를 연다).
        if matches!(completion.outcome, CompletionOutcome::Lost { .. }) {
            task.state = requested;
            super::super::postprocess::close_phase(&mut task);
            close_wait_on_end(&mut task, now_ms);
            task.checkpoint(now_ms);
            self.put(&task)?;
            return Ok(CompletionReceipt {
                task,
                duplicate: false,
            });
        }
        match self.postprocess_step(&mut task, &completion, now_ms)? {
            PostprocessStep::Continue(receipt) => return Ok(*receipt),
            PostprocessStep::Finalize => {}
            PostprocessStep::NotApplicable => record_result(&mut task, completion.result),
        }
        task.state = settle_typed_terminal(&mut task, requested);
        task.finished_at = Some(now_ms);
        if let Some(attempt) = task.attempt.as_mut() {
            attempt.completion = Some(CompletionRecord { digest });
        }
        close_wait_on_end(&mut task, now_ms);
        #[cfg(test)]
        if FAIL_COMPLETION_PUT.with(|f| f.replace(false)) {
            return Err(AgentError::InvalidArgument(
                "injected completion failure".into(),
            ));
        }
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(CompletionReceipt {
            task,
            duplicate: false,
        })
    }
}

/// 회차가 끝나는 쓰기에서 열린 입력 대기를 닫는다. 기한이 지났으면 `input_timeout` 이다.
fn close_wait_on_end(task: &mut Task, now_ms: u64) {
    if let Some(attempt) = task.attempt.as_mut() {
        input_wait::close_on_end(attempt, WaitClosed::AttemptEnded, now_ms);
    }
}

fn transition_error(task: &Task, requested: &TaskState) -> AgentError {
    AgentError::InvalidTransition {
        from: task.state.name().to_string(),
        to: requested.name().to_string(),
    }
}

pub(super) fn rejected(
    task: &Task,
    reported: Option<String>,
    reason: CompletionRejection,
) -> AgentError {
    AgentError::CompletionRejected {
        task_id: task.id.clone(),
        attempt_id: reported,
        current_attempt_id: task.attempt.as_ref().map(|a| a.id.clone()),
        reason,
    }
}
