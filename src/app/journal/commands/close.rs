//! Resolve close compatibility once, then commit its tombstone and exact cleanup obligation.
use super::*;
#[derive(Clone, Copy, Default)]
pub(super) enum Cause {
    #[default]
    Ordinary,
    ProcessExit(tasty_terminal::ResourceGeneration),
    RemoteHolder {
        client: u32,
        workspace: u32,
    },
}
pub(super) struct Request {
    #[cfg(feature = "gui")]
    pub engine: EngineId,
    pub binding: crate::runtime::journaling::journal_product::EngineBinding,
    pub target: tasty_core::CloseTarget,
    pub response: JsonRpcResponse,
    pub not_closed: JsonRpcResponse,
    pub is_user_close: bool,
    pub remote_user_close: bool,
    pub input_ref: Option<tasty_core::DataRef>,
    pub replacement: bool,
    pub undo: Option<tasty_core::UndoCapture>,
    pub expected: Vec<tasty_core::RetiredSurface>,
    pub capture_undo: bool,
    /// 예산 안에 담지 못해 닫은 항목 기록에 내용 없이 남긴 terminal과 그 엔진.
    pub omitted_history: Option<(EngineId, Vec<u32>)>,
}
impl Request {
    pub(super) fn mark_undo_failed(&mut self) {
        if let Some(body) = self.response.result.as_mut() {
            body["undo_save_failed"] = serde_json::json!(true);
            if let Some(object) = body.as_object_mut() {
                object.remove("history_omitted");
            }
        }
        self.omitted_history = None;
    }

