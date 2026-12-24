//! 플러그인 명령 단축키의 설정·조회·키 입력 처리.

use crate::app::App;
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::plugin::registry_state::shortcut_override_display;
use crate::{plugin, settings_ui};
use tasty_utils::save_error::SaveError;

pub(crate) type Draft =
    std::collections::BTreeMap<(String, String), Option<plugin::registry_state::ShortcutOverride>>;

/// 접수한 단축키 저장의 결과. `None`이면 아직 끝나지 않았다. 실패는 그 문구다.
#[derive(Clone, Default)]
pub(crate) struct ShortcutSave(std::rc::Rc<std::cell::RefCell<Option<Result<(), SaveError>>>>);

impl ShortcutSave {
    pub(crate) fn finished(saved: Result<(), SaveError>) -> Self {
        let out = Self::default();
        out.finish(saved);
        out
    }

    pub(crate) fn finish(&self, saved: Result<(), SaveError>) {
        *self.0.borrow_mut() = Some(saved);
    }

    pub(crate) fn poll(&self) -> Option<Result<(), SaveError>> {
        self.0.borrow().clone()
    }
}

/// 단축키 저장의 실패를 누가 알리는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureNotice {
    Toast,
    /// 결과를 기다리는 쪽이 알린다.
    Caller,
}

impl App {
    pub(crate) fn apply_plugin_shortcut_draft(
        &mut self,
        draft: std::collections::BTreeMap<
            (String, String),
            Option<plugin::registry_state::ShortcutOverride>,
        >,
    ) -> ShortcutSave {
        self.queue_plugin_shortcut_draft(draft, false, FailureNotice::Toast)
    }

    pub(crate) fn queue_plugin_shortcut_draft(
        &mut self,
        draft: Draft,
        retry: bool,
        notice: FailureNotice,
    ) -> ShortcutSave {
        if draft.is_empty() {
            return ShortcutSave::finished(Ok(()));
        }
        let draft = match self.plugin_files.coalesce_shortcuts(draft) {
            Ok(slot) => return self.plugin_files.await_shortcuts(slot, notice),
            Err(draft) => draft,
        };
        let (pending, held) = match self.plugin_files.reserve_shortcuts(draft.clone()) {
            Ok(reserved) => reserved,
            Err(error) => {
                self.plugin_files.settle_shortcuts(draft, false);
                return self.refuse_plugin_shortcuts(error.save_error(), notice);
            }
        };
        let values = pending.clone();
        let start = move |app: &mut App| {
            if app
                .plugin_files
                .shortcuts
                .as_ref()
                .is_some_and(|pending| std::rc::Rc::ptr_eq(pending, &values))
            {
                app.plugin_files.clear_shortcut_slot();
            }
            let draft = std::mem::take(&mut *values.borrow_mut());
            let mut events = Vec::new();
            if let Some(mgr) = app.plugin_manager.as_ref() {
                for ((id, command), value) in &draft {
                    let before =
                        shortcut_override_display(mgr.config.shortcut_override(id, command));
                    let after = shortcut_override_display(value.as_ref());
                    if before != after {
                        events.push((id.clone(), command.clone(), after, before));
                    }
                }
            }
            let change = tasty_host_plugin::manager::file_config::ConfigChange::Shortcuts(
                draft
                    .iter()
                    .map(|((id, cmd), value)| (id.clone(), cmd.clone(), value.clone()))
                    .collect(),
            );
            let context_bytes = draft_bytes(&draft).saturating_add(
                crate::app::files::file_writer::command::value_bytes(&events),
            );
            app.start_plugin_config_retained(change, context_bytes, move |app, result| {
                let saved = result.as_ref().map(|_| ()).map_err(Failure::save_error);
                let toast = app.plugin_files.finish_shortcuts(&values, &saved);
                match result {
                    Ok(_) => {
                        app.plugin_files.settle_shortcuts(draft, true);
                        if let Some(mgr) = app.plugin_manager.as_mut() {
                            crate::app::settings::settings_import::emit_shortcut_changes(
                                mgr, events,
                            );
                        }
                    }
                    Err(error) => {
                        app.plugin_files.settle_shortcuts(draft, false);
                        tracing::warn!(error=%error.message,"plugin shortcuts were not saved");
                        if toast {
                            app.toast_settings_not_saved(&error.message);
                        }
                    }
                }
            });
        };
        let admitted = self
            .plugin_files
            .enqueue_shortcuts(held.clone(), start, retry);
        match admitted {
            Ok(()) => {
                let saved = self.plugin_files.await_shortcuts(pending.clone(), notice);
                self.plugin_files.mark_shortcut_slot(pending, held);
                (self.services.reply_wake())();
                saved
            }
            Err(error) => {
                self.plugin_files
                    .keep_unqueued_shortcuts(std::mem::take(&mut *pending.borrow_mut()), held);
                self.refuse_plugin_shortcuts(error.save_error(), notice)
            }
        }
    }

