//! Resolve fixed GUI requests and deliver their original live View continuations.
#[cfg(debug_assertions)]
mod hold;

use super::*;

#[cfg(feature = "gui")]
impl crate::app::App {
    pub(crate) fn resolve_journal_requests(&mut self) {
        self.execute_journal_forwards();
        for resolved in std::mem::take(&mut self.window_resolutions) {
            self.continue_journal_request(
                resolved.ticket,
                &resolved.request,
                resolved.continuation,
            );
        }
        for (ticket, request) in self.journal.requests_needing_resolution() {
            self.resolve_one_journal_request(ticket, &request);
        }
        self.finish_live_inputs();
        self.finish_preset_captures();
        self.deliver_remote_journal_results();
        self.journal
            .deliver_plugin_replies(self.plugin_manager.as_mut());
        self.finish_settings_results();
        self.finish_divider_results();
        self.finish_structural_host_events();
        self.journal.finish_opened_sessions(&self.services);
        let completed = std::mem::take(&mut self.journal.commands.completed_intents);
        #[cfg(debug_assertions)]
        let completed = self.journal.keep_held_intents(completed);
        for result in completed {
            self.finish_structural_intent(result);
        }
        self.reconcile_journal_views();
    }

    fn resolve_one_journal_request(&mut self, ticket: u64, request: &JsonRpcRequest) {
        let count = self.workspace_window_count();
        let continuation = self.journal.advance_on_sessions(
            ticket,
            request,
            &mut self.engines.sessions,
            &self.services,
            self.view.views.keys().copied(),
            count,
            self.view.focused_view_id,
        );
        if let Some(continuation) = continuation {
            self.continue_journal_request(ticket, request, continuation);
        }
    }

    fn continue_journal_request(
        &mut self,
        ticket: u64,
        request: &JsonRpcRequest,
        continuation: session_route::Continuation,
    ) {
        let id = match continuation {
            session_route::Continuation::Mirror(id, op) => {
                self.resolve_mirror_request(ticket, id, request, op);
                return;
            }
            session_route::Continuation::Defaults(id) => id,
        };
        let focus = self.engines_mut().resolve(id).map(|context| {
            (
                (!context.engine.core.workspaces().is_empty())
                    .then(|| context.state.focused_pane_id(context.engine.core)),
                context.state.focused_surface_id(context.engine.core),
            )
        });
        self.journal.resolve_with_defaults(
            ticket,
            request,
            id,
            &mut self.engines.sessions,
            &self.services,
            self.view.views.keys().copied(),
            focus,
        );
    }

    fn finish_settings_results(&mut self) {
        for completion in self.journal.take_settings_results() {
            match completion.into_settings() {
                // 기다리는 요청에는 into_settings가 거절을 넣었고, 표시는 공통 보고가 맡는다.
                Err((origin, message)) => {
                    crate::intent::report_apply_error(
                        None,
                        &origin,
                        crate::intent::FailureContext::CategoryReset,
                        &anyhow::anyhow!(message),
                    );
                    if origin.is_user() {
                        self.toast_settings_result(
                            crate::intent::FailureContext::CategoryReset
                                .message()
                                .to_owned(),
                            crate::adapters::ui::ToastKind::Error,
                        );
                    }
                }
                Ok((settings, origin, done)) => {
                    self.apply_settings_after_structure(settings, &origin, done);
                }
            }
        }
    }

    fn finish_divider_results(&mut self) {
        for (engine, sequence, origin, response) in
            std::mem::take(&mut self.journal.commands.completed_dividers)
        {
            if let Some(context) = self.engines_mut().resolve(engine) {
                context.state.layout_previews.cancel(sequence);
                if let Some(error) = response.error {
                    crate::intent::report_apply_error(
                        context.view.as_ref().map(|_| &mut *context.state),
                        &origin,
                        crate::intent::FailureContext::Divider,
                        &anyhow::anyhow!(error.message),
                    );
                }
                if let Some(view) = context.view {
                    view.mark_dirty();
                }
            }
        }
    }