    pub fn resolve(
        request: &JsonRpcRequest,
        session: &EngineSession,
        cause: Cause,
    ) -> Result<Self, JsonRpcResponse> {
        if request.method == "terminal.kill" {
            let id = serde_json::Value::Null;
            let parent = crate::ipc::handler::pipeline::params::optional_parent(
                &request.params,
                "surface",
                &id,
            )?
            .or_else(|| {
                session
                    .runtime
                    .child_terminals
                    .single_parent(&session.core_state.live_surface_ids())
                    .map(crate::core::child_parent::ParentKey::Surface)
            })
            .ok_or_else(|| {
                JsonRpcResponse::invalid_params(
                    id.clone(),
                    "missing 'surface' parameter (0 or >1 parents — specify --surface)",
                )
            })?;
            let index =
                crate::ipc::handler::pipeline::params::require_u32(&request.params, "child", &id)?;
            let child = session
                .runtime
                .child_terminals
                .find_child(&parent, index)
                .ok_or_else(|| {
                    JsonRpcResponse::invalid_params(
                        id.clone(),
                        crate::ipc::handler::terminals::terminal::child_not_found_message(
                            &session.runtime.child_terminals,
                            &parent,
                            index,
                        ),
                    )
                })?;
            let mut normalized = request.clone();
            normalized.method = "surface.close".into();
            normalized.params["surface_id"] = serde_json::json!(child.child_surface_id);
            let mut resolved = Self::resolve(&normalized, session, cause)?;
            resolved.response = JsonRpcResponse::success(
                id,
                serde_json::json!({"killed_surface_id":child.child_surface_id,"child_index":index}),
            );
            return Ok(resolved);
        }
        if request.method == "intent.close" {
            let target: tasty_core::CloseTarget =
                serde_json::from_value(request.params["target"].clone()).map_err(|error| {
                    JsonRpcResponse::invalid_params(serde_json::Value::Null, error.to_string())
                })?;
            let mut normalized = request.clone();
            let (method, field, value) = match target {
                tasty_core::CloseTarget::Workspace(id) => ("workspace.close", "id", id),
                tasty_core::CloseTarget::Pane(id) => ("pane.close", "pane_id", id),
                tasty_core::CloseTarget::Tab(id) => ("tab.close", "tab_id", id),
                tasty_core::CloseTarget::Surface(id) => ("surface.close_self", "surface_id", id),
            };
            normalized.method = method.into();
            normalized.params = serde_json::json!({});
            normalized.params[field] = serde_json::json!(value);
            let mut resolved = if matches!(target, tasty_core::CloseTarget::Workspace(_)) {
                Self::workspace(&normalized, session, true, cause)?
            } else {
                Self::resolve(&normalized, session, cause)?
            };
            if let Some(expected) = request.params.get("expected_activation") {
                let expected: Option<u64> =
                    serde_json::from_value(expected.clone()).map_err(|error| {
                        JsonRpcResponse::invalid_params(serde_json::Value::Null, error.to_string())
                    })?;
                if resolved
                    .expected
                    .first()
                    .is_none_or(|target| target.activation_generation != expected)
                {
                    return Err(JsonRpcResponse::invalid_params(
                        serde_json::Value::Null,
                        "close belongs to a retired surface activation",
                    ));
                }
            }
            resolved.capture_undo = request.params["capture"].as_bool().unwrap_or(false);
            resolved.is_user_close = request.params["user_close"].as_bool().unwrap_or(false);
            return Ok(resolved);
        }
        if request.method == "workspace.close" {
            return Self::workspace(request, session, false, cause);
        }
        use crate::ipc::handler::pipeline::params;
        use tasty_core::CloseTarget as T;
        let id = serde_json::Value::Null;
        let bad = |reason: String| JsonRpcResponse::invalid_params(id.clone(), reason);
        let (field, target) = match request.method.as_str() {
            "tab.close" => ("tab_id", 0),
            "pane.close" => ("pane_id", 1),
            "surface.close" | "surface.close_self" => ("surface_id", 2),
            _ => return Err(bad("unsupported close request".into())),
        };
        let value = params::opt_int::<u32>(&request.params, field, &id)?
            .ok_or_else(|| bad(format!("Missing required '{field}' parameter")))?;
        let target = match target {
            0 => T::Tab(value),
            1 => T::Pane(value),
            _ => T::Surface(value),
        };
        let engine = session.as_ref();
        let core = engine.core;
        if let Cause::ProcessExit(generation) = cause
            && !matches!(target,T::Surface(surface) if engine.runtime.terminals.matches_generation(surface,generation))
        {
            return Err(bad("PTY exit belongs to a retired physical owner".into()));
        }
        // spawn 응답의 세대 표지와 함께 온 닫기: 그 뒤 surface 의 PTY 가 바뀌었으면 다른 세션이다.
        if let Some(expected) = request
            .params
            .get("expected_generation")
            .and_then(|value| value.as_str())
            && let T::Surface(surface) = target
            && engine
                .runtime
                .terminals
                .generation(surface)
                .map(crate::app::settings::session_budget::generation_tag)
                .as_deref()
                != Some(expected)
        {
            return Err(JsonRpcResponse::error_with_data(
                id.clone(),
                -32602,
                format!("surface {surface} no longer has the PTY generation {expected}"),
                serde_json::json!({"code": "generation_mismatch", "surface_id": surface}),
            ));
        }
        if let Cause::RemoteHolder { client, workspace } = cause
            && engine.live.occupancy.workspace_holder(workspace) != Some(client)
        {
            return Err(bad("remote workspace holder changed".into()));
        }
        let (workspace, targets, closes_workspace) = match target {
            T::Tab(tab_id) => {
                let pane = core
                    .find_pane_for_tab(tab_id)
                    .and_then(|id| core.find_pane_by_id(id));
                let tab = pane.and_then(|pane| pane.tabs.iter().find(|tab| tab.id == tab_id));
                let workspace = pane
                    .and_then(|pane| core.find_workspace_index_for_pane(pane.id))
                    .and_then(|index| core.workspace_at(index));
                (
                    workspace,
                    tab.map(|tab| tab.all_surface_ids()).unwrap_or_default(),
                    false,
                )
            }
            T::Pane(pane_id) => {
                let pane = core
                    .find_pane_by_id(pane_id)
                    .ok_or_else(|| bad(format!("Pane {pane_id} not found")))?;
                let workspace = core
                    .find_workspace_index_for_pane(pane_id)
                    .and_then(|index| core.workspace_at(index));
                (
                    workspace,
                    pane.tabs
                        .iter()
                        .flat_map(|tab| tab.all_surface_ids())
                        .collect(),
                    false,
                )
            }
            T::Surface(surface) => {
                let workspace = core
                    .find_workspace_index_for_surface(surface)
                    .and_then(|(index, _)| core.workspace_at(index));
                let closes =
                    workspace.is_some_and(|workspace| workspace.all_surface_ids() == vec![surface]);
                (
                    workspace,
                    core.has_surface(surface)
                        .then_some(surface)
                        .into_iter()
                        .collect(),
                    closes,
                )
            }
            T::Workspace(_) => unreachable!("workspace resolver is separate"),
        };
        if let Cause::RemoteHolder {
            workspace: expected,
            ..
        } = cause
            && workspace.is_none_or(|workspace| workspace.id != expected)
        {
            return Err(bad(
                "remote close target is outside its held workspace".into()
            ));
        }
        if let Some(response) = caller_refusal(request, core) {
            return Err(response);
        }
        // Remote structural effects are admitted separately; a mirror is never a local journal fact.
        if workspace.is_some_and(|workspace| workspace.mirror) {
            return Err(bad(
                "mirror close requires the bound remote structural effect".into(),
            ));
        }
        if matches!(cause, Cause::Ordinary)
            && let Some(surface) = targets
                .iter()
                .find(|id| engine.live.occupancy.blocks_surface_structure(**id))
        {
            return Err(bad(format!(
                "Surface {surface} is occupied by a remote attach session (hard-occupied) — someone is working in that terminal right now. Release it from the attaching instance first."
            )));
        }
        let workflow = session.task_scope.runner_registry().workflow_workspace();
        let regular = crate::runtime::engine::engine_session::regular_workspace_count(
            core,
            &session.task_scope,
        );
        let mut success = serde_json::json!({"closed":true});
        success[field] = serde_json::json!(value);
        let mut no_op = success.clone();
        no_op["closed"] = serde_json::json!(false);
        no_op["reason"] = serde_json::json!(match target {
            T::Tab(_) => "tab not found or cannot close the last tab",
            T::Pane(_) => "cannot close the last pane",
            _ => "surface not found",
        });
        Ok(Self {
            #[cfg(feature = "gui")]
            engine: session.id,
            binding: session.journal_binding.clone().ok_or_else(|| {
                JsonRpcResponse::internal_error(id.clone(), "engine has no journal binding")
            })?,
            target,
            response: JsonRpcResponse::success(id.clone(), success),
            not_closed: JsonRpcResponse::success(id, no_op),
            is_user_close: false,
            remote_user_close: false,
            input_ref: None,
            // 남는 것이 호스트의 workflow workspace 뿐이어도 마지막 workspace 를 닫는 것으로 본다.
            replacement: closes_workspace
                && (core.workspaces().len() == 1
                    || (regular == 1 && workspace.is_some_and(|ws| Some(ws.id) != workflow))),
            undo: None,
            expected: targets
                .into_iter()
                .filter_map(|id| core_expected(session, id))
                .collect(),
            capture_undo: false,
            omitted_history: None,
        })
    }
    /// 원격 holder의 닫기는 그 holder가 점유한 workspace만 닫는다. 그 holder 자신의 점유는 닫기를 막지 않지만
    /// 다른 client의 hard 점유는 막는다. 서버의 마지막 workspace를 닫으면 서버 창을 비우지 않도록 새 workspace로 대체한다.
    pub fn workspace(
        request: &JsonRpcRequest,
        session: &EngineSession,
        allow_last: bool,
        cause: Cause,
    ) -> Result<Self, JsonRpcResponse> {
        use crate::ipc::handler::pipeline::params;
        let engine = session.as_ref();
        let id = serde_json::Value::Null;
        let bad = |reason: String| JsonRpcResponse::invalid_params(id.clone(), reason);
        let explicit = params::optional_u32(&request.params, "id", &id)?;
        let index = if let Some(workspace) = explicit {
            engine
                .find_workspace_index_for_id(workspace)
                .ok_or_else(|| bad(format!("Workspace {workspace} not found")))?
        } else if let Some(index) = params::opt_int::<u64>(&request.params, "index", &id)? {
            usize::try_from(index).map_err(|_| bad("Workspace index out of range".into()))?
        } else {
            return Err(bad("Missing required 'id' or 'index' parameter".into()));
        };
        let workspace = engine.workspace_at(index).ok_or_else(|| {
            bad(format!(
                "Workspace index {index} out of range (0..{})",
                engine.workspaces().len()
            ))
        })?;
        if let Some(caller) = crate::ipc::handler::caller_surface_id(&request.params)
            && workspace.all_surface_ids().contains(&caller)
        {
            return Err(bad("Cannot close a workspace that contains your own surface. Move elsewhere first, or use 'tasty close self' to close just your surface.".into()));
        }
        if workspace.mirror {
            return Err(bad("Workspace is a mirror of a remote attach session — detach it from that session instead of closing it here".into()));
        }
        if session.task_scope.runner_registry().workflow_workspace() == Some(workspace.id) {
            return Err(bad(format!(
                "Workspace {} is the workflow workspace of this host: every task runs in it, so it cannot be closed. Its tabs and surfaces can be closed.",
                workspace.id
            )));
        }
        let remote_holder = match cause {
            Cause::RemoteHolder {
                client,
                workspace: held,
            } => {
                if engine.live.occupancy.workspace_holder(held) != Some(client) {
                    return Err(bad("remote workspace holder changed".into()));
                }
                if workspace.id != held {
                    return Err(bad(
                        "remote close target is outside its held workspace".into()
                    ));
                }
                Some(client)
            }
            _ => None,
        };
        if let Some(surface) = workspace.all_surface_ids().into_iter().find(|id| {
            engine.live.occupancy.blocks_surface_structure(*id)
                && remote_holder.is_none_or(|client| {
                    engine.live.occupancy.occupancy_of(*id).is_none_or(|lock| {
                        lock.holder != crate::core::attach::Holder::StreamClient(client)
                    })
                })
        }) {
            return Err(bad(format!(
                "Workspace holds surface {surface}, which is occupied by a remote attach session (hard-occupied) — someone is working in that terminal right now. Release it from the attaching instance first."
            )));
        }
        let regular = crate::runtime::engine::engine_session::regular_workspace_count(
            &session.core_state,
            &session.task_scope,
        );
        if !allow_last && regular == 1 {
            return Err(bad(
                crate::ipc::handler::structure::workspace::last_workspace_refusal().into(),
            ));
        }
        Ok(Self {
            #[cfg(feature = "gui")]
            engine: session.id,
            binding: session.journal_binding.clone().ok_or_else(|| {
                JsonRpcResponse::internal_error(id.clone(), "engine has no journal binding")
            })?,
            target: tasty_core::CloseTarget::Workspace(workspace.id),
            response: JsonRpcResponse::success(
                id.clone(),
                serde_json::json!({"closed":true,"id":workspace.id}),
            ),
            not_closed: JsonRpcResponse::success(
                id,
                serde_json::json!({"closed":false,"id":workspace.id}),
            ),
            is_user_close: false,
            remote_user_close: false,
            input_ref: None,
            replacement: remote_holder.is_some() && regular == 1,
            undo: None,
            expected: workspace
                .all_surface_ids()
                .into_iter()
                .filter_map(|id| core_expected(session, id))
                .collect(),
            capture_undo: false,
            omitted_history: None,
        })
    }
    pub fn input(
        &self,
        session: &EngineSession,
        view: Option<&crate::runtime::journaling::journal_product::CompletionView>,
    ) -> Result<Work, String> {
        if !self.capture_undo {
            return Ok(Work::PutPayload(
                serde_json::to_vec(&self.target).map_err(|error| error.to_string())?,
            ));
        }
        let core = &session.core_state;
        let selected: std::collections::HashSet<_> = match self.target {
            tasty_core::CloseTarget::Workspace(id) => core
                .find_workspace_index_for_id(id)
                .and_then(|index| core.workspace_at(index))
                .map(|workspace| workspace.all_surface_ids())
                .unwrap_or_default(),
            tasty_core::CloseTarget::Pane(id) => core
                .find_pane_by_id(id)
                .map(|pane| {
                    pane.tabs
                        .iter()
                        .flat_map(|tab| tab.all_surface_ids())
                        .collect()
                })
                .unwrap_or_default(),
            tasty_core::CloseTarget::Tab(id) => core
                .find_pane_for_tab(id)
                .and_then(|pane| core.find_pane_by_id(pane))
                .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == id))
                .map(|tab| tab.all_surface_ids())
                .unwrap_or_default(),
            tasty_core::CloseTarget::Surface(id) => {
                core.find_workspace_index_for_surface(id)
                    .and_then(|(index, _)| core.workspace_at(index))
                    .map(|workspace| {
                        // Closing its last leaf cascades through the containing structures, but all removed
                        // leaves still consist of this one ID.
                        workspace
                            .all_surface_ids()
                            .into_iter()
                            .filter(|surface| *surface == id)
                            .collect()
                    })
                    .unwrap_or_default()
            }
        }
        .into_iter()
        .collect();
        let display_name = if let tasty_core::CloseTarget::Surface(id) = self.target {
            core.find_tab_for_surface(id)
                .and_then(|tab| {
                    core.find_pane_for_tab(tab)
                        .and_then(|pane| core.find_pane_by_id(pane))
                        .and_then(|pane| pane.tabs.iter().find(|candidate| candidate.id == tab))
                })
                .map(|tab| {
                    session.as_ref().tab_display_name(
                        tab,
                        view.and_then(|view| view.selected_surfaces.get(&tab.id).copied())
                            .or_else(|| tab.first_surface_id()),
                    )
                })
        } else {
            None
        };
        Ok(Work::CaptureClosed {
            view: view.cloned().unwrap_or_default(),
            binding: self.binding.clone(),
            target: self.target,
            display_name,
            surfaces: crate::runtime::surfaces::surface_capture::capture_selected(
                session,
                Some(&selected),
                false,
            )?,
            restore: crate::runtime::surfaces::surface_capture::RestoreLookup::of(session),
        })
    }
    pub fn stored(&self, input: tasty_core::DataRef) -> Work {
        Work::Resolve {
            changes: vec![StreamCommand {
                stream: self.binding.stream.clone(),
                command: tasty_core::StructuralCommand::Close {
                    operation: tasty_core::OperationId(String::new()),
                    command_id: String::new(),
                    input,
                    target: self.target,
                    expected: self.expected.clone(),
                    undo: self.undo.clone(),
                    is_user_close: self.is_user_close,
                    remote_user_close: self.remote_user_close,
                },
            }],
            response: Some(ResponsePlan::Closed {
                success: self.response.clone(),
                not_closed: self.not_closed.clone(),
            }),
        }
    }
    pub fn weight(&self) -> usize {
        self.binding.stream.len()
            + serde_json::to_vec(&(&self.response, &self.not_closed, &self.expected, &self.undo))
                .map_or(usize::MAX, |bytes| bytes.len())
    }
}
impl JournalApplication {
    pub(super) fn resolve_close(&mut self, ticket: u64, session: &EngineSession) {
        let Some(pending) = self.commands.pending.get(&ticket) else {
            return;
        };
        let cause = attach_child_kill(pending, session).unwrap_or(pending.close_cause);
        match Request::resolve(&pending.request, session, cause) {
            Ok(mut request) => {
                if let Reply::Remote(remote) = &pending.reply {
                    request.is_user_close = false;
                    request.remote_user_close = remote.user;
                    request.capture_undo = remote.user;
                } else if !matches!(&pending.reply, Reply::Intent { .. }) {
                    request.is_user_close = false;
                    request.capture_undo = false;
                } else if matches!(&pending.reply,Reply::Intent {origin,..} if origin.is_user()) {
                    request.is_user_close = true;
                }
                let work = match request.input(session, self.completion_views.get(&session.id)) {
                    Ok(work) => work,
                    Err(error) => {
                        self.reject_resolved_request(
                            ticket,
                            JsonRpcResponse::internal_error(serde_json::Value::Null, error),
                        );
                        return;
                    }
                };
                let pending = self
                    .commands
                    .pending
                    .get_mut(&ticket)
                    .expect("resolved request remains pending");
                // 디스플레이 윈도우는 비면 닫힌다. workflow workspace 의 engine 은 비지 않게 새 workspace 로
                // 채운다.
                if request.replacement
                    && (session.persistence.display.is_none() || session.persistence.is_workflow())
                {
                    match default_replacement(session) {
                        Ok(mut replacement) => {
                            replacement.activate = false;
                            pending.resource = Some(replacement);
                        }
                        Err(response) => {
                            self.reject_resolved_request(ticket, response);
                            return;
                        }
                    }
                }
                pending.request.params = serde_json::Value::Null;
                pending.queued = Some(work);
                pending.closing = Some(request);
                if let Err(error) = self.add_closed_history(ticket, session) {
                    self.reject_resolved_request(
                        ticket,
                        JsonRpcResponse::internal_error(serde_json::Value::Null, error),
                    );
                    return;
                }
                self.refresh_command_weight(ticket);
            }
            Err(response) => self.reject_resolved_request(ticket, response),
        }
        (self.wake)();
    }
}

