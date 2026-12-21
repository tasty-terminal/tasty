use super::*;
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupCloseReason, PopupScope};
use crate::input::tree::links::test_link;
use crate::intent::OpenRequest;
use crate::state::focusing::focus_node::FocusNode;

pub(super) fn escape() -> InputEvent {
    InputEvent::Key(crate::adapters::ui::input::key_route::RouteKey {
        key: Some(egui::Key::Escape),
        modifiers: egui::Modifiers::NONE,
        super_held: false,
    })
}

#[test]
fn a_followup_starts_after_settlement_and_does_not_chain_again() {
    let (mut state, mut session) = crate::state::tests::test_state();
    let sid = state
        .focused_surface_id(&session.core_state)
        .expect("selected surface");
    let other = sid + 10_000;
    let mut row = crate::model::Workspace::new_with_terminal_marker(
        other,
        "Sibling".into(),
        other,
        other,
        other,
    );
    row.mirror = true;
    session.core_state.push_mirror_workspace(row);
    let engine = session.read();
    let sibling = engine.node_of_surface(other).unwrap().key();
    let key = engine.node_of_surface(sid).unwrap().key();
    state.popups.refresh_layout(state.window_key.get(), &engine);
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let branch = KeyPath::capture(&state, &engine, FocusNode::Surface(Some(sid)));
    let selected = std::sync::Mutex::new(Vec::new());
    let pick = |from, _: &super::super::links::SubtreeView<'_>| {
        selected.lock().unwrap().push(from);
        Some(if from == Some(key) { sibling } else { key })
    };
    let links = [test_link(KeyLevel::Window, &pick)];
    let mut entries = Vec::new();
    let mut first_child = None;
    let outcome = dispatch_with_links(
        &branch,
        &mut state,
        LayoutAccess::Read(&engine),
        super::super::links::Registered {
            table: &links,
            event: escape(),
        },
        |cx| {
            if cx.level() == Some(KeyLevel::Surface) {
                entries.push(cx.here());
                let owner_sid = cx.ports().surface().unwrap();
                let request =
                    OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Surface(owner_sid))
                        .focused();
                let child = cx.open_own(&request, true).expect(
                    "the previous singleton close settled before the second owner opened it",
                );
                if cx.here() == Some(key) {
                    let target = cx.reach_own_popup(child).unwrap();
                    cx.close(target, PopupCloseReason::Escape);
                    first_child = Some(child);
                } else {
                    assert!(cx.reach_own_popup(first_child.unwrap()).is_none());
                }
            }
            Flow::Pass
        },
    );
    assert_eq!(outcome, Outcome::Finished(Flow::Pass));
    assert_eq!(entries, [Some(key), Some(sibling)]);
    assert_eq!(*selected.lock().unwrap(), [Some(key)]);
    let focused = state
        .popups
        .focus()
        .expect("the followup focused its own child");
    assert_ne!(Some(focused), first_child);
    let address = state.popups.input_branch(focused);
    assert_eq!(address[0].scope(), &PopupScope::Surface(other));
    assert_eq!(address[0].layout(), Some(sibling));
    assert!(state.popups.input_child(key, None, focused).is_none());
}

#[test]
fn a_link_to_the_origin_does_not_deliver_the_key_twice() {
    let (mut state, session) = crate::state::tests::test_state();
    let engine = session.read();
    let surface = state.focused_surface_id(&engine).unwrap();
    let path = KeyPath::capture(&state, &engine, FocusNode::Surface(Some(surface)));
    let links = [test_link(KeyLevel::Window, &|from, _| from)];
    let mut deliveries = 0;
    let outcome = dispatch_with_links(
        &path,
        &mut state,
        LayoutAccess::Read(&engine),
        super::super::links::Registered {
            table: &links,
            event: escape(),
        },
        |cx| {
            if cx.ports().surface() == Some(surface) {
                deliveries += 1;
            }
            Flow::Pass
        },
    );
    assert_eq!(outcome, Outcome::Finished(Flow::Pass));
    assert_eq!(deliveries, 1);
}