    fn finish_structural_host_events(&mut self) {
        // Most journal wakes publish no host event. Only capture presentation for an engine
        // whose event needs resolution in this round.
        let events = std::mem::take(&mut self.journal.commands.completed_host_events);
        if events.is_empty() {
            return;
        }
        let needed: std::collections::HashSet<_> = events.iter().map(|(id, _)| *id).collect();
        let mut presentations: std::collections::HashMap<_, _> = self
            .engines()
            .window_pairs()
            .filter_map(|(window, main, engine)| {
                self.engines
                    .of_window(window)
                    .filter(|id| needed.contains(id))
                    .map(|id| {
                        (
                            id,
                            tasty_model::StructurePresentationSnapshot::capture(
                                engine.workspaces(),
                                engine.categories(),
                                &main.state.navigation,
                            ),
                        )
                    })
            })
            .collect();
        for (id, state, engine) in self.engines.parked_sessions() {
            if !needed.contains(&id) {
                continue;
            }
            presentations.insert(
                id,
                tasty_model::StructurePresentationSnapshot::capture(
                    engine.workspaces(),
                    engine.categories(),
                    &state.navigation,
                ),
            );
        }
        for (id, navigation, _) in self.engines.preserved_closes() {
            if needed.contains(&id)
                && let Some(engine) = self.engines.get(id)
            {
                presentations.insert(
                    id,
                    tasty_model::StructurePresentationSnapshot::capture(
                        engine.workspaces(),
                        engine.categories(),
                        &navigation,
                    ),
                );
            }
        }
        for (engine, event) in events {
            if let Some(session) = self.engines.session_mut(engine) {
                let presentation = presentations
                    .get(&engine)
                    .unwrap_or(&session.remote.presentation);
                if let Some(event) = event.resolve(&session.as_ref(), presentation) {
                    session.borrow_mut().enqueue_host_event(event);
                }
            }
        }
    }

    fn finish_tutorial_continuations(&mut self, result: &IntentResult) {
        if result.origin.is_user()
            && !result.response.idempotent_replay
            && let Some(continuation) = result.view.as_ref()
            && let Some(ticket) = continuation.tutorial_preparation.as_ref()
            && let Some(context) = self.engines_mut().resolve(result.engine)
            && context
                .view
                .as_ref()
                .is_some_and(|view| view.state.matches_identity(&continuation.view))
            && context.state.tutorial.matches_preparation(ticket)
        {
            let practice = continuation
                .tutorial_surface
                .as_ref()
                .filter(|(_, target)| {
                    result.response.error.is_none() && target.current(&context.engine.as_ref())
                })
                .map(|(surface, _)| *surface)
                .or_else(|| {
                    continuation
                        .preset_apply
                        .then_some(continuation.activate_surface)
                        .flatten()
                })
                .and_then(|surface| {
                    let (index, pane) = context.engine.find_workspace_index_for_surface(surface)?;
                    let workspace = context.engine.workspace_at(index)?.id;
                    let tab = context.engine.find_tab_for_surface(surface)?;
                    Some(tasty_tutorial::PracticeContext {
                        workspace,
                        pane,
                        tab,
                    })
                });
            if let Some(practice) = practice {
                context.state.tutorial.prepared(practice);
            } else {
                context
                    .state
                    .tutorial
                    .preparation_failed(tasty_tutorial::SetupError::Other(
                        result
                            .response
                            .error
                            .as_ref()
                            .map(|error| error.message.clone()),
                    ));
            }
            if let Some(view) = context.view {
                view.mark_dirty();
            }
        }
        if result.response.error.is_none()
            && result.origin.is_user()
            && !result.response.idempotent_replay
            && let Some(continuation) = result.view.as_ref()
            && let Some(created) = continuation.created_structure.as_ref()
            && let Some(context) = self.engines_mut().resolve(result.engine)
            && context
                .view
                .as_ref()
                .is_some_and(|view| view.state.matches_identity(&continuation.view))
        {
            context.state.observe_creation(context.engine.core, created);
        }
    }

