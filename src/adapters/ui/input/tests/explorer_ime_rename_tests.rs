use super::*;
use winit::keyboard::{KeyCode, ModifiersState};

const RENAME: InputOwner = InputOwner::Rename {
    surface: 7,
    popup: 11,
};

fn update(keys: &mut ExplorerImeKeys, event: Ime, owner: Option<InputOwner>) {
    keys.ime(&event, Some(7));
    keys.rename_ime(&event, owner);
}
fn composing() -> ExplorerImeKeys {
    let mut keys = ExplorerImeKeys::default();
    update(
        &mut keys,
        Ime::Preedit("간".into(), Some((3, 3))),
        Some(RENAME),
    );
    keys
}
fn end(keys: &mut ExplorerImeKeys) {
    for event in [
        Ime::Preedit(String::new(), None),
        Ime::Commit("간".into()),
        Ime::Preedit(String::new(), None),
    ] {
        update(keys, event, Some(RENAME));
    }
}

#[test]
fn rename_raw_enter_is_owned_through_commit_but_next_genuine_press_is_not() {
    for code in [KeyCode::Enter, KeyCode::NumpadEnter] {
        let key = PhysicalKey::Code(code);
        let mut keys = composing();
        keys.press(key, Some(RENAME), Instant::now(), None);
        // XIM can deliver a native release before clear/Commit and replay the press later.
        // Only native presses replace ownership; releasing is not evidence of replay delivery.
        end(&mut keys);
        assert_eq!(keys.take(key, Instant::now(), Some(7)), Some(RENAME));
        keys.press(key, Some(RENAME), Instant::now(), None);
        assert_eq!(keys.take(key, Instant::now(), Some(7)), None);
    }
}

#[test]
fn rename_unforwarded_end_never_claims_distinct_genuine_press_even_in_same_batch() {
    let key = PhysicalKey::Code(KeyCode::Enter);
    for captured_ending_press in [false, true] {
        for repeated in [0, 1, 3] {
            let mut keys = composing();
            if captured_ending_press {
                keys.press(key, Some(RENAME), Instant::now(), None);
            }
            end(&mut keys);
            for _ in 0..repeated {
                end(&mut keys);
            }
            // No ending KeyboardInput was forwarded. No batch boundary or delay is needed:
            // the distinct native press itself replaces ownership before its own replay.
            keys.press(key, Some(RENAME), Instant::now(), None);
            assert_eq!(keys.take(key, Instant::now(), Some(7)), None);
        }
    }
}

#[test]
fn rename_requires_its_own_nonempty_preedit_not_enabled_mode_or_background_composition() {
    let key = PhysicalKey::Code(KeyCode::Enter);
    for event in [
        Ime::Enabled,
        Ime::Preedit(String::new(), None),
        Ime::Commit("간".into()),
    ] {
        let mut keys = ExplorerImeKeys::default();
        update(&mut keys, event, Some(RENAME));
        keys.press(key, Some(RENAME), Instant::now(), None);
        assert_eq!(keys.take(key, Instant::now(), Some(7)), None);
    }
    let mut keys = ExplorerImeKeys::default();
    update(&mut keys, Ime::Preedit("간".into(), Some((3, 3))), None);
    keys.press(key, Some(RENAME), Instant::now(), None);
    assert_eq!(
        keys.take(key, Instant::now(), Some(7)),
        None,
        "opening Rename must not inherit background preedit"
    );
    let mut keys = composing();
    keys.press(
        key,
        Some(InputOwner::Rename {
            surface: 7,
            popup: 12,
        }),
        Instant::now(),
        None,
    );
    assert_eq!(
        keys.take(key, Instant::now(), Some(7)),
        None,
        "reopened popup needs its own composition"
    );
    keys.press(
        key,
        Some(InputOwner::Rename {
            surface: 8,
            popup: 11,
        }),
        Instant::now(),
        None,
    );
    assert_eq!(keys.take(key, Instant::now(), Some(8)), None);
}

#[test]
fn rename_reset_disabled_and_window_focus_reset_discard_late_ownership() {
    let key = PhysicalKey::Code(KeyCode::Enter);
    for reset in 0..3 {
        let mut keys = composing();
        keys.press(key, Some(RENAME), Instant::now(), None);
        match reset {
            0 => keys.reset_rename(),
            1 => update(&mut keys, Ime::Disabled, Some(RENAME)),
            _ => keys = ExplorerImeKeys::default(),
        }
        end(&mut keys);
        assert_eq!(keys.take(key, Instant::now(), Some(7)), None);
        keys.press(key, Some(RENAME), Instant::now(), None);
        assert_eq!(keys.take(key, Instant::now(), Some(7)), None);
    }
}

