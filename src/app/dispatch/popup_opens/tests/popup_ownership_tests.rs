//! Compare both Views' owning trees with the application-wide popup declaration index.
use super::{PLUGIN, child_picker, manager};
use crate::adapters::ui::popup::{
    PopupInstanceId, PopupPayload, PopupScope, PopupState, key_input::focus::PopupNode,
    kinds::file_picker::FILE_PICKER_POPUP_ID,
};
use crate::app::dispatch::plugin_popup_events::{close_retired_window, drain_plugin_popup_events};
use crate::app::engine_registry::EngineRegistry;
use crate::intent::OpenRequest;
use crate::plugin::PluginManager;
use crate::plugin_bridge::popup_scope::mount_opened_popup;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::MainViewState;
use std::collections::{BTreeMap, HashSet};

const DECLARATIONS: [&str; 2] = ["viewer", "surface"];

fn fixture() -> (MainViewState, EngineSession) {
    let (mut state, session) = crate::state::tests::two_pane_fixture();
    state
        .popups
        .refresh_layout(state.window_key.get(), &session.core_state);
    let def = crate::adapters::ui::popup::defs::find(FILE_PICKER_POPUP_ID).unwrap();
    state.popups.register_def(def, 1.0);
    state.popups.register(PopupState::new(
        "details",
        "details",
        egui::vec2(32.0, 32.0),
        PopupScope::Window,
    ));
    (state, session)
}

fn declare_surface(mgr: &mut PluginManager) {
    let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        serde_json::json!({"scope_kind": "surface", "size": {"width": 200, "height": 100}}),
    )
    .unwrap()
    .to_decl();
    mgr.declare_popup(PLUGIN, "surface", decl).unwrap();
}

fn mount(state: &mut MainViewState, mgr: &mut PluginManager, name: &str) -> u64 {
    let id = mgr
        .open_popup_instance(PLUGIN, name, serde_json::Value::Null)
        .unwrap();
    mount_opened_popup(state, mgr, id, Some(101));
    id
}

fn picker(state: &mut MainViewState, owner: u64) -> PopupInstanceId {
    let mut request = OpenRequest::new(FILE_PICKER_POPUP_ID, PopupScope::Window)
        .with_payload(PopupPayload::FilePicker(Box::new(child_picker(owner))));
    request.parent = Some(PopupNode::Plugin(owner));
    let id = state.popups.open_request(&request, true).unwrap();
    let popup = state.popups.instance(id).unwrap();
    assert_eq!(state.popups.parent_of(popup), request.parent);
    assert_eq!(Some(popup.scope()), state.popups.plugin_scope(owner));
    id
}

fn check(views: [&MainViewState; 2], mgr: &PluginManager) {
    let mut keys = HashSet::new();
    let mut plugins = BTreeMap::new();
    for view in views {
        for (id, key) in view
            .popups
            .check_ownership_for_test(view.window_key.get(), &mut keys)
        {
            assert!(
                plugins.insert(id, key).is_none(),
                "duplicate plugin in two Views"
            );
        }
    }
    let mut declarations = BTreeMap::new();
    for (id, meta) in mgr.popup_instances() {
        let key = plugins
            .remove(&id)
            .expect("open manager instance has a physical owner");
        assert_eq!(mgr.popup_node_key(id), Some(key));
        assert_eq!(meta.plugin_id, PLUGIN);
        assert!(
            declarations
                .insert(meta.popup_id.as_str(), (id, key))
                .is_none()
        );
    }
    assert!(plugins.is_empty(), "orphan plugin nodes: {plugins:?}");
    for name in DECLARATIONS {
        let entry = declarations.remove(name);
        assert_eq!(
            mgr.find_open_popup_instance(PLUGIN, name),
            entry.map(|(id, _)| id)
        );
        assert_eq!(
            mgr.popup_decl_node_key(PLUGIN, name),
            entry.map(|(_, key)| key)
        );
    }
    assert!(declarations.is_empty());
}

