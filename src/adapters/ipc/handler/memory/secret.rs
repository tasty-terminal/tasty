//! `memory.secret.*` IPC handlers (secret 영역).

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use serde_json::{Value, json};
use tasty_memory::{ListOpts, PutOpts};

use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::pipeline::deferred::params_bytes;
use super::{
    map_error_ref, optional_scope, parse_value, require_key, require_scope, secret_entry_to_json,
    stats_to_json,
};

pub fn handle_secret_put(
    core: &AppServices,
    engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    if let Err(e) = super::reject_closed_surface_scope(engine, &scope, &id) {
        return e;
    }
    let key = match require_key(params, &id) {
        Ok(k) => k.to_string(),
        Err(e) => return e,
    };
    let value = match parse_value(params, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let opts = PutOpts {
        expires_at: p_try!(params::opt_i64(params, "expires_at", &id)),
        cas: p_try!(params::opt_int::<u64>(params, "cas", &id)),
    };
    let owner = caller.owner().to_string();

    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.put_secret(&owner, &scope, &key, &value, &opts),
        |core, id, result| match result {
            Ok(version) => super::written(core, id, json!({ "ok": true, "version": version })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_get(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let key = match require_key(params, &id) {
        Ok(k) => k.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.get_secret(&owner, &scope, &key),
        |_, id, result| match result {
            Ok(Some(entry)) => JsonRpcResponse::success(id, secret_entry_to_json(&entry)),
            Ok(None) => JsonRpcResponse::success(id, Value::Null),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_delete(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let key = match require_key(params, &id) {
        Ok(k) => k.to_string(),
        Err(e) => return e,
    };
    let cas = p_try!(params::opt_int::<u64>(params, "cas", &id));
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.delete_secret(&owner, &scope, &key, cas),
        |core, id, result| match result {
            Ok(()) => super::written(core, id, json!({ "ok": true })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_list(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let opts = ListOpts {
        prefix: params
            .get("prefix")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        limit: p_try!(params::opt_int::<usize>(params, "limit", &id)),
        since: p_try!(params::opt_i64(params, "since", &id)),
        until: p_try!(params::opt_i64(params, "until", &id)),
        offset: p_try!(params::opt_int::<usize>(params, "offset", &id)),
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.list_secret(&owner, &scope, &opts),
        |_, id, result| match result {
            Ok(entries) => {
                let arr: Vec<Value> = entries.iter().map(secret_entry_to_json).collect();
                JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_exists(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let key = match require_key(params, &id) {
        Ok(k) => k.to_string(),
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.exists_secret(&owner, &scope, &key),
        |_, id, result| match result {
            Ok(b) => JsonRpcResponse::success(id, json!({ "exists": b })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_count(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match require_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let prefix = params
        .get("prefix")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.count_secret(&owner, &scope, prefix.as_deref()),
        |_, id, result| match result {
            Ok(n) => JsonRpcResponse::success(id, json!({ "count": n })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_scopes(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.scopes_secret(&owner),
        |_, id, result| match result {
            Ok(list) => JsonRpcResponse::success(id, json!({ "scopes": list })),
            Err(e) => map_error_ref(id, e),
        },
    )
}

pub fn handle_secret_stats(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let scope = match optional_scope(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let owner = caller.owner().to_string();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.stats_secret(&owner, scope.as_ref()),
        |_, id, result| match result {
            Ok(stats) => JsonRpcResponse::success(id, stats_to_json(&stats)),
            Err(e) => map_error_ref(id, e),
        },
    )
}
