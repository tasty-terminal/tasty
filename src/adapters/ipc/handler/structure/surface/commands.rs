use serde_json::json;

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use crate::app::services::AppServices;
use tasty_ipc::protocol::JsonRpcResponse;

use super::require_surface_id;

/// `surface.commands` — OSC 133 으로 인덱싱된 명령 record 들 (오름차순 시간).
/// `limit` (기본 50), `since` (unix ms updated_at 하한) 지원.
pub(crate) fn handle_commands(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    let limit = p_try!(params::opt_int::<usize>(params, "limit", &id));
    let since = p_try!(params::opt_i64(params, "since", &id));
    reply_commands(core, id, params, limit, since, move |id, entries| {
        JsonRpcResponse::success(id, json!({ "surface_id": surface_id, "commands": entries }))
    })
}

/// `surface.last_command` — 가장 최근 record. 없으면 `null`.
pub(crate) fn handle_last_command(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    reply_commands(core, id, params, None, None, move |id, entries| {
        let last = entries.into_iter().next_back();
        JsonRpcResponse::success(id, json!({ "surface_id": surface_id, "command": last }))
    })
}

/// `surface.command_at` — 0-based 인덱스 (음수면 끝에서부터). 범위 밖이면 `null`.
pub(crate) fn handle_command_at(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    let index = match p_try!(params::opt_i64(params, "index", &id)) {
        Some(i) => i,
        None => return JsonRpcResponse::invalid_params(id, "Missing 'index' parameter"),
    };
    reply_commands(core, id, params, None, None, move |id, entries| {
        let len = entries.len() as i64;
        let resolved = if index < 0 { len + index } else { index };
        let cmd = if resolved >= 0 && resolved < len {
            Some(entries[resolved as usize].clone())
        } else {
            None
        };
        JsonRpcResponse::success(
            id,
            json!({ "surface_id": surface_id, "index": index, "command": cmd }),
        )
    })
}

struct CommandsReadError {
    message: String,
}
impl CommandsReadError {
    fn into_response(self, id: serde_json::Value) -> JsonRpcResponse {
        JsonRpcResponse::internal_error(id, self.message)
    }
}

/// 명령 기록 읽기를 memory writer 요청으로 넣고 결과 뒤에 응답한다.
fn reply_commands(
    core: &AppServices,
    id: serde_json::Value,
    params: &serde_json::Value,
    limit: Option<usize>,
    since: Option<i64>,
    respond: impl FnOnce(serde_json::Value, Vec<serde_json::Value>) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    core.reply_store(
        id,
        crate::adapters::ipc::handler::pipeline::deferred::params_bytes(params),
        move |s| read_command_entries(s, surface_id, limit, since),
        move |_, id, entries| match entries {
            Ok(entries) => respond(id, entries),
            Err(e) => e.into_response(id),
        },
    )
}

fn read_command_entries(
    store: &mut dyn tasty_memory::MemoryStorage,
    surface_id: u32,
    limit: Option<usize>,
    since: Option<i64>,
) -> Result<Vec<serde_json::Value>, CommandsReadError> {
    let opts = tasty_memory::ListOpts {
        prefix: Some("tasty.commands.".to_string()),
        limit,
        since,
        until: None,
        offset: None,
    };
    let entries = match store.list(&tasty_memory::Scope::Surface(surface_id), &opts) {
        Ok(v) => v,
        Err(e) => {
            return Err(CommandsReadError {
                message: format!("memory.list failed: {e}"),
            });
        }
    };
    let out = entries
        .into_iter()
        .filter_map(|e| match e.value {
            tasty_memory::MemoryValue::Json(v) => Some(v),
            tasty_memory::MemoryValue::Text(s) => serde_json::from_str(&s).ok(),
            tasty_memory::MemoryValue::Binary(_) => None,
        })
        .collect();
    Ok(out)
}
