//! Fixed source/target replacement; only overwritten runtime owners enter cleanup.
use super::*;
pub(super) struct Request {
    #[cfg(feature = "gui")]
    pub engine: EngineId,
    pub(super) source: Option<EngineId>,
    pub(super) input_ref: Option<tasty_core::DataRef>,
    pop: Option<Vec<tasty_core::EntityId>>,
    transfer: Option<StreamCommand>,
    stream: String,
    replacement: tasty_core::Replacement,
    expected: Vec<tasty_core::RetiredSurface>,
}
impl Request {
    fn resolve(
        request: &JsonRpcRequest,
        session: &EngineSession,
        cause: super::close::Cause,
    ) -> Result<Self, JsonRpcResponse> {
        let input = &request.params;
        let id = serde_json::Value::Null;
        let replacement = if request.method == "intent.move-surface" {
            let source = crate::ipc::handler::pipeline::params::require_u32(input, "source", &id)?;
            let target = crate::ipc::handler::pipeline::params::require_u32(input, "target", &id)?;
            tasty_core::Replacement {
                source: tasty_core::EntityId {
                    kind: tasty_core::IdKind::Surface,
                    id: source,
                },
                target: tasty_core::EntityId {
                    kind: tasty_core::IdKind::Surface,
                    id: target,
                },
            }
        } else {
            serde_json::from_value(input.clone())
                .map_err(|error| JsonRpcResponse::invalid_params(id.clone(), error.to_string()))?
        };
        let core = &session.core_state;
        let surfaces = |entity: tasty_core::EntityId| -> Vec<u32> {
            match entity.kind {
                tasty_core::IdKind::Workspace => core
                    .find_workspace_index_for_id(entity.id)
                    .and_then(|i| core.workspace_at(i))
                    .map(|w| w.all_surface_ids())
                    .unwrap_or_default(),
                tasty_core::IdKind::Surface => core
                    .has_surface(entity.id)
                    .then_some(entity.id)
                    .into_iter()
                    .collect(),
                tasty_core::IdKind::Tab => core
                    .find_pane_for_tab(entity.id)
                    .and_then(|pane| core.find_pane_by_id(pane))
                    .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == entity.id))
                    .map(|tab| tab.all_surface_ids())
                    .unwrap_or_default(),
                tasty_core::IdKind::Pane => core
                    .find_pane_by_id(entity.id)
                    .map(|pane| {
                        pane.tabs
                            .iter()
                            .flat_map(|tab| tab.all_surface_ids())
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            }
        };
        let incoming = surfaces(replacement.source);
        let overwritten = surfaces(replacement.target);
        if let Some(destination) = overwritten
            .first()
            .and_then(|id| core.find_workspace_index_for_surface(*id))
            .and_then(|(index, _)| core.workspace_at(index))
            && session
                .live
                .occupancy
                .conflicts_on_entry(destination.id, &incoming)
        {
            return Err(JsonRpcResponse::error(
                id,
                -32020,
                "an occupied surface cannot inherit another workspace grant",
            ));
        }
        let ids: Vec<_> = incoming.into_iter().chain(overwritten).collect();
        for &surface in &ids {
            if let super::close::Cause::RemoteHolder { client, workspace } = cause {
                if session.live.occupancy.workspace_holder(workspace) != Some(client)
                    || session.live.occupancy.workspace_of_surface(surface) != Some(workspace)
                {
                    return Err(JsonRpcResponse::error(
                        id,
                        -32020,
                        "workspace grant changed",
                    ));
                }
            } else if session.live.occupancy.blocks_surface_structure(surface) {
                return Err(JsonRpcResponse::error(
                    id,
                    -32020,
                    "replacement target is hard-occupied",
                ));
            }
        }
        if ids.iter().any(|surface| {
            core.find_workspace_index_for_surface(*surface)
                .and_then(|(index, _)| core.workspace_at(index))
                .is_some_and(|workspace| workspace.mirror)
        }) {
            return Err(JsonRpcResponse::invalid_params(
                id,
                "replacement cannot mix local and remote trees",
            ));
        }
        let expected = ids
            .into_iter()
            .filter_map(|id| {
                core.find_surface_by_id(id)
                    .map(|surface| tasty_core::RetiredSurface {
                        id,
                        kind: surface.kind.clone(),
                        activation_generation: surface.activation_generation,
                    })
            })
            .collect();
        Ok(Self {
            #[cfg(feature = "gui")]
            engine: session.id,
            source: None,
            pop: None,
            transfer: None,
            input_ref: None,
            stream: session
                .journal_binding
                .as_ref()
                .ok_or_else(|| JsonRpcResponse::internal_error(id, "replacement engine unbound"))?
                .stream
                .clone(),
            replacement,
            expected,
        })
    }
    pub fn stored(&self, input: tasty_core::DataRef) -> Work {
        Work::Resolve {
            changes: self
                .transfer
                .iter()
                .cloned()
                .chain([StreamCommand {
                    stream: self.stream.clone(),
                    command: if let Some(parents) = &self.pop {
                        tasty_core::StructuralCommand::PopOut {
                            root: self.replacement.source,
                            parents: parents.clone(),
                        }
                    } else {
                        tasty_core::StructuralCommand::Replace {
                            operation: tasty_core::OperationId(String::new()),
                            command_id: String::new(),
                            input,
                            replacement: self.replacement,
                            expected: self.expected.clone(),
                        }
                    },
                }])
                .collect(),
            response: Some(ResponsePlan::Moved {
                success: JsonRpcResponse::success(
                    serde_json::Value::Null,
                    serde_json::json!({"moved":true}),
                ),
                not_moved: JsonRpcResponse::success(
                    serde_json::Value::Null,
                    serde_json::json!({"moved":false}),
                ),
            }),
        }
    }
    pub fn weight(&self) -> usize {
        self.transfer
            .as_ref()
            .map_or(0, |s| s.stream.len() + std::mem::size_of::<StreamCommand>())
            + self.stream.len()
            + serde_json::to_vec(&(&self.replacement, &self.expected))
                .map_or(usize::MAX, |bytes| bytes.len())
    }
}
impl JournalApplication {
    pub(super) fn resolve_replacement(&mut self, ticket: u64, session: &EngineSession) {
        self.resolve_between(ticket, session, None);
    }