#[test]
fn mixed_tree_survives_layout_rebinding_park_and_disposal() {
    let (mut mgr, _stub) = manager();
    declare_surface(&mut mgr);
    let (mut a, session) = fixture();
    let (mut b, _other_session) = fixture();
    let window_id = mount(&mut b, &mut mgr, "viewer");
    let surface_id = mount(&mut a, &mut mgr, "surface");
    assert_eq!(mount(&mut b, &mut mgr, "surface"), surface_id);
    let original = mgr.popup_node_key(surface_id).unwrap();
    let child = picker(&mut a, surface_id);
    let mut details = OpenRequest::new("details", PopupScope::Window);
    details.parent = Some(PopupNode::Host(child));
    let grandchild = a.popups.open_request(&details, true).unwrap();
    check([&a, &b], &mgr);

    a.popups
        .refresh_layout(a.window_key.get(), &tasty_core::CoreState::new_base());
    assert_eq!(a.popups.unresolved_plugin_ids(), [surface_id]);
    check([&a, &b], &mgr);
    a.popups
        .refresh_layout(a.window_key.get(), &session.core_state);
    assert!(a.popups.unresolved_plugin_ids().is_empty());
    check([&a, &b], &mgr);

    let mut registry = EngineRegistry::default();
    let id = registry.park_for_test(a, session);
    let parked = registry.parked_view_mut(id).unwrap();
    check([parked, &b], &mgr);
    let (unparked, mut a) = registry.unpark_first_main().unwrap();
    assert_eq!(unparked, id);
    assert_eq!(a.popups.plugin_node_key(surface_id), Some(original));
    assert_eq!(
        a.popups.parent_of(a.popups.instance(grandchild).unwrap()),
        Some(PopupNode::Host(child))
    );
    check([&a, &b], &mgr);

    close_retired_window(&mut a, std::iter::once(&mut b), Some(&mut mgr));
    assert!(a.popups.instance(child).is_none());
    assert!(a.popups.instance(grandchild).is_none());
    assert!(mgr.popup_node_key(surface_id).is_none());
    assert!(b.popups.plugin_scope(window_id).is_some());
    check([&a, &b], &mgr);
    let current = mount(&mut b, &mut mgr, "surface");
    assert_ne!(mgr.popup_node_key(current).unwrap(), original);
    check([&a, &b], &mgr);
}

#[test]
fn failed_opens_and_reopens_agree_with_the_tree_in_both_window_orders() {
    let (mut mgr, stub) = manager();
    declare_surface(&mut mgr);
    let (a, _a_session) = fixture();
    let (b, _b_session) = fixture();
    let mut views = [a, b];
    let mut prior_keys = HashSet::new();
    for round in 0..12 {
        let first = round % 2;
        let second = 1 - first;
        let old = mount(&mut views[first], &mut mgr, "surface");
        let old_key = mgr.popup_node_key(old).unwrap();
        let old_child = picker(&mut views[first], old);
        let other = mount(&mut views[second], &mut mgr, "viewer");
        check([&views[0], &views[1]], &mgr);

        mgr.fail_popup_opens_for_test(PLUGIN, "declined");
        assert!(mgr.popup_node_key(old).is_none());
        assert!(mgr.popup_node_key(other).is_none());
        let new = mount(&mut views[second], &mut mgr, "surface");
        assert_ne!(new, old);
        assert_ne!(new, other);
        assert_eq!(mount(&mut views[second], &mut mgr, "surface"), new);
        let new_key = mgr.popup_node_key(new).unwrap();
        assert!(prior_keys.insert(old_key));
        assert!(prior_keys.insert(new_key));
        let new_child = picker(&mut views[second], new);
        drain_plugin_popup_events(views.iter_mut(), Some(&mut mgr));
        // An open error silently removes the plugin. Its picker stays at the layout root.
        let old_picker = views[first].popups.instance(old_child).unwrap();
        assert_eq!(views[first].popups.parent_of(old_picker), None);
        assert_eq!(old_picker.scope(), &PopupScope::Surface(101));
        let requests = stub.drain_requests();
        let opened: Vec<_> = requests
            .iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_OPEN)
            .map(|(_, params)| params["instance_id"].as_u64().unwrap())
            .collect();
        assert_eq!(
            opened,
            [old, other, new],
            "reusing the retry must not open a fourth instance"
        );
        assert!(
            !requests
                .iter()
                .any(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
        );
        assert!(views[second].popups.instance(new_child).is_some());
        assert_eq!(mgr.find_open_popup_instance(PLUGIN, "surface"), Some(new));
        check([&views[0], &views[1]], &mgr);

        views[first]
            .plugin_popup_closes
            .push((new, tasty_plugin_protocol::PopupCloseReason::Escape));
        drain_plugin_popup_events(views.iter_mut(), Some(&mut mgr));
        assert!(views[second].popups.instance(new_child).is_none());
        let closed = stub.drain_requests();
        assert_eq!(
            closed,
            [(
                tasty_plugin_protocol::METHOD_POPUP_CLOSED.to_owned(),
                serde_json::json!({"instance_id":new,"reason":"escape"})
            )]
        );
        views[first].popups.close_instance(
            old_child,
            crate::adapters::ui::popup::PopupCloseReason::Command,
        );
        check([&views[0], &views[1]], &mgr);
    }
    drop(stub);
    assert!(
        mgr.open_popup_instance(PLUGIN, "surface", serde_json::Value::Null)
            .is_none()
    );
    check([&views[0], &views[1]], &mgr);
}

