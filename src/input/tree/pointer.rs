//! Pointer events start at the hit node and bubble along its branch, like keys (§2.3, §2.11).
//!
//! The hit is a read-only descent from the window (`MainViewState::pointer_hit`). It only chooses a
//! key. The chosen branch is captured once as a [`KeyPath`] and re-entered by address by the same
//! dispatcher as keys, carrying the actual [`InputEvent::Pointer`]. Nodes outside that branch,
//! including sibling surfaces and their popups, are never visited.
//!
//! A release starts at the node recorded for that button when it was pressed (the grab,
//! `PointerGrabs::node_of`), wherever the pointer is now. If that node is gone the release ends
//! there: it is not handed to the window or to whatever is under the pointer now.
//!
//! The default action of a press (focus) is an effect applied once after the bubble. A handler that
//! suppresses it marks the effect box (`NodeCx::prevent_default`); `Flow` stays `Handled`/`Pass`.

use super::dispatch::{self, Flow, InputEvent, LayoutAccess, NodeCx, Outcome};
use super::path::KeyPath;
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::core::CoreState;
use crate::state::MainViewState;
use crate::state::focusing::focus_node::FocusNode;
use tasty_model::NodeKey;

/// The deepest node under a pointer position, chosen by the read-only descent. Each layout variant
/// carries the actual key of the node whose rectangle or divider band was hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerHit {
    /// A popup node (box, dropdown, covering range) and its runtime key at hit time.
    Popup { node: PopupNode, key: NodeKey },
    /// A split node whose divider band holds the position.
    Split(NodeKey),
    /// A displayed surface leaf.
    Surface(NodeKey),
    /// The window node itself: a modal, a window-drawn layer, or no layout node.
    Window,
}

