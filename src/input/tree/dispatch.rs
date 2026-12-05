//! Only the dispatcher can bind a handler to a layout, popup, or surface.
use super::path::{KeyPath, Position};
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::{PopupCloseReason, PopupManager};
use crate::core::CoreState;
use crate::state::MainViewState;
use std::marker::PhantomData;
use tasty_model::NodeKey;

/// The actual event the dispatcher carries. A registered link matches on this value, so a
/// pointer event can never satisfy a key-only link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputEvent {
    Key(crate::adapters::ui::input::key_route::RouteKey),
    Pointer(super::pointer::PointerEvent),
}

#[must_use]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Flow {
    Handled,
    Pass,
}

#[derive(Clone, Copy)]
struct Target {
    key: NodeKey,
    popup: Option<PopupNode>,
    surface: Option<u32>,
}

/// A handler may retain a target in the effect queue but cannot carry it into another visit.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'cx> {
    target: Target,
    brand: PhantomData<fn(&'cx ()) -> &'cx ()>,
}

/// The bound input endpoint. It is constructed from the re-entered position, never from an
/// id supplied by a handler.
pub(crate) struct NodePorts<'a> {
    object: Option<&'a mut dyn tasty_model::Surface>,
    surface: Option<super::SurfacePort>,
    popup: Option<PopupNode>,
}

impl<'a> NodePorts<'a> {
    fn bind(position: &Position, object: Option<&'a mut dyn tasty_model::Surface>) -> Self {
        let surface = match position {
            Position::Layout(id, _, domain) if id.kind() == tasty_core::NodeKind::Surface => domain
                .map(|domain| super::SurfacePort {
                    id: domain,
                    key: Some(id.key()),
                }),
            _ => None,
        };
        Self {
            object,
            surface,
            popup: position.popup(),
        }
    }

    pub(crate) fn surface(&self) -> Option<u32> {
        self.surface.map(|s| s.id)
    }
    pub(super) fn surface_input(&self) -> Option<super::SurfacePort> {
        self.surface
    }
    pub(crate) fn popup(&self) -> Option<PopupNode> {
        self.popup
    }
}

pub(super) enum Access<'a> {
    Read(&'a PopupManager),
    Write(&'a mut PopupManager),
}

impl Access<'_> {
    fn get(&self) -> &PopupManager {
        match self {
            Self::Read(p) => p,
            Self::Write(p) => p,
        }
    }
}

#[derive(Default)]
pub(crate) struct Effects {
    close: Vec<(Target, PopupCloseReason)>,
    focus: Option<Target>,
    default_focus: Option<Target>,
    prevent_default: bool,
    linked: Vec<super::links::LinkTarget>,
}

/// Loss of popup focus can clear the losing node's own focus only.
pub(crate) struct BlurCx<'a> {
    clear: &'a mut dyn FnMut(),
}

impl BlurCx<'_> {
    pub(crate) fn clear_focus(self) {
        (self.clear)();
    }
}

impl Effects {
    fn apply(self, state: &mut MainViewState, core: Option<&CoreState>) -> bool {
        for (target, reason) in self.close {
            let Some(node) = live_popup(&state.popups, target) else {
                continue;
            };
            match node {
                PopupNode::Host(id) => state.popups.close_instance(id, reason),
                PopupNode::Plugin(id) => state.plugin_popup_closes.push((id, reason)),
            }
        }
        let mut changed = false;
        for target in [
            self.focus,
            self.default_focus.filter(|_| !self.prevent_default),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(node) = live_popup(&state.popups, target) {
                if state.popups.press_takes_focus(node) {
                    if let Some(old) = state.popups.focus().filter(|old| *old != node) {
                        BlurCx {
                            clear: &mut || state.popups.unfocus_node(old),
                        }
                        .clear_focus();
                    }
                    changed |= state.popups.focus_on_press(Some(node));
                }
            } else if let (Some(core), Some(surface)) = (core, target.surface) {
                changed |= focus_displayed_surface(state, core, target.key, surface);
            }
        }
        changed
    }
}

/// A surface may focus itself only while its exact leaf is displayed. Mirror leaves can
/// share the domain id used by the navigation selection.
fn focus_displayed_surface(
    state: &mut MainViewState,
    core: &CoreState,
    key: NodeKey,
    sid: u32,
) -> bool {
    let index = core.tree_snapshot();
    let Some(branch) = index.addressed_path(key) else {
        return false;
    };
    let Some(ws) = core.workspace_at(state.active_workspace_index(core)) else {
        return false;
    };
    if !branch.iter().any(|(node, _)| node.key() == ws.key()) {
        return false;
    }
    let Some((pane_node, _)) = branch
        .iter()
        .find(|(node, _)| node.kind() == tasty_core::NodeKind::Pane)
    else {
        return false;
    };
    let Some(pane) = core
        .domain_id_of(*pane_node)
        .and_then(|id| ws.pane_layout().find_pane(id))
    else {
        return false;
    };
    let Some(tab) = state
        .drawn_tab(pane)
        .filter(|tab| state.draws_tab(core, pane, tab))
    else {
        return false;
    };
    let Some(surface) = index
        .surface_in_tab(tab.key(), sid)
        .filter(|node| node.key() == key)
    else {
        return false;
    };
    if state.layout_node_covered(core, surface) {
        return false;
    }
    let mut changed = state.popups.focus_on_press(None);
    changed |= state.html_address.has_keyboard_focus() || state.tutorial.keyboard_focus;
    state.html_address.release_focus();
    state.tutorial.keyboard_focus = false;
    changed |= state
        .navigation
        .select_pane(&core.workspaces(), ws, pane.id);
    changed |= state
        .navigation
        .select_surface(&core.workspaces(), tab, sid);
    changed
}