#[test]
fn seeded_mixed_changes_preserve_every_index_after_each_operation() {
    let (mut mgr, stub) = manager();
    declare_surface(&mut mgr);
    let (a, a_session) = fixture();
    let (b, b_session) = fixture();
    let mut views = [a, b];
    let sessions = [a_session, b_session];
    let empty = tasty_core::CoreState::new_base();
    let mut seed = 0x6bf4_914eu32;
    let mut visited = [0; 8];
    for _ in 0..512 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let index = (seed >> 24) as usize % 2;
        let name = DECLARATIONS[(seed >> 12) as usize % 2];
        let operation = (seed >> 20) as usize % visited.len();
        let view = &mut views[index];
        let mut expected_close = None;
        let local = view.popups.plugin_popup_ids().find(|&id| {
            mgr.popup_instance(id)
                .is_some_and(|meta| meta.popup_id == name)
        });
        match operation {
            0 | 1 => {
                mount(view, &mut mgr, name);
            }
            2 => {
                let Some(id) = local else { continue };
                picker(view, id);
            }
            3 => {
                let parent = view
                    .popups
                    .instances_of(FILE_PICKER_POPUP_ID)
                    .next()
                    .map(|p| p.instance);
                let mut request = OpenRequest::new("details", PopupScope::Tab(102));
                request.parent = parent.map(PopupNode::Host);
                let id = view.popups.open_request(&request, true).unwrap();
                assert_eq!(
                    view.popups.parent_of(view.popups.instance(id).unwrap()),
                    request.parent
                );
            }
            4 => {
                let layout = if seed & 1 == 0 {
                    &empty
                } else {
                    &sessions[index].core_state
                };
                view.popups.refresh_layout(view.window_key.get(), layout);
            }
            5 => {
                let Some(id) = local else { continue };
                view.plugin_popup_closes
                    .push((id, tasty_plugin_protocol::PopupCloseReason::Escape));
                drain_plugin_popup_events(views.iter_mut(), Some(&mut mgr));
                assert!(mgr.popup_node_key(id).is_none());
                expected_close = Some(id);
            }
            6 => {
                mgr.fail_popup_opens_for_test(PLUGIN, "declined");
                drain_plugin_popup_events(views.iter_mut(), Some(&mut mgr));
            }
            _ => {
                view.popups.close("details");
            }
        }
        visited[operation] += 1;
        check([&views[0], &views[1]], &mgr);
        let closes: Vec<_> = stub
            .drain_requests()
            .into_iter()
            .filter_map(|(method, params)| {
                (method == tasty_plugin_protocol::METHOD_POPUP_CLOSED).then_some(params)
            })
            .collect();
        assert_eq!(
            closes,
            expected_close
                .into_iter()
                .map(|id| serde_json::json!({"instance_id":id,"reason":"escape"}))
                .collect::<Vec<_>>()
        );
    }
    assert!(visited.iter().all(|count| *count > 0), "{visited:?}");
}

#[test]
fn only_the_view_mounting_the_invalidated_popup_schedules_a_repaint() {
    use crate::plugin_bridge::popup_scope::queue_repaints;
    let (mut mgr, _stub) = manager();
    let (mut owner, _a) = fixture();
    let (mut other, _b) = fixture();
    let id = mount(&mut owner, &mut mgr, "viewer");
    assert!(queue_repaints(&mut owner, &[id, u64::MAX]));
    assert_eq!(owner.plugin_mesh_popup_pending_repaint, HashSet::from([id]));
    assert!(!queue_repaints(&mut other, &[id]));
    assert!(other.plugin_mesh_popup_pending_repaint.is_empty());
}
