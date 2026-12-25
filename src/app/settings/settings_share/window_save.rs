//! 설정 창을 닫지 않는 저장. 편집을 먼저 파일에 쓰고, 쓴 뒤에 적용한다.
//!
//! 저장하지 못한 편집은 적용하지 않은 채 창에 남으므로 사용자가 버릴 수 있다. 설정이 저장된 뒤에 단축키와 레지스트리
//! 파일을 저장하고, 일부만 저장되면 나머지만 편집으로 남는다. 창이 닫히면 돌려줄 곳이 없으므로 창 아래의 저장을 누르고
//! 닫은 것과 같게, 저장하지 못한 편집도 이번 실행에 적용하고 메인 창에 알린다.

use tasty_settings::Settings;
use tasty_settings::merge::merge_settings_edit;
use tasty_utils::save_error::SaveError;
use winit::window::WindowId;

use crate::adapters::ui::ToastKind;
use crate::app::App;
use crate::app::plugins::plugin_glue::shortcut::{FailureNotice, ShortcutSave};
use crate::app::settings::settings_change::{self, SettingsOutcome, SettingsPoll, SettingsWait};
use crate::app::settings::settings_edit::{
    RegistrySaved, RegistrySaves, SettingsEditOwner, SettingsEdits,
};
use crate::core::origin::UserSource;
use crate::intent::IntentOrigin;
use crate::settings_ui::{PluginShortcutDraft, SaveFailure, SavedParts};

/// 끝나지 않은 저장.
pub(crate) struct WindowSave {
    window: WindowId,
    /// 저장할 설정과 그것을 만들 때 적용 중이던 설정.
    settings: Settings,
    base: Settings,
    shortcuts: PluginShortcutDraft,
    edits: SettingsEdits,
    owner: SettingsEditOwner,
    stage: Stage,
}

enum Stage {
    /// 끝나지 않은 가져오기나 구조 변경 뒤의 설정에 편집을 얹으려고 기다린다.
    Waiting,
    /// 이 표시 revision으로 설정 파일을 쓴다.
    Writing(SettingsWait, u64),
    /// 쓴 설정을 적용했고 카테고리 초기화만 기다린다.
    Resetting(SettingsWait),
    Files(ShortcutSave, RegistrySaves),
}

/// 한 단계의 결과.
enum Step {
    Pending(WindowSave),
    Next(WindowSave),
    Done,
}

/// 아무것도 저장하지 못했다.
const NOTHING_SAVED: SavedParts = SavedParts {
    settings: false,
    categories: false,
    installs: false,
    shortcuts: false,
    files: false,
    hooks: false,
};

impl App {
    /// 푸터의 Save와 같은 판정을 하되 창을 닫지 않는다. 관계 규칙이 어긋나면 푸터의 Save처럼 창에 알리고 끝낸다.
    pub(super) fn save_open_settings(&mut self, id: WindowId) {
        let current = self.current_settings();
        let owner = self.settings_edit_owner.clone();
        let Some(view) = self.settings_view_mut(id) else {
            return;
        };
        let check = view.check_save(current.as_ref());
        if let Some(blocked) = check.blocked {
            view.refuse_save(blocked);
            return;
        }
        if !check.conflicts.is_empty() {
            tracing::warn!(
                fields = ?check.conflicts,
                "settings save: settings changed elsewhere while the window was open"
            );
        }
        if let Err(error) = check.settings.validate_runtime() {
            tracing::warn!(%error, "settings were not saved");
            view.share_saved(Err(SaveFailure {
                words: Some(error),
                ..SaveFailure::default()
            }));
            return;
        }
        let (shortcuts, edits) = view.begin_save();
        let base = current.unwrap_or_else(|| view.opened_settings().clone());
        let owner = owner.expect("an open settings window has the registries it edits");
        self.state.window_saves.push(WindowSave {
            window: id,
            settings: check.settings,
            base,
            shortcuts,
            edits,
            owner,
            stage: Stage::Waiting,
        });
        self.finish_window_saves();
    }