    pub(super) fn resolve_between(
        &mut self,
        ticket: u64,
        session: &EngineSession,
        from: Option<&EngineSession>,
    ) {
        let Some(pending) = self.commands.pending.get(&ticket) else {
            return;
        };
        let mut fallback = None;
        let resolved = Request::resolve(&pending.request, session, pending.close_cause).and_then(
            |mut target| {
                let Some(source) = from else {
                    return Ok(target);
                };
                let reject =
                    |why: &str| JsonRpcResponse::invalid_params(serde_json::Value::Null, why);
                let mut incoming = Request::resolve(&pending.request, source, pending.close_cause)?;
                if !matches!(pending.close_cause, super::close::Cause::Ordinary)
                    || incoming.expected.is_empty()
                    || target.expected.is_empty()
                {
                    return Err(reject("invalid transfer owners"));
                }
                let workspace = tasty_core::IdKind::Workspace;
                if (source.persistence.is_workflow() && incoming.replacement.source.kind == workspace)
                    || (session.persistence.is_workflow()
                        && target.replacement.target.kind == workspace)
                {
                    return Err(reject(
                        "the workflow workspace cannot be moved or replaced: open it from the display window list instead",
                    ));
                }
                let a = source
                    .journal_binding
                    .as_ref()
                    .ok_or_else(|| reject("transfer source missing"))?;
                let b = session
                    .journal_binding
                    .as_ref()
                    .ok_or_else(|| reject("transfer target missing"))?;
                if a.stream == b.stream
                    || a.journal_id != b.journal_id
                    || a.runtime_epoch != b.runtime_epoch
                {
                    return Err(reject("stale transfer binding"));
                }
                for (owner, items) in [(source, &incoming.expected), (session, &target.expected)] {
                    for surface in items {
                        let core = &owner.core_state;
                        if owner
                            .live
                            .occupancy
                            .workspace_of_surface(surface.id)
                            .is_some()
                            || !owner.has_surface_object(surface.id)
                            || core
                                .find_workspace_index_for_surface(surface.id)
                                .and_then(|(i, _)| core.workspace_at(i))
                                .is_none_or(|w| w.mirror)
                        {
                            return Err(reject(
                                "moving an occupied or remote subtree is unavailable",
                            ));
                        }
                    }
                }
                if (source.persistence.display.is_none() || source.persistence.is_workflow())
                    && source.core_state.workspaces().len() == 1
                    && source
                        .core_state
                        .workspace_at(0)
                        .is_some_and(|ws| ws.all_surface_ids().len() == incoming.expected.len())
                {
                    let mut replacement = super::close::default_replacement(source)?;
                    replacement.activate = false;
                    fallback = Some(replacement);
                }
                target.transfer = Some(StreamCommand {
                    stream: a.stream.clone(),
                    command: tasty_core::StructuralCommand::TransferFrom {
                        source_incarnation: a.incarnation,
                        source_revision: a.revision,
                        target_incarnation: b.incarnation,
                        target_revision: b.revision,
                    },
                });
                target.source = Some(source.id);
                incoming.expected.append(&mut target.expected);
                target.expected = incoming.expected;
                Ok(target)
            },
        );
        match resolved {
            Ok(request) => {
                let bytes = match serde_json::to_vec(&request.replacement) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        self.reject_resolved_request(
                            ticket,
                            JsonRpcResponse::internal_error(
                                serde_json::Value::Null,
                                error.to_string(),
                            ),
                        );
                        return;
                    }
                };
                let pending = self
                    .commands
                    .pending
                    .get_mut(&ticket)
                    .expect("replacement admission remains owned");
                pending.request.params = serde_json::Value::Null;
                pending.queued = Some(Work::PutPayload(bytes));
                pending.resource = fallback;
                pending.replacing = Some(request);
                self.refresh_command_weight(ticket);
                (self.wake)();
            }
            Err(response) => self.reject_resolved_request(ticket, response),
        }
    }
}

#[cfg(feature = "gui")]
#[path = "popout.rs"]
mod popout;