impl JournalApplication {
    /// 닫은 항목 기록에 terminal 내용을 남은 큐 예산 안에서만 담는다. 예산은 상한에서 다른 대기 요청과
    /// 이 요청의 내용 없는 크기를 뺀 값이다. 담지 못한 내용은 기다리지 않고 빼며 닫기를 진행한다.
    /// 내용 없는 요청 자체가 상한을 넘으면 `refresh_command_weight`가 기존처럼 거절한다.
    fn add_closed_history(&mut self, ticket: u64, session: &EngineSession) -> Result<(), String> {
        if !session.runtime.settings.general.restore_surface_content {
            return Ok(());
        }
        let held = self
            .commands
            .pending
            .iter()
            .filter(|(other, _)| **other != ticket)
            .map(|(_, pending)| pending.bytes)
            .fold(0usize, usize::saturating_add)
            .saturating_add(
                self.commands
                    .completed_live
                    .iter()
                    .map(|(resume, _)| resume.weight())
                    .fold(0usize, usize::saturating_add),
            );
        let pending = self
            .commands
            .pending
            .get_mut(&ticket)
            .ok_or("close request disappeared")?;
        let base = super::pending_weight(pending);
        let Some(Work::CaptureClosed { surfaces, .. }) = pending.queued.as_mut() else {
            return Ok(());
        };
        // 응답에 덧붙일 생략 목록의 자리도 남긴다.
        let budget = tasty_ipc::admission::QUEUED_BYTES_LIMIT
            .saturating_sub(held)
            .saturating_sub(base)
            .saturating_sub(32 + 12 * surfaces.len());
        let omitted = crate::runtime::surfaces::surface_capture::add_history_within(
            session, surfaces, budget,
        )?;
        if omitted.is_empty() {
            return Ok(());
        }
        let limit = tasty_ipc::admission::QUEUED_BYTES_LIMIT;
        tracing::warn!(
            "closed item record keeps no terminal history for surfaces {omitted:?}: it does not fit the {limit} byte queue budget"
        );
        let closing = pending
            .closing
            .as_mut()
            .ok_or("close request disappeared")?;
        if let Some(result) = closing.response.result.as_mut() {
            result["history_omitted"] = serde_json::json!(omitted);
        }
        closing.omitted_history = Some((session.id, omitted));
        Ok(())
    }
}

