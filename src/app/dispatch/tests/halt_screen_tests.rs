//! 구조 저널이 중단된 뒤 끊긴 플러그인이 화면에 남긴 것을 치우는지 잰다.
//! App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{PLUGIN, app, call};
use super::halt_round_tests::round;
use crate::app::App;
use crate::model::EmptySurface;
use crate::state::MainViewState;
use serde_json::json;
use std::time::{Duration, Instant};
use winit::window::WindowId;

const OTHER: &str = "com.example.other";

/// 첫 workspace의 surface 두 개를 플러그인 두 곳의 문서로 바꾼다. (PLUGIN의 surface, OTHER의 surface)
fn show_documents(app: &mut App) -> (u32, u32) {
    let session = app.engines.all_sessions_mut().next().expect("session");
    let ids = session.core_state.local_workspaces()[0].all_surface_ids();
    let (sender, _receiver) = std::sync::mpsc::channel();
    for (id, plugin, kind) in [(ids[0], PLUGIN, "doc"), (ids[1], OTHER, "other-doc")] {
        let decl = serde_json::from_value(json!({
            "kind": kind,
            "display_name_i18n_key": "surface.kind.markdown",
            "rendering": "webview"
        }))
        .expect("surface kind");
        let registry = &session.runtime.surface_registry;
        crate::plugin_bridge::remote_kind::register_remote_kind(
            registry,
            plugin,
            &decl,
            sender.clone(),
        );
        let def = registry.get_live(kind).expect("registered kind");
        let document = (def.restore)(id, None, &json!({"file": "notes.md"}))
            .and_then(|prepared| prepared.publish())
            .expect("document surface");
        session.install_surface_object(id, document);
    }
    (ids[0], ids[1])
}

fn is_empty_slot(app: &mut App, id: u32) -> bool {
    let session = app.engines.all_sessions_mut().next().expect("session");
    let object = session.surface_object(id).expect("surface");
    object.as_any().is::<EmptySurface>()
}

fn window_state(app: &App, window: WindowId) -> &MainViewState {
    &app.view.views[&window]
        .as_main()
        .expect("main window")
        .state
}

fn main_window(app: &mut App, window: WindowId) -> &mut crate::view::MainView {
    let view = app.view.views.get_mut(&window).expect("window");
    view.as_main_mut().expect("main window")
}

