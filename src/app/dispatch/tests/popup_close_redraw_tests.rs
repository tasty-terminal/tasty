//! plugin 팝업의 닫기를 적용한 회차에 그 팝업을 가진 창이 다시 그려지는지 잰다. 닫기는 큐에 먼저 들어가고 회차 끝에
//! 적용되므로, 그 사이에 그린 프레임에는 팝업이 남아 있다.

use super::app_level::{PLUGIN, app};
use serde_json::json;
use tasty_plugin_protocol::PopupCloseReason;

/// Given 창 둘 가운데 하나에 열린 plugin 팝업과, 닫기를 큐에 넣은 뒤 이미 다시 그린 창들, When 회차 끝이 닫기를 적용하면,
/// Then 팝업을 가진 창만 다시 그린다. 닫을 것이 없는 다음 회차는 아무 창도 다시 그리지 않는다.
#[test]
fn the_window_of_a_closed_plugin_popup_is_drawn_again() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_window_of_a_closed_plugin_popup_is_drawn_again",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .expect("manager")
        .attach_caller_stub_for_test(PLUGIN);
    let mut ran = false;
    // 이유: 숨긴 창을 만들 ActiveEventLoop는 콜백 안에서만 유효하다.
    #[allow(deprecated)]
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if ran || !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        ran = true;
        let owner =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
        let other =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        let decl: tasty_plugin_protocol::PopupDeclSpec = serde_json::from_value(
            json!({"scope_kind": "window", "size": {"width": 10, "height": 10}}),
        )
        .expect("spec");
        for reason in [
            PopupCloseReason::PluginRequest,
            PopupCloseReason::OutsideClick,
            PopupCloseReason::Escape,
        ] {
            let mgr = app.plugin_manager.as_mut().expect("manager");
            mgr.declare_popup(PLUGIN, "viewer", decl.to_decl())
                .expect("declare");
            let main = app.view.views.get_mut(&owner).expect("owner window");
            main.as_main_mut()
                .expect("main")
                .state
                .pending_popup_opens
                .push(crate::state::PendingPopupOpen {
                    plugin_id: PLUGIN.into(),
                    popup_id: "viewer".into(),
                    context: serde_json::Value::Null,
                    target_surface: None,
                });
            app.dispatch_pending_popup_opens();
            let id = app
                .plugin_manager
                .as_ref()
                .expect("manager")
                .find_open_popup_instance(PLUGIN, "viewer")
                .expect("opened");
            let drawn = |app: &mut crate::app::App| {
                for view in app.view.views.values_mut() {
                    view.as_main_mut().expect("main").base.state.dirty = false;
                }
            };
            let dirty = |app: &crate::app::App, id| {
                let view = app.view.views[&id].as_main().expect("main");
                view.base.state.dirty
            };
            app.enqueue_plugin_popup_close(id, reason);
            drawn(&mut app);
            app.dispatch_plugin_popup_events();
            let mgr = app.plugin_manager.as_ref().expect("manager");
            assert!(mgr.popup_instance(id).is_none(), "{reason:?}");
            assert!(dirty(&app, owner), "{reason:?}: the owner window");
            assert!(!dirty(&app, other), "{reason:?}: the other window");
            drawn(&mut app);
            app.dispatch_plugin_popup_events();
            assert!(!dirty(&app, owner), "{reason:?}: nothing left to close");
        }
        drop(stub.drain_requests());
    });
    assert!(ran);
}
