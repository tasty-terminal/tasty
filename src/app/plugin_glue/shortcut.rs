//! 플러그인 명령 단축키의 설정·조회·키 입력 처리.

use crate::app::App;
use crate::app::window_access::engines_mut;
use crate::plugin::registry_state::shortcut_override_display;
use crate::{plugin, settings_ui, shortcuts};

pub(crate) type Draft =
    std::collections::BTreeMap<(String, String), Option<plugin::registry_state::ShortcutOverride>>;

fn emit_shortcut_changed_events(
    mgr: &mut plugin::PluginManager,
    emit_queue: Vec<(String, String, Option<String>, Option<String>)>,
) {
    for (plugin_id, command_id, shortcut, prev_shortcut) in emit_queue {
        use tasty_plugin_protocol::EventScope;
        use tasty_plugin_protocol::events::payloads::CommandShortcutChanged;
        let payload = CommandShortcutChanged {
            plugin_id,
            command_id,
            shortcut,
            prev_shortcut,
        };
        mgr.emit_host_event("command.shortcut_changed", &payload, EventScope::System);
    }
}

impl App {
    pub(crate) fn apply_plugin_shortcut_draft(
        &mut self,
        draft: std::collections::BTreeMap<
            (String, String),
            Option<plugin::registry_state::ShortcutOverride>,
        >,
    ) {
        self.queue_plugin_shortcut_draft(draft, false);
    }

    pub(crate) fn queue_plugin_shortcut_draft(&mut self, draft: Draft, retry: bool) {
        if draft.is_empty() {
            return;
        }
        let draft = match self.plugin_files.coalesce_shortcuts(draft) {
            Ok(()) => return,
            Err(draft) => draft,
        };
        let (pending, held) = match self.plugin_files.reserve_shortcuts(draft) {
            Ok(reserved) => reserved,
            Err(error) => {
                tracing::warn!(error=%error.message,"plugin shortcuts not accepted");
                self.toast_settings_result(error.message, crate::adapters::ui::ToastKind::Error);
                return;
            }
        };
        let values = pending.clone();
        let start =
            move |app: &mut App| {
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
                let context_bytes = draft_bytes(&draft)
                    .saturating_add(crate::app::file_writer::command::value_bytes(&events));
                app.start_plugin_config_retained(change, context_bytes, move |app, result| {
                    match result {
                        Ok(_) => {
                            app.plugin_files.settle_shortcuts(draft, true);
                            if let Some(mgr) = app.plugin_manager.as_mut() {
                                emit_shortcut_changed_events(mgr, events);
                            }
                        }
                        Err(error) => {
                            app.plugin_files.settle_shortcuts(draft, false);
                            tracing::warn!(error=%error.message,"plugin shortcuts were not saved");
                            app.toast_settings_result(
                                error.message,
                                crate::adapters::ui::ToastKind::Error,
                            );
                        }
                    }
                });
            };
        let admitted = self
            .plugin_files
            .enqueue_shortcuts(held.clone(), start, retry);
        match admitted {
            Ok(()) => {
                self.plugin_files.mark_shortcut_slot(pending, held);
                (self.services.reply_wake())();
            }
            Err(error) => {
                self.plugin_files
                    .keep_unqueued_shortcuts(std::mem::take(&mut *pending.borrow_mut()), held);
                tracing::warn!(error=%error.message,"plugin shortcuts not accepted");
                self.toast_settings_result(error.message, crate::adapters::ui::ToastKind::Error);
            }
        }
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

    /// 가져오기·내보내기는 등록 여부와 무관하게 저장된 override 전체를 사용한다.
    pub(crate) fn plugin_bundle_context(&self) -> settings_ui::PluginBundleContext {
        let Some(mgr) = self.plugin_manager.as_ref() else {
            return settings_ui::PluginBundleContext::default();
        };
        settings_ui::PluginBundleContext {
            overrides: mgr.config.shortcut_overrides().clone(),
            installed_plugin_ids: mgr
                .packages()
                .iter()
                .map(|p| p.manifest.id.clone())
                .collect(),
            plugin_names: mgr
                .packages()
                .iter()
                .map(|p| (p.manifest.id.clone(), p.manifest.name.clone()))
                .collect(),
        }
    }

    /// 사건 시점에 등록된 명령을 소유 노드에 결속한다. 창 처리기는 이 키에 맞은 명령만 실행할 수 있다.
    pub(crate) fn window_plugin_bindings(
        &mut self,
        id: winit::window::WindowId,
        event: &winit::event::KeyEvent,
    ) -> WindowPluginBindings {
        if event.state != winit::event::ElementState::Pressed {
            return WindowPluginBindings::default();
        }
        let Some((main, engine)) = engines_mut!(self).window_pair(id) else {
            return WindowPluginBindings::default();
        };
        let mods = main.base.state.modifiers;
        let key = shortcuts::shortcut_lookup_key(&event.logical_key, &event.physical_key, mods);
        WindowPluginBindings::capture(
            &main.state,
            &engine,
            self.plugin_manager.as_ref(),
            |sid| main.webviews.contains_key(&sid),
            &key,
            mods,
            main.key_plugin_step,
        )
    }
}

mod window_bindings;
pub(crate) use window_bindings::{WindowPluginBindings, run_forwarded_plugin_binding};

pub(crate) fn draft_bytes(draft: &Draft) -> usize {
    crate::app::file_writer::command::value_bytes(&draft.iter().collect::<Vec<_>>())
}

#[cfg(test)]
#[path = "shortcut_state_tests.rs"]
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
        assert_eq!(focused_plugin_surface(&state, &engine.as_ref()), expected);
        let read = engine.read();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        assert_eq!(focused_plugin_surface(&state, &engine.as_ref()), None);
        assert_eq!(plugin_surface(&engine.as_ref(), anchor), expected);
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
