//! TaskService의 작업 API. 원본은 memory의 TaskStore이며 engine별 허브는 TaskScope로 받는다.

use std::collections::HashSet;

use tasty_agent::task::{Completion, CompletionOutcome, CompletionReceipt};
use tasty_agent::{AgentError, ReducerInput, Task, TaskId, TaskResult, TaskState};

use crate::{TaskScope, TaskService};

impl TaskService {
    /// task 와 그 레코드 revision 을 같은 writer 요청 안에서 읽는다.
    pub fn task_get_with_revision(
        &self,
        scope: &TaskScope,
        task_id: &TaskId,
    ) -> Result<Option<(Task, Option<u64>)>, AgentError> {
        let (scope, task_id) = (scope.clone(), task_id.clone());
        self.transact(move |tx| tx.task_get_with_revision(&scope, &task_id))
    }

    pub fn task_cancel(
        &self,
        scope: &TaskScope,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let (scope, task_id) = (scope.clone(), task_id.clone());
        self.transact(move |tx| tx.task_cancel(&scope, &task_id, now_ms))
    }

    pub fn task_retry(
        &self,
        scope: &TaskScope,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let (scope, task_id) = (scope.clone(), task_id.clone());
        self.transact(move |tx| tx.task_retry(&scope, &task_id, now_ms))
    }

    pub fn task_set_state(
        &self,
        scope: &TaskScope,
        task_id: &TaskId,
        new_state: TaskState,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let (scope, task_id) = (scope.clone(), task_id.clone());
        self.transact(move |tx| tx.task_set_state(&scope, &task_id, new_state.clone(), now_ms))
    }

    /// 외부 완료 보고. 결과와 종결을 한 번에 기록하고 이 보고로 종결된 task 의 대기자를 깨운다
    /// ([`TaskStore::complete`]).
    pub fn task_complete(
        &self,
        scope: &TaskScope,
        task_id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt, AgentError> {
        let (scope, task_id) = (scope.clone(), task_id.clone());
        self.transact(move |tx| tx.task_complete(&scope, &task_id, completion.clone(), now_ms))
    }

    /// 훅 매핑을 소비해 exit code가 0 또는 없으면 성공, 나머지는 실패로 처리한다.
    /// 등록된 원 hub를 사용한다. 소유 정보 없는 legacy 등록만 호출 scope를 사용한다.
    /// 매핑은 저장 전에 제거하며 저장 실패 때 다시 등록하지 않는다. 훅을 건 회차가 이미
    /// 끝났거나 바뀌었으면 보고를 적용하지 않는다.
    ///
    /// 메인 루프가 부른다. 완료 기록은 기다리지 않는 writer 요청이고, 대기자 깨우기는 그 요청이
    /// 확정된 뒤 메인 루프가 결과를 거둘 때 한다. 기록하지 못하면 로그만 남긴다.
    pub fn resolve_hook_task_wait(
        &self,
        scope: &TaskScope,
        hook_id: u64,
        exit_code: Option<i32>,
        now_ms: u64,
    ) {
        let Some(wait) = self.hook_task_waits().resolve_owned(hook_id) else {
            return;
        };
        let hub = match wait.owner {
            Some(owner) => owner.completion,
            None => scope.waker_hub().clone(),
        };
        let outcome = match exit_code {
            Some(code) if code != 0 => CompletionOutcome::Failed {
                error: format!("command exited with code {code}"),
            },
            _ => CompletionOutcome::Succeeded,
        };
        // 훅은 응답 본문 없이 끝났다는 사실만 알린다. 성공의 출력은 null 이다.
        let output =
            matches!(outcome, CompletionOutcome::Succeeded).then_some(serde_json::Value::Null);
        let completion = Completion {
            attempt_id: wait.attempt,
            result: TaskResult {
                exit_code,
                output,
                error: None,
            },
            outcome,
            postprocess: None,
            main_copy_dropped: false,
        };
        let task_id = wait.task;
        let workspace_id = wait.workspace;
        let (request, recovery) = self.unit_request_with_recovery(0, move |tx| {
            tx.complete_with(&hub, workspace_id, &task_id, completion.clone(), now_ms)
                .map_err(|error| (error.to_string(), task_id.clone()))
        });
        self.memory_access().submit_detached(
            request,
            "hook task completion",
            Some(Box::new(|output| {
                match output.into_value::<(
                    Result<CompletionReceipt, (String, TaskId)>,
                    crate::task_tx::TaskEffects,
                )>() {
                    Some((Ok(_), effects)) => effects.apply(),
                    Some((Err((error, task_id)), effects)) => {
                        effects.apply();
                        tracing::warn!(%error, %task_id, "resolve_hook_task_wait completion not recorded");
                    }
                    None => tracing::error!("hook task completion returned another value"),
                }
            })),
        );
        recovery.schedule(self.memory_access());
    }

    /// 저장소 잠금 안에서는 입력 결과만 모으고 실제 reducer 실행은 호출자가 락 밖에서 한다.
    pub fn task_reduce_collect(
        &self,
        scope: &TaskScope,
        inputs: &[TaskId],
    ) -> Result<Vec<ReducerInput>, AgentError> {
        let (scope, inputs) = (scope.clone(), inputs.to_vec());
        self.transact(move |tx| tx.task_reduce_collect(&scope, &inputs))
    }
}

/// 러너가 task 에 다는 단계 표지. `Task::phase` 에 더해, handle 이 남은 Ready task 는 이전 회차의
/// 프로세스가 끝난 것을 확인할 때까지 시작하지 않으므로 [`WAITING_PREVIOUS_ATTEMPT`] 이다.
pub fn task_phase(task: &Task, stored_handles: &HashSet<TaskId>) -> Option<&'static str> {
    task_phase_with_handle(task, stored_handles.contains(&task.id))
}