pub(super) fn save_notice(
    completed: &JsonRpcResponse,
    reply: &Reply,
    closing: Option<&Request>,
) -> Option<crate::app::journal::notices::RecoveryNotice> {
    if completed.error.is_some() || completed.idempotent_replay || matches!(reply, Reply::Remote(_))
    {
        return None;
    }
    let body = completed.result.as_ref()?;
    if body["closed"] != true {
        return None;
    }
    if body["undo_save_failed"] == true
        && let Reply::Intent { engine, .. } = reply
    {
        return Some(crate::app::journal::notices::RecoveryNotice::warning(
            Some(*engine),
            crate::i18n::t("recovery.undo_disk_full_title").to_owned(),
            crate::i18n::t("recovery.undo_disk_full_body").to_owned(),
        ));
    }
    let (engine, omitted) = closing?.omitted_history.as_ref()?;
    Some(omitted_history_notice(*engine, omitted.len()))
}

/// 닫기는 확정됐지만 일부 terminal의 내용을 닫은 항목 기록에 담지 못했다는 경고.
pub(super) fn omitted_history_notice(
    engine: EngineId,
    terminals: usize,
) -> crate::app::journal::notices::RecoveryNotice {
    crate::app::journal::notices::RecoveryNotice::warning(
        Some(engine),
        crate::i18n::t("recovery.close_history_omitted_title").to_owned(),
        crate::app::journal::notices::close_history_omitted_body(
            u32::try_from(terminals).unwrap_or(u32::MAX),
        ),
    )
}

