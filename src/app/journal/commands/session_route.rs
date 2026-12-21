//! Bind and classify a journal ticket on its session owner before any View or remote action.
use super::*;
use crate::app::engine_registry::SessionRoots;
use tasty_ipc::stream::StructuralOp;
use winit::window::WindowId;

enum SessionRoute {
    Local(EngineId),
    Source(EngineId),
    Mirror(EngineId, StructuralOp),
}

pub(in crate::app) enum Continuation {
    Defaults(EngineId),
    Mirror(EngineId, StructuralOp),
}

pub(in crate::app) struct WindowResolution {
    pub(in crate::app) ticket: u64,
    pub(in crate::app) request: JsonRpcRequest,
    pub(in crate::app) continuation: Continuation,
}

impl JournalApplication {
    /// A native layout is needed only for a preset or workspace default. Ordinary structural
    /// commands can resolve and enter publication even when that window has stopped drawing.
    #[allow(clippy::too_many_arguments)] // reason: journal ticket, canonical owners and published routing observations
    pub(in crate::app) fn advance_on_sessions(
        &mut self,
        ticket: u64,
        request: &JsonRpcRequest,
        sessions: &mut SessionRoots,
        services: &crate::app::services::AppServices,
        window_order: impl Iterator<Item = WindowId> + Clone,
        main_windows: usize,
        focused: Option<WindowId>,
    ) -> Option<Continuation> {
        match self.session_route(
            ticket,
            request,
            sessions,
            window_order,
            main_windows,
            focused,
        )? {
            SessionRoute::Mirror(id, op) => return Some(Continuation::Mirror(id, op)),
            SessionRoute::Source(id) => {
                self.resolve_source(ticket, sessions, services, id, request)
            }
            SessionRoute::Local(id)
                if matches!(request.method.as_str(), "workspace.create" | "preset.apply") =>
            {
                return Some(Continuation::Defaults(id));
            }
            SessionRoute::Local(id) => {
                if let Some(session) = sessions.get_mut(id) {
                    self.resolve_local(
                        ticket,
                        &request.method,
                        session,
                        services,
                        local::LocalDestination::Session,
                    );
                } else {
                    self.reject_resolved_request(
                        ticket,
                        JsonRpcResponse::invalid_params(
                            serde_json::Value::Null,
                            crate::app::requests_in::request_owner::unavailable_engine_message(
                                request,
                            ),
                        ),
                    );
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)] // reason: ticket and request are resolved against the same published engine and window order
    pub(in crate::app) fn resolve_with_defaults(
        &mut self,
        ticket: u64,
        request: &JsonRpcRequest,
        id: EngineId,
        sessions: &mut SessionRoots,
        services: &crate::app::services::AppServices,
        windows: impl Iterator<Item = WindowId> + Clone,
        focus: Option<(Option<u32>, Option<u32>)>,
    ) {
        let Some(session) = sessions.get(id) else {
            self.reject_resolved_request(
                ticket,
                JsonRpcResponse::invalid_params(
                    serde_json::Value::Null,
                    crate::app::requests_in::request_owner::unavailable_engine_message(request),
                ),
            );
            return;
        };
        let destination = match (request.method.as_str(), focus) {
            ("preset.apply", focus) => {
                local::LocalDestination::Preset(focus.and_then(|(pane, _)| pane))
            }
            ("workspace.create", Some((_, surface))) => {
                let kind = request
                    .params
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("terminal");
                local::LocalDestination::Workspace(
                    crate::ipc::handler::structure::workspace::resolve_create_cwd(
                        &request.params,
                        kind,
                        surface,
                        &session.as_ref(),
                        &|source| sessions.named_cwd(windows.clone(), source),
                        &serde_json::Value::Null,
                    ),
                )
            }
            _ => local::LocalDestination::Session,
        };
        self.resolve_local(
            ticket,
            &request.method,
            sessions.get_mut(id).expect("resolved session"),
            services,
            destination,
        );
    }

    fn resolve_source(
        &mut self,
        ticket: u64,
        sessions: &mut SessionRoots,
        services: &crate::app::services::AppServices,
        id: EngineId,
        request: &JsonRpcRequest,
    ) {
        if request.method == "intent.pop-out" {
            self.resolve_popout(ticket, sessions, id, request);
            return;
        }
        if request.method == "intent.replace"
            && let Ok(change) =
                serde_json::from_value::<tasty_core::Replacement>(request.params.clone())
        {
            use crate::app::engine_registry::RootId;
            let item = change.source;
            let source = sessions.ordered().find(|s| {
                matches!(
                    sessions.root_of(s.id),
                    Some(RootId::Window(_) | RootId::Parked(_))
                ) && match item.kind {
                    tasty_core::IdKind::Workspace => s.core_state.has_workspace(item.id),
                    tasty_core::IdKind::Pane => s.core_state.find_pane_by_id(item.id).is_some(),
                    tasty_core::IdKind::Tab => s.core_state.find_pane_for_tab(item.id).is_some(),
                    tasty_core::IdKind::Surface => s.core_state.has_surface(item.id),
                    _ => false,
                }
            });
            if let Some(source) = source
                && source.id != id
                && let Some(target) = sessions.get(id)
            {
                if !self.commands.can_advance(ticket, Some(source.id)) {
                    if let Some(pending) = self.commands.pending.get_mut(&ticket) {
                        pending.needs_resolution = true;
                    }
                    return;
                }
                self.resolve_between(ticket, target, Some(source));
                return;
            }
        }
        let missing_anchor = (request.method == "remote.structural").then(|| {
            self.unresolved_remote_anchor(
                ticket,
                sessions.ordered().map(|session| session.as_ref()),
            )
        });
        if let Some(session) = sessions.get_mut(id) {
            if let Some(missing_anchor) = missing_anchor {
                self.resolve_remote_request(ticket, session, missing_anchor);
            } else if request.method == "surface.power" {
                self.resolve_public_creation(ticket, session);
            } else if request.method == "intent.preset-apply" {
                self.resolve_preset(ticket, session, services, None);
            } else {
                self.resolve_ipc_for_engine(ticket, session);
            }
        } else {
            self.reject_resolved_request(
                ticket,
                JsonRpcResponse::invalid_params(
                    serde_json::Value::Null,
                    "intent engine no longer exists",
                ),
            );
        }
    }

    fn session_route<'a>(
        &mut self,
        ticket: u64,
        request: &JsonRpcRequest,
        sessions: &'a SessionRoots,
        window_order: impl Iterator<Item = WindowId> + Clone + 'a,
        main_windows: usize,
        focused: Option<WindowId>,
    ) -> Option<SessionRoute> {
        let pending = self.commands.pending.get(&ticket)?;
        let source = pending.reply.engine_scope();
        let id = match source {
            Some(id) => id,
            None => match sessions.structural_target(
                window_order,
                main_windows,
                focused,
                pending.engine_scope,
                request,
            ) {
                Ok(id) => id,
                Err(message) => {
                    self.reject_resolved_request(
                        ticket,
                        JsonRpcResponse::invalid_params(serde_json::Value::Null, message),
                    );
                    return None;
                }
            },
        };
        let session = sessions.get(id);
        let bound = match session {
            Some(session) => self.bind_ipc_command_engine(ticket, id, &session.core_state),
            None => self.bind_command_engine(ticket, id),
        };
        if !bound {
            return None;
        }
        if let Some(session) = session {
            let empty = crate::runtime::journaling::journal_product::CompletionView::default();
            let view = self.completion_views.get(&id).unwrap_or(&empty);
            let engine = session.as_ref();
            if let Some(op) = super::forwarding::local_op(request, &engine, view)
                && engine
                    .core
                    .find_workspace_index_for_surface(op.anchor_surface_id())
                    .and_then(|(index, _)| engine.core.workspace_at(index))
                    .is_some_and(|workspace| workspace.mirror)
            {
                let close = (request.method == "terminal.kill").then(|| {
                    let mut close = request.clone();
                    close.method = "surface.close".into();
                    close.params["surface_id"] = serde_json::json!(op.anchor_surface_id());
                    close
                });
                if let Some(response) =
                    super::close::caller_refusal(close.as_ref().unwrap_or(request), engine.core)
                {
                    self.reject_resolved_request(ticket, response);
                    return None;
                }
                return Some(SessionRoute::Mirror(id, op));
            }
        }
        Some(if source.is_some() {
            SessionRoute::Source(id)
        } else {
            SessionRoute::Local(id)
        })
    }
}