/// [`task_phase`] 의 task 한 건 판. handle 이 남았는지(`has_stored_handle`)를 직접 받는다.
pub fn task_phase_with_handle(task: &Task, has_stored_handle: bool) -> Option<&'static str> {
    if matches!(task.state, TaskState::Ready) && has_stored_handle {
        return Some(WAITING_PREVIOUS_ATTEMPT);
    }
    match task.phase() {
        Some("executing") => Some(task.activity_phase()),
        other => other,
    }
}

/// 이전 회차의 종료 확인을 기다리는 Ready task 의 단계 이름.
pub const WAITING_PREVIOUS_ATTEMPT: &str = "waiting_previous_attempt";

impl TaskService {
    /// handle 이 남은 task id(이전 회차 종료 확인 중이거나 실행 중). [`task_phase`] 에 넘긴다.
    /// 읽지 못하면 경고를 남기고 빈 목록이다.
    pub fn stored_handle_ids(&self, workspace_id: u32) -> HashSet<TaskId> {
        self.memory_access()
            .run_blocking(0, move |mem| {
                crate::runner_thread::stored_handle_ids(&*mem, workspace_id)
            })
            .unwrap_or_else(|error| Err(error.to_memory_error()))
            .unwrap_or_else(|error| {
                tracing::warn!(%error, workspace_id, "stored handles not read");
                HashSet::new()
            })
    }

    /// task 한 건의 handle 이 남았는가. 목록을 읽는 [`Self::stored_handle_ids`] 와 달리 키 하나만
    /// 읽는다([`crate::runner_host::has_stored_handle`]). 읽지 못하면 경고를 남기고 남지 않은 것으로 본다.
    pub fn has_stored_handle(&self, task_id: &TaskId) -> bool {
        let id = task_id.clone();
        self.memory_access()
            .run_blocking(0, move |mem| {
                crate::runner_host::has_stored_handle(&*mem, &id)
            })
            .unwrap_or_else(|error| {
                tracing::warn!(%error, %task_id, "stored handle not read");
                false
            })
    }
}
