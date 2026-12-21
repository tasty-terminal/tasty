//! Pointer bubble scenes. Two panes side by side: surface 11 (T, selected) on the left and
//! surface 12 (S) on the right, under one pane split.
use super::*;
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::intent::OpenRequest;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::pointer::popup_pointer::PointerLayer;

fn two_panes() -> (MainViewState, EngineSession) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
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
            pane: 1,
        },
        E::PaneSplit {
            target: 1,
            pane: 2,
            split: tasty_core::SplitSpec {
                direction: crate::model::SplitDirection::Vertical,
                ratio: tasty_core::Ratio::from_f32(0.5),
                placement: tasty_core::Placement::After,
            },
        },
    ];
    for (id, pane) in [(11, 1), (12, 2)] {
        events.push(E::TabCreated {
            id,
            pane,
            index: 0,
            name: "page".into(),
            surface: SurfaceSpec {
                id,
                kind: "terminal".into(),
                data: None,
            },
        });
    }
    let (mut state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    {
        let engine = session.borrow_mut();
        state.focus_surface_by_id(engine.core, 11);
    }
    {
        let engine = session.read();
        state.popups.refresh_layout(state.window_key.get(), &engine);
    }
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    (state, session)
}

fn leaf(core: &CoreState, sid: u32) -> NodeKey {
    core.node_of_surface(sid).unwrap().key()
}

fn split(core: &CoreState) -> NodeKey {
    core.workspace_at(0)
        .unwrap()
        .pane_layout()
        .split_key()
        .unwrap()
}

/// Keys on S's branch that are not on T's branch (S's leaf, tab, pane).
fn s_only(core: &CoreState) -> Vec<NodeKey> {
    let index = core.tree_snapshot();
    let t: Vec<_> = index
        .addressed_path(leaf(core, 11))
        .unwrap()
        .into_iter()
        .map(|(id, _)| id.key())
        .collect();
    index
        .addressed_path(leaf(core, 12))
        .unwrap()
        .into_iter()
        .map(|(id, _)| id.key())
        .filter(|key| !t.contains(key))
        .collect()
}

const PRIMARY: PointerEvent = PointerEvent::Press {
    primary: true,
    focus: true,
};

fn facts(core: &CoreState, state: &MainViewState, over_window: bool) -> PointerFacts {
    PointerFacts {
        over_window,
        selected: selected_leaf(state, core),
        scrolls: None,
    }
}

fn run(
    state: &mut MainViewState,
    core: &CoreState,
    hit: PointerHit,
    event: PointerEvent,
    facts: PointerFacts,
) -> (Delivered, Vec<Option<NodeKey>>) {
    let mut entered = Vec::new();
    let delivered = deliver_recorded(state, core, hit, event, facts, &mut |key| entered.push(key));
    (delivered, entered)
}

/// S opens its own child popup through its own context. Returns the popup's key.
fn open_child_of_s(state: &mut MainViewState, core: &CoreState) -> NodeKey {
    let path = KeyPath::from_layout(state, core, leaf(core, 12)).unwrap();
    let mut child = None;
    let outcome = dispatch::dispatch(
        &path,
        state,
        LayoutAccess::Read(core),
        InputEvent::Pointer(PointerEvent::Release),
        |cx| {
            if cx.ports().surface() == Some(12) {
                let request = OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Surface(12));
                child = cx.open_own(&request, true);
                return Flow::Handled;
            }
            Flow::Pass
        },
    );
    assert!(matches!(
        outcome,
        dispatch::Outcome::Finished(Flow::Handled)
    ));
    state
        .popups
        .input_branch(child.expect("S opened its child"))
        .first()
        .unwrap()
        .key()
}

/// E2-2: a press that starts at T and bubbles all the way up never enters S, S's tab or pane, or S's
/// child popup. The record holds T's whole branch, so it is not empty by construction.
#[test]
fn a_press_from_t_never_enters_the_sibling_branch() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let s_popup = open_child_of_s(&mut state, &engine);
    let t = leaf(&engine, 11);
    for over_window in [false, true] {
        let facts = facts(&engine, &state, over_window);
        let (delivered, entered) = run(&mut state, &engine, PointerHit::Surface(t), PRIMARY, facts);
        let forbidden = s_only(&engine);
        assert!(
            entered
                .iter()
                .flatten()
                .all(|key| !forbidden.contains(key) && *key != s_popup),
            "{entered:?}"
        );
        if over_window {
            // T passed (a window layer is over it); the bubble reached the window node.
            assert_eq!(delivered.route, PointerRoute::Above);
            let path = KeyPath::from_layout(&state, &engine, t).unwrap();
            assert_eq!(entered.len(), path.positions.len() - 1, "{entered:?}");
        } else {
            assert_eq!(delivered.route, PointerRoute::Content(Some((11, t))));
            assert_eq!(entered, [Some(t)]);
        }
    }
}