impl PointerHit {
    /// 이동·뗌의 수신자는 이 창에서 여전히 그리는 동일한 노드여야 한다.
    pub(crate) fn capture_visible(self, state: &MainViewState, core: &CoreState) -> bool {
        use tasty_core::NodeKind;
        let key = match self {
            Self::Window => return true,
            Self::Popup { node, key } => return state.popups.node_key(node) == Some(key),
            Self::Surface(key) | Self::Split(key) => key,
        };
        let index = core.tree_snapshot();
        let Some(branch) = index.addressed_path(key) else {
            return false;
        };
        let Some((node, _)) = branch.first() else {
            return false;
        };
        let Some(ws) = core.workspace_at(state.active_workspace_index(core)) else {
            return false;
        };
        if !state.window_drawn
            || branch.last().is_none_or(|(root, _)| root.key() != ws.key())
            || state.layout_node_covered(core, *node)
        {
            return false;
        }
        let Some((tab, _)) = branch.iter().find(|(n, _)| n.kind() == NodeKind::Tab) else {
            return node.kind() == NodeKind::PaneSplit;
        };
        branch
            .iter()
            .find(|(n, _)| n.kind() == NodeKind::Pane)
            .and_then(|(pane, _)| ws.pane_layout().find_pane(core.domain_id_of(*pane)?))
            .is_some_and(|pane| {
                state.drawn_tab(pane).is_some_and(|drawn| {
                    drawn.key() == tab.key() && state.draws_tab(core, pane, drawn)
                })
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerEvent {
    /// `focus` is false for a press that does not move focus (a button egui does not take, or no
    /// position).
    Press {
        primary: bool,
        focus: bool,
    },
    Release,
    Wheel,
}

/// The consumer the bubble chose. The view runs it after the bubble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerRoute {
    /// A layer above the layout (popup, banner, egui chrome, modal) keeps the event.
    Above,
    /// The hit split node took the press, or the release of its press.
    Divider,
    /// The first primary press on a surface leaf that is not selected. The selection moved as the
    /// default action after the bubble; the press is consumed.
    Activate(u32),
    /// Layout content. `Some` is the surface leaf that took it; `None` is the window's own area.
    Content(Option<(u32, NodeKey)>),
    /// Every node passed (for example a wheel over a surface that cannot scroll).
    Unhandled,
    /// The grabbed node is gone. The release ends without a receiver.
    Ended,
}

/// Facts the window knows about this event that are not tree nodes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PointerFacts {
    /// A window-drawn layer (banner, egui chrome, title bar, modal) lies over the hit node. For a
    /// release it means the press was kept above.
    pub(crate) over_window: bool,
    /// The selected surface leaf when the event arrived.
    pub(crate) selected: Option<NodeKey>,
    /// The surface leaf that can take this wheel (a terminal or a mesh leaf), decided by its owner.
    pub(crate) scrolls: Option<NodeKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Delivered {
    pub(crate) route: PointerRoute,
    /// The node whose handler took the event.
    pub(crate) node: Option<NodeKey>,
    /// The press's default action (focus) was suppressed.
    pub(crate) prevented: bool,
}

impl KeyPath {
    /// The branch from the hit node up to the engine. `None` if the hit node is gone.
    pub(crate) fn at_pointer(
        state: &MainViewState,
        core: &CoreState,
        hit: PointerHit,
    ) -> Option<Self> {
        match hit {
            PointerHit::Popup { node, key } => {
                let live = state.popups.input_branch(node).first()?.key() == key;
                live.then(|| Self::capture(state, core, FocusNode::Popup(node)))
            }
            PointerHit::Split(key) | PointerHit::Surface(key) => {
                Self::from_layout(state, core, key)
            }
            PointerHit::Window => Some(Self::window(state, core)),
        }
    }
}

/// The selected surface leaf: the selected surface of the drawn tab of the selected pane in the
/// active workspace. Another leaf with the same domain id is not selected.
pub(crate) fn selected_leaf(state: &MainViewState, core: &CoreState) -> Option<NodeKey> {
    core.workspace_at(state.active_workspace_index(core))?;
    let pane = state.focused_pane(core)?;
    let tab = state.drawn_tab(pane)?;
    let sid = state.focused_surface_id(core)?;
    core.tree_snapshot()
        .surface_in_tab(tab.key(), sid)
        .map(tasty_core::TreeNodeId::key)
}

/// Bubble one pointer event from `hit`.
pub(crate) fn deliver(
    state: &mut MainViewState,
    core: &CoreState,
    hit: PointerHit,
    event: PointerEvent,
    facts: PointerFacts,
) -> Delivered {
    deliver_recorded(state, core, hit, event, facts, &mut |_| {})
}

/// Like [`deliver`], and every node the dispatcher entered is reported to `entered` in order.
pub(crate) fn deliver_recorded(
    state: &mut MainViewState,
    core: &CoreState,
    hit: PointerHit,
    event: PointerEvent,
    facts: PointerFacts,
    entered: &mut dyn FnMut(Option<NodeKey>),
) -> Delivered {
    let ended = Delivered {
        route: PointerRoute::Ended,
        node: None,
        prevented: false,
    };
    let Some(path) = KeyPath::at_pointer(state, core, hit) else {
        return ended;
    };
    let takes = match hit {
        PointerHit::Popup { node, .. } => state.popups.press_takes_focus(node),
        _ => false,
    };
    let mut taken = None;
    let mut prevented = false;
    let mut start = true;
    let outcome = dispatch::dispatch(
        &path,
        state,
        LayoutAccess::Read(core),
        InputEvent::Pointer(event),
        |cx| {
            entered(cx.here());
            let at_start = std::mem::replace(&mut start, false);
            let node = Node {
                hit,
                at_start,
                takes,
            };
            match node.visit(cx, event, facts, &mut prevented) {
                Some(route) => {
                    taken = Some((route, cx.here()));
                    Flow::Handled
                }
                None => Flow::Pass,
            }
        },
    );
    match (outcome, taken) {
        (Outcome::Finished(Flow::Handled), Some((route, node))) => Delivered {
            route,
            node,
            prevented,
        },
        (Outcome::Finished(_), _) => Delivered {
            route: PointerRoute::Unhandled,
            node: None,
            prevented,
        },
        (Outcome::Gone, _) => ended,
    }
}

/// What a handler knows about where it stands on the branch.
struct Node {
    hit: PointerHit,
    at_start: bool,
    takes: bool,
}

impl Node {
    /// The handler of each node kind, chosen in one place.
    fn visit(
        &self,
        cx: &mut NodeCx<'_>,
        event: PointerEvent,
        facts: PointerFacts,
        prevented: &mut bool,
    ) -> Option<PointerRoute> {
        if cx.ports().popup().is_some() {
            // A press gives the popup focus after the bubble, unless the popup refuses it.
            if let PointerEvent::Press { focus: true, .. } = event
                && let Some(me) = cx.reach_self()
            {
                cx.default_focus(me);
                if !self.takes {
                    cx.prevent_default();
                    *prevented = true;
                }
            }
            return Some(PointerRoute::Above);
        }
        match cx.level() {
            Some(KeyLevel::Surface) => self.surface(cx, event, facts),
            Some(KeyLevel::Window) => self.window(event, facts),
            Some(_) => None,
            // A split node takes only the press that hit its own divider band, and that press's release.
            None if self.at_start && matches!(self.hit, PointerHit::Split(_)) => match event {
                PointerEvent::Press { primary: true, .. } => {
                    cx.prevent_default();
                    *prevented = true;
                    Some(PointerRoute::Divider)
                }
                PointerEvent::Release if !facts.over_window => Some(PointerRoute::Divider),
                _ => None,
            },
            None => None,
        }
    }

    fn surface(
        &self,
        cx: &mut NodeCx<'_>,
        event: PointerEvent,
        facts: PointerFacts,
    ) -> Option<PointerRoute> {
        let here = cx.here()?;
        let sid = cx.ports().surface()?;
        match event {
            PointerEvent::Press { primary: true, .. } if facts.selected != Some(here) => {
                // Selecting the leaf is the default action, applied once after the bubble.
                let me = cx.reach_self()?;
                cx.default_focus(me);
                Some(PointerRoute::Activate(sid))
            }
            PointerEvent::Wheel if facts.scrolls != Some(here) => None,
            _ if facts.over_window => None,
            _ => Some(PointerRoute::Content(Some((sid, here)))),
        }
    }

    fn window(&self, event: PointerEvent, facts: PointerFacts) -> Option<PointerRoute> {
        if facts.over_window {
            return Some(PointerRoute::Above);
        }
        match event {
            // A wheel that a surface passed up is not redirected to another surface.
            PointerEvent::Wheel if !matches!(self.hit, PointerHit::Window) => None,
            _ => Some(PointerRoute::Content(None)),
        }
    }
}

#[cfg(test)]
#[path = "tests/pointer_tests.rs"]
mod tests;
