//! Worker replies settle the accepted command before publishing its original response.
use super::*;

/// Both close and transfer reserve the replacement workspace before committing
/// the removal. The second input belongs to the new terminal, not the removal.
fn resolve_with_fallback(
    input: tasty_core::DataRef,
    original: Option<tasty_core::DataRef>,
    resource: Option<&mut create::Request>,
    stored: impl FnOnce(tasty_core::DataRef) -> Work,
) -> Result<Work, String> {
    let Some(resource) = resource else {
        return Ok(stored(input));
    };
    let Some(original) = original else {
        return resource.reservation();
    };
    let Work::Resolve {
        mut changes,
        response,
    } = stored(original)
    else {
        return Err("expected structural removal".into());
    };
    let Work::Resolve {
        changes: creation, ..
    } = resource.stored(input)
    else {
        return Err("expected replacement workspace".into());
    };
    changes.extend(creation);
    Ok(Work::Resolve { changes, response })
}

impl JournalApplication {
    /// 이번 완료가 확정한 플러그인 세션을 예산 장부에 알린다.
    pub(crate) fn finish_opened_sessions(&mut self, core: &crate::app::services::AppServices) {
        let opened = std::mem::take(&mut self.commands.opened_sessions);
        if !opened.is_empty() {
            crate::app::settings::session_budget::opened(core, opened);
        }
    }

