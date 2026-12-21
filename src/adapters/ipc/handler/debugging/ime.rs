use serde_json::json;

use super::super::pipeline::params::{self, p_try};
use crate::runtime::engine::engine_access::EngineMut;
use crate::view::main::MainView;
use crate::view::main::keys::ime as window_ime;
use tasty_ipc::protocol::JsonRpcResponse;

/// IME 상태는 창마다 다르므로 MainView를 직접 받아 입력을 재현한다.
pub fn handle_ime_method(
    w: &mut MainView,
    engine: &mut EngineMut<'_>,
    method: &str,
    params: &serde_json::Value,
    id: serde_json::Value,
) -> JsonRpcResponse {
    match method {
        "surface.ime_enable" => handle_ime_enable(w, engine, id),
        "surface.ime_disable" => handle_ime_disable(w, engine, id),
        "surface.ime_preedit" => handle_ime_preedit(w, engine, params, id),
        "surface.ime_commit" => handle_ime_commit(w, engine, params, id),
        "surface.ime_status" => handle_ime_status(w, id),
        _ => JsonRpcResponse::method_not_found(id, method),
    }
}

fn handle_ime_enable(
    w: &mut MainView,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
) -> JsonRpcResponse {
    window_ime::handle_event(w, &engine.read(), winit::event::Ime::Enabled, false);
    JsonRpcResponse::success(id, json!({ "active": true }))
}

fn handle_ime_disable(
    w: &mut MainView,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
) -> JsonRpcResponse {
    window_ime::handle_event(w, &engine.read(), winit::event::Ime::Disabled, false);
    JsonRpcResponse::success(id, json!({ "active": false, "preedit_cleared": true }))
}

fn handle_ime_preedit(
    w: &mut MainView,
    engine: &mut EngineMut<'_>,
    params: &serde_json::Value,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let text = match params.get("text").and_then(|v| v.as_str()) {
        Some(t) => t.to_string(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'text' parameter"),
    };

    if text.is_empty() {
        window_ime::handle_event(
            w,
            &engine.read(),
            winit::event::Ime::Preedit(String::new(), None),
            false,
        );
        return JsonRpcResponse::success(id, json!({ "preedit_active": false }));
    }

    let cursor = p_try!(params::opt_int::<u64>(params, "cursor", &id))
        .map(|c| (c as usize, (c as usize) + text.len()));

    let text_for_response = text.clone();
    match window_ime::ipc_set_preedit(w, &engine.read(), text, cursor) {
        Some((anchor_col, anchor_row, surface_id)) => JsonRpcResponse::success(
            id,
            json!({
                "preedit_active": true,
                "text": text_for_response,
                "anchor_col": anchor_col,
                "anchor_row": anchor_row,
                "surface_id": surface_id,
            }),
        ),
        None => JsonRpcResponse::internal_error(id, "No focused terminal"),
    }
}

fn handle_ime_commit(
    w: &mut MainView,
    engine: &mut EngineMut<'_>,
    params: &serde_json::Value,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let text = match params.get("text").and_then(|v| v.as_str()) {
        Some(t) => t.to_string(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'text' parameter"),
    };

    window_ime::ipc_commit(w, &engine.read(), &text);

    JsonRpcResponse::success(id, json!({ "committed": true, "text": text }))
}

fn handle_ime_status(w: &MainView, id: serde_json::Value) -> JsonRpcResponse {
    let preedit_text = w.presentation.ime_preedit.as_ref().map(|p| p.text.as_str());
    JsonRpcResponse::success(
        id,
        json!({
            "active": w.presentation.ime_active,
            "preedit_text": preedit_text,
            "has_preedit": w.presentation.ime_preedit.is_some(),
        }),
    )
}