#[test]
fn rename_only_consumes_its_enter_and_keeps_other_editor_and_popup_keys() {
    let bindings = crate::settings::KeybindingSettings::default();
    let mods = ModifiersState::empty();
    assert!(RENAME.consumes(&bindings, &Key::Named(NamedKey::Enter), mods));
    for key in [
        NamedKey::Escape,
        NamedKey::Delete,
        NamedKey::ArrowDown,
        NamedKey::Tab,
    ] {
        assert!(!RENAME.consumes(&bindings, &Key::Named(key), mods));
    }
    assert!(!RENAME.consumes(&bindings, &Key::Character("a".into()), mods));
}

#[test]
fn rename_owner_requires_current_focused_explorer_entry_popup_and_respects_other_popups() {
    use crate::adapters::ui::popup::PopupState;
    use crate::runtime::surfaces::surface_binding::SurfaceBinding;
    use crate::state::RenameTarget;
    let (mut state, engine) = crate::state::tests::test_state();
    let read = engine.read();
    let sid = read.workspace_at(0).unwrap().all_surface_ids()[0];
    // Target admission uses a real current binding; no filesystem or surface factory runs here.
    let entry = || {
        crate::adapters::ui::menus::rename_popup::RenamePayload::new(
            RenameTarget::ExplorerEntry {
                surface_id: sid,
                path: "owned-fixture.txt".into(),
                binding: SurfaceBinding::capture(&read, sid).unwrap(),
            },
            String::new(),
        )
    };
    crate::adapters::ui::menus::rename_popup::open_for_test(
        &mut state,
        entry(),
        crate::model::popup_kind::PopupScope::Window,
        None,
    );
    let owner =
        rename_input_owner(&state, &read).expect("focused Explorer Rename must participate");
    assert_eq!(owner.surface(), sid);
    state.popups.set_focused("rename", false);
    assert_eq!(rename_input_owner(&state, &read), None);
    state.popups.set_focused("rename", true);
    // 열려 있기만 한 plugin 팝업은 rename 입력을 가져가지 않는다. 키 주인인 plugin 팝업은 가져간다.
    state.plugin_popup_open = true;
    assert_eq!(
        rename_input_owner(&state, &read).map(|o| o.surface()),
        Some(sid)
    );
    state
        .popups
        .mount_plugin_for_test(9, crate::model::popup_kind::PopupScope::Window);
    state.popups.set_focus(Some(
        crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(9),
    ));
    assert_eq!(rename_input_owner(&state, &read), None);
    state.popups.detach_plugin(9);
    state.popups.set_focused("rename", true);
    state.plugin_popup_open = false;
    state.popups.register(PopupState::new(
        "other",
        "",
        egui::Vec2::ZERO,
        crate::model::popup_kind::PopupScope::Window,
    ));
    state
        .popups
        .open_centered_focused("other", crate::model::popup_kind::PopupScope::Window);
    assert_eq!(rename_input_owner(&state, &read), None);
    state.popups.close("other");
    state.popups.close("rename");
    crate::adapters::ui::menus::rename_popup::open_for_test(
        &mut state,
        entry(),
        crate::model::popup_kind::PopupScope::Window,
        None,
    );
    assert_ne!(
        rename_input_owner(&state, &read),
        Some(owner),
        "reopening changes ownership"
    );
    for rename in crate::adapters::ui::menus::rename_popup::instances_mut(&mut state) {
        rename.target = RenameTarget::TabName { tab_id: 1 };
    }
    assert_eq!(
        rename_input_owner(&state, &read),
        None,
        "other rename targets are outside this fix"
    );
}

/// Two Explorer Renames on surfaces 101 (A) and 201 (B), B opened last so it is on top and focused.
/// Each box sits inside its own Surface cover and the covers do not overlap, as a pass would publish
/// them. A press inside A's box then moves focus to A through the window's press entry; the pass that
/// raises a pressed popup has not run, so B keeps the highest sequence.
struct TwoRenames {
    state: crate::state::MainViewState,
    session: crate::runtime::engine::engine_session::EngineSession,
    a: crate::adapters::ui::popup::PopupInstanceId,
    b: crate::adapters::ui::popup::PopupInstanceId,
}

