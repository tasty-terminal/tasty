//! agent.*의 인자를 읽고 협업 기능의 결과를 IPC 응답으로 변환한다.
//! 자리의 순서와 판정은 workflow 엔진이, task 실행은 별도의 작업 러너가 담당한다.

use serde_json::Value;
use tasty_agent::{AgentError, TaskId};

use tasty_ipc::protocol::JsonRpcResponse;

/// 회차에 묶인 결과 쓰기(완료 보고·결과 제출)를 거절했다. approval.* 의 `-32014`(store_poisoned)와
/// 뜻이 달라 따로 둔다. 도메인 코드 표는 docs/dev-guide/api-conventions.md 에 있다.
const AGENT_ATTEMPT_REJECTED: i32 = -32018;
/// 입력 대기의 답을 받지 않았다.
const AGENT_ANSWER_REFUSED: i32 = -32025;
/// workflow 엔진이 자리에 대한 명령이나 실행의 삭제를 받지 않았다.
const AGENT_WORKFLOW_REFUSED: i32 = -32023;

pub(super) fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map(|value| value as u64)
        .unwrap_or(0)
}

/// 제출은 workspace 를 지정하지 않는다. `workspace_id` 가 적혀 있으면 무시하지 않고 거절한다.
pub(super) fn reject_workspace(params: &Value, id: &Value) -> Result<(), JsonRpcResponse> {
    if params.get("workspace_id").is_none() {
        return Ok(());
    }
    Err(JsonRpcResponse::invalid_params(
        id.clone(),
        "'workspace_id' is not accepted: every task runs in the workflow workspace of this host, \
         so a submission names no workspace",
    ))
}

pub(super) fn task_id_param(params: &Value, id: &Value) -> Result<TaskId, JsonRpcResponse> {
    params
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| {
            JsonRpcResponse::invalid_params(id.clone(), "Missing required 'id' (task id)")
        })
}

pub(super) fn agent_err_to_response(id: Value, err: AgentError) -> JsonRpcResponse {
    use AgentError::*;
    // match에서 err의 일부 필드를 이동하기 전에 메시지를 만든다.
    let msg = err.to_string();
    match err {
        TaskNotFound(_) => JsonRpcResponse::error(id, -32004, msg),
        InvalidArgument(_) | InvalidTransition { .. } => JsonRpcResponse::invalid_params(id, msg),
        AlreadyTerminal(_) => JsonRpcResponse::error(id, -32008, msg),
        // 보고를 적용하지 않았다. 사유와 두 회차 id 로 호출자가 다시 낼지 정한다.
        CompletionRejected {
            attempt_id,
            current_attempt_id,
            reason,
            ..
        } => JsonRpcResponse::error_with_data(
            id,
            AGENT_ATTEMPT_REJECTED,
            msg,
            serde_json::json!({
                "reason": reason,
                "attempt_id": attempt_id,
                "current_attempt_id": current_attempt_id,
            }),
        ),
        // 결과 제출을 받지 않았다. 완료 보고 거절과 같은 코드이고 data 로 사유와 회차를 싣는다.
        SubmissionRejected {
            attempt_id,
            current_attempt_id,
            reason,
            ..
        } => JsonRpcResponse::error_with_data(
            id,
            AGENT_ATTEMPT_REJECTED,
            msg,
            serde_json::json!({
                "reason": reason,
                "attempt_id": attempt_id,
                "current_attempt_id": current_attempt_id,
            }),
        ),
        // report 블록에 쓰지 않았다. 회차에 묶인 쓰기 거절과 같은 코드다.
        ReportRejected {
            task_id,
            attempt,
            reason,
            state,
        } => JsonRpcResponse::error_with_data(
            id,
            AGENT_ATTEMPT_REJECTED,
            msg,
            serde_json::json!({
                "reason": reason,
                "task_id": task_id,
                "attempt": attempt,
                "state": state,
            }),
        ),
        // 실패 단계와 타입 오류(task·경로·기대·실제)를 error.data 로 돌려준다.
        TypeContract(failure) => JsonRpcResponse::error_with_data(
            id,
            -32602,
            msg,
            serde_json::to_value(&*failure).unwrap_or(Value::Null),
        ),
        // 레코드가 있지만 해석하지 못한 것은 없다는 답(-32602·-32004)과 구분한다.
        UnreadableRecord(_) | Memory(_) | Serde(_) => JsonRpcResponse::error(id, -32603, msg),
    }
}

