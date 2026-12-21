//! 승인 요청의 현재 상태와 저장된 기록 조회.

use super::*;
use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use crate::app::services::AppServices;

pub fn handle_cancel(
    core: &mut crate::app::services::AppServices,
    _engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let req_id = match params.get("id").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => ApprovalId(s.to_string()),
        _ => return JsonRpcResponse::invalid_params(id, "Missing 'id'"),
    };
    // 권한 상승 요청은 응답과 마찬가지로 사용자만 취소한다.
    let host_elevation = core
        .approval_store
        .get(&req_id)
        .is_some_and(|r| r.request.host_elevation.is_some());
    if host_elevation && responder_from_caller(caller) != Responder::User {
        return map_error(id, ApprovalError::UserResponseRequired(req_id));
    }
    match core.cancel_approval(&req_id) {
        Ok(transition) => {
            let body = record_to_json(&transition.change.record);
            reply_after_record(core, id, transition, body)
        }
        Err(e) => map_error(id, e),
    }
}

/// 메인 루프를 막지 않도록 별도 워커에서 승인 결과를 기다린다.
/// timeout_ms가 0 또는 null이면 요청의 제한시간을 쓰고, 둘 다 없으면 계속 기다린다.
pub fn await_blocking(
    store: &ApprovalStore,
    memory: &tasty_memory::writer::MemoryAccess,
    rpc_id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let req_id = match params.get("id").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => ApprovalId(s.to_string()),
        _ => return JsonRpcResponse::invalid_params(rpc_id, "Missing 'id'"),
    };
    let timeout_ms = match p_try!(params::opt_int::<u64>(params, "timeout_ms", &rpc_id)) {
        Some(0) => None,
        Some(v) => Some(v),
        None => store.get(&req_id).and_then(|r| r.request.timeout_ms),
    };
    // 이 대기가 만료 전이를 적용했을 때만 App 기능이 그 기록을 제출하고 기다린다.
    let outcome =
        crate::app::approval::approval_records::await_approval(store, memory, &req_id, timeout_ms);
    match outcome {
        Ok(WaitOutcome::Responded {
            choice,
            by,
            comment,
        }) => JsonRpcResponse::success(
            rpc_id,
            json!({
                "outcome": "responded",
                "choice": choice,
                "by": by,
                "comment": comment,
            }),
        ),
        Ok(WaitOutcome::TimedOut { default_choice }) => JsonRpcResponse::success(
            rpc_id,
            json!({
                "outcome": "timed_out",
                "default_choice": default_choice,
            }),
        ),
        Ok(WaitOutcome::Cancelled) => {
            JsonRpcResponse::success(rpc_id, json!({ "outcome": "cancelled" }))
        }
        Err(e) => map_error(rpc_id, e),
    }
}

/// `approval.await` — 블로킹 대기를 워커로 돌린다. store 선택은 호출자 몫
/// (`agent::task::spawn_task_await` 와 같은 이유).
pub(crate) fn spawn_approval_await(
    store: std::sync::Arc<tasty_approval::ApprovalStore>,
    memory: tasty_memory::writer::MemoryAccess,
    rpc_id: Value,
    params: Value,
    response_tx: &std::sync::mpsc::SyncSender<JsonRpcResponse>,
) {
    let response_tx = response_tx.clone();
    std::thread::spawn(move || {
        let resp = await_blocking(&store, &memory, rpc_id, &params);
        tasty_ipc::server::send_response(&response_tx, resp);
    });
}

pub fn handle_get(
    core: &AppServices,
    _engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let req_id = match params.get("id").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => ApprovalId(s.to_string()),
        _ => return JsonRpcResponse::invalid_params(id, "Missing 'id'"),
    };
    match core.approval_store.get(&req_id) {
        Some(rec) => JsonRpcResponse::success(id, record_to_json(&rec)),
        None => JsonRpcResponse::success(id, Value::Null),
    }
}