fn live_popup(popups: &PopupManager, target: Target) -> Option<PopupNode> {
    let node = target.popup?;
    (popups.input_branch(node).first()?.key() == target.key).then_some(node)
}

pub(crate) struct NodeCx<'cx> {
    position: &'cx Position,
    ancestors: &'cx [Position],
    ports: NodePorts<'cx>,
    popups: Access<'cx>,
    effects: &'cx mut Effects,
}

impl<'cx> NodeCx<'cx> {
    pub(crate) fn here(&self) -> Option<NodeKey> {
        self.position.key()
    }
    /// Only keys on the remainder of this event path are visible. There is no key-to-node lookup.
    pub(crate) fn ancestor_keys(&self) -> impl Iterator<Item = NodeKey> + Clone + '_ {
        self.ancestors.iter().filter_map(Position::key)
    }

    pub(crate) fn level(&self) -> Option<KeyLevel> {
        self.position.level()
    }
    pub(crate) fn ports(&self) -> &NodePorts<'_> {
        &self.ports
    }

    pub(super) fn invoke_surface(
        &mut self,
        handle: super::SurfaceKeyHandler,
        event: &super::handlers::KeyEvent<'_>,
        takes: bool,
    ) -> Option<Flow> {
        let object = self.ports.object.take()?;
        let flow = handle(object, self, event, takes);
        self.ports.object = Some(object);
        Some(flow)
    }

    pub(crate) fn reach_self(&self) -> Option<Reach<'cx>> {
        Some(Reach {
            target: Target {
                key: self.here()?,
                popup: self.ports.popup(),
                surface: self.ports.surface(),
            },
            brand: PhantomData,
        })
    }
    pub(crate) fn reach_own_popup(&self, node: PopupNode) -> Option<Reach<'cx>> {
        let key = self
            .popups
            .get()
            .input_child(self.here()?, self.ports.popup(), node)?;
        Some(Reach {
            target: Target {
                key,
                popup: Some(node),
                surface: None,
            },
            brand: PhantomData,
        })
    }
    /// The receiving popup can release only its own focus. Its frame later decides whether
    /// an unused Escape should close or refold it, after its children and body have run.
    pub(super) fn receive_escape(&mut self) {
        if let (Some(PopupNode::Host(id)), Access::Write(popups)) =
            (self.ports.popup(), &mut self.popups)
        {
            popups.receive_host_escape(id);
        }
    }
    pub(crate) fn open_own(
        &mut self,
        request: &crate::intent::OpenRequest,
        by_user: bool,
    ) -> Option<PopupNode> {
        let owner = self.here()?;
        let scope = self.position.scope()?;
        let parent = self.ports.popup();
        let Access::Write(popups) = &mut self.popups else {
            return None;
        };
        let wants_focus = popups.request_takes_focus(request, by_user);
        let node =
            PopupNode::Host(popups.open_input_child(owner, parent, scope, request, by_user)?);
        if wants_focus && let Some(reach) = self.reach_own_popup(node) {
            self.focus(reach);
        }
        Some(node)
    }
    pub(crate) fn close(&mut self, reach: Reach<'cx>, reason: PopupCloseReason) {
        self.effects.close.push((reach.target, reason));
    }
    pub(crate) fn focus(&mut self, reach: Reach<'cx>) {
        self.effects.focus = Some(reach.target);
    }
    pub(crate) fn default_focus(&mut self, reach: Reach<'cx>) {
        self.effects.default_focus = Some(reach.target);
    }
    pub(crate) fn prevent_default(&mut self) {
        self.effects.prevent_default = true;
    }
}

/// The read-only receiver query and the live input entry share this walk. Nothing consults a
/// newer index after the path was captured, including when a handler opened its own popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Outcome {
    Finished(Flow),
    Gone,
}

