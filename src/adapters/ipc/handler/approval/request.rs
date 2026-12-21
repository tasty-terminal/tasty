//! 승인 요청 생성.

use super::*;
use crate::adapters::ipc::handler::pipeline::params::{self, p_try};

pub fn handle_request(
    core: &mut crate::app::services::AppServices,
    window: &mut dyn crate::ipc::window_port::IpcWindow,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let title = match params.get("title").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => return JsonRpcResponse::invalid_params(id, "Missing or empty 'title'"),
    };
    let body = params
        .get("body")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let choices: Vec<ApprovalChoice> = match params.get("choices") {
        None => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                let key = match v.get("key").and_then(|x| x.as_str()) {
                    Some(k) if !k.is_empty() => k.to_string(),
                    _ => {
                        return JsonRpcResponse::invalid_params(
                            id,
                            "each choice requires 'key' string",
                        );
                    }
                };
                let label = v
                    .get("label")
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| key.clone());
                let destructive = v
                    .get("destructive")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                out.push(ApprovalChoice {
                    key,
                    label,
                    destructive,
                });
            }
            out
        }
        Some(_) => return JsonRpcResponse::invalid_params(id, "'choices' must be an array"),
    };

    let default_choice = params
        .get("default_choice")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let timeout_ms = p_try!(params::opt_int::<u64>(params, "timeout_ms", &id));

    let severity = match params.get("severity").and_then(|v| v.as_str()) {
        None => Severity::Info,
        Some(s) => match parse_severity(s) {
            Some(sev) => sev,
            None => {
                return JsonRpcResponse::invalid_params(
                    id,
                    format!("invalid severity '{s}' (info|warn|danger)"),
                );
            }
        },
    };

    let surface_id = match crate::adapters::ipc::handler::pipeline::params::optional_u32(
        params,
        "surface_id",
        &id,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    };

    // workspace_id, surface 소속, 활성 workspace 순으로 선택한다.
    // 대상이 없는 요청의 활성 workspace 기본값은 호환을 위해 유지한다(docs/design/policies/focus.md).
    let targeted_workspace = match crate::adapters::ipc::handler::pipeline::params::optional_u32(
        params,
        "workspace_id",
        &id,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    }
    .or_else(|| {
        surface_id
            .and_then(|sid| engine.find_workspace_index_for_surface(sid))
            .map(|(idx, _)| {
                engine
                    .workspace_at(idx)
                    .expect("workspace index is valid")
                    .id
            })
    });
    let workspace_id = targeted_workspace.or_else(|| {
        engine
            .workspace_at(window.active_workspace_index(engine))
            .map(|ws| ws.id)
    });
    // 활성 workspace 기본값으로 놓인 승인의 알림은 그 workspace에 속하지 않는다.
    #[cfg(feature = "gui")]
    let belonging = if targeted_workspace.is_some() {
        crate::app::command::NotificationBelonging::Workspace
    } else {
        crate::app::command::NotificationBelonging::Placed
    };

    let metadata = params.get("metadata").cloned().unwrap_or(Value::Null);
    // 권한 상승 요청은 host 만 만든다. 같은 kind 를 흉내 낸 요청은 사용자를 속일 수 있으므로 받지 않는다.
    if metadata.get("kind").and_then(|v| v.as_str()) == Some(ELEVATION_KIND) {
        return map_error(
            id,
            ApprovalError::InvalidRequest(format!(
                "metadata.kind '{ELEVATION_KIND}' is reserved for host-issued requests"
            )),
        );
    }

    let req = ApprovalRequest {
        id: ApprovalId::generate(),
        requester: requester_from_caller(caller),
        workspace_id,
        surface_id,
        title,
        body,
        choices,
        default_choice,
        timeout_ms,
        severity,
        created_at: 0,
        metadata,
        host_elevation: None,
    };

    match core.request_approval(req) {
        Ok(transition) => {
            let record = &transition.change.record;
            #[cfg(feature = "gui")]
            window.enqueue_approval_popup(engine, record, belonging);
            let body = json!({
                "id": record.request.id,
                "record": record_to_json(record),
            });
            reply_after_record(core, id, transition, body)
        }
        Err(e) => map_error(id, e),
    }
}