    fn activate_completed_intent(&mut self, result: &mut IntentResult) {
        if result.response.error.is_none()
            && result.origin.is_user()
            && let Some(continuation) = result.view.take()
            && let Some(surface) = continuation.activate_surface
            && let Some(context) = self.engines_mut().resolve(result.engine)
            && context
                .view
                .as_ref()
                .is_some_and(|view| view.state.matches_identity(&continuation.view))
            && context
                .state
                .navigation
                .matches_generation(&continuation.selection)
            && let Some((index, pane_id)) = context.engine.find_workspace_index_for_surface(surface)
            && let Some(workspace) = context.engine.workspace_at(index)
            && let Some(pane) = workspace.pane_layout().find_pane(pane_id)
            && let Some(tab) = pane.tabs.iter().find(|tab| tab.contains_surface(surface))
        {
            if let Some(saved) = result
                .response
                .result
                .as_ref()
                .and_then(|value| value.get("presentation"))
                .and_then(|value| {
                    serde_json::from_value::<tasty_core::UndoPresentation>(value.clone()).ok()
                })
            {
                restore_saved_presentation(context.state, &context.engine.as_ref(), saved);
            }
            context
                .state
                .navigation
                .select_workspace(&context.engine.workspaces(), workspace.id);
            let workspaces = context.engine.workspaces();
            context
                .state
                .navigation
                .select_pane(&workspaces, workspace, pane.id);
            context
                .state
                .navigation
                .select_tab(&workspaces, pane, tab.id);
            context
                .state
                .navigation
                .select_surface(&workspaces, tab, surface);
            if let Some(followup) = continuation.after_create {
                match followup {
                    crate::intent::CreateFollowup::Prompt { kind } => {
                        context.state.enqueue_convert_input_popup(
                            &context.engine.read(),
                            &kind,
                            Some(surface),
                        );
                    }
                }
            }
            if let Some(view) = context.view {
                view.mark_dirty();
            }
        }
    }

    fn finish_structural_intent(&mut self, mut result: IntentResult) {
        result.finish_completion();
        if let Some(next) = result.view.as_mut()
            && let Some(draft) = next.local_draft.take()
            && let Some(context) = self.engines_mut().resolve(result.engine)
            && let Some(view) = context.view
            && view.state.matches_identity(&next.view)
        {
            if !context.state.attach_pending.settle_local(
                draft,
                next.activate_surface,
                result.response.error.is_some(),
            ) {
                next.activate_surface = None;
            }
            view.mark_dirty();
        }
        if result.response.error.is_none()
            && let Some(surface) = result
                .response
                .result
                .as_ref()
                .and_then(|value| value.get("restored_surface_id"))
                .and_then(|value| value.as_u64())
                .and_then(|id| u32::try_from(id).ok())
            && let Some(view) = result.view.as_mut()
        {
            view.activate_surface = Some(surface);
        }
        // A tutorial may have been dismissed while its example was being assembled.
        if let Some(continuation) = result.view.as_mut()
            && let Some(ticket) = continuation.tutorial_preparation.as_ref()
            && self
                .engines_mut()
                .resolve(result.engine)
                .is_none_or(|context| !context.state.tutorial.matches_preparation(ticket))
        {
            continuation.activate_surface = None;
        }
        self.finish_tutorial_continuations(&result);
        if result.response.error.is_none()
            && result.origin.is_user()
            && let Some(continuation) = result.view.as_ref()
            && continuation.close_empty_engine
            && let Some(context) = self.engines_mut().resolve(result.engine)
            && context.engine.workspaces().is_empty()
            && let Some(view) = context.view
            && view.state.matches_identity(&continuation.view)
        {
            view.state.close_requested = true;
        }
        let prior = if result.origin.is_user() {
            self.linked_selection(result.engine)
        } else {
            None
        };
        self.activate_completed_intent(&mut result);
        self.relay_selection(result.engine, prior);
        if let Some(error) = result.response.error
            && let Some(context) = self.engines_mut().resolve(result.engine)
        {
            report_structural_failure(
                context.state,
                context.view.as_ref().map(|view| &view.state),
                result.view.as_ref(),
                &result.origin,
                &error,
                result.response.idempotent_replay,
            );
            if let Some(view) = context.view {
                view.mark_dirty();
            }
        }
    }

