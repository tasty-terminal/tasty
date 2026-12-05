//! Decide only the content and binding attached to the node currently being visited.
use super::SurfaceKeyHandler;
use super::dispatch::{Flow, NodeCx};
use crate::adapters::ui::input::edit_key::EditBindings;
use crate::adapters::ui::input::key_level::{
    BindingMatches, BindingPlan, BindingSite, KeyLevel, PathLevels,
};
use crate::adapters::ui::input::key_route::{
    AttachedNode, EGUI_SURFACE_YIELDS_TO_ANCESTOR_BINDINGS, KeyEnd, KeyNode, KeyReceiver,
    PopupFold, RouteKey, Routed, ScopeContent, start_takes,
};
use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard};

pub(crate) struct KeyEvent<'a> {
    pub(crate) key: RouteKey,
    pub(super) edits: &'a EditBindings,
    pub(super) matching: &'a BindingMatches,
}

impl<'a> KeyEvent<'a> {
    pub(crate) fn new(
        key: RouteKey,
        edits: &'a EditBindings,
        matching: &'a BindingMatches,
    ) -> Self {
        Self {
            key,
            edits,
            matching,
        }
    }
}

/// Registered surface handlers receive only the endpoint bound to this visit.
pub(crate) fn yielding_surface(
    _: &mut dyn tasty_model::Surface,
    _: &mut NodeCx<'_>,
    _: &KeyEvent<'_>,
    _: bool,
) -> Flow {
    Flow::Pass
}

pub(crate) fn egui_surface(
    _: &mut dyn tasty_model::Surface,
    cx: &mut NodeCx<'_>,
    _: &KeyEvent<'_>,
    takes: bool,
) -> Flow {
    if takes && cx.ports().surface().is_some() && !EGUI_SURFACE_YIELDS_TO_ANCESTOR_BINDINGS {
        Flow::Handled
    } else {
        Flow::Pass
    }
}

pub(super) struct Routing<'a> {
    pub(super) event: KeyEvent<'a>,
    pub(super) result: Routed,
    end: KeyEnd,
    surface: Option<super::SurfacePort>,
    from_attached: bool,
    yielding_escape: bool,
    sites: Vec<BindingSite>,
}

impl<'a> Routing<'a> {
    pub(super) fn new(
        first: Option<&KeyNode>,
        levels: PathLevels,
        key: RouteKey,
        edits: &'a EditBindings,
        matching: &'a BindingMatches,
    ) -> Self {
        let end = if let Some(KeyNode::Scope(scope)) = first
            && let ScopeContent::Yielding(sid) = scope.content
        {
            KeyEnd::Surface(sid)
        } else {
            KeyEnd::Drop
        };
        let receiver = match end {
            KeyEnd::Surface(sid) => KeyReceiver::Surface(sid),
            KeyEnd::Drop => KeyReceiver::Drop,
        };
        Self {
            event: KeyEvent {
                key,
                edits,
                matching,
            },
            result: Routed {
                receiver,
                port: super::InputPort::for_receiver(receiver, None),
                levels,
                escape: key.bare_escape(),
            },
            end,
            surface: None,
            from_attached: false,
            yielding_escape: false,
            sites: Vec::new(),
        }
    }

    pub(super) fn select(&mut self, receiver: KeyReceiver) {
        self.result.receiver = receiver;
        self.result.port = super::InputPort::for_receiver(receiver, self.surface);
    }

    fn receive(&mut self, receiver: KeyReceiver) -> Flow {
        self.select(receiver);
        Flow::Handled
    }

    pub(super) fn record_level(&mut self, level: KeyLevel) {
        if self.result.levels.contains(level) {
            self.record_binding(BindingSite::Level(level));
        }
    }

    pub(super) fn record_binding(&mut self, site: BindingSite) {
        if self.event.matching.matches(site) {
            self.sites.push(site);
        }
    }

    /// A command may decline at delivery. The same walk records the remaining reachable
    /// candidates and the first content receiver that will accept the unclaimed press.
    pub(super) fn finish(mut self) -> (Routed, BindingPlan) {
        let fallback = self.result;
        if !self.sites.is_empty() {
            self.select(KeyReceiver::Shortcut { end: self.end });
        }
        (
            self.result,
            BindingPlan {
                sites: self.sites,
                fallback: Some(fallback),
                ..Default::default()
            },
        )
    }