    /// 끝난 단계가 있는 저장을 다음 단계로 옮긴다. 저장마다 앞 저장이 끝난 설정에 얹으므로 하나씩 차례로 한다.
    pub(crate) fn finish_window_saves(&mut self) {
        let mut saves = std::mem::take(&mut self.state.window_saves).into_iter();
        while let Some(mut save) = saves.next() {
            loop {
                match self.step_window_save(save) {
                    Step::Next(next) => save = next,
                    Step::Done => break,
                    Step::Pending(save) => {
                        let waiting = std::iter::once(save).chain(saves).collect();
                        self.state.window_saves = waiting;
                        return;
                    }
                }
            }
        }
    }

    fn step_window_save(&mut self, mut save: WindowSave) -> Step {
        match std::mem::replace(&mut save.stage, Stage::Waiting) {
            Stage::Waiting if self.settings_are_moving() => Step::Pending(save),
            Stage::Waiting => {
                self.write_window_settings(&mut save);
                Step::Next(save)
            }
            Stage::Writing(mut wait, revision) => match wait.poll() {
                SettingsPoll::Pending => {
                    save.stage = Stage::Writing(wait, revision);
                    Step::Pending(save)
                }
                SettingsPoll::Ready(SettingsOutcome::Applied { saved: Ok(()), .. }) => {
                    self.apply_window_settings(save, revision)
                }
                SettingsPoll::Ready(SettingsOutcome::Applied {
                    saved: Err(error), ..
                }) => self.window_settings_failed(save, revision, error.into_cause()),
                SettingsPoll::Ready(SettingsOutcome::Rejected(error)) => {
                    self.window_settings_failed(save, revision, error)
                }
                SettingsPoll::Ready(SettingsOutcome::Superseded) | SettingsPoll::Dropped => {
                    let error = "the save ended without a result".to_owned();
                    self.window_settings_failed(save, revision, error)
                }
            },
            Stage::Resetting(mut wait) => match wait.poll() {
                SettingsPoll::Pending => {
                    save.stage = Stage::Resetting(wait);
                    Step::Pending(save)
                }
                SettingsPoll::Ready(SettingsOutcome::Rejected(error)) => {
                    self.save_what_is_applied();
                    self.window_reset_failed(save, error)
                }
                SettingsPoll::Dropped => {
                    self.save_what_is_applied();
                    let error = "the reset ended without a result".to_owned();
                    self.window_reset_failed(save, error)
                }
                // 더 새 변경은 스스로 저장한다.
                SettingsPoll::Ready(SettingsOutcome::Superseded) => {
                    let error = "a newer settings change replaced it".to_owned();
                    self.window_reset_failed(save, error)
                }
                SettingsPoll::Ready(SettingsOutcome::Applied { .. }) => {
                    self.save_window_files(&mut save);
                    Step::Next(save)
                }
            },
            Stage::Files(shortcuts, registry) => {
                let (Some(shortcut), Some(registry_saved)) = (shortcuts.poll(), registry.poll())
                else {
                    save.stage = Stage::Files(shortcuts, registry);
                    return Step::Pending(save);
                };
                let open = self.settings_view_mut(save.window).is_some();
                if open {
                    self.take_back_registry_edits(registry, &registry_saved);
                    if shortcut.is_err() {
                        self.plugin_files.forget_failed_shortcuts(save.shortcuts);
                    }
                }
                let saved = SavedParts {
                    settings: true,
                    installs: true,
                    categories: true,
                    shortcuts: shortcut.is_ok(),
                    files: registry_saved.files.is_ok(),
                    hooks: registry_saved.hooks.is_ok(),
                };
                if open {
                    let files = registry_saved.failures().next();
                    let error = shortcut.err().or(files.map(|failed| failed.error));
                    self.settle_window_save(save.window, saved, error.map(SaveError::into_cause));
                } else if !saved.all() {
                    // 편집은 이번 실행에 적용됐다. 단축키는 이 저장이 끝난 뒤에 적용한다.
                    let errors: Vec<_> = shortcut
                        .as_ref()
                        .err()
                        .into_iter()
                        .chain(registry_saved.errors())
                        .map(ToString::to_string)
                        .collect();
                    tracing::warn!(
                        ?saved,
                        ?errors,
                        "edits of a closed settings window were not saved"
                    );
                    self.tell_unsaved_edits(shortcut.err(), registry_saved);
                }
                Step::Done
            }
        }
    }

