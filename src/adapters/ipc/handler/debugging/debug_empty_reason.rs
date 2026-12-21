//! 빈 자리가 된 사유를 debug 빌드에서 채운다. 사유를 채우는 사용자 경로가 생기기 전에 응답·모델 상태를 재현하는 용도다.

#![cfg(debug_assertions)]

use serde_json::json;
use tasty_ipc::protocol::JsonRpcResponse;

use crate::model::{EmptyCause, EmptyReason, EmptySurface};
use crate::runtime::engine::engine_access::EngineMut;

/// `debug.surface.set_empty_reason` — `{ surface_id, cause, plugin_id, plugin_name }`. 대상이 빈 자리
/// (`EmptySurface`)일 때만 사유를 채운다. 빈 자리를 새로 만들지 않으며, 사유는 저장되지 않는다.
pub(in super::super) fn handle_set_empty_reason(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match super::super::require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(response) => return response,
    };
    let text = |key: &str| params.get(key).and_then(|v| v.as_str());
    let Some(code) = text("cause") else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'cause' parameter");
    };
    let Some(cause) = EmptyCause::from_code(code) else {
        return JsonRpcResponse::invalid_params(
            id,
            format!(
                "invalid 'cause' '{code}': expected plugin_disabled, plugin_removed or plugin_disconnected"
            ),
        );
    };
    let Some(plugin_id) = text("plugin_id") else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'plugin_id' parameter");
    };
    let Some(plugin_name) = text("plugin_name") else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'plugin_name' parameter");
    };
    let Some(surface) = engine.surface_object_mut(surface_id) else {
        return JsonRpcResponse::invalid_params(id, format!("Surface {surface_id} not found"));
    };
    let Some(empty) = surface.as_any_mut().downcast_mut::<EmptySurface>() else {
        return JsonRpcResponse::invalid_params(
            id,
            format!("Surface {surface_id} is not an empty surface"),
        );
    };
    empty.reason = Some(EmptyReason {
        cause,
        plugin_id: plugin_id.to_owned(),
        plugin_name: plugin_name.to_owned(),
    });
    JsonRpcResponse::success(
        id,
        json!({
            "surface_id": surface_id,
            "empty_reason": cause.code(),
            "empty_reason_plugin_id": plugin_id,
        }),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_core::DomainEvent as E;

    use crate::model::{DeferredPlugin, EmptySurface};

    const EMPTY: u32 = 11;
    const WAIT: u32 = 12;
    const SLOT: u32 = 13;

    fn engine_with_slots() -> crate::runtime::engine::engine_session::EngineSession {
        let mut events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: 10,
            },
        ];
        for (index, id) in [EMPTY, WAIT, SLOT].into_iter().enumerate() {
            events.push(E::TabCreated {
                id: 100 + id,
                pane: 10,
                index,
                name: format!("t{id}"),
                surface: tasty_core::SurfaceSpec {
                    id,
                    kind: "empty".into(),
                    data: None,
                },
            });
        }
        let model = crate::state::tests::test_model(events);
        let (_state, mut session) = crate::state::tests::test_state_from_model(model);
        session.install_surface_object(EMPTY, Box::new(EmptySurface::new(EMPTY)));
        session.install_surface_object(
            WAIT,
            Box::new(EmptySurface::new_deferred_plugin(
                WAIT,
                DeferredPlugin {
                    kind: "markdown".into(),
                    snapshot: json!({ "file": "/a.md" }),
                },
            )),
        );
        session.install_surface_object(
            SLOT,
            Box::new(
                crate::runtime::surfaces::surface_restorer::JournalPlaceholder {
                    id: SLOT,
                    kind: "markdown".into(),
                    data: None,
                    creation_seed: None,
                    activation: None,
                    attempts: 0,
                    failure: None,
                    recovery_blocked: false,
                },
            ),
        );
        session
    }

    fn set(
        session: &mut crate::runtime::engine::engine_session::EngineSession,
        params: serde_json::Value,
    ) -> tasty_ipc::protocol::JsonRpcResponse {
        let mut engine = session.borrow_mut();
        super::handle_set_empty_reason(&mut engine, json!(1), &params)
    }

    fn params(surface: u32, cause: &str) -> serde_json::Value {
        json!({
            "surface_id": surface,
            "cause": cause,
            "plugin_id": "com.example.viewer",
            "plugin_name": "Viewer",
        })
    }

    fn reason_of(
        session: &crate::runtime::engine::engine_session::EngineSession,
        id: u32,
    ) -> Option<crate::model::EmptyReason> {
        session
            .surface_object(id)
            .and_then(|s| s.as_any().downcast_ref::<EmptySurface>())
            .and_then(|e| e.reason().cloned())
    }

    /// 빈 자리와 plugin 대기 자리 모두에 사유를 채우고, 응답은 공개 응답과 같은 키를 쓴다.
    #[test]
    fn fills_the_reason_of_empty_and_waiting_slots() {
        let mut session = engine_with_slots();
        for (id, cause) in [(EMPTY, "plugin_removed"), (WAIT, "plugin_disconnected")] {
            let response = set(&mut session, params(id, cause));
            let result = response
                .result
                .unwrap_or_else(|| panic!("{:?}", response.error));
            assert_eq!(result["surface_id"], id);
            assert_eq!(result["empty_reason"], cause);
            assert_eq!(result["empty_reason_plugin_id"], "com.example.viewer");
            let reason = reason_of(&session, id).expect("reason set");
            assert_eq!(reason.cause.code(), cause);
            assert_eq!(reason.plugin_name, "Viewer");
        }
        let engine = session.borrow_mut();
        let list = super::super::super::structure::surface::handle_surface_list(
            &engine.as_ref(),
            json!(1),
        )
        .result
        .expect("surface.list result");
        let entry = list
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == WAIT)
            .cloned()
            .expect("listed");
        assert_eq!(entry["empty_reason"], "plugin_disconnected", "{entry}");
    }

    /// 빈 자리가 아닌 surface, 없는 surface, 모르는 사유, 빠진 인자는 거절하고 아무것도 바꾸지 않는다.
    #[test]
    fn rejects_what_it_cannot_fill() {
        let mut session = engine_with_slots();
        for p in [
            params(SLOT, "plugin_disabled"),
            params(999, "plugin_disabled"),
            params(EMPTY, "plugin_not_loaded"),
            json!({ "surface_id": EMPTY, "cause": "plugin_disabled", "plugin_id": "p" }),
            json!({ "surface_id": EMPTY, "cause": "plugin_disabled", "plugin_name": "P" }),
            json!({ "surface_id": EMPTY, "plugin_id": "p", "plugin_name": "P" }),
        ] {
            let response = set(&mut session, p.clone());
            assert!(response.error.is_some(), "{p} was accepted");
        }
        assert!(reason_of(&session, EMPTY).is_none());
        // 대조: 같은 자리에 올바른 인자는 받는다.
        assert!(
            set(&mut session, params(EMPTY, "plugin_disabled"))
                .error
                .is_none()
        );
        assert!(reason_of(&session, EMPTY).is_some());
    }

    /// debug로 채운 사유는 저장 자료에 들어가지 않는다: 채우기 전과 뒤의 capture가 같다.
    #[test]
    fn a_debug_reason_is_not_saved() {
        let mut session = engine_with_slots();
        let before = crate::runtime::surfaces::surface_capture::capture(&session).expect("capture");
        assert!(
            set(&mut session, params(WAIT, "plugin_disabled"))
                .error
                .is_none()
        );
        assert!(
            set(&mut session, params(EMPTY, "plugin_disabled"))
                .error
                .is_none()
        );
        let after = crate::runtime::surfaces::surface_capture::capture(&session).expect("capture");
        let bytes = |c: &[crate::runtime::surfaces::surface_capture::CapturedSurface]| {
            c.iter()
                .map(|s| (s.surface, s.bytes.clone()))
                .collect::<Vec<_>>()
        };
        assert!(before.iter().any(|s| s.surface == WAIT), "{before:?}");
        assert_eq!(bytes(&before), bytes(&after));
    }
}