/// 원격 holder 출처 자식을 그 자식을 만든 plugin 이 `terminal.kill` 로 닫으면 holder 의 닫기로 처리한다.
/// 출처가 그 workspace 의 현재 holder 연결에 묶여 있을 때만이며 다른 호출자는 일반 규칙을 따른다.
fn attach_child_kill(pending: &super::Pending, session: &EngineSession) -> Option<Cause> {
    if pending.request.method != "terminal.kill" || !matches!(pending.close_cause, Cause::Ordinary)
    {
        return None;
    }
    let Reply::Plugin { plugin_id, .. } = &pending.reply else {
        return None;
    };
    let key = pending.request.params.get("parent_external")?.as_str()?;
    if !tasty_ipc::agent_child::is_attach_parent(key) {
        return None;
    }
    let index = u32::try_from(pending.request.params.get("child")?.as_u64()?).ok()?;
    let children = &session.runtime.child_terminals;
    let child = children
        .find_child(
            &crate::core::child_parent::ParentKey::External(key.to_owned()),
            index,
        )?
        .child_surface_id;
    let occupancy = &session.live.occupancy;
    if !crate::remote::agent_children::may_drive_as(occupancy, children, child, plugin_id) {
        return None;
    }
    let workspace = occupancy.workspace_of_surface(child)?;
    Some(Cause::RemoteHolder {
        client: occupancy.workspace_holder(workspace)?,
        workspace,
    })
}

