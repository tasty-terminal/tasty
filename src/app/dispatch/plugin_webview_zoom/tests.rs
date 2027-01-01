//! 값이 바뀐 surface 의 창만 다시 그리고, parked 세션의 surface 에도 기록하며, 다시 창에 붙으면 그 값을 쓰는지 본다.

use winit::window::WindowId;

use super::record_plugin_zoom;
use crate::app::engine_registry::EngineRegistry;

const OWNER: &str = "com.tasty.markdown";

/// markdown surface(`sid`) 하나를 가진 세션. 소유 plugin 은 [`OWNER`] 다.
fn markdown_session(
    sid: u32,
) -> (
    crate::state::MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let events = vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: sid,
            name: "w".into(),
            category: 0,
            index: 0,
            pane: sid,
        },
        E::TabCreated {
            id: sid,
            pane: sid,
            index: 0,
            name: "doc".into(),
            surface: SurfaceSpec {
                id: sid,
                kind: "markdown".into(),
                data: None,
            },
        },
    ];
    let (state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    session.install_surface_object(
        sid,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            sid,
            "markdown",
            OWNER.into(),
            "doc".into(),
        )),
    );
    (state, session)
}

fn attach(
    reg: &mut EngineRegistry,
    session: crate::runtime::engine::engine_session::EngineSession,
    wid: u64,
) {
    let id = reg
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("pending engine already present"));
    reg.attach_window(
        WindowId::from(wid),
        id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
}

fn windows(ids: &[u64]) -> Vec<WindowId> {
    ids.iter().map(|w| WindowId::from(*w)).collect()
}

/// 포커스와 무관하게 대상 surface 가 있는 창만 다시 그린다. 값이 그대로면 다시 그리지 않는다.
#[test]
fn only_the_window_holding_the_surface_is_redrawn_when_the_value_changes() {
    let mut reg = EngineRegistry::default();
    attach(&mut reg, markdown_session(31).1, 1);
    attach(&mut reg, markdown_session(32).1, 2);
    let (redraw, outcome) = record_plugin_zoom(&reg, windows(&[1, 2]), OWNER, 32, Some(140.0));
    assert_eq!(redraw, Some(WindowId::from(2)));
    assert_eq!(outcome.expect("accepted").zoom, Some(140.0));
    let (redraw, outcome) = record_plugin_zoom(&reg, windows(&[1, 2]), OWNER, 32, Some(140.0));
    assert_eq!(redraw, None, "같은 값은 다시 그리지 않는다");
    assert!(outcome.is_ok());
    let (redraw, outcome) = record_plugin_zoom(&reg, windows(&[1, 2]), OWNER, 99, Some(140.0));
    assert_eq!(redraw, None);
    assert!(matches!(outcome, Err((-32000, _))));
}

/// parked 세션의 surface 에도 기록하고(응답 같음) 다시 그리지 않는다. 다시 창에 붙으면 해석 결과가 그 값이다.
#[test]
fn a_parked_surface_records_the_value_and_uses_it_after_resuming() {
    let mut reg = EngineRegistry::default();
    let (state, session) = markdown_session(41);
    reg.park_for_test(state, session);
    let (redraw, outcome) = record_plugin_zoom(&reg, windows(&[]), OWNER, 41, Some(170.0));
    assert_eq!(redraw, None);
    assert_eq!(outcome.expect("accepted").zoom, Some(170.0));
    let (id, _state) = reg.unpark_first_main().expect("parked root");
    reg.attach_window(
        WindowId::from(5),
        id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    let engine = reg
        .window_engine(WindowId::from(5))
        .expect("resumed window");
    assert_eq!(
        crate::app::webview::webview_sync::resolve_webview_settings(&engine, 41).zoom_percent,
        170.0
    );
}

#[test]
fn webview_set_script_finds_a_parked_surface() {
    use super::super::plugin_webview_script::record_plugin_script;
    let mut reg = EngineRegistry::default();
    let (state, session) = markdown_session(41);
    reg.park_for_test(state, session);
    let params = serde_json::json!({"surface_id":41,"name":"app.js","source":"ok"});
    let req = crate::ipc::handler::webview::script::parse_set_script(&params).unwrap();
    let result = record_plugin_script(&reg, std::iter::empty(), OWNER, req);
    if cfg!(windows) {
        assert_eq!(result.unwrap()["bytes"], 2);
    } else {
        assert_eq!(
            result.unwrap_err().1,
            "webview.set_script: not supported on this host"
        );
    }
}