    pub(crate) fn rebind_moved_mirrors(&mut self) {
        for (row, from, to) in self.journal.take_mirror_moves() {
            if self.engines.pending_id() == Some(to) {
                self.journal.mirror_moves.push((row, from, to));
                continue;
            }
            if let Ok(target) = self.mirror_install_target(Some(to), Some(row), None, false) {
                self.state.mirror_attempts.rebind_row(row, from, &target);
            }
        }
    }
    fn reconcile_journal_views(&mut self) {
        self.rebind_moved_mirrors();
        for (engine, replacement) in std::mem::take(&mut self.journal.replacements) {
            if let Some(context) = self.engines_mut().resolve(engine) {
                context
                    .state
                    .navigation
                    .apply_replacement(&context.engine.workspaces(), replacement);
            }
        }
        for id in self.journal.take_changed_engines() {
            if let Some(mut context) = self.engines_mut().resolve(id) {
                context.state.reconcile_presentation(&context.engine);
                context
                    .engine
                    .refresh_attach_presentation(&context.state.navigation);
                if let Some(view) = context.view {
                    view.mark_dirty();
                }
            }
        }
    }
}

fn restore_saved_presentation(
    state: &mut crate::state::RequestContext,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    saved: tasty_core::UndoPresentation,
) {
    let workspaces = engine.workspaces();
    for (workspace, pane) in saved.focused_panes {
        if let Some(workspace) = engine
            .find_workspace_index_for_id(workspace)
            .and_then(|index| engine.workspace_at(index))
        {
            state.navigation.select_pane(&workspaces, workspace, pane);
        }
    }
    for (pane, tab) in saved.selected_tabs {
        if let Some(pane) = engine.find_pane_by_id(pane) {
            state.navigation.select_tab(&workspaces, pane, tab);
        }
    }
    for (tab, surface) in saved.selected_surfaces {
        if let Some(tab) = engine
            .find_pane_for_tab(tab)
            .and_then(|pane| engine.find_pane_by_id(pane))
            .and_then(|pane| pane.tabs.iter().find(|candidate| candidate.id == tab))
        {
            state.navigation.select_surface(&workspaces, tab, surface);
        }
    }
}

/// Preset, split refusal and generic failure are mutually exclusive display paths.
fn report_structural_failure(
    state: &mut crate::state::RequestContext,
    view: Option<&crate::view::state::ViewState>,
    continuation: Option<&IntentViewContinuation>,
    origin: &crate::intent::IntentOrigin,
    error: &tasty_ipc::protocol::JsonRpcError,
    replay: bool,
) {
    let view =
        view.filter(|view| !replay && continuation.is_none_or(|c| view.matches_identity(&c.view)));
    let shown = view.is_some_and(|view| {
        continuation.is_some_and(|c| show_failed_preset(&mut state.toasts, view, c, origin, false))
            || show_refused_split(&mut state.toasts, error, origin, false)
    });
    crate::intent::report_apply_error(
        (view.is_some() && !shown).then_some(state),
        origin,
        crate::intent::FailureContext::Layout,
        &anyhow::anyhow!(error.message.clone()),
    );
}

fn show_failed_preset(
    toasts: &mut crate::adapters::ui::notices::toast::ToastManager,
    view: &crate::view::state::ViewState,
    continuation: &IntentViewContinuation,
    origin: &crate::intent::IntentOrigin,
    replay: bool,
) -> bool {
    if continuation.preset_apply
        && origin.is_user()
        && !replay
        && view.matches_identity(&continuation.view)
    {
        toasts.push(
            crate::i18n::t("preset.toast.apply_failed"),
            tasty_model::toast_kind::ToastKind::Error,
            tasty_model::toast_kind::ToastScope::Window,
        );
        true
    } else {
        false
    }
}