pub(super) fn is_close_method(method: &str) -> bool {
    matches!(
        method,
        "terminal.kill"
            | "workspace.close"
            | "tab.close"
            | "pane.close"
            | "surface.close"
            | "surface.close_self"
            | "intent.close"
    )
}

impl JournalApplication {
    /// Project admitted user closes even while their first journal write is pending.
    #[cfg(feature = "gui")]
    pub(crate) fn user_closures(
        &self,
        sessions: &[&EngineSession],
    ) -> std::collections::HashMap<EngineId, std::collections::BTreeSet<u32>> {
        let mut targets = std::collections::HashMap::<_, std::collections::BTreeSet<_>>::new();
        for pending in self.commands.pending.values() {
            if let Reply::Intent { origin, engine, .. } = &pending.reply
                && origin.is_user()
                && !pending.replay
                && is_close_method(&pending.request.method)
            {
                let Some(session) = sessions.iter().find(|s| s.id == *engine) else {
                    continue;
                };
                let early;
                let close = if let Some(request) = &pending.closing {
                    request
                } else {
                    let Ok(request) =
                        Request::resolve(&pending.request, session, pending.close_cause)
                    else {
                        continue;
                    };
                    early = request;
                    &early
                };
                if !crate::state::MainViewState::can_project_close(
                    &session.core_state,
                    close.target,
                ) {
                    continue;
                }
                targets
                    .entry(*engine)
                    .or_default()
                    .extend(close.expected.iter().map(|s| s.id));
            }
        }
        targets
    }
    /// Surfaces an admitted close may still retire. A close is admitted before its targets are
    /// resolved, so unresolved closes are resolved here against the current structure; resolved
    /// ones keep their captured targets until the command finishes.
    pub(crate) fn closing_surfaces(
        &self,
        sessions: &[&EngineSession],
    ) -> std::collections::BTreeSet<u32> {
        let mut closing = std::collections::BTreeSet::new();
        for pending in self.commands.pending.values() {
            if let Some(request) = &pending.closing {
                closing.extend(request.expected.iter().map(|surface| surface.id));
            } else if is_close_method(&pending.request.method) {
                for session in sessions {
                    if let Ok(request) =
                        Request::resolve(&pending.request, session, pending.close_cause)
                    {
                        closing.extend(request.expected.iter().map(|surface| surface.id));
                    }
                }
            }
        }
        closing
    }
}

