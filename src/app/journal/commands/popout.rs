//! The target window stays hidden and unbound until the joint commit is projected.
use super::*;
use crate::app::engine_registry::{RootId, SessionRoots};
use tasty_core::{EntityId, IdKind, StructuralCommand};

fn parents(kind: IdKind) -> &'static [IdKind] {
    use IdKind::*;
    match kind {
        Surface => &[Workspace, Pane, Tab],
        Tab => &[Workspace, Pane],
        Pane => &[Workspace],
        _ => &[],
    }
}
impl Request {
    pub(in crate::app::journal::commands) fn reserving_parents(&self) -> bool {
        self.pop.as_ref().is_some_and(Vec::is_empty)
            && !parents(self.replacement.source.kind).is_empty()
    }
    pub(in crate::app::journal::commands) fn reserve_parents(
        &mut self,
        ranges: &[tasty_event_store::IdRange],
    ) -> Result<Work, String> {
        let selected = self.replacement.source;
        let ids = self.pop.as_mut().ok_or("missing pop-out reservation")?;
        for &kind in parents(selected.kind) {
            let range = ranges
                .iter()
                .find(|r| r.kind == kind.label() && r.end == r.start + 1)
                .ok_or("missing pop-out ID")?;
            ids.push(EntityId {
                kind,
                id: u32::try_from(range.start).map_err(|e| e.to_string())?,
            });
        }
        Ok(Work::PutPayload(
            serde_json::to_vec(&selected).map_err(|e| e.to_string())?,
        ))
    }
}
impl JournalApplication {
    pub(crate) fn admit_popout(&mut self, id: EngineId, root: EntityId) {
        self.admit_intent_request(
            id,
            "intent.pop-out",
            serde_json::to_value(root).expect("structural ID serializes"),
            &crate::intent::IntentOrigin::User {
                source: crate::intent::UserSource::ContextMenu,
            },
            None,
        );
    }
    pub(crate) fn popout_pending(&self, id: EngineId) -> bool {
        self.commands
            .pending
            .values()
            .any(|p| p.reply.engine_scope() == Some(id) && p.request.method == "intent.pop-out")
    }
    pub(in crate::app::journal::commands) fn resolve_popout(
        &mut self,
        ticket: u64,
        sessions: &SessionRoots,
        id: EngineId,
        request: &JsonRpcRequest,
    ) {
        if let Err(error) = self.try_popout(ticket, sessions, id, request) {
            self.reject_resolved_request(ticket, error);
        }
    }
    fn try_popout(
        &mut self,
        ticket: u64,
        sessions: &SessionRoots,
        id: EngineId,
        request: &JsonRpcRequest,
    ) -> Result<(), JsonRpcResponse> {
        let reject = |why: &str| JsonRpcResponse::invalid_params(serde_json::Value::Null, why);
        let root: EntityId = serde_json::from_value(request.params.clone())
            .map_err(|_| reject("missing pop-out ID"))?;
        let source = sessions
            .ordered()
            .find(|s| {
                matches!(
                    sessions.root_of(s.id),
                    Some(RootId::Window(_) | RootId::Parked(_))
                ) && match root.kind {
                    IdKind::Surface => s.core_state.has_surface(root.id),
                    IdKind::Tab => s.core_state.find_pane_for_tab(root.id).is_some(),
                    IdKind::Pane => s.core_state.find_pane_by_id(root.id).is_some(),
                    IdKind::Workspace => s.core_state.has_workspace(root.id),
                    IdKind::Category => false,
                }
            })
            .ok_or_else(|| reject("pop-out source disappeared"))?;
        if source.persistence.is_workflow() && root.kind == IdKind::Workspace {
            return Err(reject(
                "the workflow workspace cannot be moved: open it from the display window list instead",
            ));
        }
        if !self.commands.can_advance(ticket, Some(source.id)) {
            if let Some(p) = self.commands.pending.get_mut(&ticket) {
                p.needs_resolution = true;
            }
            return Ok(());
        }
        let target = sessions
            .get(id)
            .filter(|s| s.journal_binding.is_none() && s.persistence.display.is_some())
            .ok_or_else(|| reject("display target changed"))?;
        let binding = source
            .journal_binding
            .as_ref()
            .ok_or_else(|| reject("unbound source"))?;
        let (mut draft, count) = draft_for(source, root, request)?;
        draft.expected.clear();
        draft.engine = id;
        draft.source = Some(source.id);
        draft.stream = target
            .persistence
            .layout_stream()
            .ok_or_else(|| reject("missing display layout"))?
            .stream_name();
        draft.pop = Some(Vec::new());
        draft.transfer = Some(StreamCommand {
            stream: binding.stream.clone(),
            command: StructuralCommand::TransferFrom {
                source_incarnation: binding.incarnation,
                source_revision: binding.revision,
                target_incarnation: 0,
                target_revision: None,
            },
        });
        let pending = self
            .commands
            .pending
            .get_mut(&ticket)
            .ok_or_else(|| reject("pop-out admission missing"))?;
        if (source.persistence.display.is_none() || source.persistence.is_workflow())
            && source.core_state.workspaces().len() == 1
            && source
                .core_state
                .workspace_at(0)
                .is_some_and(|ws| ws.all_surface_ids().len() == count)
        {
            let mut fallback = super::super::close::default_replacement(source)?;
            fallback.activate = false;
            pending.resource = Some(fallback);
        }
        pending.queued = Some(if parents(root.kind).is_empty() {
            Work::PutPayload(serde_json::to_vec(&root).expect("structural ID serializes"))
        } else {
            Work::Reserve(parents(root.kind).iter().map(|k| (*k, 1)).collect())
        });
        pending.replacing = Some(draft);
        self.refresh_command_weight(ticket);
        (self.wake)();
        Ok(())
    }
}

fn draft_for(
    source: &EngineSession,
    root: EntityId,
    request: &JsonRpcRequest,
) -> Result<(Request, usize), JsonRpcResponse> {
    let replacement = tasty_core::Replacement {
        source: root,
        target: root,
    };
    if root.kind == IdKind::Workspace
        && let Some(ws) = source
            .core_state
            .mirror_workspaces()
            .iter()
            .find(|w| w.id == root.id && w.is_saved_remote_row())
    {
        return Ok((
            Request {
                engine: source.id,
                source: None,
                input_ref: None,
                pop: None,
                transfer: None,
                stream: String::new(),
                replacement,
                expected: Vec::new(),
            },
            ws.all_surface_ids().len(),
        ));
    }
    let mut query = request.clone();
    query.params = serde_json::to_value(replacement).expect("structural IDs serialize");
    let draft = Request::resolve(&query, source, super::super::close::Cause::Ordinary)?;
    let count = draft.expected.len() / 2;
    if count == 0
        || draft.expected.iter().any(|s| {
            !source.has_surface_object(s.id)
                || source.live.occupancy.workspace_of_surface(s.id).is_some()
        })
    {
        return Err(JsonRpcResponse::invalid_params(
            serde_json::Value::Null,
            "pop-out source is busy or missing",
        ));
    }
    Ok((draft, count))
}
