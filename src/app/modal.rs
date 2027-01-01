//! 모달은 일반 view 맵에 두고 ViewRegistry의 활성 모달로 구별하며 한 번에 하나만 활성화한다.
//! 종료 확인은 다른 모달과 달리 열기 실패 때도 종료를 계속한다.
//! 공통 첫 프레임 처리는 present_first_frame에 두고 각 창의 실패 정책은 호출부에 남긴다.

pub(crate) mod accounts;
pub(crate) mod network;
pub(crate) mod plugins;
pub(crate) mod preset;
pub(crate) mod quit;
pub(crate) mod settings;
pub(crate) mod setup_wizard;
pub(crate) mod shake;

use winit::window::WindowId;

use crate::app::App;
use crate::view;
use crate::view::ModalKind;
use crate::view::ui::View as _;

/// 모달을 꺼내기 전에 저장을 거절하면 창과 초안이 살아 있어야 한다.
pub(crate) fn allow_modal_close(
    check: Option<&crate::settings_ui::plugin_rules::SaveCheck>,
    refuse_save: impl FnOnce(crate::settings_ui::plugin_rules::Blocked),
) -> bool {
    if let Some(blocked) = check.and_then(|c| c.blocked.as_ref()) {
        refuse_save(blocked.clone());
        return false;
    }
    true
}

impl App {
    pub(crate) fn open_modal(
        &mut self,
        modal: Box<dyn crate::view::ui::View>,
        window_id: WindowId,
        kind: ModalKind,
    ) {
        // 모달 중 뗌은 단계 0·1 에서 막히므로 모달 전 눌림은 지금 푼다.
        for main in self.main_windows_iter_mut() {
            main.release_held_keys_on_modal_entry();
        }
        // 포인터의 뗌과 이동도 막힌다.
        for (id, view) in &mut self.view.views {
            if let Some(main) = view.as_main_mut()
                && let Some(engine) = self.engines.window_read(*id)
            {
                main.end_pointer_on_modal_entry(&engine);
            }
        }
        self.view.views.insert(window_id, modal);
        self.view.set_active_modal(window_id, kind);
    }

    pub(crate) fn close_active_modal(&mut self) {
        // 설정 창의 저장과 마법사의 완료는 꺼내기 전에 저장 후보를 판정한다. 관계 규칙이 어긋나면 창을 그대로
        // 두고 아무것도 적용하지 않는다.
        let check = self.settings_save_check();
        if !allow_modal_close(check.as_ref(), |blocked| {
            if let Some(modal) = self
                .view
                .active_modal_id()
                .and_then(|id| self.view.views.get_mut(&id))
            {
                if let Some(settings) = modal.as_any_mut().downcast_mut::<view::SettingsView>() {
                    settings.refuse_save(blocked);
                } else if let Some(wizard) =
                    modal.as_any_mut().downcast_mut::<view::SetupWizardView>()
                {
                    wizard.refuse_save(&crate::settings_ui::plugin_rules::save_blocked_message(
                        blocked.items.len(),
                    ));
                }
            }
        }) {
            return;
        }
        let Some(active) = self.view.take_active_modal() else {
            return;
        };
        let Some(mut modal) = self.view.views.remove(&active.id) else {
            return;
        };
        let origin = crate::intent::IntentOrigin::User {
            source: crate::core::origin::UserSource::Menu(
                crate::app::settings::font_rejection::SETTINGS_SAVE_MENU,
            ),
        };
        // 판정에 쓴 병합 결과를 그대로 저장한다.
        let checked = check.map(|check| {
            if !check.conflicts.is_empty() {
                tracing::warn!(
                    fields = ?check.conflicts,
                    "settings changed elsewhere while the window was open"
                );
            }
            check.settings
        });
        if let Some(wizard) = modal.as_any_mut().downcast_mut::<view::SetupWizardView>() {
            if let Some(settings) = checked {
                let done = crate::app::settings::settings_change::SettingsDone::for_setup(
                    wizard.take_installs(),
                );
                self.cascade_settings_updated(settings, &origin, done);
            } else {
                wizard.cancel();
            }
        } else if let Some(settings_modal) = modal.as_any_mut().downcast_mut::<view::SettingsView>()
        {
            self.state.share_notices.window_closed();
            self.state.hub_account.window_closed();
            let plugin_draft = settings_modal.take_plugin_shortcut_draft();
            // Only footer Save returns execution edits; Cancel leaves application services unchanged.
            let execution_edits = settings_modal.take_execution_edits();
            if execution_edits.is_some() {
                let settings = checked.unwrap_or_else(|| settings_modal.settings.clone());
                self.cascade_settings_updated(settings, &origin, None);
            }

            for main in self.main_windows_iter_mut() {
                main.state.settings_open_requested = false;
            }
            self.apply_plugin_shortcut_draft(plugin_draft);
            let owner = self.settings_edit_owner.take();
            if let (Some(owner), Some(edits)) = (owner, execution_edits) {
                self.apply_settings_edits(owner, edits);
            }
        } else if let Some(accounts) = modal
            .as_any_mut()
            .downcast_mut::<view::accounts::AccountsView>()
        {
            self.finish_accounts_view(accounts);
        } else if modal.as_any().is::<view::PluginsView>() {
            for main in self.main_windows_iter_mut() {
                main.state.plugins_open = false;
                main.mark_dirty();
            }
        }
    }

    /// 설정 창의 저장과 마법사의 완료 모두 열 때 값·편집본·지금 엔진 값을 병합한 뒤 관계 규칙을 판정한다.
    fn settings_save_check(&self) -> Option<crate::settings_ui::plugin_rules::SaveCheck> {
        let modal = self.view.views.get(&self.view.active_modal_id()?)?.as_any();
        let (opened, edited, pages) =
            if let Some(wizard) = modal.downcast_ref::<view::SetupWizardView>() {
                (
                    wizard.opened_settings(),
                    wizard.finishing()?,
                    wizard.pages(),
                )
            } else {
                let settings = modal
                    .downcast_ref::<view::SettingsView>()
                    .filter(|v| v.closing_with_save())?;
                (
                    settings.opened_settings(),
                    &settings.settings,
                    settings.plugin_settings_pages(),
                )
            };
        let current = self
            .engines()
            .windowed_and_parked()
            .next()
            .map(|engine| &engine.runtime.settings);
        Some(crate::settings_ui::plugin_rules::check_save(
            opened, edited, current, pages,
        ))
    }
}
