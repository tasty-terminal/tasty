//! Additional-window continuation. Engine ownership stays in EngineRegistry until publication.
#[path = "popup_layout.rs"]
mod popup_layout;

use super::*;
use crate::runtime::engine::engine_session::EngineId;
use crate::view::ui::View as _;

pub(crate) struct PendingWindow {
    pub(super) pop_out: bool,
    pub(crate) window: Arc<Window>,
    /// 여는 동안 GPU 오류가 나면 비운다. engine은 열리면 보관했다가 창과 함께 다시 연다.
    pub(super) gpu: Option<GpuState>,
    pub(super) engine: EngineId,
    pub(super) origin: WindowRequestOrigin,
    pub(super) invalid_theme_name: Option<String>,
    pub(crate) completion: Option<crate::app::event::IpcCompletion>,
    pub(super) plugin_deadline: Option<std::time::Instant>,
}

impl PendingWindow {
    /// GPU 자원을 놓고 창을 숨긴다. 기다리던 요청에는 오류로 답한다.
    pub(in crate::app) fn lose_gpu(&mut self, reason: &str) {
        self.gpu = None;
        self.window.set_visible(false);
        if let Some(completion) = self.completion.take() {
            completion.reply_window_create(Err(crate::i18n::t_fmt(
                WindowCreationTarget::NewWindow.body_key(),
                reason,
            )));
        }
    }
}

use crate::app::journal::commands::split_floor::SplitGeometry;
use crate::app::journal::window_inputs::JournalWindowInput;

impl App {
    pub(in crate::app) fn journal_window_inputs(&self) -> Vec<JournalWindowInput> {
        self.view
            .views
            .iter()
            .filter_map(|(&window, view)| {
                let main = view.as_main()?;
                Some(JournalWindowInput {
                    attachment: self.engines.attached_window(window)?,
                    navigation: main.state.navigation.clone(),
                    geometry: SplitGeometry {
                        terminal_rect: main.compute_terminal_rect(),
                        tab_bar_height: main.state.tab_bar_height,
                        scale: main.base.gpu.scale_factor(),
                    },
                })
            })
            .collect()
    }

