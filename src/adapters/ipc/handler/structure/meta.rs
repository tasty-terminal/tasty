use serde_json::json;

use crate::app::services::AppServices;
use crate::runtime::engine::engine_access::EngineMut;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::require_surface_id;

/// `surface.meta.{set,get,unset,list}`가 모두 먼저 거치는 검사. 헤드리스 플러그인 호출처럼 라우터가 대상
/// 소유를 확인하지 않는 경로가 있어, 넘겨받은 engine에 열린 surface가 아니면 라우터와 같은 공용 문구로
/// 거절한다. 각 핸들러는 이 검사를 통과한 뒤에만 원격 통지를 쌓고 저장소 작업을 낸다.
fn open_surface(
    engine: &EngineMut<'_>,
    id: &serde_json::Value,
    method: &str,
    params: &serde_json::Value,
) -> Result<u32, JsonRpcResponse> {
    let surface_id = require_surface_id(params, id)?;
    let target = crate::core::request_target::ResourceId {
        kind: crate::core::request_target::Kind::Surface,
        id: u64::from(surface_id),
    };
    if !crate::core::request_target::engine_has_resource(&engine.as_ref(), target) {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            crate::core::request_target::unowned_target_message(target, method),
        ));
    }
    Ok(surface_id)
}

pub(crate) fn handle_surface_meta_set(
    core: &AppServices,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match open_surface(engine, &id, "surface.meta.set", params) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    relayed(engine, surface_id, params, true);
    let key = match params.get("key").and_then(|v| v.as_str()) {
        Some(k) => k.to_owned(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'key' parameter"),
    };
    let value = match params.get("value").and_then(|v| v.as_str()) {
        Some(v) => v.to_owned(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'value' parameter"),
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |m| crate::surface_meta::SurfaceMetaStore::put(m, surface_id, &key, &value),
        move |core, id, result| match result {
            Ok(()) => crate::adapters::ipc::handler::memory::written(
                core,
                id,
                json!({ "ok": true, "surface_id": surface_id }),
            ),
            Err(e) => meta_write_failed(id, "set", e),
        },
    )
}

/// 쓰기 실패의 기존 응답(-32603, 원인 문구)을 유지한다.
fn meta_write_failed(
    id: serde_json::Value,
    what: &str,
    e: &tasty_memory::MemoryError,
) -> JsonRpcResponse {
    JsonRpcResponse::internal_error(id, format!("surface meta {what} failed: memory: {e}"))
}

pub(crate) fn handle_surface_meta_get(
    core: &AppServices,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match open_surface(engine, &id, "surface.meta.get", params) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    let key = match params.get("key").and_then(|v| v.as_str()) {
        Some(k) => k.to_owned(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'key' parameter"),
    };
    // 조회 실패는 값 없음으로 답하는 기존 의미를 유지한다.
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |m| {
            Ok(crate::surface_meta::SurfaceMetaStore::get(
                m, surface_id, &key,
            ))
        },
        move |_, id, result| match result {
            Ok(value) => {
                JsonRpcResponse::success(id, json!({ "value": value, "surface_id": surface_id }))
            }
            Err(e) => super::super::memory::map_error_ref(id, e),
        },
    )
}

/// 원격 출처 자식의 메타 변경을 client 로 옮길 통지로 쌓는다. 처리 자체는 하지 않는다.
/// 옮길 키는 자식을 만든 plugin 의 `remote_attach.relay_meta` 선언으로 정해진다.
fn relayed(engine: &EngineMut<'_>, surface: u32, params: &serde_json::Value, set: bool) {
    let Some(key) = params.get("key").and_then(|v| v.as_str()) else {
        return;
    };
    let value = if set {
        match params.get("value").and_then(|v| v.as_str()) {
            Some(value) => Some(value.to_owned()),
            None => return,
        }
    } else {
        None
    };
    crate::remote::agent_children::relay(
        &engine.as_ref(),
        surface,
        tasty_ipc::agent_child::Notice::Meta {
            key: key.to_owned(),
            value,
        },
    );
}

pub(crate) fn handle_surface_meta_unset(
    core: &AppServices,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match open_surface(engine, &id, "surface.meta.unset", params) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    relayed(engine, surface_id, params, false);
    let key = match params.get("key").and_then(|v| v.as_str()) {
        Some(k) => k.to_owned(),
        None => return JsonRpcResponse::invalid_params(id, "Missing 'key' parameter"),
    };
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |m| crate::surface_meta::SurfaceMetaStore::remove(m, surface_id, &key),
        move |core, id, result| match result {
            Ok(()) => crate::adapters::ipc::handler::memory::written(
                core,
                id,
                json!({ "ok": true, "surface_id": surface_id }),
            ),
            Err(e) => meta_write_failed(id, "unset", e),
        },
    )
}

pub(crate) fn handle_surface_meta_list(
    core: &AppServices,
    engine: &EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match open_surface(engine, &id, "surface.meta.list", params) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    // 목록 조회 실패는 빈 맵으로 답하는 기존 의미를 유지한다.
    core.reply_unit(
        id,
        super::super::pipeline::deferred::params_bytes(params),
        move |m| Ok(crate::surface_meta::SurfaceMetaStore::list(m, surface_id)),
        move |_, id, result| match result {
            Ok(data) => {
                JsonRpcResponse::success(id, json!({ "surface_id": surface_id, "data": data }))
            }
            Err(e) => super::super::memory::map_error_ref(id, e),
        },
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_ipc::caller::CallerContext;
    use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
    use tasty_memory::Scope;

    use crate::app::services::AppServices;

    fn call(
        core: &mut AppServices,
        engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
        state: &mut crate::state::RequestContext,
        method: &str,
        surface_id: u32,
    ) -> JsonRpcResponse {
        let req = JsonRpcRequest {
            caller_agent_id: None,
            response_timeout_ms: None,
            idempotency_key: None,
            session_token: None,
            jsonrpc: "2.0".into(),
            id: Some(json!(1)),
            method: method.into(),
            params: json!({ "surface_id": surface_id, "key": "role", "value": "x" }),
        };
        super::super::super::handle_with_caller(core, state, engine, &req, &CallerContext::local())
    }

    fn set(
        core: &mut AppServices,
        engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
        state: &mut crate::state::RequestContext,
        surface_id: u32,
    ) -> JsonRpcResponse {
        call(core, engine, state, "surface.meta.set", surface_id)
    }

    fn refusal(method: &str, surface_id: u32) -> String {
        tasty_utils::target::unowned_target_message("surface", u64::from(surface_id), method)
    }

    /// 라우터를 거치지 않고 핸들러를 직접 불러도 없는 surface에는 쓰지 않는다.
    #[test]
    fn only_an_open_surface_takes_metadata() {
        let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
        let mut core = super::super::super::cli_entry_tests::test_core_builder()
            .with_memory(std::sync::Arc::new(std::sync::Mutex::new(store)))
            .build()
            .expect("core");
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let live: Vec<u32> = engine
            .workspaces()
            .into_iter()
            .flat_map(|ws| ws.all_surface_ids())
            .collect();
        let open = *live.first().expect("fixture 에 열린 surface 가 있다");
        let gone = live.iter().max().copied().unwrap_or(open) + 1;

        let refused = set(&mut core, &mut engine, &mut state, gone);
        let error = refused.error.expect("없는 surface 에 쓰기가 거절돼야 한다");
        assert_eq!(error.code, -32602, "{}", error.message);
        assert_eq!(error.message, refusal("surface.meta.set", gone));
        let left = core.with_memory(|m| m.get(&Scope::Surface(gone), "role"));
        assert!(
            matches!(left, Ok(None)),
            "거절한 쓰기가 저장소에 남았다: {left:?}"
        );

        let written = set(&mut core, &mut engine, &mut state, open);
        assert!(
            written.error.is_none(),
            "열린 surface 쓰기: {:?}",
            written.error
        );
        let stored = core.with_memory(|m| m.get(&Scope::Surface(open), "role"));
        assert!(
            matches!(stored, Ok(Some(_))),
            "열린 surface 의 값이 저장되지 않았다: {stored:?}"
        );
    }

    /// 네 메서드 모두 없는 surface를 공용 대상 부재 문구로 거절하고, 열린 surface의 값은 그대로 둔다.
    #[test]
    fn every_meta_method_refuses_a_surface_that_is_not_open() {
        let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
        let mut core = super::super::super::cli_entry_tests::test_core_builder()
            .with_memory(std::sync::Arc::new(std::sync::Mutex::new(store)))
            .build()
            .expect("core");
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let live: Vec<u32> = engine
            .workspaces()
            .into_iter()
            .flat_map(|ws| ws.all_surface_ids())
            .collect();
        let open = *live.first().expect("fixture 에 열린 surface 가 있다");
        let gone = live.iter().max().copied().unwrap_or(open) + 1;
        assert!(
            set(&mut core, &mut engine, &mut state, open)
                .error
                .is_none()
        );

        for method in [
            "surface.meta.set",
            "surface.meta.get",
            "surface.meta.unset",
            "surface.meta.list",
        ] {
            let response = call(&mut core, &mut engine, &mut state, method, gone);
            let error = response
                .error
                .unwrap_or_else(|| panic!("{method}: 없는 surface 요청이 성공했다"));
            assert_eq!(error.code, -32602, "{method}: {}", error.message);
            assert_eq!(error.message, refusal(method, gone), "{method}");
        }
        let left = core.with_memory(|m| m.get(&Scope::Surface(gone), "role"));
        assert!(matches!(left, Ok(None)), "{left:?}");
        let kept = core.with_memory(|m| m.get(&Scope::Surface(open), "role"));
        assert!(matches!(kept, Ok(Some(_))), "{kept:?}");
    }
}