pub(crate) enum LayoutAccess<'a> {
    Read(&'a CoreState),
    Event(&'a mut CoreState),
}

impl LayoutAccess<'_> {
    fn core(&self) -> &CoreState {
        match self {
            Self::Read(core) => core,
            Self::Event(core) => core,
        }
    }
}
pub(super) fn walk(
    path: &KeyPath,
    layout: &mut LayoutAccess<'_>,
    window: super::WindowAccess<'_>,
    effects: &mut Effects,
    links: super::links::Registered<'_>,
    mut visit: impl for<'cx> FnMut(&mut NodeCx<'cx>) -> Flow,
) -> Outcome {
    let (window, drafts, mut access) = match window {
        super::WindowAccess::Query(state) => (
            state.window_key.get(),
            &state.attach_pending.entries,
            Access::Read(&state.popups),
        ),
        super::WindowAccess::Event(state) => (
            state.window_key.get(),
            &state.attach_pending.entries,
            Access::Write(&mut state.popups),
        ),
    };
    for (index, position) in path.positions.iter().enumerate() {
        let mut current = match (&mut *layout, position) {
            (LayoutAccess::Event(core), Position::Layout(id, address, _)) => {
                let Some(node) = core.node_mut(address, id.key()) else {
                    return Outcome::Gone;
                };
                Some(node)
            }
            (accessor, pos) if pos.is_live(accessor.core(), access.get(), window, drafts) => None,
            _ => return Outcome::Gone,
        };
        let object = current.as_mut().and_then(|node| node.surface_object_mut());

        let popups = match &mut access {
            Access::Read(p) => Access::Read(p),
            Access::Write(p) => Access::Write(p),
        };
        let mut cx = NodeCx {
            position,
            ancestors: &path.positions[index + 1..],
            ports: NodePorts::bind(position, object),
            popups,
            effects,
        };
        if visit(&mut cx) == Flow::Handled {
            return Outcome::Finished(Flow::Handled);
        }
        if let Some(target) = links.select(path, position, cx.ancestor_keys()) {
            effects.linked.push(target);
        }
    }
    Outcome::Finished(Flow::Pass)
}

pub(crate) fn dispatch(
    path: &KeyPath,
    state: &mut MainViewState,
    layout: LayoutAccess<'_>,
    event: InputEvent,
    visit: impl for<'cx> FnMut(&mut NodeCx<'cx>) -> Flow,
) -> Outcome {
    dispatch_with_links(
        path,
        state,
        layout,
        super::links::Registered {
            table: super::links::LINKS,
            event,
        },
        visit,
    )
}

pub(super) fn dispatch_with_links(
    path: &KeyPath,
    state: &mut MainViewState,
    mut layout: LayoutAccess<'_>,
    links: super::links::Registered<'_>,
    mut visit: impl for<'cx> FnMut(&mut NodeCx<'cx>) -> Flow,
) -> Outcome {
    let mut effects = Effects::default();
    let result = walk(
        path,
        &mut layout,
        super::WindowAccess::Event(state),
        &mut effects,
        links,
        &mut visit,
    );
    let followups = std::mem::take(&mut effects.linked);
    effects.apply(state, Some(layout.core()));
    for link in followups {
        if let Some(next) = KeyPath::from_layout(state, layout.core(), link.key()) {
            let mut effects = Effects::default();
            let _flow = walk(
                &next,
                &mut layout,
                super::WindowAccess::Event(state),
                &mut effects,
                links,
                &mut visit,
            );
            // This event may match another link but never starts a third event.
            effects.apply(state, Some(layout.core()));
        }
    }
    result
}

/// Existing input commands that already resolved a popup use the same local context at
/// their settlement boundary. In particular a picker request can never lend its plugin
/// parent's command a view-wide popup manager.
pub(crate) fn at_popup<R>(
    state: &mut MainViewState,
    node: PopupNode,
    visit: impl for<'cx> FnOnce(&mut NodeCx<'cx>) -> R,
) -> Option<(R, bool)> {
    let position = Position::Popup(state.popups.input_branch(node).into_iter().next()?);
    let mut effects = Effects::default();
    let result = visit(&mut NodeCx {
        position: &position,
        ancestors: &[],
        ports: NodePorts::bind(&position, None),
        popups: Access::Write(&mut state.popups),
        effects: &mut effects,
    });
    let changed = effects.apply(state, None);
    Some((result, changed))
}

pub(crate) fn escape_popup(state: &mut MainViewState, node: PopupNode) -> bool {
    at_popup(state, node, |cx| cx.receive_escape()).is_some()
}

pub(crate) fn press_popup(state: &mut MainViewState, node: PopupNode) -> bool {
    let takes = state.popups.press_takes_focus(node);
    at_popup(state, node, |cx| {
        if let Some(target) = cx.reach_self() {
            cx.default_focus(target);
            if !takes {
                cx.prevent_default();
            }
        }
    })
    .is_some_and(|(_, changed)| changed)
}

pub(crate) fn close_popup(state: &mut MainViewState, node: PopupNode, reason: PopupCloseReason) {
    at_popup(state, node, |cx| {
        if let Some(target) = cx.reach_self() {
            cx.close(target, reason);
        }
    });
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod visit_tests;