    fn refuse_plugin_shortcuts(&mut self, error: SaveError, notice: FailureNotice) -> ShortcutSave {
        tracing::warn!(%error, "plugin shortcuts not accepted");
        if notice == FailureNotice::Toast {
            self.toast_settings_not_saved(&error.to_string());
        }
        ShortcutSave::finished(Err(error))
    }

    /// 저장하지 못한 단축키를 이번 실행에 적용한다. 다른 플러그인 파일 작업이 관리자의 설정을 파일의 값으로 바꾼 뒤에도 다시
    /// 적용한다. 설정 창이 결과를 기다리는 동안에는 편집으로 돌려줄 수 있으므로 적용하지 않는다.
    pub(crate) fn apply_unsaved_plugin_shortcuts(&mut self) {
        if self.plugin_files.failed_shortcuts.is_empty() || !self.state.window_saves.is_empty() {
            return;
        }
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        let mut events = Vec::new();
        for (key, value) in &self.plugin_files.failed_shortcuts {
            let (id, command) = key;
            let before = mgr.config.shortcut_override(id, command).cloned();
            let applied = &mut self.plugin_files.applied_shortcuts;
            let known = applied.insert(key.clone(), value.clone()).as_ref() == Some(value);
            if before == *value {
                continue;
            }
            mgr.config.put_shortcut_override(id, command, value.clone());
            if !known {
                events.push((
                    id.clone(),
                    command.clone(),
                    shortcut_override_display(value.as_ref()),
                    shortcut_override_display(before.as_ref()),
                ));
            }
        }
        crate::app::settings::settings_import::emit_shortcut_changes(mgr, events);
    }

    pub(crate) fn snapshot_plugin_shortcuts(&self) -> settings_ui::PluginShortcutSnapshot {
        let Some(mgr) = self.plugin_manager.as_ref() else {
            return settings_ui::PluginShortcutSnapshot::default();
        };
        let name_for: std::collections::HashMap<&str, &str> = mgr
            .packages()
            .iter()
            .map(|p| (p.manifest.id.as_str(), p.manifest.name.as_str()))
            .collect();

        let rows: Vec<settings_ui::PluginShortcutRow> = mgr
            .command_registry
            .iter_all()
            .map(|e| settings_ui::PluginShortcutRow {
                plugin_id: e.plugin_id.clone(),
                plugin_name: name_for
                    .get(e.plugin_id.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| e.plugin_id.clone()),
                command_id: e.command_id.clone(),
                title_i18n_key: e.title_i18n_key.clone(),
                binding_mode: e.binding_mode.clone(),
                manifest_default: e.manifest_default.clone(),
                current_override: mgr
                    .config
                    .shortcut_override(&e.plugin_id, &e.command_id)
                    .cloned(),
            })
            .collect();
        settings_ui::PluginShortcutSnapshot { rows }
    }
}

mod window_bindings;
pub(crate) use window_bindings::{WindowPluginBindings, run_forwarded_plugin_binding};