/// agent 저장소 연산 하나를 memory writer 요청으로 넣고 그 결과 뒤에 응답한다. 연산의 판단과 쓰기가
/// 한 요청 안에서 끝나므로 같은 묶음의 앞 요청 반영을 본다. 연산이 거절돼도 그 전에 쓴 내용은
/// 직접 잠금 때와 같이 남는다.
pub(super) fn reply_agent<T: Send + 'static>(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
    mut body: impl FnMut(&mut dyn tasty_memory::MemoryStorage) -> Result<T, AgentError> + Send + 'static,
    respond: impl FnOnce(&crate::app::services::AppServices, Value, T) -> JsonRpcResponse
    + Send
    + 'static,
) -> JsonRpcResponse {
    core.reply_unit(
        id,
        super::pipeline::deferred::params_bytes(params),
        move |mem| Ok(body(mem)),
        move |core, id, result| match result {
            Ok(Ok(value)) => respond(core, id, value),
            Ok(Err(error)) => agent_err_to_response(id, error),
            Err(error) => JsonRpcResponse::error(id, -32603, format!("memory: {error}")),
        },
    )
}

/// task 연산 하나를 memory writer 요청([`tasty_task_runtime::TaskTx`])으로 넣고 그 결과 뒤에
/// 응답한다. 판단과 쓰기가 한 요청 안에서 끝나므로 같은 묶음의 앞 요청 반영을 본다. 연산이 거절돼도
/// 그 전에 쓴 내용은 남는다. 대기자 깨우기·runner 정리 시작처럼 연산이 내는 효과는 commit을 확인한
/// 뒤 메인 루프에서 실행한다. writer는 본문을 다시 실행할 수 있으므로 본문은 효과를 직접 내지 않는다.
pub(super) fn reply_task<T: Send + 'static>(
    core: &crate::app::services::AppServices,
    id: Value,
    params: &Value,
    body: impl FnMut(&mut tasty_task_runtime::TaskTx<'_>) -> Result<T, AgentError> + Send + 'static,
    respond: impl FnOnce(&crate::app::services::AppServices, Value, T) -> JsonRpcResponse
    + Send
    + 'static,
) -> JsonRpcResponse {
    let reply_id = id.clone();
    let (request, recovery) = core
        .tasks
        .unit_request_with_recovery(super::pipeline::deferred::params_bytes(params), body);
    core.reply_with_memory(
        id,
        request,
        move |core, completion| match tasty_memory::writer::settle(completion) {
            Ok(output) => match output
                .into_value::<(Result<T, AgentError>, tasty_task_runtime::TaskEffects)>()
            {
                Some((result, effects)) => {
                    effects.apply();
                    match result {
                        Ok(value) => respond(core, reply_id, value),
                        Err(error) => agent_err_to_response(reply_id, error),
                    }
                }
                None => JsonRpcResponse::internal_error(reply_id, "unexpected memory output"),
            },
            Err(failure) => {
                recovery.schedule(core.tasks.memory_access());
                super::pipeline::deferred::unsettled_response(
                    reply_id,
                    &failure,
                    super::memory::map_error_ref,
                )
            }
        },
    )
}

pub(super) fn name_param(params: &Value, id: &Value) -> Result<String, JsonRpcResponse> {
    params
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| JsonRpcResponse::invalid_params(id.clone(), "Missing required 'name'"))
}

