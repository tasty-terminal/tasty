//! 사용자 입력을 재현하는 플러그인 팝업 IPC. 디버그 빌드에서만 제공한다.

#![cfg(debug_assertions)]

use serde_json::json;

use crate::plugin::PluginManager;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_plugin_protocol::popup_decl::PopupKeyboard;

pub fn handle_list(
    mgr: Option<&PluginManager>,
    id: serde_json::Value,
    surface_of: impl Fn(u64) -> Option<u32>,
) -> JsonRpcResponse {
    let Some(mgr) = mgr else {
        return JsonRpcResponse::success(id, json!({ "contributes": [], "instances": [] }));
    };
    let contributes: Vec<_> = mgr
        .declared_popup_keys()
        .into_iter()
        .map(|(plugin_id, popup_id)| {
            json!({
                "plugin_id": plugin_id,
                "popup_id": popup_id,
                "trigger": { "kind": "ipc" },
            })
        })
        .collect();
    let instances: Vec<_> = mgr
        .popup_instances()
        .map(|(inst_id, inst)| {
            json!({
                "instance_id": inst_id,
                "plugin_id": inst.plugin_id,
                "popup_id": inst.popup_id,
                // 호스트 팝업과 같은 순번을 써 겹침 순서를 비교할 수 있다. 키를 받지 않는 팝업은 host와 같이 0이다.
                // 같은 id를 다시 선언해도 열린 인스턴스는 연 때의 선언을 유지한다.
                "z_seq": match inst.contribute.layout.keyboard {
                    PopupKeyboard::None => 0,
                    _ => inst.z_seq,
                },
                "scope": match inst.contribute.scope {
                    crate::plugin::manifest::PopupScopeDecl::Window => "window",
                    crate::plugin::manifest::PopupScopeDecl::Workspace => "workspace",
                    crate::plugin::manifest::PopupScopeDecl::Pane => "pane",
                    crate::plugin::manifest::PopupScopeDecl::Tab => "tab",
                    crate::plugin::manifest::PopupScopeDecl::Surface => "surface",
                },
                "scope_surface": surface_of(inst_id),
            })
        })
        .collect();
    JsonRpcResponse::success(
        id,
        json!({ "contributes": contributes, "instances": instances }),
    )
}

/// `debug.popup.open` — `{ plugin_id, popup_id, surface_id?, context? }`로 popup 인스턴스 강제 open.
/// surface 선언 popup은 `surface_id`로 대상을 결속한다. 없거나 없는 surface를 가리키면 열지 않고 -32602다.
#[cfg(feature = "gui")]
pub fn handle_open(
    mgr: Option<&mut PluginManager>,
    id: serde_json::Value,
    params: &serde_json::Value,
    surface_exists: impl Fn(u32) -> bool,
) -> JsonRpcResponse {
    let Some(plugin_id) = params.get("plugin_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'plugin_id' parameter");
    };
    let Some(popup_id) = params.get("popup_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'popup_id' parameter");
    };
    let context = params
        .get("context")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let surface_id = match super::super::pipeline::params::read_int::<u32>(params, "surface_id") {
        Ok(sid) => sid,
        Err(msg) => return JsonRpcResponse::invalid_params(id, msg),
    };
    if let Some(sid) = surface_id
        && !surface_exists(sid)
    {
        return JsonRpcResponse::invalid_params(id, format!("surface {sid} not found"));
    }
    let Some(mgr) = mgr else {
        return JsonRpcResponse::error(id, -32002, "plugin manager not initialized");
    };
    if surface_id.is_none()
        && crate::plugin_bridge::popup_scope::declared_popup_scope(mgr, plugin_id, popup_id)
            == Some(crate::plugin::manifest::PopupScopeDecl::Surface)
    {
        return JsonRpcResponse::error(
            id,
            -32602,
            format!(
                "popup '{plugin_id}/{popup_id}' is declared with surface scope; surface_id required"
            ),
        );
    }
    // 에이전트가 연 팝업은 passive 다(`popup_scope::opened_by_user`의 `Agent`). 창의 포커스 노드를 바꾸지 않고,
    // 덮는 팝업이면 창의 포커스 정규화가 포커스 노드로 한다. `keyboard: none`으로 선언한 팝업은 범위를 덮어도 포커스
    // 노드가 되지 않는다.
    match mgr.open_popup_instance(plugin_id, popup_id, context) {
        Some(instance_id) => {
            let user_opened = crate::plugin_bridge::popup_scope::opened_by_user(
                crate::plugin_bridge::popup_scope::PopupOpener::Agent,
            );
            JsonRpcResponse::success(
                id,
                json!({ "instance_id": instance_id, "user_opened": user_opened }),
            )
        }
        None => JsonRpcResponse::error(
            id,
            -32602,
            format!("popup '{plugin_id}/{popup_id}' not found or plugin not running"),
        ),
    }
}

// 닫기는 App::enqueue_plugin_popup_close를 통해 렌더의 닫기 큐에 넣어야 자식 피커도 정리된다.
// 헤드리스는 목록 조회만 제공한다. 닫기 경로가 없어 열기를 허용하지 않는다.

#[cfg(all(test, feature = "gui"))]
#[path = "tests/popup_tests.rs"]
mod tests;
