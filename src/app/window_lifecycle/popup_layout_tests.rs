//! Exercise the structure boundary without waiting for a redraw of the parked View.
use super::{PLUGIN, manager};
use crate::app::App;
use crate::app::auto_attach::test_rig::{ROW, app_with_saved_row, event_loop};
use crate::app::journal::PopupPublication;
use crate::runtime::engine_session::EngineId;
use std::sync::Arc;
use tasty_host_plugin::manager::CallerStub;
use winit::event_loop::EventLoop;
use winit::window::WindowId;

fn parked_app(events: &EventLoop<crate::AppEvent>) -> (App, EngineId, CallerStub) {
    let mut app = app_with_saved_row(events, None);
    let window = WindowId::from(u64::MAX - 2);
    let id = app.engines.of_window(window).unwrap();
    let (mut state, _) = crate::state::tests::test_state();
    state
        .popups
        .refresh_layout(state.window_key.get(), &app.engines.read(id).unwrap());
    assert_eq!(app.engines.park(window, state), Some(id));
    let (mgr, stub) = manager();
    app.plugin_manager = Some(mgr);
    (app, id, stub)
}

fn open_surface(app: &mut App, engine: EngineId, name: &str, surface: u32) -> u64 {
    let mgr = app.plugin_manager.as_mut().unwrap();
    let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        serde_json::json!({"scope_kind": "surface", "size": {"width": 200, "height": 100}}),
    )
    .unwrap()
    .to_decl();
    mgr.declare_popup(PLUGIN, name, decl).unwrap();
    let id = mgr
        .open_popup_instance(PLUGIN, name, serde_json::Value::Null)
        .unwrap();
    let state = app.engines.parked_view_mut(engine).unwrap();
    crate::plugin_bridge::popup_scope::mount_opened_popup(state, mgr, id, Some(surface));
    id
}

fn close_requests(stub: &CallerStub) -> Vec<serde_json::Value> {
    stub.drain_requests()
        .into_iter()
        .filter_map(|(method, params)| {
            (method == tasty_plugin_protocol::METHOD_POPUP_CLOSED).then_some(params)
        })
        .collect()
}

#[test]
fn removing_an_unattached_parked_row_closes_its_surface_popup_before_the_next_frame() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "removing_an_unattached_parked_row_closes_its_surface_popup_before_the_next_frame",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = event_loop();
    let (mut app, engine, stub) = parked_app(&events);
    let id = open_surface(&mut app, engine, "row", 9_003);
    app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
    assert!(app.saved_remote_row_engine(ROW).is_none());
    assert!(
        app.engines
            .parked_view_mut(engine)
            .unwrap()
            .popups
            .plugin_scope(id)
            .is_none()
    );
    assert_eq!(
        close_requests(&stub),
        [serde_json::json!({"instance_id":id, "reason":"host_shutdown"})]
    );
    let reopened = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .open_popup_instance(PLUGIN, "row", serde_json::Value::Null)
        .unwrap();
    assert_ne!(id, reopened);
}