/// A release starts at the press node even when the pointer is now over S.
#[test]
fn a_release_goes_to_the_press_node_not_the_sibling_under_the_pointer() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let t = leaf(&engine, 11);
    let mut grabs = crate::state::pointer::pointer_grabs::PointerGrabs::default();
    grabs.hold_node(winit::event::MouseButton::Left, PointerHit::Surface(t));
    let from = grabs.node_of(winit::event::MouseButton::Left).unwrap();
    let facts = facts(&engine, &state, false);
    let (delivered, entered) = run(&mut state, &engine, from, PointerEvent::Release, facts);
    assert_eq!(delivered.route, PointerRoute::Content(Some((11, t))));
    assert_eq!(entered, [Some(t)]);
    grabs.release(winit::event::MouseButton::Left);
    assert_eq!(grabs.node_of(winit::event::MouseButton::Left), None);
}

/// A grab whose node is gone ends the release. It is not handed to the window or to the node now
/// under the pointer. A closed popup and a key that is no longer in the layout both end.
#[test]
fn a_release_of_a_vanished_press_node_ends_without_a_receiver() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let popup_key = open_child_of_s(&mut state, &engine);
    let node = state
        .popups
        .instance_for(COMMAND_PALETTE_POPUP_ID, &PopupScope::Surface(12))
        .map(PopupNode::Host)
        .unwrap();
    let grabbed = PointerHit::Popup {
        node,
        key: popup_key,
    };
    crate::input::tree::dispatch::close_popup(
        &mut state,
        node,
        crate::adapters::ui::popup::PopupCloseReason::Escape,
    );
    for (hit, over_window) in [(grabbed, true), (PointerHit::Surface(popup_key), false)] {
        let facts = facts(&engine, &state, over_window);
        let (delivered, entered) = run(&mut state, &engine, hit, PointerEvent::Release, facts);
        assert_eq!(delivered.route, PointerRoute::Ended, "{hit:?}");
        assert!(entered.is_empty(), "{entered:?}");
    }
    // Contrast: the window node itself is never gone.
    let facts = facts(&engine, &state, false);
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Window,
        PointerEvent::Release,
        facts,
    );
    assert_eq!(delivered.route, PointerRoute::Content(None));
}

/// The split node takes only a primary press on its own band and blocks the default focus. A press
/// or wheel that a surface passed up does not start a drag at the ancestor split.
#[test]
fn only_the_hit_split_takes_the_press_and_it_blocks_the_default_focus() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let split = split(&engine);
    let before = selected_leaf(&state, &engine);
    let facts_now = facts(&engine, &state, false);
    let (delivered, entered) = run(
        &mut state,
        &engine,
        PointerHit::Split(split),
        PRIMARY,
        facts_now,
    );
    assert_eq!(delivered.route, PointerRoute::Divider);
    assert!(delivered.prevented);
    assert_eq!(entered, [Some(split)]);
    assert_eq!(selected_leaf(&state, &engine), before);

    let secondary = PointerEvent::Press {
        primary: false,
        focus: true,
    };
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Split(split),
        secondary,
        facts_now,
    );
    assert_eq!(delivered.route, PointerRoute::Content(None));

    let t = leaf(&engine, 11);
    let over = facts(&engine, &state, true);
    let (delivered, entered) = run(&mut state, &engine, PointerHit::Surface(t), PRIMARY, over);
    assert!(
        entered.contains(&Some(split)),
        "the split was entered as an ancestor"
    );
    assert_eq!(delivered.route, PointerRoute::Above);
    assert!(!delivered.prevented);
    let (delivered, entered) = run(
        &mut state,
        &engine,
        PointerHit::Surface(t),
        PointerEvent::Wheel,
        facts_now,
    );
    assert!(entered.contains(&Some(split)));
    assert_eq!(delivered.route, PointerRoute::Unhandled);
}