    /// 창이 닫힌 뒤 저장하지 못한 편집을 알린다. 종료할 때 다시 저장하는 것은 한 토스트로 알린다. 다시 저장할 내용이 없는
    /// 파일에는 다시 시도한다고 말하지 않는다.
    fn tell_unsaved_edits(&mut self, shortcut: Option<SaveError>, registry: RegistrySaved) {
        let (retried, lost): (Vec<_>, Vec<_>) =
            registry.failures().partition(|failed| failed.retried);
        let retried = shortcut
            .into_iter()
            .chain(retried.into_iter().map(|failed| failed.error));
        if let Some(error) = retried.into_iter().next() {
            self.toast_settings_not_saved(&error.to_string());
        }
        for failed in lost {
            crate::app::files::file_consumers::report(failed.file, vec![failed.error.to_string()]);
        }
    }

    /// 지금 설정이 곧 바뀐다. 끝난 뒤의 값에 편집을 얹어야 한다.
    fn settings_are_moving(&self) -> bool {
        self.settings_import.is_running() || self.journal.has_pending_settings()
    }

    /// 지금 적용 중인 설정에 편집을 얹는다.
    fn put_on_current(&self, save: &mut WindowSave) {
        if let Some(current) = self.current_settings() {
            save.settings = merge_settings_edit(&save.base, &save.settings, &current).settings;
            save.base = current;
        }
    }

    /// 창 아래의 저장처럼 먼저 적용하고 저장한다. 저장하지 못하면 토스트가 알린다.
    fn apply_like_the_footer(&mut self, save: &mut WindowSave) {
        self.put_on_current(save);
        let installs = std::mem::take(&mut save.edits.setup_installs);
        let done = settings_change::SettingsDone::for_setup(installs);
        self.cascade_settings_updated(save.settings.clone(), &window_origin(), done);
        if save.edits.clear_scrollback {
            self.clear_stored_scrollback();
        }
    }

    /// 지금 설정에 편집을 얹어 쓴다. 아직 적용하지 않는다.
    fn write_window_settings(&mut self, save: &mut WindowSave) {
        self.put_on_current(save);
        let (done, wait) = settings_change::pair(self.services.reply_wake());
        self.services
            .settings_saves_mut()
            .seed_plugin_baseline(&save.base.plugin_settings);
        self.services
            .submit_settings_save(save.settings.clone(), None, Some(done));
        save.stage = Stage::Writing(wait, self.services.settings_saves_mut().visible());
        // 접수 거절이나 writer 없는 구성의 결과는 바로 나와 있다.
        (self.services.reply_wake())();
    }

    fn apply_window_settings(&mut self, mut save: WindowSave, revision: u64) -> Step {
        // 쓰는 동안 다른 변경이 들어왔으면 그 변경의 저장이 이 편집을 덮었다. 새 값에 다시 얹어 쓴다.
        if self.settings_are_moving() || self.services.settings_saves_mut().visible() != revision {
            save.stage = Stage::Waiting;
            return Step::Next(save);
        }
        let reset = self.apply_written_settings(save.settings.clone(), &window_origin());
        for id in &save.edits.setup_installs {
            self.register_setup_install(id.clone());
        }
        if save.edits.clear_scrollback {
            self.clear_stored_scrollback();
        }
        match reset {
            Some(wait) => save.stage = Stage::Resetting(wait),
            None => self.save_window_files(&mut save),
        }
        Step::Next(save)
    }

