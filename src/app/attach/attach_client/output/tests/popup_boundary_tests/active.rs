//! A real MainView receives an initial mirror, a reconnected snapshot, and a saved-row removal.
use super::*;
use crate::app::App;
use crate::app::attach::attach_client::tests::supply_ids;
use crate::app::attach::auto_attach::test_rig::{
    app_with_saved_row, binding, event_loop, restore_hidden_window,
};
use tasty_remote::transport::PreparedConnection;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::WindowId;

fn prepared(
    remotes: &[u32],
) -> (
    PreparedConnection,
    std::sync::mpsc::Receiver<tasty_remote::connection::QueuedFrame>,
) {
    let (tree, surfaces) = shape(remotes);
    let (session, frames) = test_session_with_frames(ROW, HashMap::new());
    (
        PreparedConnection {
            port: 0,
            remote_workspace: binding().remote_workspace,
            client_id: 1,
            server_instance: None,
            name: "mirror".into(),
            tree,
            surfaces,
            resize_acks: false,
            transport: session.transport,
        },
        frames,
    )
}

fn open(app: &mut App, window: WindowId, name: &str, surface: u32) -> (u64, tasty_model::NodeKey) {
    let mgr = app.plugin_manager.as_mut().unwrap();
    let id = mgr.open_popup_instance(PLUGIN, name, Value::Null).unwrap();
    let state = &mut app
        .view
        .views
        .get_mut(&window)
        .unwrap()
        .as_main_mut()
        .unwrap()
        .state;
    crate::plugin_bridge::popup_scope::mount_opened_popup(state, mgr, id, Some(surface));
    let key = state.popups.plugin_node_key(id).unwrap();
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, name), Some(key));
    assert!(state.popups.unresolved_plugin_ids().is_empty());
    (id, key)
}

fn closed_gone(app: &App, window: WindowId, stub: &CallerStub, id: u64) {
    assert_eq!(
        requests(stub, tasty_plugin_protocol::METHOD_POPUP_CLOSED),
        [closed(id)]
    );
    let mgr = app.plugin_manager.as_ref().unwrap();
    assert!(mgr.popup_node_key(id).is_none());
    assert!(mgr.popup_decl_node_key(PLUGIN, "gone").is_none());
    assert!(
        app.view.views[&window]
            .as_main()
            .unwrap()
            .state
            .popups
            .plugin_node_key(id)
            .is_none()
    );
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn installing_and_reconnecting_a_window_mirror_and_removing_an_unattached_row_settle_popups_immediately()
 {
    let display = std::env::var("DISPLAY").expect("isolated test DISPLAY");
    let declared = std::env::var("TASTY_E2E_DISPLAY").expect("explicit E2E display");
    assert!(declared == "inherit" || declared == display);
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = event_loop();
    let mut app = app_with_saved_row(&events, None);
    let placeholder = WindowId::from(u64::MAX - 2);
    let engine = app.engines.of_window(placeholder).unwrap();
    const OTHER_ROW: u32 = ROW + 10;
    const OTHER_SURFACE: u32 = OTHER_ROW + 3;
    let mut other = tasty_model::Workspace::new_with_terminal_marker(
        OTHER_ROW,
        "other".into(),
        OTHER_ROW + 1,
        OTHER_ROW + 2,
        OTHER_SURFACE,
    );
    other.mirror = true;
    other.remote_row = Some(binding());
    {
        let mut session = app.engines.get_mut(engine).unwrap();
        session.push_mirror_workspace(other);
        supply_ids(&session);
    }
    let (mut state, _) = crate::state::tests::test_state();
    state
        .popups
        .refresh_layout(state.window_key.get(), &app.engines.read(engine).unwrap());
    assert_eq!(app.engines.park(placeholder, state), Some(engine));
    let (mgr, stub) = manager();
    app.plugin_manager = Some(mgr);
    let mut ran = false;
    #[allow(deprecated)]
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) || ran {
            return;
        }
        ran = true;
        let window = restore_hidden_window(&mut app, active);
        let (old, old_key) = open(&mut app, window, "gone", KEPT_LOCAL);
        let first = app
            .mirror_install_target(Some(engine), Some(ROW), None, false)
            .unwrap();
        let (connection, _frames) = prepared(&[KEPT_REMOTE, GONE_REMOTE]);
        assert_eq!(app.install_new_mirror(&first, connection).unwrap(), ROW);
        closed_gone(&app, window, &stub, old);
        let mapping = &app.remote.sessions[0].state.remote_to_local;
        let (kept_surface, gone_surface) = (mapping[&KEPT_REMOTE], mapping[&GONE_REMOTE]);
        assert!(
            app.engines
                .read(engine)
                .unwrap()
                .node_of_surface(KEPT_LOCAL)
                .is_none()
        );
        let (kept, kept_key) = open(&mut app, window, "kept", kept_surface);
        let (gone, gone_key) = open(&mut app, window, "gone", gone_surface);
        assert_ne!(old_key, gone_key);
        let reconnect = app
            .mirror_install_target(Some(engine), None, Some(0), false)
            .unwrap();
        let (connection, _new_frames) = prepared(&[KEPT_REMOTE]);
        app.install_reconnected_mirror(0, &reconnect, connection)
            .unwrap();
        closed_gone(&app, window, &stub, gone);
        assert_eq!(
            app.remote.sessions[0].state.remote_to_local,
            HashMap::from([(KEPT_REMOTE, kept_surface)])
        );
        assert!(
            app.engines
                .read(engine)
                .unwrap()
                .node_of_surface(gone_surface)
                .is_none()
        );
        let (other, other_key) = open(&mut app, window, "gone", OTHER_SURFACE);
        assert_ne!(other_key, gone_key);
        app.apply_saved_row_action(OTHER_ROW, crate::intent::SavedRowAction::CloseLocally);
        closed_gone(&app, window, &stub, other);
        assert!(app.saved_remote_row_engine(OTHER_ROW).is_none());
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert_eq!(mgr.popup_decl_node_key(PLUGIN, "kept"), Some(kept_key));
        assert_eq!(mgr.find_open_popup_instance(PLUGIN, "kept"), Some(kept));
        assert_eq!(
            app.view.views[&window]
                .as_main()
                .unwrap()
                .state
                .popups
                .plugin_node_key(kept),
            Some(kept_key)
        );
    });
    assert!(ran);
}