    pub(in crate::app::journal) fn answer_command(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, JournalError>,
        sessions: &mut [&mut EngineSession],
    ) -> Result<bool, String> {
        let Some(pending) = self.commands.pending.get_mut(&ticket) else {
            return Ok(false);
        };
        // Every reply ends the outstanding request; a follower's later Finished is pushed by its
        // leader without a request of its own.
        pending.in_flight = false;
        if let Some(outcome) = pending.take_retry_outcome(result) {
            crate::ipc::handler::pipeline::idempotency::note_journal_retry(outcome);
        }
        let finished_command = completed_command_id(result);
        if let Some(command) = finished_command
            && self
                .creations
                .values()
                .any(|creation| creation.holds_command(command))
        {
            // The structure is published, but the replaced owner is still retiring. The settled
            // creation reads this command again.
            pending.waiting_command = Some(command.to_owned());
            return Ok(true);
        }
        let unconfirmed = finished_command.and_then(|command| {
            self.commands
                .unconfirmed_cleanup
                .get(command)
                .map(|reason| (command.to_owned(), reason.clone()))
        });
        let completed = if let Some((command, reason)) = unconfirmed {
            JsonRpcResponse::error(
                serde_json::Value::Null,
                crate::ipc::protocol::ERR_OPERATION_RECOVERY_REQUIRED,
                format!("command {command} published its structure but did not finish: {reason}"),
            )
        } else {
            match result {
                Ok(ResultValue::NeedsResolution) => {
                    pending.admitted = true;
                    if let Some(changes) = pending.fixed.take() {
                        pending.request.params = serde_json::Value::Null;
                        pending.queued = Some(Work::Resolve {
                            changes,
                            response: Some(ResponsePlan::Fixed(JsonRpcResponse::success(
                                serde_json::Value::Null,
                                serde_json::json!({"updated":true}),
                            ))),
                        });
                        self.refresh_command_weight(ticket);
                    } else {
                        pending.needs_resolution = true;
                    }
                    (self.wake)();
                    return Ok(true);
                }
                Ok(ResultValue::JoinedAdmission { .. }) => {
                    pending.replay = true;
                    pending.admitted = true;
                    return Ok(true);
                }
                #[cfg(feature = "gui")]
                Ok(ResultValue::Reserved(ids))
                    if pending
                        .replacing
                        .as_ref()
                        .is_some_and(|r| r.reserving_parents()) =>
                {
                    pending.queued = Some(
                        pending
                            .replacing
                            .as_mut()
                            .expect("pop-out owner")
                            .reserve_parents(ids)?,
                    );
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::Reserved(ids)) if pending.resource.is_some() => {
                    pending.queued = Some(
                        pending
                            .resource
                            .as_mut()
                            .expect("resource reservation")
                            .reserved(ids)?,
                    );
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::ClosedCaptured {
                    input,
                    undo,
                    undo_failed,
                }) => {
                    let closing = pending
                        .closing
                        .as_mut()
                        .ok_or("close capture lost its request")?;
                    if *undo_failed {
                        closing.mark_undo_failed();
                    }
                    closing.undo = undo.clone();
                    closing.input_ref = Some(*input);
                    pending.queued = Some(if let Some(replacement) = pending.resource.as_mut() {
                        replacement.reservation()?
                    } else {
                        closing.stored(*input)
                    });
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                #[cfg(feature = "gui")]
                Ok(ResultValue::InputStored(input)) if pending.forward.is_some() => {
                    let draft = pending.forward.as_ref().expect("forward input owner");
                    pending.queued = Some(Work::Resolve {
                        changes: vec![StreamCommand {
                            stream: draft.stream.clone(),
                            command: tasty_core::StructuralCommand::PrepareForward {
                                operation: tasty_core::OperationId(String::new()),
                                command_id: String::new(),
                                input: *input,
                            },
                        }],
                        response: Some(ResponsePlan::Fixed(draft.response.clone())),
                    });
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::InputStored(input)) if pending.replacing.is_some() => {
                    let movement = pending.replacing.as_mut().expect("replacement input owner");
                    pending.queued = Some(resolve_with_fallback(
                        *input,
                        movement.input_ref,
                        pending.resource.as_mut(),
                        |id| movement.stored(id),
                    )?);
                    movement.input_ref.get_or_insert(*input);
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::InputStored(input)) if pending.closing.is_some() => {
                    let closing = pending.closing.as_mut().expect("close input owner");
                    pending.queued = Some(resolve_with_fallback(
                        *input,
                        closing.input_ref,
                        pending.resource.as_mut(),
                        |id| closing.stored(id),
                    )?);
                    closing.input_ref.get_or_insert(*input);
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::AssemblyResolved {
                    stream,
                    input,
                    plan,
                }) => {
                    pending.queued = Some(match (input, plan) {
                        (Some(input), Some(plan)) => Work::Resolve {
                            changes: vec![StreamCommand {
                                stream: stream.clone(),
                                command: tasty_core::StructuralCommand::PrepareAssembly {
                                    operation: tasty_core::OperationId(String::new()),
                                    command_id: String::new(),
                                    input: *input,
                                    plan: plan.clone(),
                                },
                            }],
                            response: Some(if pending.request.method == "preset.apply" {
                                let root = plan.snapshot.root;
                                let mut response =
                                    serde_json::json!({"applied":true,"kind":root.kind.label()});
                                response[format!("{}_id", root.kind.label())] =
                                    serde_json::json!(root.id);
                                ResponsePlan::Fixed(JsonRpcResponse::success(
                                    serde_json::Value::Null,
                                    response,
                                ))
                            } else {
                                ResponsePlan::AssemblyRestored {
                                    stream: stream.clone(),
                                    root: plan.snapshot.root,
                                    surfaces: plan.snapshot.surfaces.keys().copied().collect(),
                                    presentation: plan.snapshot.presentation.clone(),
                                }
                            }),
                        },
                        (None, None) => Work::Resolve {
                            changes: Vec::new(),
                            response: Some(ResponsePlan::Fixed(JsonRpcResponse::success(
                                serde_json::Value::Null,
                                serde_json::json!({"restored":false}),
                            ))),
                        },
                        _ => return Err("undo preparation result is incomplete".into()),
                    });
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::InputStored(input)) if pending.resource.is_some() => {
                    pending.queued = Some(
                        pending
                            .resource
                            .as_ref()
                            .expect("resource input")
                            .stored(*input),
                    );
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::Executed(executed))
                    if executed.status == tasty_event_store::CommandStatus::InProgress =>
                {
                    pending.waiting_command = Some(executed.command_id.clone());
                    if pending.closing.is_some() {
                        pending.closing_operations = executed
                            .response
                            .as_deref()
                            .and_then(|bytes| {
                                serde_json::from_slice::<
                                    crate::runtime::journaling::journal_product::ResponseProgress,
                                >(bytes)
                                .ok()
                            })
                            .map(|progress| {
                                progress
                                    .results
                                    .into_iter()
                                    .filter_map(|result| match result {
                                        tasty_core::StructuralResult::Pending { operation } => {
                                            Some(operation)
                                        }
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                    #[cfg(feature = "gui")]
                    let mut forward_start = None;
                    #[cfg(feature = "gui")]
                    if !pending.replay
                        && let Some(mut draft) = pending.forward.take()
                    {
                        // 접수 응답(`forwarded`)은 원격 결과가 아니므로 run은 forward가 넘겨받는다.
                        if let Reply::Intent { completion, .. } = &mut pending.reply {
                            draft.completion = completion.take().map(|run| {
                                crate::request_runs::RunGuard::new(
                                    run,
                                    crate::app::journal::forward::FORWARD_ENDED,
                                )
                            });
                        }
                        let progress: crate::runtime::journaling::journal_product::ResponseProgress =
                            serde_json::from_slice(
                                executed
                                    .response
                                    .as_deref()
                                    .ok_or("forward command progress missing")?,
                            )
                            .map_err(|error| error.to_string())?;
                        let Some(tasty_core::StructuralResult::Pending { operation }) =
                            progress.results.first()
                        else {
                            return Err("forward command operation missing".into());
                        };
                        forward_start = Some((draft, operation.clone()));
                    }

                    if !pending.replay
                        && let Some(request) = pending.resource.take()
                    {
                        let progress: crate::runtime::journaling::journal_product::ResponseProgress =
                            serde_json::from_slice(
                                executed
                                    .response
                                    .as_deref()
                                    .ok_or("public creation progress missing")?,
                            )
                            .map_err(|error| error.to_string())?;
                        let Some(tasty_core::StructuralResult::Pending { operation }) =
                            progress.results.last()
                        else {
                            return Err("public creation operation missing".into());
                        };
                        pending.one_shot_reserved = request
                            .one_shot_input
                            .as_ref()
                            .map_or(0, |input| input.body.len());
                        pending.created = Some(create::Completed::from_request(&request));
                        let creation_ticket = self.next_ticket;
                        self.next_ticket += 1;
                        let mut creation = crate::app::journal::creation::Creation::committed(
                            creation_ticket,
                            request.binding,
                            &self.worker,
                            operation.clone(),
                        )?;
                        creation.set_one_shot_input(request.one_shot_input);
                        creation.set_origin_command(executed.command_id.clone());
                        if self
                            .creations
                            .insert((request.engine, creation.ticket), creation)
                            .is_some()
                        {
                            return Err("engine already owns a materialization continuation".into());
                        }
                    }
                    self.refresh_command_weight(ticket);
                    #[cfg(feature = "gui")]
                    if let Some((draft, operation)) = forward_start {
                        self.start_forward(draft, operation)?;
                    }
                    return Ok(true);
                }
                Ok(ResultValue::Stored(record) | ResultValue::Command(record))
                    if record.status == tasty_event_store::CommandStatus::InProgress =>
                {
                    pending.replay |= matches!(result, Ok(ResultValue::Stored(_)));
                    pending.waiting_command = Some(record.command_id.clone());
                    return Ok(true);
                }
                Ok(ResultValue::Reserved(ids)) => {
                    let CategoryReservation { stream, name } = pending
                        .category
                        .take()
                        .ok_or("reservation has no resolved category request")?;
                    let id = ids
                        .first()
                        .filter(|range| range.kind == "category" && range.end == range.start + 1)
                        .map(|range| u32::try_from(range.start))
                        .transpose()
                        .map_err(|error| error.to_string())?
                        .ok_or("category reservation result missing")?;
                    pending.queued = Some(Work::Resolve {
                        changes: vec![StreamCommand {
                            stream: stream.clone(),
                            command: tasty_core::StructuralCommand::CreateCategory {
                                reserved_id: id,
                                name,
                            },
                        }],
                        response: Some(ResponsePlan::CategoryCreated { stream, id }),
                    });
                    self.refresh_command_weight(ticket);
                    return Ok(true);
                }
                Ok(ResultValue::RecoveryRequired {
                    command_id,
                    reason,
                    replay,
                }) => {
                    let mut response = JsonRpcResponse::error(
                        serde_json::Value::Null,
                        crate::ipc::protocol::ERR_OPERATION_RECOVERY_REQUIRED,
                        format!("command {command_id} requires recovery: {reason}"),
                    );
                    response.idempotent_replay = *replay;
                    response
                }
                Ok(ResultValue::Cancelled) => oversized_response(serde_json::Value::Null),
                Ok(ResultValue::Stored(record) | ResultValue::Command(record)) => {
                    let bytes = record
                        .response
                        .as_ref()
                        .ok_or("stored structure result has no response")?;
                    let mut reply: JsonRpcResponse =
                        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
                    reply.idempotent_replay = matches!(result, Ok(ResultValue::Stored(_)));
                    reply
                }
                Ok(ResultValue::Executed(executed)) => {
                    let bytes = executed
                        .response
                        .as_ref()
                        .ok_or("committed structure result has no response")?;
                    serde_json::from_slice(bytes).map_err(|error| error.to_string())?
                }
                Err(error) => JsonRpcResponse::error(
                    serde_json::Value::Null,
                    error.ipc_code(),
                    error.to_string(),
                ),
                other => {
                    return Err(format!(
                        "unexpected structural command completion: {other:?}"
                    ));
                }
            }
        };
        let mut pending = self
            .commands
            .pending
            .remove(&ticket)
            .expect("pending command");
        self.commands.forget_unconfirmed_cleanup();
        let mut completed = completed;
        completed.id = pending.request.id.unwrap_or_default();
        completed.idempotent_replay |= pending.replay;
        // The stored body is historical. Volatile display work runs only for its first result,
        // after the committed local projection and before the original response is published.
        if completed.error.is_none()
            && !completed.idempotent_replay
            && let Some(display) = pending.display
            && let Some((engine, event)) = display.apply(sessions)
        {
            self.changed_engines.insert(engine);
            if let Some(event) = event {
                self.commands.completed_host_events.push((engine, event));
            }
        }
        if let Some(notice) =
            close::save_notice(&completed, &pending.reply, pending.closing.as_ref())
        {
            self.notices.push(notice);
        }
        if completed.error.is_none()
            && !completed.idempotent_replay
            && let Some(created) = pending.created
        {
            record_shell_origin(sessions, &created, &pending.reply);
            #[cfg(feature = "gui")]
            if let Reply::Intent {
                view: Some(view),
                origin,
                ..
            } = &mut pending.reply
                && origin.is_user()
            {
                view.created_structure = created.created_structure.clone();
                #[cfg(feature = "gui")]
                if view.tutorial_preparation.is_some() {
                    view.tutorial_surface = sessions
                        .iter()
                        .find(|session| session.id == created.engine)
                        .and_then(|session| {
                            crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(
                                &session.as_ref().read(),
                                created.surface,
                            )
                            .map(|target| (created.surface, target))
                        });
                }
            }
            if created.activate
                && let Reply::Intent {
                    view: Some(view),
                    origin,
                    ..
                } = &mut pending.reply
                && origin.is_user()
            {
                view.activate_surface = Some(created.surface);
            }
            if matches!(
                created.destination,
                tasty_core::CreationDestination::Restore { .. }
            ) {
                self.restorations.activated(created.engine, created.surface);
            }
            created.notify(sessions, &mut self.commands.completed_host_events);
        }

        if completed.error.is_none()
            && let Reply::Resume(resume) = &mut pending.reply
            && resume.generation.is_none()
        {
            resume.generation = sessions
                .iter()
                .find(|session| session.id == resume.engine)
                .and_then(|session| session.runtime.terminals.generation(resume.surface));
            let produced = sessions
                .iter()
                .find(|session| session.id == resume.engine)
                .and_then(|session| session.core_state.find_surface_by_id(resume.surface))
                .and_then(|surface| surface.activation_generation);
            self.share_activation(resume, produced);
        }
        self.commands.opened_sessions.extend(tag_plugin_session(
            &pending.reply,
            &pending.request.method,
            &mut completed,
            sessions,
        ));
        match pending.reply {
            Reply::Resume(mut resume) => {
                if let Some(surface) = resume.advance(&mut completed) {
                    // The shell of this terminal may have started while the request waited for
                    // the ones before it, so the activation is read when its turn comes.
                    let activation = sessions
                        .iter()
                        .find(|session| session.id == resume.engine)
                        .and_then(|session| session.core_state.find_surface_by_id(surface))
                        .and_then(|surface| surface.activation_generation);
                    self.continue_live_resume(resume, surface, activation);
                } else {
                    self.commands.deliver(Reply::Resume(resume), completed);
                }
            }
            reply => self.commands.deliver(reply, completed),
        }
        Ok(true)
    }
}

/// The command identity of a finished (not in-progress) structural result.
fn completed_command_id(result: &Result<ResultValue, JournalError>) -> Option<&str> {
    match result {
        Ok(ResultValue::Stored(record) | ResultValue::Command(record))
            if record.status != tasty_event_store::CommandStatus::InProgress =>
        {
            Some(&record.command_id)
        }
        Ok(ResultValue::Executed(executed))
            if executed.status != tasty_event_store::CommandStatus::InProgress =>
        {
            Some(&executed.command_id)
        }
        _ => None,
    }
}

/// provider 플러그인이 만든(또는 PTY 를 바꾼) 세션: 생성이 확정된 지금의 세대를 응답에 싣고, 같은
/// 표지로 예산 장부에 알릴 세션을 돌려준다. 다시 돌려주는 저장된 응답에는 싣지 않는다.
fn tag_plugin_session(
    reply: &Reply,
    method: &str,
    completed: &mut JsonRpcResponse,
    sessions: &[&mut EngineSession],
) -> Option<crate::app::settings::session_budget::OpenedSession> {
    let Reply::Plugin { plugin_id, .. } = reply else {
        return None;
    };
    if completed.error.is_some()
        || completed.idempotent_replay
        || !matches!(method, "terminal.spawn" | "terminal.respawn")
    {
        return None;
    }
    let result = completed.result.as_mut()?;
    let surface = result
        .get("child_surface_id")
        .and_then(serde_json::Value::as_u64)
        .and_then(|surface| u32::try_from(surface).ok())?;
    let generation = sessions
        .iter()
        .find_map(|session| session.runtime.terminals.generation(surface))
        .map(crate::app::settings::session_budget::generation_tag)?;
    result["child_generation"] = serde_json::Value::String(generation.clone());
    Some(crate::app::settings::session_budget::OpenedSession {
        plugin_id: plugin_id.clone(),
        surface,
        generation,
    })
}

fn record_shell_origin(
    sessions: &mut [&mut EngineSession],
    created: &create::Completed,
    reply: &Reply,
) {
    if let Some(session) = sessions
        .iter_mut()
        .find(|session| session.id == created.engine)
        && session
            .runtime
            .terminals
            .generation(created.surface)
            .is_some()
    {
        use tasty_model::banner_kind::BannerOrigin;
        let origin = match reply {
            Reply::Intent { origin, .. } => BannerOrigin::from(origin),
            Reply::Ipc(_) | Reply::Plugin { .. } | Reply::Remote(_) => BannerOrigin::Agent,
            _ => BannerOrigin::System,
        };
        session.live.shell_origins.insert(created.surface, origin);
    }
}
