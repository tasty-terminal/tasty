//! 승인 요청의 호출자 변환과 IPC 응답. 기록의 key·scope·직렬화와 저장은
//! [`crate::app::approval::approval_records`]가 맡는다.

use serde_json::{Value, json};
use tasty_approval::{
    ApprovalChoice, ApprovalError, ApprovalId, ApprovalRecord, ApprovalRequest, ApprovalStore,
    Requester, Responder, Severity, WaitOutcome,
};
use tasty_memory::{MemoryValue, PutOpts, Scope};

use crate::app::approval::approval_records::{ApprovalTransition, RecordReceipt};
use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

pub(super) fn requester_from_caller(caller: &CallerContext) -> Requester {
    match caller {
        CallerContext::Local { .. } => Requester::User,
        CallerContext::Plugin { plugin_id, .. } => Requester::Plugin {
            id: plugin_id.clone(),
        },
        CallerContext::Agent { agent_id, .. } => Requester::Plugin {
            id: agent_id.clone(),
        },
    }
}

pub(super) fn responder_from_caller(caller: &CallerContext) -> Responder {
    match caller {
        CallerContext::Local { .. } => Responder::User,
        CallerContext::Plugin { plugin_id, .. } => Responder::Agent {
            id: plugin_id.clone(),
        },
        CallerContext::Agent { agent_id, .. } => Responder::Agent {
            id: agent_id.clone(),
        },
    }
}

pub(super) fn parse_severity(s: &str) -> Option<Severity> {
    match s {
        "info" => Some(Severity::Info),
        "warn" => Some(Severity::Warn),
        "danger" => Some(Severity::Danger),
        _ => None,
    }
}

pub(super) fn map_error(id: Value, err: ApprovalError) -> JsonRpcResponse {
    use ApprovalError::*;
    match err {
        NotFound(s) => JsonRpcResponse::error(id, -32004, format!("not_found: {s}")),
        AlreadyResponded(aid) => {
            JsonRpcResponse::error(id, -32010, format!("already_responded: {aid}"))
        }
        SelfResponse => JsonRpcResponse::error(id, -32011, "self_response_forbidden"),
        UserResponseRequired(aid) => {
            JsonRpcResponse::error(id, -32019, format!("user_response_required: {aid}"))
        }
        InvalidChoice(c) => JsonRpcResponse::invalid_params(id, format!("invalid_choice: {c}")),
        InvalidRequest(m) => JsonRpcResponse::invalid_params(id, format!("invalid_request: {m}")),
        TimedOut => JsonRpcResponse::error(id, -32012, "timed_out"),
        Cancelled => JsonRpcResponse::error(id, -32013, "cancelled"),
        // 요청 형식 오류가 아닌 상태 변경 실패다. 원인은 store에서 기록한다.
        StorePoisoned => JsonRpcResponse::error(id, -32014, "store_poisoned"),
    }
}

/// App이 제출한 기록이 끝난 뒤 `body`로 응답한다. 기록 실패는 경고만 남기고 응답은 그대로
/// 보낸다. writer가 접수하지 않았으면 그 거절로 응답한다.
pub(super) fn reply_after_record(
    core: &AppServices,
    id: Value,
    transition: ApprovalTransition,
    body: Value,
) -> JsonRpcResponse {
    match transition.record {
        RecordReceipt::Accepted(ticket) => {
            let record_id = transition.change.record.request.id;
            let reply_id = id.clone();
            core.reply_with_ticket(id, ticket, move |core, completion| {
                if let Err(failure) = tasty_memory::writer::settle(completion) {
                    tracing::warn!("approval: memory put failed for {record_id}: {failure:?}");
                }
                crate::adapters::ipc::handler::memory::written(core, reply_id, body)
            })
        }
        RecordReceipt::Refused(error) => {
            crate::adapters::ipc::handler::pipeline::deferred::submit_error_response(id, &error)
        }
        RecordReceipt::Skipped => crate::adapters::ipc::handler::memory::written(core, id, body),
    }
}

pub(super) fn record_to_json(record: &ApprovalRecord) -> Value {
    serde_json::to_value(record).unwrap_or(Value::Null)
}

/// 권한 요청 레코드를 호출자가 조회할 수 있도록 공통 error.data를 만든다.
pub(crate) fn elevation_error_data(
    record: &ApprovalRecord,
    permission: &str,
    method: &str,
) -> Value {
    json!({
        "kind": ELEVATION_KIND,
        "approval_id": record.request.id,
        "permission": permission,
        "method": method,
    })
}

/// host 가 발행한 권한 상승 요청의 metadata kind. 공개 `approval.request` 는 이 값을 받지 않는다.
pub(super) const ELEVATION_KIND: &str = "capability_elevation";