/// `approval.list` — 전체 record. 필터: `state` (pending|responded|timed_out|cancelled|terminal),
/// `workspace_id`.
pub fn handle_list(
    core: &AppServices,
    _engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let state_filter = params.get("state").and_then(|v| v.as_str());
    let workspace_filter = match crate::adapters::ipc::handler::pipeline::params::optional_u32(
        params,
        "workspace_id",
        &id,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    };

    let mut records = core.approval_store.list();
    if let Some(f) = state_filter {
        records.retain(|r| {
            use tasty_approval::ApprovalState as S;
            match (f, &r.state) {
                ("pending", S::Pending) => true,
                ("responded", S::Responded { .. }) => true,
                ("timed_out", S::TimedOut { .. }) => true,
                ("cancelled", S::Cancelled { .. }) => true,
                ("terminal", s) => s.is_terminal(),
                _ => false,
            }
        });
    }
    if let Some(wid) = workspace_filter {
        records.retain(|r| r.request.workspace_id == Some(wid));
    }
    records.sort_by_key(|r| r.request.created_at);
    let arr: Vec<Value> = records.iter().map(record_to_json).collect();
    JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
}

/// `approval.history` — 영속 기록 조회. memory 에서 모든 scope 의 approval 항목을
/// 읽어 필터링한다. 필터: `since`/`until` (unix ms, memory updated_at 기준),
/// `workspace_id`, `requester_id`, `decision`, `state`, `limit`.
///
/// 응답: `{ entries: [...], count, returned }`.
pub fn handle_history(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let since = p_try!(params::opt_i64(params, "since", &id));
    let until = p_try!(params::opt_i64(params, "until", &id));
    let workspace_filter = match crate::adapters::ipc::handler::pipeline::params::optional_u32(
        params,
        "workspace_id",
        &id,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let requester_filter = params
        .get("requester_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let decision_filter = params
        .get("decision")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let state_filter = params
        .get("state")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let limit = p_try!(params::opt_int::<usize>(params, "limit", &id));

    // 여러 scope를 writer 안에서 한 번에 읽어 같은 시점의 기록을 본다.
    core.reply_unit(
        id,
        crate::adapters::ipc::handler::pipeline::deferred::params_bytes(params),
        move |s| {
            crate::app::approval::approval_records::stored_records(
                s,
                workspace_filter,
                since,
                until,
            )
        },
        move |_, id, result| {
            let mut collected = match result {
                Ok(records) => records,
                Err(e) => {
                    return JsonRpcResponse::error(
                        id,
                        -32603,
                        format!("memory scopes failed: {e}"),
                    );
                }
            };
            if let Some(ref rid) = requester_filter {
                collected.retain(|r| match &r.request.requester {
                    tasty_approval::Requester::User => rid == "user",
                    tasty_approval::Requester::Plugin { id } => id == rid,
                    tasty_approval::Requester::Agent { id } => id == rid,
                });
            }
            if let Some(ref decision) = decision_filter {
                collected.retain(|r| match &r.state {
                    tasty_approval::ApprovalState::Responded { choice, .. } => choice == decision,
                    _ => false,
                });
            }
            if let Some(ref sf) = state_filter {
                use tasty_approval::ApprovalState as S;
                collected.retain(|r| {
                    matches!(
                        (sf.as_str(), &r.state),
                        ("pending", S::Pending)
                            | ("responded", S::Responded { .. })
                            | ("timed_out", S::TimedOut { .. })
                            | ("cancelled", S::Cancelled { .. })
                    ) || (sf == "terminal" && r.state.is_terminal())
                });
            }

            collected.sort_by(|a, b| {
                let ta = transition_at(&a.state).unwrap_or(a.request.created_at);
                let tb = transition_at(&b.state).unwrap_or(b.request.created_at);
                tb.cmp(&ta)
            });

            let total = collected.len();
            if let Some(n) = limit {
                collected.truncate(n);
            }
            let returned = collected.len();
            let arr: Vec<Value> = collected.iter().map(record_to_json).collect();
            JsonRpcResponse::success(
                id,
                json!({ "entries": arr, "count": total, "returned": returned }),
            )
        },
    )
}