#[test]
fn a_journal_poll_restores_scopes_and_distinguishes_acked_from_failed_removals() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_journal_poll_restores_scopes_and_distinguishes_acked_from_failed_removals",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = event_loop();
    let (mut app, engine, stub) = parked_app(&events);
    let local_surface =
        app.engines.read(engine).unwrap().local_workspaces()[0].all_surface_ids()[0];
    let mirror_id = open_surface(&mut app, engine, "mirror", 9_003);
    let local_id = open_surface(&mut app, engine, "local", local_surface);
    let full = app.engines.read(engine).unwrap().tree_snapshot();
    let row = app
        .engines
        .get_mut(engine)
        .unwrap()
        .remove_mirror_workspace(ROW)
        .unwrap();
    let without_row = app.engines.read(engine).unwrap().tree_snapshot();
    app.engines
        .get_mut(engine)
        .unwrap()
        .push_mirror_workspace(row);
    let empty = tasty_core::CoreState::new_base().tree_snapshot();
    let publication =
        |batch_id, index: &Arc<tasty_core::TreeIndex>, acknowledged| PopupPublication {
            batch_id,
            engine,
            index: index.clone(),
            acknowledged,
        };

    app.finish_journal_popup_layouts(vec![
        publication(20, &without_row, true),
        publication(21, &full, true),
    ]);
    assert!(close_requests(&stub).is_empty());
    assert_eq!(
        app.plugin_manager
            .as_ref()
            .unwrap()
            .popup_instances()
            .count(),
        2
    );
    app.finish_journal_popup_layouts(vec![
        publication(22, &without_row, true),
        publication(23, &empty, false),
    ]);
    assert_eq!(
        close_requests(&stub),
        [serde_json::json!({"instance_id":mirror_id,"reason":"host_shutdown"})]
    );
    assert_eq!(
        app.plugin_manager
            .as_ref()
            .unwrap()
            .popup_instances()
            .count(),
        0
    );
    let state = app.engines.parked_view_mut(engine).unwrap();
    assert!(state.popups.plugin_scope(mirror_id).is_none());
    assert!(state.popups.plugin_scope(local_id).is_none());
}

#[test]
fn a_removed_row_defers_its_picker_to_the_orphan_pass_and_cancels_a_surviving_picker_at_once() {
    use crate::adapters::ui::popup::{
        PopupCloseReason, PopupScope,
        file_picker::{FILE_PICKER_POPUP_ID, instances},
        focus::PopupNode,
    };
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_removed_row_defers_its_picker_to_the_orphan_pass_and_cancels_a_surviving_picker_at_once",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = event_loop();
    let (mut app, engine, stub) = parked_app(&events);
    let owner = open_surface(&mut app, engine, "row", 9_003);
    let state = app.engines.parked_view_mut(engine).unwrap();
    instances::install_for_test(
        state,
        PopupScope::Surface(9_003),
        super::child_picker(owner),
    );
    let child = state
        .popups
        .instances_of(FILE_PICKER_POPUP_ID)
        .next()
        .unwrap();
    assert_eq!(
        state.popups.parent_of(child),
        Some(PopupNode::Plugin(owner))
    );
    let child = child.instance;

    // A picker already in another View retains its original requester and live window scope.
    let (mut other, session) = crate::state::tests::test_state();
    other
        .popups
        .refresh_layout(other.window_key.get(), &session.as_ref().read());
    instances::install_for_test(&mut other, PopupScope::Window, super::child_picker(owner));
    other
        .plugin_popup_closes
        .push((owner, tasty_plugin_protocol::PopupCloseReason::OutsideClick));
    let other = app.engines.park_for_test(other, session);
    app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
    assert_eq!(
        close_requests(&stub),
        [serde_json::json!({"instance_id":owner,"reason":"outside_click"})]
    );

    let surviving = app.engines.parked_view_mut(other).unwrap();
    let closed = surviving.popups.take_closed_queue();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].reason, PopupCloseReason::ParentClosed);
    instances::finish(surviving, &closed[0]);
    assert_eq!(
        surviving.dialogs.finished_file_pickers[0].result,
        crate::state::FilePickerResult::Cancelled
    );

    let state = app.engines.parked_view_mut(engine).unwrap();
    let pending = state
        .popups
        .instance(child)
        .expect("wait for the host orphan pass");
    assert!(pending.layout_key().is_none());
    assert!(state.popups.parent_of(pending).is_none());
    assert!(state.popups.take_closed_queue().is_empty());
    state.popups.close_scope_orphans();
    let closed = state.popups.take_closed_queue();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].instance, child);
    assert_eq!(closed[0].reason, PopupCloseReason::TargetGone);
    instances::finish(state, &closed[0]);
    assert_eq!(
        state.dialogs.finished_file_pickers[0].result,
        crate::state::FilePickerResult::Cancelled
    );
    state.popups.close_scope_orphans();
    assert!(state.popups.take_closed_queue().is_empty());
    assert!(close_requests(&stub).is_empty());
}

#[path = "popup_shutdown_tests.rs"]
mod shutdown;

#[path = "popup_queue_tests.rs"]
mod queue;