fn two_renames_with_a_pressed() -> TwoRenames {
    use crate::adapters::ui::popup::key_input::occlusion::Occluder;
    use crate::runtime::surfaces::surface_binding::SurfaceBinding;
    use crate::state::RenameTarget;
    let (mut state, session) = crate::state::tests::two_pane_fixture();
    let read = session.read();
    let mut open = |sid: u32| {
        let entry = crate::adapters::ui::menus::rename_popup::RenamePayload::new(
            RenameTarget::ExplorerEntry {
                surface_id: sid,
                path: "owned-fixture.txt".into(),
                binding: SurfaceBinding::capture(&read, sid).unwrap(),
            },
            String::new(),
        );
        crate::adapters::ui::menus::rename_popup::open_for_test(
            &mut state,
            entry,
            crate::model::popup_kind::PopupScope::Surface(sid),
            None,
        )
        .expect("rename opens")
    };
    let a = open(101);
    let b = open(201);
    let z = |state: &crate::state::MainViewState, iid| state.popups.instance(iid).unwrap().z_seq;
    let (z_a, z_b) = (z(&state, a), z(&state, b));
    let rect = |x: f32, w: f32| egui::Rect::from_min_size(egui::pos2(x, 20.0), egui::vec2(w, w));
    state.popup_paint.host.covers = vec![
        Occluder::host(state.popups.instance(a).unwrap(), rect(0.0, 200.0)),
        Occluder::host(state.popups.instance(b).unwrap(), rect(300.0, 200.0)),
    ];
    state.popup_paint.host.boxes = vec![
        Occluder::host(state.popups.instance(a).unwrap(), rect(20.0, 100.0)),
        Occluder::host(state.popups.instance(b).unwrap(), rect(320.0, 100.0)),
    ];
    state.take_press_snapshot(&read, egui::pos2(70.0, 70.0), egui::PointerButton::Primary);
    assert_eq!(
        state.focus_node(&read),
        crate::state::focusing::focus_node::FocusNode::Popup(
            crate::adapters::ui::popup::key_input::focus::PopupNode::Host(a)
        ),
        "the press moves focus to A"
    );
    assert_eq!(
        (z(&state, a), z(&state, b)),
        (z_a, z_b),
        "the press raises nothing"
    );
    drop(read);
    TwoRenames {
        state,
        session,
        a,
        b,
    }
}

#[test]
fn rename_owner_reads_the_sequence_of_the_focused_rename_instance() {
    let scene = two_renames_with_a_pressed();
    let read = scene.session.read();
    let z_a = scene.state.popups.instance(scene.a).unwrap().z_seq;
    let z_b = scene.state.popups.instance(scene.b).unwrap().z_seq;
    assert!(z_a < z_b, "B is on top");
    assert_eq!(
        scene.state.popups.open_geometry("rename").map(|g| g.0),
        Some(z_b)
    );
    assert_eq!(
        rename_input_owner(&scene.state, &read),
        Some(InputOwner::Rename {
            surface: 101,
            popup: z_a,
        }),
        "rename owner took its sequence from another instance"
    );
}

#[test]
fn closing_another_rename_keeps_the_composition_owner() {
    let TwoRenames {
        mut state,
        session,
        a,
        b,
    } = two_renames_with_a_pressed();
    let read = session.read();
    let key = PhysicalKey::Code(KeyCode::Enter);
    let mut keys = ExplorerImeKeys::default();
    let feed = |keys: &mut ExplorerImeKeys, state: &crate::state::MainViewState, event: Ime| {
        keys.ime(&event, Some(101));
        keys.rename_ime(&event, rename_input_owner(state, &read));
    };
    assert!(
        matches!(
            rename_input_owner(&state, &read),
            Some(InputOwner::Rename { surface: 101, .. })
        ),
        "A's Rename owns input before composing"
    );
    feed(&mut keys, &state, Ime::Preedit("간".into(), Some((3, 3))));
    let z_a = state.popups.instance(a).unwrap().z_seq;
    state
        .popups
        .close_instance(b, crate::adapters::ui::popup::PopupCloseReason::Command);
    assert!(
        state.popups.instance(b).is_none_or(|p| !p.open),
        "B is closed"
    );
    assert_eq!(
        state.focus_node(&read),
        crate::state::focusing::focus_node::FocusNode::Popup(
            crate::adapters::ui::popup::key_input::focus::PopupNode::Host(a)
        ),
        "A keeps focus"
    );
    assert_eq!(
        state.popups.instance(a).unwrap().z_seq,
        z_a,
        "A keeps its sequence"
    );
    let pressed = raw_key_owner(&mut state, &read);
    keys.press(key, pressed, Instant::now(), None);
    for event in [
        Ime::Preedit(String::new(), None),
        Ime::Commit("간".into()),
        Ime::Preedit(String::new(), None),
    ] {
        feed(&mut keys, &state, event);
    }
    let paired = keys.take(key, Instant::now(), Some(101));
    assert!(
        paired.is_some() && paired == rename_input_owner(&state, &read),
        "rename composition lost its owner when another rename closed"
    );
}
