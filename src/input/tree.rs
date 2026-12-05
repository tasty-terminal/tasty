//! Freeze the positions on the input branch, then visit only that branch.

pub(crate) mod dispatch;
mod handlers;
mod input_port;
mod links;
mod path;
pub(crate) mod pointer;

pub(crate) use dispatch::{Flow, NodeCx};
pub(crate) use handlers::{KeyEvent, egui_surface, yielding_surface};
pub(crate) type SurfaceKeyHandler =
    fn(&mut dyn tasty_model::Surface, &mut NodeCx<'_>, &KeyEvent<'_>, bool) -> Flow;
#[cfg(feature = "gui")]
pub(crate) use input_port::NodeEditor;
pub(crate) use input_port::{InputPort, SurfacePort};
pub(crate) use path::{KeyPath, selected_key};

use crate::adapters::ui::input::edit_key::EditBindings;
use crate::adapters::ui::input::key_level::{
    BindingMatches, BindingPlan, BindingSite, KeyLevel, PathLevels,
};
use crate::adapters::ui::input::key_route::{KeyNode, KeyReceiver, RouteKey, Routed};
use crate::adapters::ui::popup::focus::PopupNode;
use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;

pub(crate) enum WindowAccess<'a> {
    Query(&'a MainViewState),
    Event(&'a mut MainViewState),
}
pub(crate) fn surface_handler(
    path: &KeyPath,
    engine: &EngineRead<'_>,
) -> Option<(tasty_model::NodeKey, SurfaceKeyHandler)> {
    path.positions.iter().find_map(|position| {
        let path::Position::Layout(id, address, _) = position else {
            return None;
        };
        let leaf = engine.surface_at(address, id.key())?;
        let kind = leaf
            .object()
            .map_or_else(|| leaf.descriptor().kind(), |surface| surface.kind());
        engine
            .surface_registry
            .get(kind)
            .map(|def| (id.key(), def.key_handler))
    })
}

/// Snapshots may also be queried for prospective keys (for example, pending edit replay).
/// Only dispatching an actual event gives registered handlers a writable child list.
pub(crate) fn route_window_key(
    window: WindowAccess<'_>,
    mut layout: dispatch::LayoutAccess<'_>,
    path: &KeyPath,
    surface_handler: Option<(tasty_model::NodeKey, SurfaceKeyHandler)>,
    facts: &[KeyNode],
    event: KeyEvent<'_>,
) -> (Routed, BindingPlan) {
    let key = event.key;
    let mut routing = handlers::Routing::new(
        facts.first(),
        path.levels(),
        key,
        event.edits,
        event.matching,
    );
    let mut overlay = facts
        .first()
        .filter(|n| !matches!(n, KeyNode::Scope(_) | KeyNode::Popup(_)));
    let mut popup_facts = facts
        .iter()
        .filter(|node| matches!(node, KeyNode::Popup(_)))
        .peekable();
    let mut surface = None;
    let mut handle = |cx: &mut NodeCx<'_>| {
        if let Some(port) = cx.ports().surface_input() {
            surface = Some(port);
        }
        if let Some(node) = overlay.take()
            && routing.visit(node, Some(cx), None) == Flow::Handled
        {
            return Flow::Handled;
        }
        if let Some(popup) = cx.ports().popup() {
            if let Some(node) =
                popup_facts.next_if(|n| matches!(n, KeyNode::Popup(p) if p.node == popup))
                && routing.visit(node, Some(cx), None) == Flow::Handled
            {
                return Flow::Handled;
            }
            if let PopupNode::Plugin(id) = popup {
                routing.record_binding(BindingSite::Popup(id));
            }
        }
        let Some(level) = cx.level() else {
            return Flow::Pass;
        };
        if level == KeyLevel::Engine {
            routing.record_level(level);
            return Flow::Pass;
        }
        if !path.levels().contains(level) {
            return Flow::Pass;
        }
        let Some(node) = facts
            .iter()
            .find(|n| matches!(n, KeyNode::Scope(s) if s.level == level))
        else {
            return Flow::Pass;
        };
        let handler = surface_handler
            .filter(|(key, _)| Some(*key) == cx.here())
            .map(|(_, handler)| handler);
        routing.visit(node, Some(cx), handler)
    };
    let outcome = match window {
        WindowAccess::Query(state) => dispatch::walk(
            path,
            &mut layout,
            WindowAccess::Query(state),
            &mut dispatch::Effects::default(),
            links::Registered {
                table: links::LINKS,
                event: dispatch::InputEvent::Key(key),
            },
            &mut handle,
        ),
        WindowAccess::Event(state) => dispatch::dispatch(
            path,
            state,
            layout,
            dispatch::InputEvent::Key(key),
            &mut handle,
        ),
    };
    let bind = |receiver| Routed {
        receiver,
        port: InputPort::for_receiver(receiver, surface),
        levels: path.levels(),
        escape: key.bare_escape(),
    };
    if outcome == dispatch::Outcome::Gone {
        return (bind(KeyReceiver::Drop), BindingPlan::default());
    }
    let (receiver, fallback, sites) = routing.finish();
    (
        bind(receiver),
        BindingPlan {
            sites,
            fallback: Some(bind(fallback)),
            ..Default::default()
        },
    )
}

/// Settings and preset editor windows have no main layout tree. They feed their own
/// window widget and bindings to the same handler as a main window.
pub(crate) fn route_separate_key(
    path: &[KeyNode],
    key: RouteKey,
    edits: &EditBindings,
    matching: &[KeyLevel],
) -> Routed {
    let levels = path
        .iter()
        .filter_map(|node| match node {
            KeyNode::Scope(s) => Some(s.level),
            _ => None,
        })
        .fold(PathLevels::engine_only(), PathLevels::with);
    let matching = BindingMatches {
        levels: PathLevels::from_levels(matching.iter().copied()),
        popups: Vec::new(),
    };
    let mut route = handlers::Routing::new(path.first(), levels, key, edits, &matching);
    if path
        .iter()
        .all(|node| route.visit(node, None, None) == Flow::Pass)
    {
        route.record_level(KeyLevel::Engine);
    }
    let (receiver, _, _) = route.finish();
    Routed {
        receiver,
        port: InputPort::for_receiver(receiver, None),
        levels,
        escape: key.bare_escape(),
    }
}
