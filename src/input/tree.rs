//! Freeze the positions on the input branch, then visit only that branch.

pub(crate) mod dispatch;
mod handlers;
mod links;
mod path;

pub(crate) use dispatch::{Flow, NodeCx};
pub(crate) use handlers::{
    KeyEvent, SurfaceKeyHandler, egui_surface, route_separate_key, yielding_surface,
};
pub(crate) use path::KeyPath;

use crate::adapters::ui::input::edit_key::EditBindings;
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::adapters::ui::input::key_route::{
    KeyNode, RouteKey, Routed, ScopeContent, ScopeKeyNode,
};
use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;

pub(crate) enum WindowAccess<'a> {
    Query(&'a MainViewState),
    Event(&'a mut MainViewState),
}
impl WindowAccess<'_> {
    pub(crate) fn state(&self) -> &MainViewState {
        match self {
            Self::Query(v) => v,
            Self::Event(v) => v,
        }
    }
}

/// Snapshots may also be queried for prospective keys (for example, pending edit replay).
/// Only dispatching an actual event gives registered handlers a writable child list.
pub(crate) fn route_window_key(
    window: WindowAccess<'_>,
    engine: &EngineRead<'_>,
    path: &KeyPath,
    facts: &[KeyNode],
    key: RouteKey,
    edits: &EditBindings,
    matching: &[KeyLevel],
) -> Routed {
    let mut routing = handlers::Routing::new(facts.first(), path.levels(), key, edits, matching);
    let mut overlay = facts.first().filter(|n| !matches!(n, KeyNode::Scope(_)));
    let mut handle = |cx: &mut NodeCx<'_>| {
        if let Some(node) = overlay.take()
            && routing.visit(node, Some(cx), None) == Flow::Handled
        {
            return Flow::Handled;
        }
        let Some(level) = cx.level() else {
            return Flow::Pass;
        };
        if level == KeyLevel::Engine {
            return routing.at_level(level);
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
        let handler = if let KeyNode::Scope(ScopeKeyNode {
            content: ScopeContent::Yielding(sid) | ScopeContent::Egui { sid, .. },
            ..
        }) = node
        {
            // Only the current surface can select a registry entry for this visit.
            cx.ports()
                .surface()
                .filter(|id| id == sid)
                .and_then(|id| engine.find_surface_by_id(id))
                .and_then(|surface| engine.surface_registry.get(surface.kind()))
                .map(|kind| kind.key_handler)
        } else {
            None
        };
        routing.visit(node, Some(cx), handler)
    };
    let _flow = match window {
        WindowAccess::Query(state) => dispatch::walk(
            path,
            engine,
            state.window_key.get(),
            dispatch::Access::Read(&state.popups),
            &mut dispatch::Effects::default(),
            &mut handle,
        ),
        WindowAccess::Event(state) => dispatch::dispatch(path, state, engine, &mut handle),
    };
    routing.result
}