/// The first primary press on an unselected leaf selects it once, as the effect after the bubble.
#[test]
fn a_press_on_an_unselected_leaf_selects_it_after_the_bubble() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let s = leaf(&engine, 12);
    assert_eq!(state.focused_surface_id(&engine), Some(11));
    let facts_now = facts(&engine, &state, true);
    let (delivered, entered) = run(
        &mut state,
        &engine,
        PointerHit::Surface(s),
        PRIMARY,
        facts_now,
    );
    assert_eq!(delivered.route, PointerRoute::Activate(12));
    assert!(!delivered.prevented);
    assert_eq!(entered, [Some(s)]);
    assert_eq!(state.focused_surface_id(&engine), Some(12));
    assert_eq!(selected_leaf(&state, &engine), Some(s));
    // Now selected: the next press is content, not another activation.
    let facts_now = facts(&engine, &state, false);
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Surface(s),
        PRIMARY,
        facts_now,
    );
    assert_eq!(delivered.route, PointerRoute::Content(Some((12, s))));
}

/// A press on a popup stops at the popup and focuses it after the bubble.
#[test]
fn a_press_on_a_popup_stops_there_and_focuses_it_after_the_bubble() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let key = open_child_of_s(&mut state, &engine);
    let node = state
        .popups
        .instance_for(COMMAND_PALETTE_POPUP_ID, &PopupScope::Surface(12))
        .map(PopupNode::Host)
        .unwrap();
    state.popups.focus_on_press(None);
    let facts_now = facts(&engine, &state, true);
    let (delivered, entered) = run(
        &mut state,
        &engine,
        PointerHit::Popup { node, key },
        PRIMARY,
        facts_now,
    );
    assert_eq!(delivered.route, PointerRoute::Above);
    assert_eq!(entered, [Some(key)]);
    assert_eq!(
        state.popups.focus().is_some(),
        state.popups.press_takes_focus(node)
    );
    assert_eq!(delivered.prevented, !state.popups.press_takes_focus(node));
}

/// The wheel: the leaf that can scroll takes it; a leaf that cannot passes and nobody takes it; a
/// wheel outside every leaf goes to the window (the selected surface).
#[test]
fn a_wheel_bubbles_to_the_first_node_that_scrolls() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let s = leaf(&engine, 12);
    let mut f = facts(&engine, &state, false);
    f.scrolls = Some(s);
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Surface(s),
        PointerEvent::Wheel,
        f,
    );
    assert_eq!(delivered.route, PointerRoute::Content(Some((12, s))));
    f.scrolls = None;
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Surface(s),
        PointerEvent::Wheel,
        f,
    );
    assert_eq!(delivered.route, PointerRoute::Unhandled);
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Window,
        PointerEvent::Wheel,
        f,
    );
    assert_eq!(delivered.route, PointerRoute::Content(None));
    f.over_window = true;
    let (delivered, _) = run(
        &mut state,
        &engine,
        PointerHit::Surface(s),
        PointerEvent::Wheel,
        f,
    );
    assert_eq!(delivered.route, PointerRoute::Above);
}

/// A registered key link never matches a pointer event: the link predicate reads the actual event.
#[test]
fn a_key_link_never_matches_a_pointer_event() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let t = leaf(&engine, 11);
    let s = leaf(&engine, 12);
    let path = KeyPath::from_layout(&state, &engine, t).unwrap();
    let pick = |_, _: &super::super::links::SubtreeView<'_>| Some(s);
    let links = [super::super::links::test_link(KeyLevel::Window, &pick)];
    let mut entered = Vec::new();
    let outcome = dispatch::dispatch_with_links(
        &path,
        &mut state,
        LayoutAccess::Read(&engine),
        super::super::links::Registered {
            table: &links,
            event: InputEvent::Pointer(PointerEvent::Wheel),
        },
        |cx| {
            entered.push(cx.here());
            Flow::Pass
        },
    );
    assert!(matches!(outcome, dispatch::Outcome::Finished(Flow::Pass)));
    assert!(!entered.contains(&Some(s)), "{entered:?}");
    assert!(entered.contains(&Some(t)));
}