/// 메뉴·단축키로 한 split 이 탐색기 칸 하한 때문에 거절되면 그 창에 info 토스트를 띄운다. 레이아웃은
/// 바뀌지 않았다. 에이전트 split 은 IPC 오류만 받는다.
fn show_refused_split(
    toasts: &mut crate::adapters::ui::notices::toast::ToastManager,
    error: &tasty_ipc::protocol::JsonRpcError,
    origin: &crate::intent::IntentOrigin,
    replay: bool,
) -> bool {
    let refused = error
        .data
        .as_ref()
        .and_then(|data| data.get("reason"))
        .and_then(|reason| reason.as_str())
        == Some(super::split_floor::REFUSAL_REASON);
    if refused && origin.is_user() && !replay {
        toasts.push(
            crate::i18n::t("toast.split_refused"),
            tasty_model::toast_kind::ToastKind::Info,
            tasty_model::toast_kind::ToastScope::Window,
        );
        true
    } else {
        false
    }
}

/// 끝난 category 초기화와 그 뒤에 적용할 설정.
#[cfg(feature = "gui")]
pub(crate) struct SettingsCompletion {
    pub(crate) generation: u64,
    pub(crate) settings: Option<Box<crate::settings::Settings>>,
    /// 접수 때 사용자가 바꾼 플러그인 키. 기동 맞춤이 `settings` 에 잇지 않는다.
    pub(crate) user_plugin_keys: crate::app::plugins::plugin_settings_conform::EditedPluginKeys,
    pub(crate) origin: crate::intent::IntentOrigin,
    pub(crate) done: Option<crate::app::settings::settings_change::SettingsDone>,
    pub(crate) response: JsonRpcResponse,
}

#[cfg(feature = "gui")]
impl SettingsCompletion {
    /// 성공이면 적용할 설정과 결과를 기다리는 요청을 돌려준다. 초기화가 실패했으면 설정을 적용하지 않고
    /// 기다리는 요청에 거절을 넣은 뒤, 공통 오류 보고에 쓸 출처와 사유를 돌려준다.
    pub(crate) fn into_settings(
        self,
    ) -> Result<
        (
            crate::settings::Settings,
            crate::intent::IntentOrigin,
            Option<crate::app::settings::settings_change::SettingsDone>,
        ),
        (crate::intent::IntentOrigin, String),
    > {
        if let Some(error) = self.response.error {
            if let Some(done) = self.done {
                done.finish(
                    crate::app::settings::settings_change::SettingsOutcome::Rejected(format!(
                        "category reset failed: {}",
                        error.message
                    )),
                );
            }
            return Err((self.origin, error.message));
        }
        let settings = *self.settings.expect("successful settings continuation");
        Ok((settings, self.origin, self.done))
    }
}

#[cfg(test)]
mod preset_failure_tests {
    use super::*;
    use crate::intent::{AgentSource, IntentOrigin, UserSource};

