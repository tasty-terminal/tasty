//! agent.*의 인자를 읽고 협업 기능의 결과를 IPC 응답으로 변환한다.
//! 저장소 조립과 workspace별 영속 처리는 src/core/agent/의 AppServices 메서드가 맡는다.
//! task 실행은 별도의 작업 러너가 담당한다.

use serde_json::Value;
use tasty_agent::{AgentError, TaskId};

use tasty_ipc::protocol::JsonRpcResponse;

/// 회차에 묶인 결과 쓰기(완료 보고·결과 제출)를 거절했다. approval.* 의 `-32014`(store_poisoned)와
/// 뜻이 달라 따로 둔다. 도메인 코드 표는 docs/dev-guide/api-conventions.md 에 있다.
const AGENT_ATTEMPT_REJECTED: i32 = -32018;
/// 입력 대기의 답을 받지 않았다.
const AGENT_ANSWER_REFUSED: i32 = -32025;
/// workflow 실행이 실행 task 에 대한 명령이나 실행 단위 삭제를 받지 않았다.
const AGENT_WORKFLOW_REFUSED: i32 = -32023;

pub(super) fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map(|value| value as u64)
        .unwrap_or(0)
}

pub(super) fn workspace_id_param(params: &Value, id: &Value) -> Result<u32, JsonRpcResponse> {
    super::pipeline::params::require_u32(params, "workspace_id", id)
}

/// 제출한 task 가 기록에 갖는 workspace 인 이 호스트의 workflow workspace. 제출은 workspace 를 지정하지
/// 않는다. `workspace_id` 가 적혀 있으면 무시하지 않고 거절한다.
pub(super) fn submit_workspace(
    core: &crate::app::services::AppServices,
    params: &Value,
    id: &Value,
) -> Result<u32, JsonRpcResponse> {
    if params.get("workspace_id").is_some() {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "'workspace_id' is not accepted: every task runs in the workflow workspace of this \
             host, so a submission names no workspace",
        ));
    }
    core.tasks
        .workflow_workspace_for_submission()
        .ok_or_else(|| JsonRpcResponse::invalid_params(id.clone(), WORKFLOW_WORKSPACE_NOT_READY))
}

const WORKFLOW_WORKSPACE_NOT_READY: &str = "the workflow workspace of this host is not ready";

/// 이 호스트의 workflow workspace. 아직 준비되지 않았으면 그 사실로 거절한다.
pub(super) fn workflow_workspace(
    core: &crate::app::services::AppServices,
    id: &Value,
) -> Result<u32, JsonRpcResponse> {
    core.tasks
        .workflow_workspace()
        .ok_or_else(|| JsonRpcResponse::invalid_params(id.clone(), WORKFLOW_WORKSPACE_NOT_READY))
}

/// 조회·정리할 workspace. 적지 않으면 이 호스트의 workflow workspace 다.
pub(super) fn workspace_or_workflow(
    core: &crate::app::services::AppServices,
    params: &Value,
    id: &Value,
) -> Result<u32, JsonRpcResponse> {
    match params.get("workspace_id") {
        None | Some(Value::Null) => workflow_workspace(core, id),
        Some(_) => workspace_id_param(params, id),
    }
}

/// 조회할 workspace. 요청이 하나를 지정했으면 그것이고, 아니면 task 를 지정받은 workspace 전체다
/// (지금 없는 workspace 포함).
pub(super) fn designated_workspaces(
    tx: &mut tasty_task_runtime::TaskTx<'_>,
    scope: &tasty_task_runtime::TaskScope,
    requested: Option<u32>,
) -> Result<Vec<u32>, AgentError> {
    match requested {
        Some(workspace) => Ok(vec![workspace]),
        None => tx.task_workspaces(scope),
    }
}

/// 이전 버전이 workspace 저장 범위에 남긴 끝나지 않은 task 기록이 있으면 응답에 그 사실 한 줄을
/// 싣는다. 그 기록은 목록에 나오지 않고 실행되지 않는다.
pub(super) fn with_legacy_notice(
    core: &crate::app::services::AppServices,
    mut response: JsonRpcResponse,
) -> JsonRpcResponse {
    let count = core.tasks.legacy_unfinished();
    if count != 0
        && let Some(Value::Object(result)) = response.result.as_mut()
    {
        result.insert(
            "legacy_notice".into(),
            Value::from(format!(
                "{count} unfinished task record(s) written by an earlier version remain in \
                 workspace storage; they are not listed, run or deleted"
            )),
        );
    }
    response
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
        DependencyCycle(_)
        | UnknownDependency(_)
        | InvalidArgument(_)
        | InvalidTransition { .. } => JsonRpcResponse::invalid_params(id, msg),
        AlreadyTerminal(_) => JsonRpcResponse::error(id, -32008, msg),
        TaskReferenced { referenced_by, .. } => JsonRpcResponse::error_with_data(
            id,
            -32010,
            msg,
            serde_json::json!({ "referenced_by": referenced_by }),
        ),
        TaskRunning(_) => JsonRpcResponse::error(id, -32011, msg),
        // workflow 실행이 요청을 받지 않았다. 사유와 실행·job·task 로 호출자가 다음 행동을 정한다.
        WorkflowRefused {
            run_id,
            job_id,
            task_id,
            reason,
            ..
        } => JsonRpcResponse::error_with_data(
            id,
            AGENT_WORKFLOW_REFUSED,
            msg,
            serde_json::json!({
                "reason": reason,
                "run_id": run_id,
                "job_id": job_id,
                "task_id": task_id,
            }),
        ),
        // 요청의 durability 를 고치면 받는다. 대체 모드의 원인을 함께 싣는다.
        StoreNotDurable { cause } => JsonRpcResponse::error_with_data(
            id,
            -32602,
            msg,
            serde_json::json!({"location": "/durability", "store_durable": false, "cause": cause}),
        ),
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
        // 레코드는 이미 써서 그래프가 활성일 수 있다. 호출자가 남은 task 를 찾을 수 있게 graph_id 를 싣는다.
        GraphPartiallyActivated { graph_id, source } => JsonRpcResponse::error_with_data(
            id,
            -32603,
            msg,
            serde_json::json!({
                "graph_id": graph_id,
                "possibly_active": true,
                "cause": source.to_string(),
            }),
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

pub(super) fn escape_dot(s: &str) -> String {
    s.replace('"', "\\\"").replace('\n', " ")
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
mod input_wait;
pub(crate) mod pool;
mod ratelimit;
mod report;
pub(crate) mod task;
mod task_graph_submit;
mod task_graph_view;
mod workflow_run;

pub use agent_turn::*;
pub use barrier::*;
pub use input_wait::{handle_task_answer, handle_task_await_input, handle_task_input_state};
pub use ratelimit::*;
pub use report::*;
pub use task::*;
pub use task_graph_submit::*;
pub use workflow_run::{handle_workflow_delete, handle_workflow_submit};

#[path = "agent/tests/postprocess_ipc_tests.rs"]
#[cfg(test)]
mod postprocess_ipc_tests;

#[path = "agent/tests/report_ipc_tests.rs"]
#[cfg(test)]
mod report_ipc_tests;

#[path = "agent/tests/pool_request_ipc_tests.rs"]
#[cfg(test)]
mod pool_request_ipc_tests;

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

#[path = "agent/tests/workflow_run_ipc_tests.rs"]
#[cfg(test)]
mod workflow_run_ipc_tests;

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