pub(crate) fn draft_bytes(draft: &Draft) -> usize {
    crate::app::files::file_writer::command::value_bytes(&draft.iter().collect::<Vec<_>>())
}

#[cfg(test)]
#[path = "tests/shortcut_state_tests.rs"]
mod state_tests;

#[cfg(test)]
mod action_tests {
    use super::window_bindings::run_shortcut_action;
    use crate::plugin::manifest::ToolAction;

    const SURFACE_POPUP: &str = "com.example.viewer/confirm";

    fn open() -> ToolAction {
        ToolAction::OpenPopup {
            popup_id: SURFACE_POPUP.into(),
        }
    }

    fn matched() -> (String, String, Option<u32>) {
        ("com.example.viewer".into(), "confirm".into(), None)
    }

    /// 초안 선택 중 global 로 매칭된 명령 단축키는 초안에 걸어 두고 키를 소비한다.
    #[test]
    fn a_global_shortcut_on_a_pending_draft_is_held_and_consumes_the_key() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        let pending = state.attach_pending.entries[0].id;
        let target = state.command_target(&read);
        assert!(run_shortcut_action(
            &mut state,
            &read,
            None,
            matched(),
            open(),
            &target
        ));
        assert_eq!(state.attach_pending.deferred.waiting_for(pending), 1);
        assert!(state.pending_popup_opens.is_empty());
    }

    /// 호출자가 넘긴 입력 시점 대상으로 실행한다. 지금 초안이 선택돼 있어도 넘겨받은 surface 가 대상이다.
    #[test]
    fn a_shortcut_runs_on_the_target_its_caller_bound() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let anchor = state.focused_surface_id(&read).expect("focused surface");
        let target = state.command_target(&read);
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        let pending = state.attach_pending.entries[0].id;
        assert!(run_shortcut_action(
            &mut state,
            &read,
            None,
            matched(),
            open(),
            &target
        ));
        assert_eq!(state.attach_pending.deferred.waiting_for(pending), 0);
        assert_eq!(state.pending_popup_opens.len(), 1);
        assert_eq!(state.pending_popup_opens[0].target_surface, Some(anchor));
    }

    /// 초안이 선택돼 있으면 포커스 plugin surface 가 없다. 초안 뒤에 남은 기존 plugin surface 의 surface 범위
    /// 명령을 고르지 않는다. native WebView 가 넘긴 키는 받은 surface 로 고른다.
    #[test]
    fn a_draft_hides_the_previous_plugin_surface_from_shortcut_scope() {
        use crate::plugin_bridge::key_dispatch::{focused_plugin_surface, plugin_surface};
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let anchor = state
            .focused_surface_id(&session.read())
            .expect("focused surface");
        let plugin = "com.example.viewer";
        session.install_surface_object(
            anchor,
            Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
                anchor,
                "terminal",
                plugin.into(),
                "remote".into(),
            )),
        );
        let engine = session.borrow_mut();
        let expected = Some((plugin.to_string(), anchor));
        assert_eq!(focused_plugin_surface(&state, &engine.read()), expected);
        let read = engine.read();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        assert_eq!(focused_plugin_surface(&state, &engine.read()), None);
        assert_eq!(plugin_surface(&engine.read(), anchor), expected);
    }

    /// 대상 surface 도 초안도 없으면 surface 팝업 명령은 실행하지 않고 키를 다음 처리자에 넘긴다.
    #[test]
    fn a_blocked_shortcut_runs_nothing_and_passes_the_key_on() {
        let (mut state, mut session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![]));
        state
            .tool_registry
            .set_surface_popups([SURFACE_POPUP.to_string()].into_iter().collect());
        let engine = session.borrow_mut();
        let read = engine.read();
        assert_eq!(state.command_surface_target(&read), None);
        let target = state.command_target(&read);
        assert!(!run_shortcut_action(
            &mut state,
            &read,
            None,
            matched(),
            open(),
            &target
        ));
        assert!(state.pending_popup_opens.is_empty());
    }
}