    pub(crate) fn poll_journal_application(&mut self) {
        self.capture_published_input_targets();
        let inputs = self.journal_window_inputs();
        if let Err(error) = self.journal.poll_sessions(
            &mut self.engines.sessions,
            &inputs,
            self.plugin_manager.as_mut(),
        ) {
            if self.journal.first_halt_report() {
                tracing::error!("journal publication halted: {error}");
            }
            // The resolution below is skipped while an interrupted cleanup pauses observation, and
            // a halted loop does not come back to it. Accepted requests get their errors here.
            self.answer_halted_journal_waiters();
        }
        let publications = self.journal.take_popup_publications();
        self.finish_journal_popup_layouts(publications);
        self.deliver_recovery_notices();
        self.collect_restore_notice_acknowledgements();
        let mut sessions = self.engines.sessions.ordered_mut();
        if !self.journal.pauses_observation() {
            crate::app::attach::attach_activation::poll(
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
            self.close_empty_displays();
            self.observe_linked_windows();
            self.sync_display_pins();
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
        let mut closing: std::collections::HashMap<_, _> = self
            .journal
            .user_closures(&self.engines.all_sessions().collect::<Vec<_>>())
            .into_iter()
            .filter_map(|(id, targets)| Some((self.engines.window_of(id)?, targets)))
            .collect();
        for (wid, main, engine) in self.engines_mut().window_pairs() {
            let mut next = closing.remove(&wid).unwrap_or_default();
            main.state.attach_pending.extend_remote_closures(
                &engine.read(),
                &main.base.state.identity(),
                &mut next,
            );
            if !main.state.close_frame_pending && main.state.project_closing(&engine.read(), next) {
                main.mark_dirty();
            }
        }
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
            // The task runners belong to the host and outlive this engine.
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
            if crate::runtime::journaling::resource_retirement::poll_engine_release(
                session,
                self.plugin_manager.as_mut(),
            ) {
                self.display_relations.forget(id);
                self.journal.forget_released_engine(id);
                let display = session.persistence.display;
                drop(self.engines.finish_retiring(id));
                if let Some(display) = display {
                    self.finish_display_release(display);
                }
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
                self.journal.queue_surface_capture(
                    session,
                    true,
                    crate::app::journal::CaptureCause::PreserveClose,
                );
                self.journal.queue_view(
                    crate::runtime::journaling::journal_product::view_record::StoredView::capture(
                        binding.clone(),
                        &session.core_state,
                        active,
                        &navigation,
                    ),
                );
                self.engines
                    .mark_closed_view_checkpoint(id, self.journal.latest_view_sequence());
            } else if !self.journal.has_pending_view_for(&binding.stream) {
                if session.persistence.display.is_some() {
                    self.journal.release_preserving_layout(id, binding);
                } else {
                    self.engines.mark_retiring_release(id);
                }
            }
        }
    }

    pub(in crate::app) fn release_failed_pending_window(&mut self, id: EngineId) {
        // 실패한 창에 걸린 외부 활성화는 다음 창으로 넘기지 않는다.
        self.pending_external_activation = None;
        let Some(session) = self.engines.session_mut(id) else {
            return;
        };
        crate::app::attach::attach_activation::cancel_engine(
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
            self.journal.release_preserving_layout(id, binding);
        }
    }

    /// 결속 전에 실패한 대기 창을 닫는다. engine은 발행한 자원이 없으므로 바로 놓는다.
    pub(in crate::app) fn fail_unbound_pending_window(&mut self, error: String) {
        let Some(mut pending) = self.pending_window.take() else {
            return;
        };
        let id = pending.engine;
        self.fail_pending_plugin_window(pending.window.id());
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
        if let Some(display) = self.engines.get(id).and_then(|e| e.persistence.display) {
            self.journal.release_display_id(display);
        }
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
            if pending.pop_out && !self.journal.popout_pending(id) {
                self.fail_unbound_pending_window(
                    "display transfer cancelled before publication".into(),
                );
            }
            return;
        }
        let deadline = *pending.plugin_deadline.get_or_insert_with(|| {
            std::time::Instant::now() + crate::app::startup::boot_machine::PLUGIN_WAIT_DEADLINE
        });
        let needed = self.boot_required_plugin_kinds();
        if !self.boot_pump_step_plugins_registered(&needed) && std::time::Instant::now() < deadline
        {
            return;
        }
        let Some(session) = self.engines.session_mut(id) else {
            if let Some(pending) = self.pending_window.take() {
                self.fail_pending_plugin_window(pending.window.id());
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
                self.fail_pending_plugin_window(pending.window.id());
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
                self.fail_pending_plugin_window(pending.window.id());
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
        if self.plugin_windows.cancelled == Some(pending.window.id()) {
            self.forget_pending_plugin_window(pending.window.id());
            self.release_failed_pending_window(id);
            return;
        }
        let presentation = self.journal.take_restored_presentation(id);
        let mut state = match self.assemble_app_state(presentation) {
            Ok(state) => state,
            Err(error) => {
                self.fail_pending_plugin_window(pending.window.id());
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
            crate::adapters::ui::notices::info_modal::show_info_modal(
                &mut state,
                build_theme_fallback_modal(&theme),
            );
        }
        let Some(gpu) = pending.gpu else {
            if self.engines.park_pending(state).is_some() {
                self.rebind_moved_mirrors();
                self.open_window_when_gpu_returns(id);
            }
            return;
        };
        let window_id = pending.window.id();
        let behind = matches!(pending.origin, WindowRequestOrigin::Agent)
            .then(|| (pending.window.clone(), self.focused_main_winit()));
        let pop_window = pending.pop_out.then(|| pending.window.clone());
        self.register_window(gpu, state, id, pending.window, pending.origin);
        self.rebind_moved_mirrors();
        if let Some(window) = pop_window {
            window.set_visible(true);
        }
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
