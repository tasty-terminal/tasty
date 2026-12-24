//! 가져온 설정을 모든 창에 적용한다.

use tasty_settings::Settings;
use tasty_settings::merge::merge_settings_edit;

use super::Adopted;
use crate::app::App;
use crate::app::settings::settings_change::{self, SettingsOutcome, SettingsPoll, SettingsWait};
use crate::intent::IntentOrigin;

/// 카테고리 초기화의 결과를 기다리는 가져오기.
pub(super) struct Resetting {
    wait: SettingsWait,
    adopted: Adopted,
}

impl App {
    /// 지금 적용 중인 설정. 창도 parked 상태도 없으면 마지막으로 저장을 넣은 설정이다.
    pub(crate) fn current_settings(&self) -> Option<Settings> {
        self.engines()
            .windowed_and_parked()
            .next()
            .map(|engine| engine.runtime.settings.clone())
            .or_else(|| self.services.latest_settings().cloned())
    }

    /// 끝난 가져오기를 적용하고 원 요청에 답한다. 플러그인 파일 작업의 결과를 거둔 뒤에 부른다.
    pub(crate) fn settle_settings_import(&mut self) {
        self.settle_category_reset();
        let Some(adopted) = self.take_finished_import(App::current_settings) else {
            return;
        };
        // 구조 변경을 기다리는 설정 사본은 접수 때의 값 전체를 담고 있다. 사용자가 바꾼 값만 새 값 위에 남긴다.
        let next = &adopted.settings;
        self.journal.patch_pending_settings(|pending, _| {
            *pending = merge_settings_edit(&adopted.base, pending, next).settings;
        });
        // 새 가져오기가 끝났으므로 앞선 가져오기의 결과를 모르는 상태도 끝났다.
        self.state.share_notices.sure();
        let reset = self.apply_written_settings(adopted.settings.clone(), &IntentOrigin::System);
        let shortcuts = self.snapshot_plugin_shortcuts();
        for view in self.view.views.values_mut() {
            if let Some(window) = view
                .as_any_mut()
                .downcast_mut::<crate::view::SettingsView>()
            {
                window.rebase(&adopted.settings);
                window.set_plugin_shortcuts(shortcuts.clone());
            }
        }
        match reset {
            Some(wait) => {
                self.settings_import.resetting = Some(Resetting { wait, adopted });
                self.settle_category_reset();
            }
            None => adopted.finish(),
        }
        self.settle_settings_saves();
    }

    /// 카테고리 초기화의 결과가 나왔으면 가져오기의 원 요청에 답한다.
    fn settle_category_reset(&mut self) {
        let Some(resetting) = &mut self.settings_import.resetting else {
            return;
        };
        match resetting.wait.poll() {
            SettingsPoll::Pending => {}
            SettingsPoll::Ready(SettingsOutcome::Applied { .. }) => {
                self.finish_category_reset(None)
            }
            SettingsPoll::Ready(SettingsOutcome::Superseded) => self.finish_category_reset(Some((
                "superseded",
                "a newer settings change replaced it".to_owned(),
            ))),
            SettingsPoll::Ready(SettingsOutcome::Rejected(message)) => {
                self.finish_category_reset(Some(("rejected", message)));
            }
            SettingsPoll::Dropped => self.finish_category_reset(Some((
                "rejected",
                "the reset ended without a result".to_owned(),
            ))),
        }
    }

    /// 종료 기한까지 초기화가 끝나지 않은 가져오기에 답한다.
    pub(crate) fn expire_category_reset(&mut self) {
        let message = "the app closed before the workspace categories were reset".to_owned();
        self.finish_category_reset(Some(("unfinished", message)));
    }

    pub(crate) fn category_reset_pending(&self) -> bool {
        self.settings_import.resetting.is_some()
    }

    fn finish_category_reset(&mut self, not_applied: Option<(&str, String)>) {
        let Some(Resetting { mut adopted, .. }) = self.settings_import.resetting.take() else {
            return;
        };
        if let Some((reason, message)) = not_applied {
            tracing::warn!(
                reason,
                message,
                "an import could not turn workspace categories off"
            );
            adopted.report["not_applied"] = serde_json::json!([{
                "path": "general.workspace_categories_enabled",
                "reason": reason,
                "message": message,
            }]);
            // 파일에는 끈 값이 있고 앱은 켠 채로 돈다. 더 새 변경은 스스로 저장하므로 그 밖의 때에만 맞춘다.
            if reason != "superseded"
                && let Some(current) = self.current_settings()
            {
                self.services.submit_settings_save(current, None, None);
                self.settle_settings_saves();
            }
        }
        adopted.finish();
    }

    /// 이미 파일에 쓴 설정을 적용한다. 카테고리를 끄는 값은 구조를 초기화한 뒤에만 적용할 수 있다. 나머지 값을 먼저 적용하고 그 값만 일반 설정
    /// 변경과 같은 길로 보낸다. 더 새 변경에 밀려도 가져온 다른 값은 남는다. 그 값의 결과를 기다려야 하면 돌려준다.
    pub(crate) fn apply_written_settings(
        &mut self,
        settings: Settings,
        origin: &IntentOrigin,
    ) -> Option<SettingsWait> {
        let categories_on = self
            .current_settings()
            .is_some_and(|current| current.general.workspace_categories_enabled);
        if !categories_on || settings.general.workspace_categories_enabled {
            self.apply_settings_in_memory(&settings, origin);
            return None;
        }
        let mut first = settings.clone();
        first.general.workspace_categories_enabled = true;
        self.apply_settings_in_memory(&first, origin);
        let (done, wait) = settings_change::pair(self.services.reply_wake());
        self.cascade_settings_updated(settings, &IntentOrigin::System, Some(done));
        Some(wait)
    }
}
