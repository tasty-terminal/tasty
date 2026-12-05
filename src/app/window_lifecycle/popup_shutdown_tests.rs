//! Shutdown and a halted journal settle the same parked popup by different contracts.
use super::*;
use crate::app::shutdown_machine::{ShutdownPhase, ShutdownState};
use std::time::{Duration, Instant};

#[test]
fn saving_layout_detaches_parked_popup_nodes_and_leaves_their_wire_instances_for_shutdown() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "saving_layout_detaches_parked_popup_nodes_and_leaves_their_wire_instances_for_shutdown",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = event_loop();
    let (mut app, engine, stub) = parked_app(&events);
    let surface = app.engines.read(engine).unwrap().local_workspaces()[0].all_surface_ids()[0];
    let local = open_surface(&mut app, engine, "local", surface);
    let mirror = open_surface(&mut app, engine, "mirror", 9_003);
    let mgr = app.plugin_manager.as_ref().unwrap();
    let before = [
        ("local", local, mgr.popup_node_key(local).unwrap()),
        ("mirror", mirror, mgr.popup_node_key(mirror).unwrap()),
    ];
    app.state.shutdown = Some(ShutdownState::saving_layout(0, true));

    app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
    assert!(
        app.engines
            .parked_view_mut(engine)
            .unwrap()
            .popups
            .plugin_scope(local)
            .is_some()
    );
    app.finish_journal_popup_layouts(vec![PopupPublication {
        acknowledged: true,
        engine,
        batch_id: 1,
        index: tasty_core::CoreState::new_base().tree_snapshot(),
    }]);
    let (_, mut retired) = app.engines.unpark_first().unwrap();
    assert_eq!(retired.popups.plugin_popup_ids().count(), 0);
    app.close_retired_window_popups(&mut retired);
    assert!(close_requests(&stub).is_empty());
    let mgr = app.plugin_manager.as_ref().unwrap();
    for (name, id, key) in before {
        assert_eq!(mgr.popup_decl_node_key(PLUGIN, name), Some(key));
        assert_eq!(mgr.find_open_popup_instance(PLUGIN, name), Some(id));
    }
    app.begin_plugin_shutdown();
    let sent = stub.drain_requests();
    assert!(
        sent.iter().any(|(method, _)| method == "shutdown"),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
    );
}

/// The checkpoint deadline drives a real journal halt with work still waiting to be written.
fn halt_journal(app: &mut App, engine: EngineId) {
    use crate::runtime::journal_product::{EngineBinding, view_record::StoredView};
    let binding = EngineBinding {
        journal_id: "popup-halt".into(),
        stream: "structure:slot-1".into(),
        incarnation: 1,
        runtime_epoch: 1,
        published_cut: None,
        revision: None,
    };
    let view = StoredView::capture(
        binding,
        &app.engines.read(engine).unwrap(),
        None,
        &crate::model::StructurePresentationSnapshot::default(),
    );
    app.journal.queue_view(view);
    let now = Instant::now();
    assert!(app.journal.has_pending_view_writes());
    assert!(
        !app.journal
            .shutdown_persistence_pending(&mut Some(now), now)
    );
    assert!(app.journal.is_halted() && !app.journal.pauses_observation());
}

fn restore_hidden_window(app: &mut App, active: &winit::event_loop::ActiveEventLoop) -> WindowId {
    let (engine, state) = app.engines.unpark_first().expect("a parked View");
    let window = Arc::new(
        active
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(128, 128)),
            )
            .expect("isolated X11 window"),
    );
    let id = window.id();
    let gpu = app
        .create_gpu_state(
            window.clone(),
            &crate::settings::Settings::default().appearance,
        )
        .expect("test GPU");
    app.register_window(
        gpu,
        state,
        engine,
        window,
        crate::app::event::WindowRequestOrigin::Agent,
    );
    id
}

/// Real native windows exercise both branches of request_halted_close. Run this by itself on
/// the E2E display, which has a GPU or software renderer.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn halted_nonlast_window_closes_its_survivor_and_last_window_shutdown_keeps_the_removed_popup_silent()
 {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let display = std::env::var("DISPLAY").expect("isolated test DISPLAY");
    let declared = std::env::var("TASTY_E2E_DISPLAY").expect("explicit E2E display");
    assert!(
        declared == "inherit" || declared == display,
        "E2E display mismatch"
    );
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = event_loop();
    let (mut app, engine, stub) = parked_app(&events);
    let removed = open_surface(&mut app, engine, "removed", 9_003);
    let local = app.engines.read(engine).unwrap().local_workspaces()[0].all_surface_ids()[0];
    let survivor = open_surface(&mut app, engine, "survivor", local);
    let (other, session) = crate::state::tests::test_state();
    app.engines.park_for_test(other, session);
    let mut ran = false;
    #[allow(deprecated)]
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) || ran {
            return;
        }
        ran = true;
        let first = restore_hidden_window(&mut app, active);
        let last = restore_hidden_window(&mut app, active);
        assert_eq!(app.main_window_count(), 2);
        halt_journal(&mut app, engine);
        app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_node_key(removed).is_none());
        assert!(mgr.popup_decl_node_key(PLUGIN, "removed").is_none());
        assert_eq!(
            mgr.find_open_popup_instance(PLUGIN, "survivor"),
            Some(survivor)
        );
        assert!(close_requests(&stub).is_empty());

        app.request_halted_close(first, active);
        assert_eq!(app.main_window_count(), 1);
        assert!(app.state.shutdown.is_none());
        assert_eq!(
            close_requests(&stub),
            [serde_json::json!({"instance_id":survivor,"reason":"host_shutdown"})]
        );
        assert!(
            app.plugin_manager
                .as_ref()
                .unwrap()
                .popup_decl_node_key(PLUGIN, "survivor")
                .is_none()
        );
        app.request_halted_close(last, active);
        let end = Instant::now() + Duration::from_secs(30);
        assert!(tasty_utils::test_wait::holds_by_every(
            end,
            Duration::from_millis(16),
            |last| {
                if !last && app.shutdown_needs_frames() {
                    app.drive_shutdown_frame(active);
                }
                matches!(
                    app.state.shutdown.as_ref().map(|sd| &sd.phase),
                    Some(ShutdownPhase::Exited)
                )
            }
        ));
        assert!(close_requests(&stub).is_empty());
    });
    assert!(ran, "X11 event loop resumed");
}