    fn save_window_files(&mut self, save: &mut WindowSave) {
        let shortcuts =
            self.queue_plugin_shortcut_draft(save.shortcuts.clone(), false, FailureNotice::Caller);
        let edits = std::mem::take(&mut save.edits.registry);
        let registry = self.apply_registry_edits(save.owner.clone(), edits, false);
        save.stage = Stage::Files(shortcuts, registry);
    }

    fn window_settings_failed(
        &mut self,
        mut save: WindowSave,
        revision: u64,
        error: String,
    ) -> Step {
        if self.settings_view_mut(save.window).is_none() {
            // 버릴 수 있는 창이 없다. 창 아래의 저장처럼 이번 실행에 적용하고, 다시 저장한 결과가 토스트로 나온다.
            self.apply_like_the_footer(&mut save);
            self.save_window_files(&mut save);
            return Step::Next(save);
        }
        let current = self.current_settings().unwrap_or(save.base);
        self.services
            .settings_saves_mut()
            .withdraw(revision, Some(current));
        self.settle_window_save(save.window, NOTHING_SAVED, Some(error));
        Step::Done
    }

    /// 파일에는 카테고리를 끈 값이 있고 앱은 켠 채로 돈다. 파일을 앱에 맞춘다.
    fn save_what_is_applied(&mut self) {
        if let Some(current) = self.current_settings() {
            self.services.submit_settings_save(current, None, None);
        }
    }

    /// 다른 설정은 저장하고 적용했지만 카테고리를 끄지 못했다. 끄는 편집만 남긴다.
    fn window_reset_failed(&mut self, mut save: WindowSave, error: String) -> Step {
        if self.settings_view_mut(save.window).is_some() {
            // 설치한 플러그인은 설정을 적용할 때 이미 등록했다.
            let saved = SavedParts {
                settings: true,
                installs: true,
                ..NOTHING_SAVED
            };
            self.settle_window_save(save.window, saved, Some(error));
            return Step::Done;
        }
        let message = crate::i18n::t_fmt_fit("toast.settings_not_applied", &error);
        self.toast_settings_result(message, ToastKind::Error);
        self.save_window_files(&mut save);
        Step::Next(save)
    }

    fn settle_window_save(&mut self, window: WindowId, saved: SavedParts, error: Option<String>) {
        let current = self.current_settings();
        let shortcuts = self.snapshot_plugin_shortcuts();
        let Some(view) = self.settings_view_mut(window) else {
            return;
        };
        view.set_plugin_shortcuts(shortcuts);
        let settled = view.settle_save(saved, current.as_ref());
        view.share_saved(settled.map_err(|left| SaveFailure { left, words: error }));
    }

    /// 종료가 시작됐다. 끝나지 않은 저장의 남은 편집을 창 아래의 저장처럼 한꺼번에 넘긴다. 접수한 저장은 종료가
    /// 기다린다.
    pub(crate) fn hand_over_window_saves(&mut self) {
        // 창 아래의 저장이 카테고리 초기화를 기다리는 중일 수 있다.
        self.apply_waiting_settings_at_shutdown();
        for mut save in std::mem::take(&mut self.state.window_saves) {
            match save.stage {
                // 쓰고 있는 설정도 아직 적용하지 않았다. 레이아웃을 저장할지는 적용한 설정으로 정한다.
                Stage::Waiting | Stage::Writing(..) => {
                    self.apply_like_the_footer(&mut save);
                    self.apply_waiting_settings_at_shutdown();
                }
                Stage::Resetting(_) => {}
                Stage::Files(..) => continue,
            }
            self.apply_plugin_shortcut_draft(save.shortcuts);
            self.apply_registry_edits(save.owner, save.edits.registry, true);
        }
    }
}

/// 사용자가 창에서 저장한 것이다.
fn window_origin() -> IntentOrigin {
    IntentOrigin::User {
        source: UserSource::Menu(crate::app::settings::font_rejection::SETTINGS_SAVE_MENU),
    }
}
