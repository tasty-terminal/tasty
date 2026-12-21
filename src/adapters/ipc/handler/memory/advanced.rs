//! 만료 항목 정리와 메모리 조회·내보내기·가져오기.

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use serde_json::{Value, json};
use std::collections::HashSet;
use tasty_memory::{ListOpts, MemoryEntry, MemoryValue, Scope};

use crate::app::services::AppServices;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::pipeline::deferred::params_bytes;
use super::{
    decode_b64, entry_to_json, hide_host_keys, map_error_ref, optional_scope,
    reject_closed_surface_scope, reject_host_key, reject_pty_space_surface_scope, require_scope,
};

/// 만료 항목은 읽기에서 이미 제외된다. gc는 디스크를 정리하고 quota를 회복하며 Local만 허용한다.
pub fn handle_gc(
    core: &AppServices,
    _engine: &crate::core::CoreState,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    core.reply_unit(
        id,
        params_bytes(params),
        |s| s.purge_expired(),
        |core, id, result| match result {
            Ok(stats) => super::written(
                core,
                id,
                json!({ "regular": stats.regular, "secret": stats.secret }),
            ),
            Err(e) => map_error_ref(id, e),
        },
    )
}

/// `memory.query` — `application/json` value 들을 dot-path 매칭으로 필터링.
/// 파라미터: `scope`, `path` (예: `"task.status"`), `equals` (임의 JSON value),
/// 그리고 list 와 동일한 `prefix`/`since`/`until`/`limit`/`offset`.
pub fn handle_query(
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
    let path = match params.get("path").and_then(|v| v.as_str()) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => {
            return JsonRpcResponse::invalid_params(id, "Missing or empty 'path' parameter");
        }
    };
    let equals = match params.get("equals") {
        Some(v) => v.clone(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'equals' parameter"),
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
    let caller = caller.clone();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.query(&scope, &path, &equals, &opts),
        move |_, id, result| match result {
            Ok(entries) => {
                let entries = hide_host_keys(&caller, entries);
                let arr: Vec<Value> = entries.iter().map(entry_to_json).collect();
                JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

/// `memory.export` — regular 영역 entry 를 dump. `scope` 가 옵션 (없으면 전체).
/// Secret 은 export 하지 않는다. 응답: `{ entries: [...], count: N }`.
pub fn handle_export(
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
    let caller = caller.clone();
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.export_regular(scope.as_ref()),
        move |_, id, result| match result {
            Ok(entries) => {
                let entries = hide_host_keys(&caller, entries);
                let arr: Vec<Value> = entries.iter().map(entry_to_json).collect();
                JsonRpcResponse::success(id, json!({ "entries": arr, "count": arr.len() }))
            }
            Err(e) => map_error_ref(id, e),
        },
    )
}

/// `memory.import` — regular 영역으로 entry 입력. `entries` 는 export 응답과 같은
/// 형태의 배열. `replace` (기본 false) 면 기존 key 덮어쓰기. CAS 는 적용하지 않는다.
/// 응답: `{ applied: N, skipped: M }`.
/// `open_surfaces`는 여러 engine을 가진 라우터가 붙인 모든 engine의 열린 surface다.
/// 한 요청의 엔트리가 여러 창의 surface를 가리킬 수 있어 전달받은 engine만으로는 판정할 수 없다.
pub fn handle_import(
    core: &AppServices,
    engine: &crate::core::CoreState,
    open_surfaces: Option<&HashSet<u32>>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let entries_json = match params.get("entries").and_then(|v| v.as_array()) {
        Some(arr) => arr.clone(),
        None => {
            return JsonRpcResponse::invalid_params(id, "Missing 'entries' array parameter");
        }
    };
    let replace = params
        .get("replace")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut entries: Vec<MemoryEntry> = Vec::with_capacity(entries_json.len());
    for ev in &entries_json {
        match parse_export_entry(ev) {
            Ok(e) => entries.push(e),
            Err(msg) => return JsonRpcResponse::invalid_params(id, msg),
        }
    }
    for e in &entries {
        if let Err(resp) = reject_host_key(caller, &e.key, &id) {
            return resp;
        }
    }
    if let Err(resp) = reject_import_scopes(engine, open_surfaces, &entries, &id) {
        return resp;
    }
    let owner = caller.owner().to_string();
    // 중간 항목이 거절되면 앞 항목은 반영된 채 오류를 돌려주는 기존 의미를 실행 단위가 유지한다.
    core.reply_unit(
        id,
        params_bytes(params),
        move |s| s.import_regular(&owner, &entries, replace),
        |core, id, result| match result {
            Ok(stats) => super::written(
                core,
                id,
                json!({ "applied": stats.applied, "skipped": stats.skipped }),
            ),
            Err(e) => map_error_ref(id, e),
        },
    )
}

/// put과 같은 scope 검사를 쓰기 전에 모든 엔트리에 적용한다. `import_regular`는 항목마다
/// commit하므로 중간 엔트리에서 거절하면 앞 엔트리만 반영된다.
fn reject_import_scopes(
    engine: &crate::core::CoreState,
    open_surfaces: Option<&HashSet<u32>>,
    entries: &[MemoryEntry],
    id: &Value,
) -> Result<(), JsonRpcResponse> {
    for e in entries {
        let scope = Scope::parse(&e.scope).map_err(|s| {
            JsonRpcResponse::invalid_params(id.clone(), format!("invalid scope: {s}"))
        })?;
        reject_pty_space_surface_scope(&scope, id)?;
        if let Scope::Surface(sid) = scope
            && open_surfaces.is_some_and(|open| open.contains(&sid))
        {
            continue;
        }
        reject_closed_surface_scope(engine, &scope, id)?;
    }
    Ok(())
}

/// export 응답 객체 (`entry_to_json` 출력) 을 `MemoryEntry` 로 복원. timestamp/version
/// 은 import 에서 무시되며 새 record 가 caller_owner 로 발급된다.
fn parse_export_entry(ev: &Value) -> Result<MemoryEntry, String> {
    let scope = ev
        .get("scope")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "entry missing 'scope'".to_string())?
        .to_string();
    let key = ev
        .get("key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "entry missing 'key'".to_string())?
        .to_string();
    let kind = ev.get("kind").and_then(|v| v.as_str()).unwrap_or("json");
    let value = match kind {
        "text" => match ev.get("value").and_then(|v| v.as_str()) {
            Some(s) => MemoryValue::Text(s.to_string()),
            None => return Err(format!("entry '{key}': kind=text requires 'value' string")),
        },
        "json" => match ev.get("value") {
            Some(v) => MemoryValue::Json(v.clone()),
            None => return Err(format!("entry '{key}': kind=json requires 'value'")),
        },
        "binary" => match ev.get("value_b64").and_then(|v| v.as_str()) {
            Some(b64) => {
                MemoryValue::Binary(decode_b64(b64).map_err(|e| format!("entry '{key}': {e}"))?)
            }
            None => return Err(format!("entry '{key}': kind=binary requires 'value_b64'")),
        },
        other => return Err(format!("entry '{key}': unknown kind '{other}'")),
    };
    let expires_at = ev.get("expires_at").and_then(|v| v.as_i64());
    Ok(MemoryEntry {
        scope,
        key,
        value,
        created_at: 0,
        updated_at: 0,
        expires_at,
        version: 0,
        owner: None,
    })
}