/// The read-only descent on real geometry: the left content is T's leaf key, the band between the
/// panes is the pane split's own key, and a window layer over the band skips the split.
#[test]
fn the_hit_descends_to_the_leaf_or_the_split_under_the_point() {
    let (state, session) = two_panes();
    let engine = session.read();
    let rect = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1000.0),
        height: PhysicalPx(600.0),
    };
    let ws = engine.workspace_at(0).unwrap();
    let panes = state.pane_rects(&engine, ws, rect, 1.0);
    let left = panes.iter().find(|(id, _)| *id == 1).unwrap().1;
    let right = panes.iter().find(|(id, _)| *id == 2).unwrap().1;
    let mid_y = (left.y + left.height * 0.5).value();
    let band_x = ((left.x + left.width).value() + right.x.value()) * 0.5;
    let inside = ((left.x + left.width * 0.5).value(), mid_y);
    let hit =
        |layer, at, dividers| state.pointer_hit(&engine, layer, Some(at), rect, 1.0, dividers);
    assert_eq!(
        hit(PointerLayer::Content, inside, true),
        PointerHit::Surface(leaf(&engine, 11))
    );
    assert_eq!(
        hit(PointerLayer::Content, (band_x, mid_y), true),
        PointerHit::Split(split(&engine))
    );
    assert_ne!(
        hit(PointerLayer::Chrome, (band_x, mid_y), true),
        PointerHit::Split(split(&engine))
    );
    assert_ne!(
        hit(PointerLayer::Content, (band_x, mid_y), false),
        PointerHit::Split(split(&engine))
    );
    assert_eq!(hit(PointerLayer::Modal, inside, true), PointerHit::Window);
}

/// Before/after: the old press chain (divider first on content, then activation unless a modal or
/// popup blocks surfaces, then the window layer, then content) against the bubble, for every layer,
/// target and button.
#[test]
fn press_routes_match_the_old_chain() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let layers = [
        PointerLayer::Modal,
        PointerLayer::Banner,
        PointerLayer::Chrome,
        PointerLayer::Content,
    ];
    #[derive(Clone, Copy, Debug)]
    enum At {
        Band,
        Leaf(u32),
        Outside,
    }
    let mut compared = 0;
    for layer in layers {
        for at in [At::Band, At::Leaf(11), At::Leaf(12), At::Outside] {
            for primary in [true, false] {
                let selected = state.focused_surface_id(&engine);
                // The old chain.
                let old = if primary && layer.is_content() && matches!(at, At::Band) {
                    "divider"
                } else if primary
                    && !layer.blocks_surfaces()
                    && let At::Leaf(sid) = at
                    && selected != Some(sid)
                {
                    "activate"
                } else if !layer.is_content() {
                    "above"
                } else {
                    "content"
                };
                // The new hit descent (modelled for the band, which has no leaf under it here).
                let hit = match (layer, at) {
                    (PointerLayer::Modal, _) => PointerHit::Window,
                    (l, At::Band) if l.is_content() => PointerHit::Split(split(&engine)),
                    (_, At::Leaf(sid)) => PointerHit::Surface(leaf(&engine, sid)),
                    _ => PointerHit::Window,
                };
                let event = PointerEvent::Press {
                    primary,
                    focus: true,
                };
                let f = facts(&engine, &state, !layer.is_content());
                let (delivered, _) = run(&mut state, &engine, hit, event, f);
                let new = match delivered.route {
                    PointerRoute::Divider => "divider",
                    PointerRoute::Activate(_) => "activate",
                    PointerRoute::Above => "above",
                    PointerRoute::Content(_) => "content",
                    other => panic!("{other:?}"),
                };
                assert_eq!(new, old, "{layer:?} {at:?} primary={primary}");
                compared += 1;
                // Keep T selected for the next case.
                state.focus_surface_by_id(&engine, 11);
            }
        }
    }
    assert_eq!(compared, 32);
}

/// Before/after for the release: the old rule (a press kept above stays above, a modal blocks) and
/// the bubble from the press node agree for every press node and grab.
#[test]
fn release_routes_match_the_old_grab_rule() {
    let (mut state, session) = two_panes();
    let engine = session.read();
    let t = leaf(&engine, 11);
    let nodes = [
        PointerHit::Surface(t),
        PointerHit::Split(split(&engine)),
        PointerHit::Window,
    ];
    let mut compared = 0;
    for node in nodes {
        for above in [false, true] {
            let old = above;
            let f = facts(&engine, &state, above);
            let (delivered, entered) = run(&mut state, &engine, node, PointerEvent::Release, f);
            assert_eq!(
                delivered.route == PointerRoute::Above,
                old,
                "{node:?} {above}"
            );
            assert!(!entered.contains(&Some(leaf(&engine, 12))));
            compared += 1;
        }
    }
    assert_eq!(compared, 6);
}
