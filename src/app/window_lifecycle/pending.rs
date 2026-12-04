//! Additional-window continuation. Engine ownership stays in EngineRegistry until publication.
use super::*;
use crate::runtime::engine_session::EngineId;

pub(crate) struct PendingWindow {
    pub(crate) window: Arc<Window>,
    pub(super) gpu: GpuState,
    pub(super) engine: EngineId,
    pub(super) origin: WindowRequestOrigin,
    pub(super) invalid_theme_name: Option<String>,
    pub(crate) completion: Option<crate::app::event::IpcCompletion>,
    pub(super) plugin_deadline: Option<std::time::Instant>,
}

impl App {
    fn activate_displayed_restorations(&mut self) {
        // Materialization belongs to App/Engine; View contributes only the displayed IDs.
        // Revisit after each completion so Busy/another activation never loses a visible leaf.
        let selected: Vec<_> = self
            .engines()
            .window_pairs()
            .filter_map(|(window, main, engine)| {
                let id = self.engines.of_window(window)?;
                let workspace =
                    engine.workspace_at(main.state.active_workspace_index(engine.core))?;
                let surfaces = workspace
                    .pane_layout()
                    .all_pane_ids()
                    .into_iter()
                    .filter_map(|id| workspace.pane_layout().find_pane(id))
                    .filter_map(|pane| pane.tabs.get(main.state.navigation.tab_index(pane)))
                    .flat_map(|tab| tab.all_surface_ids())
                    .collect::<Vec<_>>();
                Some((id, surfaces))
            })
            .collect();
        for (id, surfaces) in selected {
            let Some(session) = self.engines.session_mut(id) else {
                continue;
            };
            session
                .borrow_mut()
                .reify_displayed_mirror_resources(&surfaces);
            for surface in surfaces {
                match self.journal.activate_restored_surface(session, surface) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::error!("selected surface restore failed: {error}");
                        break;
                    }
                }
            }
        }
    }

    pub(crate) fn poll_journal_application(&mut self) {
        self.capture_published_input_targets();
        let projections: Vec<_> = self
            .engines()
            .window_pairs()
            .filter_map(|(window, main, engine)| {
                self.engines.of_window(window).map(|id| {
                    (
                        id,
                        crate::model::StructurePresentationSnapshot::capture(
                            engine.workspaces(),
                            engine.categories(),
                            &main.state.navigation,
                        ),
                        shown_workspace(engine.workspaces(), &main.state.navigation).map(
                            |workspace| {
                                crate::app::journal::commands::split_floor::ShownWorkspace {
                                    workspace,
                                    geometry:
                                        crate::app::journal::commands::split_floor::SplitGeometry {
                                            terminal_rect: main.compute_terminal_rect(),
                                            tab_bar_height: main.state.tab_bar_height,
                                            scale: main.base.gpu.scale_factor(),
                                        },
                                }
                            },
                        ),
                    )
                })
            })
            .collect();
        self.journal
            .retain_split_geometries(|id| projections.iter().any(|(shown, _, _)| *shown == id));
        // 한 엔진을 여러 창이 보여 줄 수 있으므로 창마다의 view 를 엔진별로 모은다.
        let mut views: std::collections::HashMap<_, Vec<_>> = std::collections::HashMap::new();
        for (id, _, view) in &projections {
            views.entry(*id).or_default().extend(*view);
        }
        for (id, views) in views {
            self.journal.update_split_geometry(id, views);
        }
        for (id, presentation, _) in projections {
            if let Some(session) = self.engines.session_mut(id) {
                self.journal
                    .update_completion_view(id, &session.core_state, &presentation);
            }
        }
        self.activate_displayed_restorations();
        let mut sessions: Vec<_> = self.engines.all_sessions_mut().collect();
        if let Err(error) = self
            .journal
            .poll_bootstrap(&mut sessions, self.plugin_manager.as_mut())
        {
            tracing::error!("journal publication halted: {error}");
            for session in &mut sessions {
                crate::app::attach_activation::cancel_engine(
                    &mut self.pending_server_attaches,
                    session.id,
                    &mut session.borrow_mut(),
                    &self.stream_hub,
                );
            }
        }
        drop(sessions);
        // Also detach deleted layout keys when projection or acknowledgment failed.
        // Host close hooks run only at the existing frame boundary.
        for id in std::mem::take(&mut self.journal.popup_layout_changes) {
            if let Some(window) = self.engines.window_of(id) {
                if let Some(main) = self
                    .view
                    .views
                    .get_mut(&window)
                    .and_then(|view| view.as_main_mut())
                    && let Some(engine) = self.engines.window_engine(window)
                {
                    main.state
                        .popups
                        .refresh_layout(main.state.window_key.get(), engine.core);
                }
            } else {
                self.engines.refresh_parked_popup_layout(id);
            }
        }
        self.deliver_recovery_notices();
        self.collect_restore_notice_acknowledgements();
        let mut sessions: Vec<_> = self.engines.all_sessions_mut().collect();
        if !self.journal.pauses_observation() {
            crate::app::attach_activation::poll(
                &mut self.pending_server_attaches,
                &mut self.journal,
                &mut sessions,
                &self.stream_hub,
            );
        }
        drop(sessions);
        if !self.journal.pauses_observation() {
            self.resolve_journal_requests();
            self.apply_attach_client_output();
        }
        if !self.journal.pauses_observation() && !self.journal.is_halted() {
            for session in self.engines.all_sessions_mut() {
                let mut engine = session.borrow_mut();
                engine.poll_input_submissions();
                // Resolved remote replies have run; local closes must not wait for client input.
                engine.push_structure_changes();
            }
            self.dispatch_pending_surface_lifecycle();
            self.dispatch_pending_host_events();
        }
        self.sync_closing_surfaces();
        self.poll_preserved_window_closes();
        for id in self.journal.take_retired_engines() {
            self.engines.mark_retiring_release(id);
        }
        self.poll_retiring_engine_owners();
    }

    /// Tell the plugin host which surfaces admitted closes may retire, so a new plugin process
    /// does not receive them, and so it publishes those that a finished close left alive.
    pub(crate) fn sync_closing_surfaces(&mut self) {
        let Some(plugins) = self.plugin_manager.as_mut() else {
            return;
        };
        let sessions: Vec<_> = self.engines.all_sessions().collect();
        plugins.set_closing_surfaces(self.journal.closing_surfaces(&sessions));
    }

    pub(crate) fn poll_retiring_engine_owners(&mut self) {
        for id in self.engines.releasing_ids() {
            let Some(session) = self.engines.session_mut(id) else {
                continue;
            };
            if matches!(
                session.poll_runner_stop(&self.services.tasks),
                tasty_task_runtime::RunnerStopObservation::Waiting
            ) {
                continue;
            }
            // WorkerFailed is an actual joined worker failure, reported once by the registry.
            // It does not cancel tasks; physical EngineRelease still needs its own receipts.
            if self.journal.is_halted() {
                if !self
                    .journal
                    .release_halted_resources(session, self.plugin_manager.as_mut())
                {
                    continue;
                }
            } else {
                if self.journal.has_pending_engine_effects(id)
                    || session.runtime.has_pending_delivery()
                {
                    continue;
                }
            }
            if crate::runtime::resource_retirement::poll_engine_release(
                session,
                self.plugin_manager.as_mut(),
            ) {
                self.journal.forget_released_engine(id);
                drop(self.engines.finish_retiring(id));
            }
        }
    }

    pub(crate) fn engine_release_poll_deadline(&self) -> Option<std::time::Instant> {
        self.engines
            .has_releasing()
            .then(|| std::time::Instant::now() + std::time::Duration::from_millis(10))
    }

    pub(crate) fn poll_preserved_window_closes(&mut self) {
        if self.journal.pauses_observation() && !self.journal.is_halted() {
            return;
        }
        for (id, mut navigation, checkpoint) in self.engines.preserved_closes() {
            if self.journal.is_halted() {
                self.engines.mark_retiring_release(id);
                continue;
            }
            if self.journal.has_pending_engine_effects(id) {
                continue;
            }
            let Some(session) = self.engines.session_mut(id) else {
                continue;
            };
            if !session.pending_resource_retirements.is_empty()
                || !session.pending_materializations.is_empty()
                || session.runtime.has_pending_delivery()
            {
                continue;
            }
            let Some(binding) = session.journal_binding.clone() else {
                continue;
            };
            if checkpoint.is_none() {
                navigation.reconcile(&session.core_state.workspaces());
                let active = navigation.workspace_id(&session.core_state.workspaces());
                self.journal.queue_surface_capture(session, true);
                self.journal.queue_view(
                    crate::runtime::journal_product::view_record::StoredView::capture(
                        binding.clone(),
                        &session.core_state,
                        active,
                        &navigation,
                    ),
                );
                self.engines
                    .mark_closed_view_checkpoint(id, self.journal.latest_view_sequence());
            } else if !self.journal.has_pending_view_for(&binding.stream) {
                self.engines.mark_retiring_release(id);
            }
        }
    }

    fn release_failed_pending_window(&mut self, id: EngineId) {
        // 실패한 창에 걸린 외부 활성화는 다음 창으로 넘기지 않는다.
        self.pending_external_activation = None;
        let Some(session) = self.engines.session_mut(id) else {
            return;
        };
        crate::app::attach_activation::cancel_engine(
            &mut self.pending_server_attaches,
            id,
            &mut session.borrow_mut(),
            &self.stream_hub,
        );
        let Some(binding) = session.journal_binding.clone() else {
            // Ordinary failure calls arrive only after binding. Keep an unexpected accepted opener
            // owned rather than dropping resources whose publication status is not known.
            tracing::error!(?id, "failed pending window has no journal binding");
            return;
        };
        if self.engines.begin_retiring_pending(id) {
            self.journal.release_failed_opening(id, binding);
        }
    }

    /// 결속 전에 실패한 대기 창을 닫는다. engine은 발행한 자원이 없으므로 바로 놓는다.
    fn fail_unbound_pending_window(&mut self, error: String) {
        let Some(mut pending) = self.pending_window.take() else {
            return;
        };
        let id = pending.engine;
        if let Some(completion) = pending.completion.take() {
            completion.reply_window_create(Err(error.clone()));
        }
        self.notify_window_creation_failed(
            WindowCreationTarget::NewWindow,
            pending.origin,
            "journal engine initialization failed",
            error,
        );
        drop(pending);
        if self.engines.begin_retiring_pending(id) {
            self.engines.mark_retiring_release(id);
        }
    }

    pub(crate) fn poll_pending_window(&mut self) {
        if let Some(error) = self.journal.halt_reason().map(str::to_owned) {
            self.fail_unbound_pending_window(error);
            return;
        }
        let Some(pending) = self.pending_window.as_mut() else {
            return;
        };
        let id = pending.engine;
        if let Some(error) = self.journal.take_refused_opening(id) {
            self.fail_unbound_pending_window(error);
            return;
        }
        if self.engines.journal_binding(id).is_none() {
            return;
        }
        let deadline = *pending.plugin_deadline.get_or_insert_with(|| {
            std::time::Instant::now() + crate::app::boot_machine::PLUGIN_WAIT_DEADLINE
        });
        let needed = self.boot_required_plugin_kinds();
        if !self.boot_pump_step_plugins_registered(&needed) && std::time::Instant::now() < deadline
        {
            return;
        }
        let Some(session) = self.engines.session_mut(id) else {
            if let Some(pending) = self.pending_window.take() {
                if let Some(completion) = pending.completion {
                    completion.reply_window_create(Err("opening engine disappeared".into()));
                }
                self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    pending.origin,
                    "journal engine initialization failed",
                    "opening engine disappeared",
                );
            }
            return;
        };
        let result = self.journal.poll_restore_bootstrap(session);
        if let Err(error) = result {
            self.release_failed_pending_window(id);
            if let Some(pending) = self.pending_window.take() {
                if let Some(completion) = pending.completion {
                    completion.reply_window_create(Err(error.clone()));
                }
                self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    pending.origin,
                    "journal engine initialization failed",
                    error,
                );
            }
            return;
        }
        if !self.journal.is_ready(id) {
            return;
        }
        // A failed or uncertain first creation leaves the engine ready but without a workspace;
        // a View needs one, so the window creation fails instead of showing an empty window.
        if self
            .engines
            .session_mut(id)
            .is_some_and(|session| session.core_state.workspaces().is_empty())
        {
            let error = match self.journal.take_first_workspace_failure(id) {
                Some(reason) => {
                    format!("the new window's first workspace was not created: {reason}")
                }
                None => "the new window's first workspace was not created".into(),
            };
            self.release_failed_pending_window(id);
            if let Some(pending) = self.pending_window.take() {
                if let Some(completion) = pending.completion {
                    completion.reply_window_create(Err(error.clone()));
                }
                self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    pending.origin,
                    "journal engine initialization failed",
                    error,
                );
            }
            return;
        }
        let Some(pending) = self.pending_window.take() else {
            return;
        };
        let presentation = self.journal.take_restored_presentation(id);
        let mut state = match self.assemble_app_state(presentation) {
            Ok(state) => state,
            Err(error) => {
                self.release_failed_pending_window(id);
                if let Some(completion) = pending.completion {
                    completion.reply_window_create(Err(error.clone()));
                }
                self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    pending.origin,
                    "cannot assemble the committed engine View",
                    error,
                );
                return;
            }
        };
        if let Some(theme) = pending.invalid_theme_name {
            crate::adapters::ui::info_modal::show_info_modal(
                &mut state,
                build_theme_fallback_modal(&theme),
            );
        }
        let window_id = pending.window.id();
        let behind = matches!(pending.origin, WindowRequestOrigin::Agent)
            .then(|| (pending.window.clone(), self.focused_main_winit()));
        self.register_window(pending.gpu, state, id, pending.window, pending.origin);
        if let Some((window, anchor)) = behind {
            show_agent_window(&window, anchor.as_deref());
            self.pending_focus_hint_clear.insert(window_id);
        }
        self.apply_pending_external_activation(window_id);
        if let Some(completion) = pending.completion {
            completion.reply_window_create(Ok(u64::from(window_id)));
        }
    }
}

/// 창이 지금 보여 주는 workspace. workspace 가 없으면 `None`.
fn shown_workspace(
    workspaces: tasty_core::workspaces::WorkspaceRead<'_>,
    navigation: &crate::state::navigation::NavigationState,
) -> Option<crate::model::WorkspaceId> {
    workspaces
        .get(navigation.workspace_index(&workspaces))
        .map(|workspace| workspace.id)
}