#[test]
fn a_plugin_that_disconnects_after_the_halt_leaves_the_screen() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugin_that_disconnects_after_the_halt_leaves_the_screen",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (stopped, kept) = show_documents(&mut app);
    let manager = app.plugin_manager.as_mut().expect("manager");
    let (stub, feed) = manager.attach_calling_stub_for_test(PLUGIN);
    // 이벤트 채널을 쥐고 있어야 연결이 살아 있는 플러그인으로 남는다.
    let (other, _running) = manager.attach_calling_stub_for_test(OTHER);
    let mut opened = None;
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 번만 부른다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if opened.is_some() || !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let window =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        let popup = json!({
            "popup_id": "tab",
            "decl": {"scope_kind": "tab", "size": {"width": 10, "height": 10}}
        });
        call(&mut app, &stub, 1, "popup.declare", popup);
        let show = json!({"popup_id": "tab", "target": {"kind": "tab", "id": 102}});
        let popup = call(&mut app, &stub, 2, "popup.show", show)["result"]["instance_id"]
            .as_u64()
            .expect("popup instance");
        let banner = json!({"banner_id": "pane", "decl": {"scope_kind": "pane"}});
        call(&mut app, &stub, 3, "banner.declare", banner);
        stub.drain_requests();
        let manager = app.plugin_manager.as_mut().expect("manager");
        manager.send_command_invoke(PLUGIN, 1, "show");
        let origin = stub.next_request().expect("the command").id;
        let open = json!({
            "banner_id": "pane",
            "target": {"kind": "pane", "id": 10},
            "origin_request_id": origin
        });
        let banner = call(&mut app, &stub, 4, "banner.open", open)["result"]["instance_id"]
            .as_u64()
            .expect("banner instance");
        opened = Some((window, popup, banner));
    });
    let (window, popup, banner) = opened.expect("the event loop never resumed");
    let state = window_state(&app, window);
    assert!(state.popups.plugin_popup_ids().any(|id| id == popup));
    assert!(state.banners.plugin_instances().any(|id| id == banner));
    assert!(!is_empty_slot(&mut app, stopped) && !is_empty_slot(&mut app, kept));
    stub.drain_requests();
    other.drain_requests();

    app.journal.halt_for_test("injected publication failure");
    // 마지막으로 보이던 native 페이지가 이 플러그인의 것이었다.
    main_window(&mut app, window).webview_any_visible = true;
    drop(feed);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app
        .plugin_manager
        .as_ref()
        .is_some_and(|manager| manager.stopped_owners().is_empty())
    {
        assert!(Instant::now() < deadline, "the disconnect was never seen");
        round(&mut events, &mut app);
    }

    let state = window_state(&app, window);
    assert!(
        !state.popups.plugin_popup_ids().any(|id| id == popup),
        "the popup stays on screen"
    );
    assert!(
        !state.banners.plugin_instances().any(|id| id == banner),
        "the banner stays on screen"
    );
    assert!(is_empty_slot(&mut app, stopped), "the surface stays");
    assert!(!is_empty_slot(&mut app, kept), "a running plugin is hidden");
    assert!(
        other.drain_requests().is_empty(),
        "cleanup called another plugin"
    );
    assert_eq!(
        app.halted_webview_paint_deadline(),
        None,
        "the loop keeps waking for a page that is gone"
    );
    app.view.views.clear();
}

/// 중단 중에 플러그인 끄기가 파일에 저장돼도 화면 정리는 끊긴 플러그인과 같은 범위만 한다. 플러그인 창을 닫으면
/// 다른 플러그인과 스크립트에 알리므로 창은 남긴다.
#[test]
fn a_plugin_disabled_during_the_halt_keeps_its_window() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugin_disabled_during_the_halt_keeps_its_window",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (stopped, kept) = show_documents(&mut app);
    let manager = app.plugin_manager.as_mut().expect("manager");
    let (_stub, _feed) = manager.attach_calling_stub_for_test(PLUGIN);
    let (other, _running) = manager.attach_calling_stub_for_test(OTHER);
    manager.subscribe_stub_for_test(OTHER, "plugin.disabled");
    let mut opened = None;
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 번만 부른다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if opened.is_some() || !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let main =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
        let window =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        opened = Some((main, window));
    });
    let (main, window) = opened.expect("the event loop never resumed");
    app.plugin_windows
        .own_by_plugin_for_test(window, PLUGIN, None);
    app.journal.halt_for_test("injected publication failure");
    let applied = std::rc::Rc::new(std::cell::Cell::new(None));
    let result = applied.clone();
    app.enqueue_plugin_config(
        tasty_host_plugin::manager::file_config::ConfigChange::Enabled {
            id: PLUGIN.to_owned(),
            enabled: false,
        },
        move |_, outcome| result.set(Some(outcome.is_ok())),
    )
    .unwrap_or_else(|_| panic!("the change is admitted"));
    other.drain_requests();
    let deadline = Instant::now() + Duration::from_secs(30);
    while applied.get().is_none() {
        assert!(Instant::now() < deadline, "the change never finished");
        round(&mut events, &mut app);
    }
    assert_eq!(applied.get(), Some(true));

    assert!(app.view.views.contains_key(&main));
    assert!(
        app.view.views.contains_key(&window),
        "the plugin window was closed while halted"
    );
    assert!(is_empty_slot(&mut app, stopped), "the surface stays");
    assert!(!is_empty_slot(&mut app, kept), "a running plugin is hidden");
    assert!(other.drain_requests().is_empty(), "another plugin is told");
    app.view.views.clear();
}
