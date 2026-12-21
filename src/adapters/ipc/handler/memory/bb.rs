//! `memory.bb.*` (blackboard) IPC handlers.

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use serde_json::{Value, json};
use tasty_memory::blackboard;

use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::{entry_to_json, map_error_ref, parse_value, require_str, require_workspace_id};

pub fn handle_bb_create(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let schema = params.get("schema").cloned();
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_create(s, &owner, workspace_id, &name, schema.clone()),
        |core, id, result| match result {
            Ok(version) => super::written(core, id, json!({ "ok": true, "version": version })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_put(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let field = match require_str(params, "field", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let value = match parse_value(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let cas = p_try!(params::opt_int::<u64>(params, "cas", &id));
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_put(s, &owner, workspace_id, &name, &field, &value, cas),
        |core, id, result| match result {
            Ok(version) => super::written(core, id, json!({ "ok": true, "version": version })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_get(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let field = match require_str(params, "field", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_get(s, workspace_id, &name, &field),
        |_, id, result| match result {
            Ok(Some(entry)) => JsonRpcResponse::success(id, entry_to_json(&entry)),
            Ok(None) => JsonRpcResponse::success(id, Value::Null),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_get_all(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_get_all(s, workspace_id, &name),
        |_, id, result| match result {
            Ok(entries) => {
                let arr: Vec<Value> = entries.iter().map(entry_to_json).collect();
                JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_get_meta(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_get_meta(s, workspace_id, &name),
        |_, id, result| match result {
            Ok(Some(entry)) => JsonRpcResponse::success(id, entry_to_json(&entry)),
            Ok(None) => JsonRpcResponse::success(id, Value::Null),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_delete_field(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let field = match require_str(params, "field", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let cas = p_try!(params::opt_int::<u64>(params, "cas", &id));
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_delete_field(s, &owner, workspace_id, &name, &field, cas),
        |core, id, result| match result {
            Ok(()) => super::written(core, id, json!({ "ok": true })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_delete(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_delete(s, &owner, workspace_id, &name),
        |core, id, result| match result {
            Ok(removed) => super::written(core, id, json!({ "ok": true, "removed": removed })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_list(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_list(s, workspace_id),
        |_, id, result| match result {
            Ok(names) => {
                JsonRpcResponse::success(id, json!({ "names": names, "count": names.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_exists(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_exists(s, workspace_id, &name),
        |_, id, result| match result {
            Ok(exists) => JsonRpcResponse::success(id, json!({ "exists": exists })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_snapshot(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let snapshot_id = match require_str(params, "snapshot_id", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_snapshot(s, &owner, workspace_id, &name, &snapshot_id),
        |core, id, result| match result {
            Ok(version) => super::written(core, id, json!({ "ok": true, "version": version })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_snapshot_get(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let snapshot_id = match require_str(params, "snapshot_id", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_snapshot_get(s, workspace_id, &name, &snapshot_id),
        |_, id, result| match result {
            Ok(Some(snap)) => match serde_json::to_value(&snap) {
                Ok(v) => JsonRpcResponse::success(id, v),
                Err(e) => JsonRpcResponse::internal_error(id, format!("serialize: {e}")),
            },
            Ok(None) => JsonRpcResponse::success(id, Value::Null),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_snapshot_list(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_snapshot_list(s, workspace_id, &name),
        |_, id, result| match result {
            Ok(ids) => {
                JsonRpcResponse::success(id, json!({ "snapshot_ids": ids, "count": ids.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_snapshot_delete(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let snapshot_id = match require_str(params, "snapshot_id", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_snapshot_delete(s, &owner, workspace_id, &name, &snapshot_id),
        |core, id, result| match result {
            Ok(()) => super::written(core, id, json!({ "ok": true })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_bb_snapshot_restore(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match require_workspace_id(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let name = match require_str(params, "name", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let snapshot_id = match require_str(params, "snapshot_id", &id) {
        Ok(s) => s.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |s| blackboard::bb_snapshot_restore(s, &owner, workspace_id, &name, &snapshot_id),
        |core, id, result| match result {
            Ok(restored) => super::written(core, id, json!({ "ok": true, "restored": restored })),
            Err(e) => map_error_ref(id, e),
        },
    )
}