    fn continuation(view: &crate::view::state::ViewState) -> IntentViewContinuation {
        IntentViewContinuation {
            local_draft: None,
            remote_request: None,
            view: view.identity(),
            selection: std::sync::Weak::new(),
            activate_surface: None,
            close_empty_engine: false,
            preset_apply: true,
            after_create: None,
            created_structure: None,
            tutorial_preparation: None,
            tutorial_surface: None,
        }
    }
    fn user() -> IntentOrigin {
        IntentOrigin::User {
            source: UserSource::Shortcut("preset-test"),
        }
    }
    #[test]
    fn failed_user_preset_displays_the_original_view_error() {
        // 다른 시험의 전역 번역 초기화와 경쟁하지 않도록 문구를 만들기 전에 초기화한다.
        crate::i18n::init("en");
        let view = crate::view::state::ViewState::default();
        let mut toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        show_failed_preset(&mut toasts, &view, &continuation(&view), &user(), false);
        assert_eq!(
            toasts.messages(),
            vec![crate::i18n::t("preset.toast.apply_failed")]
        );
    }
    #[test]
    fn stale_agent_replayed_and_other_intent_failures_do_not_show_preset_toasts() {
        let original = crate::view::state::ViewState::default();
        let replacement = crate::view::state::ViewState::default();
        let mut continuation = continuation(&original);
        let mut toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        show_failed_preset(&mut toasts, &replacement, &continuation, &user(), false);
        show_failed_preset(
            &mut toasts,
            &original,
            &continuation,
            &IntentOrigin::Agent {
                source: AgentSource::Ipc,
            },
            false,
        );
        show_failed_preset(&mut toasts, &original, &continuation, &user(), true);
        continuation.preset_apply = false;
        show_failed_preset(&mut toasts, &original, &continuation, &user(), false);
        assert_eq!(toasts.len(), 0);
    }
    #[test]
    fn structural_failure_displays_one_message_and_respects_view_lifetime() {
        let (mut state, _) = crate::state::tests::test_state();
        let view = crate::view::state::ViewState::default();
        let old = crate::view::state::ViewState::default();
        let preset = continuation(&view);
        report_structural_failure(
            &mut state,
            Some(&view),
            Some(&preset),
            &user(),
            &refusal(),
            false,
        );
        assert_eq!(
            state.toasts.messages(),
            vec![crate::i18n::t("preset.toast.apply_failed")],
            "preset takes precedence without an extra split or generic toast"
        );
        state.toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        let mut ordinary = continuation(&view);
        ordinary.preset_apply = false;
        report_structural_failure(
            &mut state,
            Some(&view),
            Some(&ordinary),
            &user(),
            &refusal(),
            false,
        );
        assert_eq!(
            state.toasts.messages(),
            vec![crate::i18n::t("toast.split_refused")]
        );
        state.toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        let error = tasty_ipc::protocol::JsonRpcResponse::invalid_params(
            serde_json::Value::Null,
            "internal.method /private/path",
        )
        .error
        .unwrap();
        for (shown, replay, origin) in [
            (None, false, user()),
            (Some(&old), false, user()),
            (Some(&view), true, user()),
            (Some(&view), false, crate::intent::IntentOrigin::System),
            (
                Some(&view),
                false,
                crate::intent::IntentOrigin::Agent {
                    source: crate::intent::AgentSource::Ipc,
                },
            ),
        ] {
            report_structural_failure(&mut state, shown, Some(&ordinary), &origin, &error, replay);
        }
        assert_eq!(state.toasts.len(), 0);
        report_structural_failure(
            &mut state,
            Some(&view),
            Some(&ordinary),
            &user(),
            &error,
            false,
        );
        assert_eq!(
            state.toasts.messages(),
            vec![crate::intent::FailureContext::Layout.message()]
        );
    }
    fn refusal() -> tasty_ipc::protocol::JsonRpcError {
        super::super::split_floor::refusal_for_tests()
            .error
            .expect("refusal error")
    }
    #[test]
    fn a_refused_user_split_shows_an_info_toast() {
        crate::i18n::init("en");
        let mut toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        show_refused_split(&mut toasts, &refusal(), &user(), false);
        assert_eq!(
            toasts.messages(),
            vec![crate::i18n::t("toast.split_refused")]
        );
    }
    #[test]
    fn agent_replayed_and_other_failures_show_no_split_toast() {
        let mut toasts = crate::adapters::ui::notices::toast::ToastManager::new();
        let agent = IntentOrigin::Agent {
            source: AgentSource::Ipc,
        };
        show_refused_split(&mut toasts, &refusal(), &agent, false);
        show_refused_split(&mut toasts, &refusal(), &user(), true);
        let other = tasty_ipc::protocol::JsonRpcError {
            data: None,
            ..refusal()
        };
        show_refused_split(&mut toasts, &other, &user(), false);
        assert_eq!(toasts.len(), 0);
    }
}