#[test]
fn a_surface_default_cannot_retake_focus_from_the_popup_opened_by_its_handler() {
    let (mut state, session) = crate::state::tests::test_state();
    let engine = session.read();
    let sid = state.focused_surface_id(&engine).unwrap();
    let scope = PopupScope::Surface(sid);
    state.popups.refresh_layout(state.window_key.get(), &engine);
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let branch = KeyPath::capture(&state, &engine, FocusNode::Surface(Some(sid)));
    let mut child = None;
    for prevent in [false, true] {
        let outcome = dispatch(
            &branch,
            &mut state,
            LayoutAccess::Read(&engine),
            escape(),
            |cx| {
                if cx.level() == Some(KeyLevel::Surface) {
                    let own = cx.reach_self().unwrap();
                    let request = OpenRequest::new(
                        crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID,
                        scope.clone(),
                    );
                    let node = cx.open_own(&request, true).unwrap();
                    child = Some(node);
                    cx.focus(cx.reach_own_popup(node).unwrap());
                    cx.default_focus(own);
                    if prevent {
                        cx.prevent_default();
                    }
                }
                Flow::Pass
            },
        );
        assert_eq!(outcome, Outcome::Finished(Flow::Pass));
        assert!(child.is_some());
        assert_eq!(state.popups.focus(), child);
    }
}

/// Both leaves have the same persisted id; only the selected mirror leaf's
/// registration and object slot may take a mutable key delivery.
#[test]
fn a_registered_surface_receives_its_own_mutable_object_when_ids_collide() {
    use crate::adapters::ui::input::{key_class::KeyEventValue, key_nodes::PreparedKey};
    use crate::input::tree::{WindowAccess, handlers::KeyEvent};
    use crate::plugin_bridge::remote_surface::RemoteSurface;
    use crate::runtime::surfaces::surface_registry::test_definition;
    use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

    fn wrong(
        _: &mut dyn tasty_model::Surface,
        _: &mut NodeCx<'_>,
        _: &KeyEvent<'_>,
        _: bool,
    ) -> Flow {
        panic!("the unselected leaf's registration received the key")
    }
    fn right(
        surface: &mut dyn tasty_model::Surface,
        cx: &mut NodeCx<'_>,
        _: &KeyEvent<'_>,
        _: bool,
    ) -> Flow {
        let own = surface
            .as_any_mut()
            .downcast_mut::<RemoteSurface>()
            .unwrap();
        assert_eq!(own.kind_static, "selected");
        assert_eq!(cx.ports().surface(), Some(own.id));
        own.plugin_id = "handled".into();
        Flow::Handled
    }

    let (mut state, mut session) = crate::state::tests::test_state();
    let sid = state.focused_surface_id(&session.core_state).unwrap();
    let mut original = test_definition("representative");
    original.key_handler = wrong;
    session.runtime.surface_registry.register(original);
    let mut selected = test_definition("selected");
    selected.key_handler = right;
    session.runtime.surface_registry.register(selected);
    session.install_surface_object(
        sid,
        Box::new(RemoteSurface::new(
            sid,
            "representative",
            "original".into(),
            "Original".into(),
        )),
    );
    let other = sid + 10_000;
    let mut row = crate::model::Workspace::new_with_terminal_marker(
        other,
        "Mirror".into(),
        other,
        other,
        sid,
    );
    row.mirror = true;
    let tab = &mut row.pane_layout_mut().find_pane_mut(other).unwrap().tabs[0];
    let leaf = tab.layout_mut().find_surface_leaf_mut(sid).unwrap();
    leaf.replace_object(Box::new(RemoteSurface::new(
        sid,
        "selected",
        "selected".into(),
        "Selected".into(),
    )));
    let mirror_key = leaf.key();
    session.core_state.push_mirror_workspace(row);
    state.set_active_workspace_index(&session.core_state, 1);
    let representative = session.core_state.node_of_surface(sid).unwrap().key();
    assert_ne!(representative, mirror_key);
    let key = Key::Named(NamedKey::F6);
    let press = KeyEventValue {
        logical: &key,
        physical: PhysicalKey::Code(KeyCode::F6),
        mods: ModifiersState::CONTROL,
        pressed: true,
    };
    let plan = PreparedKey::capture(&state, &session.read(), &press, false, false, |_, _| {
        Default::default()
    });
    let _settled = plan.resolve(
        WindowAccess::Event(&mut state),
        LayoutAccess::Event(&mut session.core_state),
    );
    let index = session.core_state.tree_snapshot();
    let owner = |key| {
        session
            .core_state
            .surface_at(index.address_of(key).unwrap(), key)
            .unwrap()
            .object()
            .unwrap()
            .as_any()
            .downcast_ref::<RemoteSurface>()
            .unwrap()
            .plugin_id
            .as_str()
    };
    assert_eq!(owner(representative), "original");
    assert_eq!(owner(mirror_key), "handled");
    let press = KeyEventValue {
        logical: &Key::Named(NamedKey::Tab),
        physical: PhysicalKey::Code(KeyCode::Tab),
        mods: ModifiersState::empty(),
        pressed: true,
    };
    let plan = PreparedKey::capture(&state, &session.read(), &press, false, true, |_, _| {
        Default::default()
    });
    let routed = plan.resolve(
        WindowAccess::Event(&mut state),
        LayoutAccess::Event(&mut session.core_state),
    );
    assert_eq!(
        state.window_feeds_key(routed.decision, true, true),
        Some(false)
    );
    let port = |key| crate::input::tree::SurfacePort {
        id: sid,
        key: Some(key),
    };
    use crate::adapters::ui::input::key_nodes::KeyDecision;
    use crate::adapters::ui::input::key_route::KeyReceiver;
    use crate::state::focusing::held_keys::{HeldRoute, KeyPhase, PressNode};

    state.note_press_node(
        &session.core_state,
        Some((egui::Key::A, KeyPhase::Press)),
        KeyReceiver::Surface(sid),
    );
    assert_eq!(
        state.held_presses.node_of(egui::Key::A),
        Some(PressNode::Surface {
            sid,
            key: mirror_key
        })
    );
    let repeat = Some((egui::Key::A, KeyPhase::Repeat));
    assert_eq!(
        state
            .route_held_key(&session.core_state, repeat, KeyDecision::Current)
            .1,
        HeldRoute::Owned
    );

    assert!(state.segment_accepts_surface(port(mirror_key)));
    assert!(
        !state.segment_accepts_surface(port(representative)),
        "a duplicate domain id is not the receiving egui leaf"
    );
    state.set_active_workspace_index(&session.core_state, 0);
    assert_eq!(
        state
            .route_held_key(&session.core_state, repeat, KeyDecision::Current)
            .1,
        HeldRoute::Dropped
    );
}

