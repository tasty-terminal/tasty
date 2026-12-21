//! 빈 자리가 된 사유가 공개 응답 두 종(`list tree`·`surface.list`)에 같은 키로 실리고, 저장되지 않으며,
//! 다시 만든 빈 자리에는 남지 않는지 고정한다.

use serde_json::Value;
use tasty_core::DomainEvent as E;

use crate::model::{DeferredPlugin, EmptyCause, EmptyReason, EmptySurface};

const PLAIN: u32 = 11;
const REASON: u32 = 12;
const WAIT: u32 = 13;
const WAIT_REASON: u32 = 14;

fn reason() -> EmptyReason {
    EmptyReason {
        cause: EmptyCause::Disabled,
        plugin_id: "com.example.viewer".into(),
        plugin_name: "Viewer".into(),
    }
}

fn deferred() -> DeferredPlugin {
    DeferredPlugin {
        kind: "markdown".into(),
        snapshot: serde_json::json!({ "file": "/a.md" }),
    }
}

/// 사유 있음/없음 × deferred 있음/없음의 네 빈 자리를 탭 하나씩에 둔 엔진.
fn four_empties() -> (
    crate::state::RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
) {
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
    for (index, id) in [PLAIN, REASON, WAIT, WAIT_REASON].into_iter().enumerate() {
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
    let (state, mut session) = crate::state::tests::test_state_from_model(model);
    session.install_surface_object(PLAIN, Box::new(EmptySurface::new(PLAIN)));
    session.install_surface_object(
        REASON,
        Box::new(EmptySurface::with_reason(REASON, reason(), None)),
    );
    session.install_surface_object(
        WAIT,
        Box::new(EmptySurface::new_deferred_plugin(WAIT, deferred())),
    );
    session.install_surface_object(
        WAIT_REASON,
        Box::new(EmptySurface::with_reason(
            WAIT_REASON,
            reason(),
            Some(deferred()),
        )),
    );
    (state, session)
}

fn find_leaf(tree: &Value, id: u32) -> Option<Value> {
    match tree {
        Value::Object(map) => {
            if map.get("id") == Some(&serde_json::json!(id)) && map.contains_key("type") {
                return Some(tree.clone());
            }
            map.values().find_map(|v| find_leaf(v, id))
        }
        Value::Array(items) => items.iter().find_map(|v| find_leaf(v, id)),
        _ => None,
    }
}

/// 네 빈 자리 × 두 응답의 여덟 칸: 사유가 있을 때만 두 키가 같은 값으로 실리고 표시 이름은 싣지 않는다.
/// 형태(`Empty`·`Pending`)는 사유와 관계없이 deferred가 정한다.
#[test]
fn both_responses_carry_the_reason_only_when_present() {
    let (state, mut session) = four_empties();
    let engine = session.borrow_mut();
    let active = state.active_workspace_index(&engine);
    let tree = Value::Array(crate::adapters::ipc::handler::build_engine_tree(
        &state.navigation,
        active,
        &engine.read(),
    ));
    let list = super::handle_surface_list(&engine.as_ref(), serde_json::json!(1))
        .result
        .expect("surface.list result");
    for (response, name) in [(&tree, "list tree"), (&list, "surface.list")] {
        for (id, has_reason, waits) in [
            (PLAIN, false, false),
            (REASON, true, false),
            (WAIT, false, true),
            (WAIT_REASON, true, true),
        ] {
            let e = find_leaf(response, id).unwrap_or_else(|| panic!("{name}: {id} missing"));
            let shape = if waits { "Pending" } else { "Empty" };
            assert_eq!(e["type"], shape, "{name}: {e}");
            if waits {
                assert_eq!(e["pending_reason"], "plugin_not_loaded", "{name}: {e}");
            }
            if has_reason {
                assert_eq!(e["empty_reason"], "plugin_disabled", "{name}: {e}");
                assert_eq!(
                    e["empty_reason_plugin_id"], "com.example.viewer",
                    "{name}: {e}"
                );
            } else {
                assert!(e.get("empty_reason").is_none(), "{name}: {e}");
                assert!(e.get("empty_reason_plugin_id").is_none(), "{name}: {e}");
            }
            assert!(
                !e.to_string().contains("Viewer"),
                "{name}: display name leaked: {e}"
            );
        }
    }
}

/// 사유 코드 세 개가 공개 응답 문자열과 오간다.
#[test]
fn every_cause_round_trips_through_its_code() {
    for (cause, code) in [
        (EmptyCause::Disabled, "plugin_disabled"),
        (EmptyCause::Removed, "plugin_removed"),
        (EmptyCause::Disconnected, "plugin_disconnected"),
    ] {
        assert_eq!(cause.code(), code);
        assert_eq!(EmptyCause::from_code(code), Some(cause));
    }
    assert_eq!(EmptyCause::from_code("plugin_not_loaded"), None);
}

/// 저장은 사유를 담지 않는다: 사유가 있는 빈 자리의 capture는 사유가 없는 같은 자리와 같다.
#[test]
fn capture_leaves_the_reason_out() {
    let (_state, session) = four_empties();
    let captured = crate::runtime::surfaces::surface_capture::capture(&session).expect("capture");
    let bytes = |id: u32| {
        captured
            .iter()
            .find(|c| c.surface == id)
            .map(|c| c.bytes.clone())
    };
    // deferred가 없는 빈 자리는 capture하지 않는다(비교 대상 둘 다 없음). 대조: deferred 자리는 담긴다.
    assert_eq!(bytes(PLAIN), None);
    assert_eq!(bytes(REASON), None);
    assert!(bytes(WAIT).is_some(), "{captured:?}");
    assert_eq!(bytes(WAIT_REASON), bytes(WAIT));
}

/// 종류 바꾸기와 재시작 복원이 빈 자리를 다시 만들 때 쓰는 등록 정의는 사유 없는 새 객체를 만든다.
#[test]
fn recreated_empty_surfaces_have_no_reason() {
    let registry = crate::runtime::surfaces::surface_registry::SurfaceKindRegistry::new();
    crate::runtime::surfaces::surface_registry::register_builtin_kinds(&registry);
    let def = registry.get("empty").expect("empty kind");
    let created = (def.create)(PLAIN, None, &serde_json::json!({}))
        .expect("create")
        .surface;
    let restored = (def.restore)(PLAIN, None, &serde_json::json!({}))
        .expect("restore")
        .surface;
    for surface in [created, restored] {
        let empty = surface
            .as_any()
            .downcast_ref::<EmptySurface>()
            .expect("empty object");
        assert!(empty.reason().is_none());
    }
}