    fn content(&mut self, node: &KeyNode, keyboard: PopupKeyboard, receiver: KeyReceiver) -> Flow {
        if start_takes(node, self.event.key, self.event.edits) {
            return self.receive(receiver);
        }
        if keyboard == PopupKeyboard::Text && self.event.key.command() {
            self.select(receiver);
        }
        Flow::Pass
    }

    pub(super) fn visit(
        &mut self,
        node: &KeyNode,
        cx: Option<&mut NodeCx<'_>>,
        surface_handler: Option<SurfaceKeyHandler>,
    ) -> Flow {
        if let Some(port) = cx.as_ref().and_then(|cx| cx.ports().surface_input()) {
            self.surface = Some(port);
            self.select(self.result.receiver);
        }
        match node {
            KeyNode::Scope(scope) => {
                if !self.from_attached {
                    match scope.content {
                        ScopeContent::Window => return self.receive(KeyReceiver::Window),
                        ScopeContent::Egui { sid, takes } => {
                            let accepted = cx
                                .and_then(|cx| {
                                    surface_handler.and_then(|handle| {
                                        cx.invoke_surface(handle, &self.event, takes)
                                    })
                                })
                                .map_or(
                                    takes && !EGUI_SURFACE_YIELDS_TO_ANCESTOR_BINDINGS,
                                    |flow| flow == Flow::Handled,
                                );
                            if accepted {
                                return self.receive(KeyReceiver::EguiSurface(sid));
                            }
                            if !self.result.escape {
                                self.select(KeyReceiver::EguiSurface(sid));
                            }
                        }
                        ScopeContent::Yielding(sid) => {
                            if let (Some(cx), Some(handler)) = (cx, surface_handler)
                                && cx.invoke_surface(handler, &self.event, false)
                                    == Some(Flow::Handled)
                            {
                                return self.receive(KeyReceiver::Surface(sid));
                            }
                            self.yielding_escape = self.result.escape;
                        }
                        ScopeContent::None => {}
                    }
                }
                self.record_level(scope.level);
                if self.result.escape
                    && !self.from_attached
                    && !self.yielding_escape
                    && let Some(attached) = scope
                        .attached
                        .iter()
                        .find(|p| p.escape != PopupEscape::Ignore)
                {
                    return self.receive(attached.node.receiver());
                }
                self.from_attached = false;
                Flow::Pass
            }
            KeyNode::Popup(p) => {
                let receiver = KeyReceiver::popup(p.node);
                if self.result.escape {
                    if p.escape != PopupEscape::Ignore || p.fold == PopupFold::Expanded {
                        return self.receive(receiver);
                    }
                    self.from_attached = !p.covers;
                    Flow::Pass
                } else {
                    // A key yielded by an attached popup can reach ancestor bindings.
                    // The widget underneath the popup does not receive that key.
                    self.from_attached = !p.covers;
                    self.content(node, p.keyboard, receiver)
                }
            }
            KeyNode::HtmlAddress { sid, .. } => {
                self.overlay(node, PopupKeyboard::Text, KeyReceiver::HtmlAddress(*sid))
            }
            KeyNode::Stage { .. } => self.overlay(node, PopupKeyboard::Text, KeyReceiver::Stage),
            KeyNode::Notice(id) => {
                self.overlay(node, PopupKeyboard::None, KeyReceiver::Notice(*id))
            }
            KeyNode::Tutorial => {
                self.overlay(node, PopupKeyboard::None, AttachedNode::Tutorial.receiver())
            }
        }
    }

    fn overlay(&mut self, node: &KeyNode, keyboard: PopupKeyboard, receiver: KeyReceiver) -> Flow {
        if self.result.escape {
            self.receive(receiver)
        } else {
            self.content(node, keyboard, receiver)
        }
    }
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
    let mut route = Routing::new(path.first(), levels, key, edits, &matching);
    for node in path {
        if route.visit(node, None, None) == Flow::Handled {
            return route.finish().0;
        }
    }
    route.record_level(KeyLevel::Engine);
    route.finish().0
}