fn core_expected(session: &EngineSession, id: u32) -> Option<tasty_core::RetiredSurface> {
    let surface = session.core_state.find_surface_by_id(id)?;
    Some(tasty_core::RetiredSurface {
        id,
        kind: surface.kind.clone(),
        activation_generation: surface.activation_generation,
    })
}

/// Caller protection applies before choosing local execution or remote submission.
/// Public parameters never grant the holder/system cleanup exceptions.
pub(super) fn caller_refusal(
    request: &JsonRpcRequest,
    core: &crate::core::CoreState,
) -> Option<JsonRpcResponse> {
    let caller = crate::ipc::handler::caller_surface_id(&request.params)?;
    let id = |field| {
        request
            .params
            .get(field)
            .and_then(|value| value.as_u64())
            .and_then(|id| u32::try_from(id).ok())
    };
    let reason = match request.method.as_str() {
        "surface.close" if id("surface_id") == Some(caller) => {
            "Cannot close your own surface with 'close surface'. Use 'tasty close self' instead."
        }
        "tab.close"
            if core.find_tab_for_surface(caller) == id("tab_id") && id("tab_id").is_some() =>
        {
            "Cannot close a tab that contains your own surface. Use 'tasty close self' instead."
        }
        "pane.close"
            if core.find_pane_for_surface(caller) == id("pane_id") && id("pane_id").is_some() =>
        {
            "Cannot close a pane that contains your own surface. Close all other surfaces in the pane first, then use 'tasty close self'."
        }
        _ => return None,
    };
    Some(JsonRpcResponse::invalid_params(
        serde_json::Value::Null,
        reason,
    ))
}

pub(super) fn default_replacement(
    session: &EngineSession,
) -> Result<create::Request, JsonRpcResponse> {
    let spec = super::create_spec::Spec {
        destination: super::create_spec::Destination::Workspace {
            name: Some(
                crate::app::display::guards::first_workspace_name(&session.persistence).into(),
            ),
            subtitle: None,
            description: None,
            category: Some(0),
        },
        kind: "terminal".into(),
        cwd: None,
        params: serde_json::json!({}),
    };
    let mut request = create::Request::from_spec(spec, session)?;
    if session.persistence.is_workflow() {
        request.without_startup_command();
    }
    Ok(request)
}