#[test]
fn replacing_a_mirror_drops_its_pending_focus_and_repeat_even_when_all_domain_ids_match() {
    use crate::adapters::ui::input::key_nodes::KeyDecision;
    use crate::adapters::ui::input::key_route::KeyReceiver;
    use crate::input::tree::WindowAccess;
    use crate::state::focusing::held_keys::{HeldRoute, KeyPhase};

    let (mut state, mut session) = crate::state::tests::test_state();
    let core = &mut session.core_state;
    let sid = state.focused_surface_id(core).unwrap();
    let ws = sid + 10_000;
    let mirror = || {
        let mut row =
            crate::model::Workspace::new_with_terminal_marker(ws, "Mirror".into(), ws, ws, sid);
        row.mirror = true;
        row
    };
    core.push_mirror_workspace(mirror());
    state.set_active_workspace_index(core, 1);
    state.note_press_node(
        core,
        Some((egui::Key::A, KeyPhase::Press)),
        KeyReceiver::Surface(sid),
    );
    let path = KeyPath::capture(&state, core, FocusNode::Surface(Some(sid)));
    let mut effects = Effects::default();
    let result = walk(
        &path,
        &mut LayoutAccess::Read(core),
        WindowAccess::Event(&mut state),
        &mut effects,
        None,
        |cx| {
            assert_eq!(cx.level(), Some(KeyLevel::Surface));
            cx.focus(cx.reach_self().unwrap());
            Flow::Handled
        },
    );
    assert_eq!(result, Outcome::Finished(Flow::Handled));
    core.remove_mirror_workspace(ws).unwrap();
    core.push_mirror_workspace(mirror());
    state.set_active_workspace_index(core, 1);
    assert_eq!(state.focused_surface_id(core), Some(sid));
    state.tutorial.keyboard_focus = true;
    assert!(!effects.apply(&mut state, Some(core)));
    assert!(state.tutorial.keyboard_focus);
    let repeat = Some((egui::Key::A, KeyPhase::Repeat));
    assert_eq!(
        state.route_held_key(core, repeat, KeyDecision::Current).1,
        HeldRoute::Dropped
    );
    assert_eq!(
        dispatch(
            &path,
            &mut state,
            LayoutAccess::Event(core),
            escape(),
            |_| { panic!("the replacement must never receive the captured event") }
        ),
        Outcome::Gone,
    );
}