mod agent_turn;
mod barrier;
pub(super) mod budget;
pub(super) mod engine_call;
mod input_wait;
pub(crate) mod pool;
mod ratelimit;
mod report;
pub(crate) mod task;
mod task_reduce;
mod workflow_run;
mod workflow_view;

pub use agent_turn::*;
pub use barrier::*;
pub use input_wait::{
    handle_task_answer, handle_task_await_input, handle_task_handoff, handle_task_input_state,
    handle_task_questions, handle_workflow_answer,
};
pub use ratelimit::*;
pub use report::*;
pub use task::*;
pub use task_reduce::handle_task_reduce;
pub(super) use workflow_run::drop_outdated_answer;
pub use workflow_run::{
    handle_workflow_delete, handle_workflow_fill, handle_workflow_slot, handle_workflow_submit,
};
pub use workflow_view::*;

#[path = "agent/tests/host.rs"]
#[cfg(test)]
mod host;

#[path = "agent/tests/postprocess_ipc_tests.rs"]
#[cfg(test)]
mod postprocess_ipc_tests;

#[path = "agent/tests/report_ipc_tests.rs"]
#[cfg(test)]
mod report_ipc_tests;

#[path = "agent/tests/pool_request_ipc_tests.rs"]
#[cfg(test)]
mod pool_request_ipc_tests;

#[path = "agent/tests/custom_reduce_ipc_tests.rs"]
#[cfg(test)]
mod custom_reduce_ipc_tests;

#[path = "agent/tests/record_limit_ipc_tests.rs"]
#[cfg(test)]
mod record_limit_ipc_tests;

#[path = "agent/tests/terminal_recovery_ipc_tests.rs"]
#[cfg(test)]
mod terminal_recovery_ipc_tests;

#[path = "agent/tests/task_run_stop_ipc_tests.rs"]
#[cfg(test)]
mod task_run_stop_ipc_tests;

#[path = "agent/tests/creator_ipc_tests.rs"]
#[cfg(test)]
mod creator_ipc_tests;

#[path = "agent/tests/input_wait_ipc_tests.rs"]
#[cfg(test)]
mod input_wait_ipc_tests;

#[path = "agent/tests/admission_ipc_tests.rs"]
#[cfg(test)]
mod admission_ipc_tests;

#[path = "agent/tests/submission_from_below_ipc_tests.rs"]
#[cfg(test)]
mod submission_from_below_ipc_tests;

#[path = "agent/tests/decline_new_ipc_tests.rs"]
#[cfg(test)]
mod decline_new_ipc_tests;

#[path = "agent/tests/submission_place_ipc_tests.rs"]
#[cfg(test)]
mod submission_place_ipc_tests;

#[path = "agent/tests/workflow_run_ipc_tests.rs"]
#[cfg(test)]
mod workflow_run_ipc_tests;

#[path = "agent/tests/local_run_tests.rs"]
#[cfg(test)]
mod local_run_tests;

#[path = "agent/tests/left_network_tests.rs"]
#[cfg(test)]
mod left_network_tests;

#[path = "agent/tests/orphaned_run_tests.rs"]
#[cfg(test)]
mod orphaned_run_tests;

#[path = "agent/tests/host_scope_ipc_tests.rs"]
#[cfg(test)]
mod host_scope_ipc_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_agent::CompletionRejection;

    use super::*;

    #[test]
    fn a_rejected_completion_answers_with_its_reason_and_both_attempts() {
        let err = AgentError::CompletionRejected {
            task_id: "p".into(),
            attempt_id: Some("p#1".into()),
            current_attempt_id: Some("p#2".into()),
            reason: CompletionRejection::StaleAttempt,
        };
        let e = agent_err_to_response(json!(1), err).error.expect("error");
        assert_eq!(e.code, -32018);
        let data = e.data.expect("data");
        assert_eq!(data["reason"], json!("stale_attempt"));
        assert_eq!(data["attempt_id"], json!("p#1"));
        assert_eq!(data["current_attempt_id"], json!("p#2"));
    }
}