/// `approve` 응답이 부여하는 권한의 유효 시간(1시간).
const GRANT_TTL_SECS: u64 = 3600;

/// 창 없이 권한 요청을 만든다. GUI 호출자는 publish_capability_elevation으로 팝업도 연다.
pub(crate) fn publish_capability_elevation_at(
    core: &mut crate::app::services::AppServices,
    workspace_id: Option<u32>,
    agent_id: &str,
    method: &str,
    permission: &str,
    reason: Option<&str>,
) -> Option<ApprovalRecord> {
    // 이미 같은 agent+permission 으로 host 가 발행한 Pending elevation 이 있으면 재사용.
    if let Some(existing) = core.approval_store.list().into_iter().find(|r| {
        matches!(r.state, tasty_approval::ApprovalState::Pending)
            && r.request
                .host_elevation
                .as_ref()
                .is_some_and(|e| e.agent_id == agent_id && e.permission == permission)
    }) {
        return Some(existing);
    }

    // approve → 기본 TTL (1시간), approve_permanently → 무기한.
    // grant_ttl_secs metadata 는 respond 핸들러가 grant_permission ttl 로 사용.
    let metadata = json!({
        "kind": ELEVATION_KIND,
        "agent_id": agent_id,
        "method": method,
        "permission": permission,
        "reason": reason,
        "grant_ttl_secs": GRANT_TTL_SECS,
    });

    let title = format!("Capability request: {permission}");
    let body = Some(format!(
        "Agent '{agent_id}' requires '{permission}' to call '{method}'.{}",
        match reason {
            Some(r) => format!(" Reason: {r}"),
            None => String::new(),
        }
    ));

    let req = ApprovalRequest {
        id: ApprovalId::generate(),
        requester: Requester::Plugin {
            id: agent_id.to_string(),
        },
        workspace_id,
        surface_id: None,
        title,
        body,
        choices: vec![
            ApprovalChoice::approve(),
            ApprovalChoice {
                key: "approve_permanently".to_string(),
                label: "Approve permanently".to_string(),
                destructive: false,
            },
            ApprovalChoice::deny(),
        ],
        default_choice: Some("deny".to_string()),
        timeout_ms: None,
        severity: Severity::Warn,
        created_at: 0,
        metadata,
        host_elevation: Some(tasty_approval::HostElevation {
            agent_id: agent_id.to_string(),
            permission: permission.to_string(),
            grant_ttl_secs: Some(GRANT_TTL_SECS),
        }),
    };

    match core.request_approval(req) {
        Ok(transition) => {
            transition.record.detach(core.memory_access());
            Some(transition.change.record)
        }
        Err(e) => {
            tracing::warn!("capability elevation publish failed: {e}");
            None
        }
    }
}

/// 창을 가진 경계용 — [`publish_capability_elevation_at`] 에 팝업 enqueue 를 더한다.
pub(crate) fn publish_capability_elevation(
    core: &mut crate::app::services::AppServices,
    window: &mut crate::ipc::request_scope::GateScope,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    agent_id: &str,
    method: &str,
    permission: &str,
    reason: Option<&str>,
) -> Option<ApprovalRecord> {
    let workspace_id = engine
        .workspace_at(window.active_workspace_index(engine))
        .map(|ws| ws.id);
    let record =
        publish_capability_elevation_at(core, workspace_id, agent_id, method, permission, reason)?;
    // 요청자 문맥에 대상이 없어 활성 workspace에 놓일 뿐이다.
    #[cfg(feature = "gui")]
    window.enqueue_approval_popup(&record, crate::app::command::NotificationBelonging::Placed);
    Some(record)
}

/// 완료 상태의 전이 시각을 반환한다. Pending에는 시각이 없다.
pub(super) fn transition_at(state: &tasty_approval::ApprovalState) -> Option<u64> {
    use tasty_approval::ApprovalState as S;
    match state {
        S::Pending => None,
        S::Responded { at, .. } | S::TimedOut { at, .. } | S::Cancelled { at, .. } => Some(*at),
    }
}

use crate::app::approval::approval_records::SUMMARY_KEY;

mod read;
mod request;
mod respond;
mod summary;

pub(crate) use read::spawn_approval_await;
pub use read::{handle_cancel, handle_get, handle_history, handle_list};
pub use request::handle_request;
pub use respond::handle_respond;
pub use summary::{handle_summary_get, handle_summary_set};

#[cfg(test)]
#[path = "approval/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "approval/tests/writer_tests.rs"]
mod writer_tests;

#[cfg(test)]
#[path = "approval/tests/elevation_guard_tests.rs"]
mod elevation_guard_tests;

#[cfg(test)]
#[path = "approval/tests/elevation_responder_tests.rs"]
mod elevation_responder_tests;
