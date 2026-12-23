//! 단발 reduce(`agent.task_reduce`).

use serde_json::{Value, json};
use tasty_agent::{
    AgentError, ReducerStrategy, TaskId, extract_paths, reduce_with_custom, run_custom_shell,
};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::{agent_err_to_response, reply_task};
use crate::app::services::AppServices;
use crate::runtime::engine::engine_access::EngineMut;

pub fn handle_task_reduce(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match super::workspace_or_workflow(core, params, &id) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let inputs: Vec<TaskId> = match params.get("inputs").and_then(|v| v.as_array()) {
        Some(arr) if !arr.is_empty() => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => {
            return JsonRpcResponse::invalid_params(
                id,
                "Missing or empty 'inputs' (array of task ids)",
            );
        }
    };
    let strategy_val = match params.get("strategy") {
        Some(v) => v.clone(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'strategy'"),
    };
    let strategy: ReducerStrategy = match serde_json::from_value(strategy_val) {
        Ok(s) => s,
        Err(e) => {
            return JsonRpcResponse::invalid_params(id, format!("invalid 'strategy': {e}"));
        }
    };
    let runs_a_shell = matches!(strategy, ReducerStrategy::Custom { .. });
    let extract_path = params
        .get("extract_path")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let scope = engine.task_scope.clone();
    // 경로가 없는 입력도 버리지 않고 null과 경고로 남긴 뒤 나머지를 합친다.
    let combine = move |collected: Vec<_>| {
        let (collected, warnings) = extract_paths(&collected, extract_path.as_deref());
        reduce_with_custom(&strategy, &collected, run_custom_shell)
            .map(|value| json!({ "value": value, "warnings": warnings }))
    };
    if runs_a_shell {
        let tasks = core.tasks.clone();
        return reduce_in_thread(core, id, move || {
            combine(tasks.task_reduce_collect(&scope, workspace_id, &inputs)?)
        });
    }
    reply_task(
        core,
        id,
        params,
        move |tx| tx.task_reduce_collect(&scope, workspace_id, &inputs),
        move |_, id, collected| match combine(collected) {
            Ok(value) => JsonRpcResponse::success(id, value),
            Err(e) => agent_err_to_response(id, e),
        },
    )
}

/// custom 전략의 셸은 언제 끝날지 모르므로 메인 루프가 기다리지 않는다. 모으기부터 별도 스레드에서 하고
/// 메인 루프는 답만 전한다.
fn reduce_in_thread(
    core: &AppServices,
    id: Value,
    reduce: impl FnOnce() -> Result<Value, AgentError> + Send + 'static,
) -> JsonRpcResponse {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = core.reply_wake();
    let spawned = std::thread::Builder::new()
        .name("agent-custom-reduce".into())
        .spawn(move || {
            if tx.send(reduce()).is_err() {
                tracing::debug!("the caller of a custom reduce left before it ended");
            }
            wake();
        });
    if let Err(error) = spawned {
        return JsonRpcResponse::internal_error(
            id,
            format!("could not start the reduce thread: {error}"),
        );
    }
    let reply_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(reduced) => Some(reduced),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                AgentError::InvalidArgument("the reduce ended without a result".into()),
            )),
        },
        move |_, reduced| match reduced {
            Ok(value) => JsonRpcResponse::success(reply_id, value),
            Err(error) => agent_err_to_response(reply_id, error),
        },
    )
}
