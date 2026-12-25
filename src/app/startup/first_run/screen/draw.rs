use super::super::{plugins_step::AuthState, wizard::SetupEdit};
use super::{Finished, HubThemes, Screen, SetupAction, SetupStep, WizardOrigin, t, t_fmt};
use egui::Ui;
use tasty_host_plugin::install_approval::AuthResult;
use tasty_settings::{
    AppearanceSettings, KeybindingSettings, ShellIntegrationStatus, ShellPathStatus,
};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Ground, Input, SetupPanel, checkbox, hub_themes_rule, pointer_press, setup_choice,
    setup_theme_card, setup_wizard_panel, setup_wizard_size,
};

const STEPS: [&str; 7] = [
    "setup.step_language",
    "setup.step_appearance",
    "setup.step_keybindings",
    "setup.step_shell",
    "setup.step_cli",
    "setup.step_plugins",
    "setup.step_finish",
];
const COPY: [(&str, &str); 7] = [
    ("setup.language_title", "setup.language_sub"),
    ("setup.appearance_title", "setup.appearance_sub"),
    ("setup.keybindings_title", "setup.keybindings_sub"),
    ("boot.shell_setup.title", "boot.shell_setup.subtitle"),
    ("setup.cli_title", "setup.cli_sub"),
    ("setup.plugins_title", "setup.plugins_sub"),
    ("setup.finish_title", "setup.finish_sub"),
];

/// 지금 눌림이 앱이 그린 제목 줄을 끌어 창을 옮기는 것인지. OS가 이동을 맡으면 뗌이 오지 않을 수 있고, 그러면 egui의 끌기
/// 상태도 남는다. 그래서 마지막으로 누른 자리가 제목 줄일 때만 그 끌기로 본다.
#[cfg(target_os = "linux")]
fn moves_window(ctx: &egui::Context) -> bool {
    let area = egui::Id::unique(crate::adapters::ui::titlebar::DRAG_AREA_ID);
    let pressed_at = ctx.input(|i| i.pointer.press_origin());
    ctx.is_being_dragged(area)
        && ctx
            .read_response(area)
            .zip(pressed_at)
            .is_some_and(|(area, at)| area.rect.contains(at))
}

/// 다른 OS에서는 OS가 제목 줄을 맡아 그 누름이 egui에 오지 않는다.
#[cfg(not(target_os = "linux"))]
fn moves_window(_ctx: &egui::Context) -> bool {
    false
}

/// 포인터를 누르고 있는지. 창을 옮기기 시작한 눌림도 뗌이 오지 않을 수 있어 세지 않는다.
fn pointer_held(ctx: &egui::Context) -> bool {
    pointer_press(
        ctx,
        egui::Id::unique("setup_wizard_stale_press"),
        moves_window(ctx),
    )
    .held
}

impl Screen {
    pub fn draw(&mut self, ui: &mut Ui) {
        self.poll_hub(ui.ctx());
        self.pointer_held = pointer_held(ui.ctx());
        let global = crate::theme::theme();
        let th = self.wizard_theme(&global);
        // tooltip과 드롭다운 안쪽은 ctx 스타일을 읽는다. 설정 창에 남지 않도록 끝에서 되돌린다.
        let ctx = ui.ctx().clone();
        let host_style = ctx.global_style();
        if self.reviewing.is_none() {
            tasty_egui_theme::apply_theme_to_egui(&th, &ctx);
        }
        let area = ui.available_rect_before_wrap();
        let rect =
            egui::Rect::from_center_size(area.center(), setup_wizard_size(&th).min(area.size()));
        if self.wizard.origin() == WizardOrigin::Reopen {
            // 패널 바깥은 설정 창의 바탕이다.
            ui.painter()
                .rect_filled(area, 0.0, global.scrim().to_egui());
            let frame = egui::Frame::new()
                .fill(th.bg_panel().to_egui())
                .stroke(egui::Stroke::new(
                    th.border_width.value(),
                    th.border_frame().to_egui(),
                ))
                .corner_radius(th.corner_radius.value())
                .shadow(th.shadow_modal().to_egui());
            ui.painter().add(frame.paint(rect));
        } else {
            ui.painter().rect_filled(area, 0.0, th.bg_app().to_egui());
        }
        let mut panel = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        // 자식 Ui는 부모가 이미 들고 있는 스타일을 물려받는다.
        if self.reviewing.is_none() {
            panel.set_style(ctx.global_style());
        }
        let step = self.wizard.step();
        let i = step.index();
        let first = self.wizard.origin() == WizardOrigin::FirstRun;
        let page = self
            .reviewing
            .and_then(|i| self.bundle.as_ref()?.pages.get(i));
        let title = page.map(|(_, m)| t_fmt("setup.review_title", &m.name));
        let review_valid = self.review_valid();
        let install = page.is_none()
            && step == SetupStep::Plugins
            && self
                .bundle
                .as_ref()
                .is_some_and(|b| !b.step.pending_ids().is_empty());
        let failed = self.bundle.as_ref().is_some_and(|b| {
            b.step.install_error().is_some()
                || matches!(
                    b.step.auth(),
                    AuthState::Done(
                        AuthResult::Cancelled | AuthResult::Failed(_) | AuthResult::Unavailable(_)
                    )
                )
        });
        let primary = if install && failed {
            t("setup.try_again")
        } else if install {
            t("setup.plugins_install")
        } else if step == SetupStep::Done {
            if first {
                t("setup.start")
            } else {
                t("setup.finish")
            }
        } else if step == SetupStep::Plugins && self.error.is_some() {
            t("setup.try_again")
        } else {
            t("setup.next")
        };
        let status = if self.wizard.is_pending() {
            Some(t("setup.saving"))
        } else if let Some((job, _)) = &self.loading {
            Some(match job {
                super::PluginJob::Scan => t("setup.plugins_checking"),
                super::PluginJob::Authorize => t("plugin_auth.waiting"),
                super::PluginJob::Install => t("plugin_auth.installing"),
            })
        } else if install {
            Some(t("plugin_auth.needs_confirm"))
        } else {
            None
        };
        let can_advance = step != SetupStep::Shell
            || self.wizard.preview().general.shell_path_status() == ShellPathStatus::Usable;
        let model = SetupPanel {
            steps: STEPS.map(t),
            step: i,
            title: title.as_deref().unwrap_or_else(|| t(COPY[i].0)),
            subtitle: if title.is_some() {
                t("setup.review_sub")
            } else {
                t(COPY[i].1)
            },
            quit: if first {
                t("setup.quit")
            } else {
                t("setup.cancel")
            },
            back: t("setup.back"),
            primary,
            skip: (title.is_none() && step == SetupStep::Plugins).then(|| t("setup.plugins_skip")),
            status,
            busy: self.busy(),
            can_advance: can_advance && review_valid,
        };
        let action = setup_wizard_panel(&mut panel, &th, &model, |ui| {
            if let Some(error) = &self.error {
                ui.label(error);
            }
            match step {
                SetupStep::Language => self.languages(ui, &th),
                SetupStep::Appearance => self.appearance(ui, &th),
                SetupStep::Keybindings => self.shortcuts(ui, &th),
                SetupStep::Shell => self.shell(ui, &th),
                SetupStep::CliPath => {
                    if let Some(plan) = &mut self.cli {
                        plan.draw(ui, &th, &mut self.wizard);
                    }
                    if !self.wizard.effects().is_empty() {
                        ui.label(t("setup.effect_kept"));
                    }
                }
                SetupStep::Plugins if self.reviewing.is_some() => self.review(ui),
                SetupStep::Plugins => self.plugins(ui, &th),
                SetupStep::Done => self.finish(ui),
            }
        });
        if review_valid != self.review_valid() {
            ui.ctx().request_repaint();
        }
        if action != SetupAction::None {
            self.action = action;
        }
        ctx.set_global_style(host_style);
    }

    /// 마법사를 그릴 테마. 고른 테마 카드와 같은 테마이며 배율과 모션 감소는 지금 앱의 값이다.
    /// 설치한 플러그인의 설정을 확인하는 화면은 앱의 테마로 그린다.
    fn wizard_theme(&mut self, global: &Theme) -> Theme {
        if self.reviewing.is_some() {
            return global.clone();
        }
        let appearance = self.wizard.preview().appearance;
        tasty_themes::resolve_with_runtime(
            &self.theme_look(&appearance, &appearance.theme),
            tasty_themes::ThemeRuntime {
                ui_zoom: global.ui_zoom,
                reduced_motion: global.reduced_motion,
            },
        )
    }

    /// 테마 `id`를 골랐을 때의 색. 마법사와 테마 카드가 함께 쓴다.
    /// 연 때의 테마는 사용자가 고친 색까지 설정이 들고 있다. 파일이 필요한 때는 다른 테마이거나 Hub에서 이 테마를
    /// 업데이트했을 때다.
    fn theme_look(&self, appearance: &AppearanceSettings, id: &str) -> AppearanceSettings {
        let mut look = appearance.clone();
        let opened = id == self.opened_theme;
        if !opened || self.opened_theme_updated {
            // 완료할 때와 같은 병합이다. 파일이 정하지 않은 색과 밝기는 설정이 가진 값을 따른다.
            let overrides = look.theme_overrides.clone();
            tasty_themes::apply_theme(&mut look, id);
            if opened && look.theme == id {
                look.theme_overrides = overrides;
            }
        }
        look
    }

    fn edit(&mut self, edit: SetupEdit) {
        if let Err(err) = self.wizard.edit(edit) {
            self.error = Some(format!("{err:?}"));
        }
    }
    fn languages(&mut self, ui: &mut Ui, th: &Theme) {
        ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
        let mut selected = None;
        for lang in &self.choices {
            if setup_choice(
                ui,
                th,
                lang.label(),
                lang.code == tasty_i18n::current_language(),
            )
            .clicked()
            {
                selected = Some(lang.code.clone());
            }
        }
        if let Some(code) = selected {
            self.edit(SetupEdit::Language(code.clone()));
            tasty_i18n::preview_language(&code);
            self.themes = None;
            ui.ctx().request_repaint();
        }
    }
    /// 끝난 테마 설치·제거를 거둔다. 이 마법사에서 설치한 테마는 바로 고르고, 제거하는 동안 고른
    /// 테마가 없어졌으면 제거를 시작할 때 고른 테마로 되돌린다.
    fn poll_hub(&mut self, ctx: &egui::Context) {
        let finished = self.hub.as_mut().and_then(HubThemes::poll);
        if !self.wizard.is_pending() {
            self.leave_removed_theme(ctx);
        }
        let Some(finished) = finished else {
            return;
        };
        self.themes = None;
        ctx.request_repaint();
        // 실패한 작업도 파일을 이미 바꿨을 수 있어 카드는 위에서 항상 다시 만든다.
        match finished {
            Finished::Installed(theme) => {
                self.opened_theme_updated |= theme == self.opened_theme;
                if !self.wizard.is_pending() {
                    self.edit(SetupEdit::Theme(theme));
                }
            }
            Finished::InstalledElsewhere(theme) => {
                self.opened_theme_updated |= theme == self.opened_theme;
            }
            Finished::Removed | Finished::Failed => {}
        }
    }
    /// 저장을 기다리는 동안 끝난 제거는 그대로 두었다가, 저장이 되지 않아 마법사가 남으면 그때 되돌린다.
    fn leave_removed_theme(&mut self, ctx: &egui::Context) {
        let Some(hub) = &mut self.hub else {
            return;
        };
        // 연 때의 테마가 없어졌으면 지금 다른 테마를 골라 두었어도 바탕을 바꿔야 한다.
        let opened = hub.removed_theme() == Some(self.opened_theme.as_str());
        let used = if opened {
            self.opened_theme.clone()
        } else {
            self.wizard.preview().appearance.theme
        };
        let Some(mut before) = hub.selection_before_removal(&used) else {
            return;
        };
        // 되돌아갈 테마의 파일도 없으면 설정 창과 같은 대체 테마를 고른다.
        let (theme, overrides) = (before.theme.clone(), before.theme_overrides.clone());
        tasty_themes::apply_theme(&mut before, &theme);
        if opened {
            // 제거 중인 테마를 쓰는 초안에서 열었다. 초안이 돌아갈 테마와 색을 마법사의 바탕으로 삼는다.
            if before.theme == theme {
                before.theme_overrides = overrides;
            }
            self.opened_theme.clone_from(&before.theme);
            self.opened_theme_updated = true;
            hub.set_opened_with(&before.theme);
            self.wizard.replace_opened_theme(&before);
            // 카드의 색은 바탕에서 나온다.
            self.themes = None;
        } else {
            self.edit(SetupEdit::Theme(before.theme));
        }
        ctx.request_repaint();
    }
    fn appearance(&mut self, ui: &mut Ui, th: &Theme) {
        let mut appearance = self.wizard.preview().appearance;
        ui.label(t("setup.theme_label"));
        if self.themes.is_none() {
            self.themes = Some(self.theme_choices(&appearance));
        }
        let themes = self.themes.as_deref().unwrap_or_default();
        let mut picked = None;
        for (row, pair) in themes.chunks(2).enumerate() {
            ui.push_id(row, |ui| {
                ui.columns(2, |columns| {
                    for (column, choice) in columns.iter_mut().zip(pair) {
                        let on = appearance.theme == choice.id;
                        if setup_theme_card(column, th, &choice.label, &choice.theme, on) {
                            picked = Some(choice.id.clone());
                        }
                    }
                });
            });
        }
        let before = appearance.default_font.clone();
        self.settings_ui
            .get_or_insert_with(|| Box::new(crate::settings_ui::SettingsUiState::new()))
            .draw_setup_font(ui, &mut appearance, th);
        if let Some(hub) = &mut self.hub {
            // 줄 사이 간격과 합쳐 선 위아래로 spacing_md를 둔다.
            let gap = (th.spacing_md - th.setup_gap()).value();
            ui.add_space(gap);
            hub_themes_rule(ui, th);
            ui.add_space(gap);
            let heading = egui::RichText::new(t("hub.themes.title"));
            hub.show(ui, th, heading, &appearance);
        }
        if let Some(id) = picked {
            self.edit(SetupEdit::Theme(id));
            ui.ctx().request_repaint();
        }
        if before.font_size != appearance.default_font.font_size {
            self.edit(SetupEdit::FontSize(appearance.default_font.font_size));
        }
        if before.font_family != appearance.default_font.font_family {
            self.edit(SetupEdit::FontFamily(appearance.default_font.font_family));
        }
    }
    fn shortcuts(&mut self, ui: &mut Ui, th: &Theme) {
        let keys = self.wizard.preview().keybindings;
        for name in KeybindingSettings::preset_names() {
            let Some(value) = KeybindingSettings::preset_by_name(name) else {
                continue;
            };
            let label = if *name == "Mac" { "macOS" } else { name };
            if setup_choice(ui, th, label, keys == value).clicked() {
                self.edit(SetupEdit::Keybindings(Box::new(value.clone())));
            }
            ui.horizontal_wrapped(|ui| {
                for (key, binding) in [
                    ("settings.keybindings.new_tab_label", value.new_tab),
                    (
                        "settings.keybindings.split_surface_vertical_label",
                        value.split_surface_vertical,
                    ),
                    (
                        "settings.keybindings.toggle_settings_label",
                        value.toggle_settings,
                    ),
                ] {
                    ui.small(t(key));
                    ui.monospace(binding.join(" / "));
                }
            });
        }
    }
    fn shell(&mut self, ui: &mut Ui, th: &Theme) {
        let mut general = self.wizard.preview().general;
        #[cfg(windows)]
        ui.label(crate::gpu::GpuState::git_bash_notice(
            tasty_settings::GeneralSettings::detect_bash().as_deref(),
        ));
        if Input::new()
            .mono(true)
            .show(ui, th, &mut general.shell)
            .changed()
        {
            self.edit(SetupEdit::Shell(general.shell.clone()));
        }
        let status = general.shell_path_status();
        ui.label(t(match status {
            ShellPathStatus::Usable if cfg!(windows) => "boot.shell_setup.check_valid_git_bash",
            ShellPathStatus::Usable => "boot.shell_setup.check_valid",
            ShellPathStatus::Missing => "boot.shell_setup.check_missing",
            ShellPathStatus::NotShell => "boot.shell_setup.check_not_shell",
            ShellPathStatus::Directory => "boot.shell_setup.check_directory",
            ShellPathStatus::NotExecutable => "boot.shell_setup.check_not_executable",
            ShellPathStatus::Empty => return,
        }));
        if status == ShellPathStatus::Usable {
            let key = match general.shell_integration_status_for(&general.shell) {
                ShellIntegrationStatus::Active(_) => "setup.shell_integration_on",
                ShellIntegrationStatus::WrapperMissing(_) => "setup.shell_integration_pending",
                _ => "setup.shell_integration_none",
            };
            ui.label(t_fmt(key, &general.shell));
        }
    }
    fn review(&mut self, ui: &mut Ui) {
        use super::super::plugins_step::{DraftValues, DraftVerdict, SettingsDraftPort};
        struct Rules<'a>(&'a [tasty_plugin_manifest::SettingsPageContribute]);
        impl SettingsDraftPort for Rules<'_> {
            fn check(&mut self, _: &str, values: &DraftValues) -> DraftVerdict {
                let mut errors = Vec::new();
                for page in self.0 {
                    let broken = tasty_plugin_manifest::judge_relations(page, |key| {
                        values
                            .get(key)
                            .map(crate::plugin_bridge::setting_value::neutral_setting_value)
                    });
                    for rule in broken {
                        errors.push((rule.rule_id, rule.message_key));
                    }
                }
                if errors.is_empty() {
                    DraftVerdict::Valid
                } else {
                    DraftVerdict::Invalid(errors)
                }
            }
        }
        let Some(bundle) = self.bundle.as_mut() else {
            return;
        };
        let Some((id, manifest)) = self.reviewing.and_then(|i| bundle.pages.get(i)) else {
            return;
        };
        let pages = &manifest.contributes.settings_pages;
        let state = self
            .settings_ui
            .get_or_insert_with(|| Box::new(crate::settings_ui::SettingsUiState::new()));
        let mut preview = self.wizard.preview();
        let fonts = preview.appearance.plugin_font_overrides.clone();
        let before = preview.plugin_settings.get(id).cloned().unwrap_or_default();
        for page in pages {
            ui.push_id((&id, &page.id), |ui| {
                state.draw_setup_page(ui, &mut preview, id, page)
            });
        }
        for key in fonts
            .keys()
            .chain(preview.appearance.plugin_font_overrides.keys())
        {
            let next = preview.appearance.plugin_font_overrides.get(key);
            if fonts.get(key) != next
                && let Err(e) = self
                    .wizard
                    .edit(SetupEdit::PluginFont(key.clone(), next.cloned()))
            {
                self.error = Some(format!("{e:?}"));
            }
        }
        let values = preview.plugin_settings.entry(id.clone()).or_default();
        bundle.step.review_settings(id, values, &mut Rules(pages));
        for (key, value) in values.iter() {
            if before.get(key) != Some(value)
                && let Err(e) = self.wizard.edit(SetupEdit::PluginSetting {
                    plugin_id: id.clone(),
                    key: key.clone(),
                    value: value.clone(),
                })
            {
                self.error = Some(format!("{e:?}"));
            }
        }
    }

    fn plugins(&mut self, ui: &mut Ui, th: &Theme) {
        let Some(bundle) = &mut self.bundle else {
            return;
        };
        if let Some(reason) = bundle.step.install_error() {
            ui.label(reason);
        } else if let AuthState::Done(result) = bundle.step.auth() {
            match result {
                AuthResult::Approved => {
                    ui.label(t("setup.plugins_installed_note"));
                }
                AuthResult::Failed(e) => {
                    ui.label(t_fmt("plugin_auth.failed", e));
                }
                AuthResult::Unavailable(e) => {
                    ui.label(t_fmt("plugin_auth.unavailable", e));
                }
                AuthResult::Cancelled => {
                    ui.label(t("plugin_auth.canceled"));
                }
            }
        }
        for (name, reason) in bundle.step.excluded() {
            ui.label(format!("{name} · {reason}"));
        }
        let items = bundle.step.candidates().clone();
        if items.is_empty() {
            ui.label(t("setup.plugins_nothing"));
            return;
        }
        let mut all = items.keys().all(|id| bundle.step.selected(id));
        if checkbox(
            ui,
            th,
            &mut all,
            t("setup.plugins_select_all"),
            true,
            Ground::Panel,
        )
        .changed()
        {
            bundle.step.set_all(all);
        }
        ui.label(t_fmt(
            "setup.plugins_selected",
            &bundle.step.pending_ids().len().to_string(),
        ));
        for (id, version) in items {
            let installed = bundle.step.installed().contains(&id);
            let mut selected = bundle.step.selected(&id);
            let mut label = format!("{id} {version}");
            if installed {
                label.push_str(&format!(" · {}", t("setup.plugin_installed")));
            }
            if checkbox(ui, th, &mut selected, &label, !installed, Ground::Panel).changed() {
                bundle.step.set_selected(&id, selected);
            }
        }
    }
    fn finish(&self, ui: &mut Ui) {
        let preview = self.wizard.preview();
        let preset = KeybindingSettings::preset_names()
            .iter()
            .find(|name| {
                KeybindingSettings::preset_by_name(name).as_ref() == Some(&preview.keybindings)
            })
            .copied()
            .unwrap_or("—");
        let font = preview.appearance.default_font;
        let status = t(self
            .cli
            .as_ref()
            .map_or("setup.summary_cli_not_set", |plan| plan.summary_key()));
        let (done, skipped) = self
            .bundle
            .as_ref()
            .map(|b| {
                (
                    b.step.installed().len(),
                    b.step.candidates().len() - b.step.installed().len(),
                )
            })
            .unwrap_or_default();
        for (key, value) in STEPS.iter().zip([
            tasty_i18n::current_language().to_owned(),
            format!(
                "{} · {} {}",
                preview.appearance.theme, font.font_family, font.font_size
            ),
            preset.to_owned(),
            preview.general.shell,
            status.into(),
            format!(
                "{} · {}",
                t_fmt("setup.summary_installed", &done.to_string()),
                t_fmt("setup.summary_skipped", &skipped.to_string())
            ),
        ]) {
            ui.horizontal_wrapped(|ui| {
                ui.label(t(key));
                ui.label(value);
            });
        }
        if let Some(bundle) = &self.bundle {
            for (name, reason) in bundle.step.excluded() {
                ui.label(format!("{name} · {reason}"));
            }
        }
        if skipped > 0 {
            ui.label(t("setup.install_later"));
        }
    }
}

/// 외관 단계의 테마 카드 하나.
pub(super) struct ThemeChoice {
    id: String,
    label: String,
    /// 그 테마의 색으로 만든 표본.
    theme: Theme,
}

impl Screen {
    /// 내장 테마 둘과 테마 폴더의 나머지 테마. 카드는 그 테마를 골랐을 때의 마법사와 같은 색이다.
    fn theme_choices(&self, appearance: &AppearanceSettings) -> Vec<ThemeChoice> {
        let builtin = [
            (
                tasty_themes::BUILTIN_MOCHA_ID,
                "settings.appearance.theme.dark",
            ),
            (
                tasty_themes::BUILTIN_LATTE_ID,
                "settings.appearance.theme.light",
            ),
        ];
        let sample = |id: String, label: String| ThemeChoice {
            theme: tasty_themes::resolve(&self.theme_look(appearance, &id)),
            id,
            label,
        };
        let mut choices = builtin
            .map(|(id, label)| sample(id.to_owned(), t(label).to_owned()))
            .into_iter()
            .collect::<Vec<_>>();
        choices.extend(
            tasty_themes::scan_themes()
                .into_iter()
                .filter(|entry| builtin.iter().all(|(id, _)| *id != entry.id))
                .map(|entry| sample(entry.id, entry.label)),
        );
        choices
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::bundle::Bundle;
    use super::*;
    use crate::settings::{PluginSettingValue, Settings};
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn returning_to_an_installed_page_checks_stored_settings_before_leaving() {
        let home = tempfile::tempdir().unwrap();
        let id = "org.example.review";
        let mut bundle = Bundle::scan(home.path().to_owned(), None).unwrap();
        let manifest = toml::from_str(
            r#"
manifest_version=1
id="org.example.review"
name="Review"
version="1.0.0"
api_version="1"
[entry]
type="process"
command="viewer"
[[contributes.settings_pages]]
id="review"
title_key="setup.review_sub"
category="plugin"
[[contributes.settings_pages.items]]
id="sync"
kind="toggle"
label_key="setup.next"
storage_key="enable_sync"
default=false
[[contributes.settings_pages.items]]
id="online"
kind="toggle"
label_key="setup.back"
storage_key="allow_online"
default=false
[[contributes.settings_pages.rules]]
id="needs-online"
message_key="setup.review_sub"
when={item="sync",equals=true}
require=[{item="online",equals=true}]
"#,
        )
        .unwrap();
        bundle.pages.push((id.into(), manifest));
        let mut settings = Settings::default();
        settings.set_plugin_setting(id, "enable_sync", PluginSettingValue::Bool(true));
        let mut screen = Screen::new(WizardOrigin::Reopen, settings);
        for _ in 0..5 {
            screen.wizard.next();
        }
        screen.bundle = Some(bundle);
        let ctx = tasty_egui_theme::new_context();
        let advance = |s: &mut Screen, action| {
            s.action = action;
            assert!(s.advance_reopened(&ctx).is_none());
        };
        let draw = |s: &mut Screen| {
            ctx.run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| s.review(ui))
                });
            })
            .textures_delta
            .clear();
        };
        advance(&mut screen, SetupAction::Next);
        assert_eq!(screen.reviewing, Some(0));
        draw(&mut screen);
        assert!(!screen.review_valid());
        advance(&mut screen, SetupAction::Next);
        assert_eq!(screen.wizard.step(), SetupStep::Plugins);
        advance(&mut screen, SetupAction::Back);
        assert!(screen.reviewing.is_none());
        advance(&mut screen, SetupAction::Next);
        assert_eq!(screen.reviewing, Some(0));
        screen
            .wizard
            .edit(SetupEdit::PluginSetting {
                plugin_id: id.into(),
                key: "allow_online".into(),
                value: PluginSettingValue::Bool(true),
            })
            .unwrap();
        draw(&mut screen);
        assert!(screen.review_valid());
        advance(&mut screen, SetupAction::Next);
        assert_eq!(screen.wizard.step(), SetupStep::Done);
    }

    /// 설치 버튼 옆에 시스템 확인을 안내하고, 설치가 도는 동안에는 시스템 확인을 기다린다고 알린다.
    #[test]
    fn the_install_step_announces_the_system_confirmation() {
        use crate::view::plugins::ui::text_probe::visible_text_rects;
        tasty_i18n::init("en");
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join_local("bundle/com.tasty.html");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join_local("tasty-plugin.toml"),
            "manifest_version=1\nid=\"com.tasty.html\"\nname=\"HTML\"\nversion=\"1.0.0\"\n\
             api_version=\"1\"\n[entry]\ntype=\"process\"\ncommand=\"viewer\"\n",
        )
        .unwrap();
        std::fs::write(dir.join_local("viewer"), "test").unwrap();
        let mut screen = Screen::new(WizardOrigin::Reopen, Settings::default());
        screen.bundle = Some(
            Bundle::scan(
                home.path().to_owned(),
                Some(home.path().join_local("bundle")),
            )
            .unwrap(),
        );
        for _ in 0..5 {
            screen.wizard.next();
        }
        assert_eq!(screen.wizard.step(), SetupStep::Plugins);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let shows = |screen: &mut Screen, key: &str| {
            let ctx = tasty_egui_theme::new_context();
            let mut found = false;
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                };
                let mut out = ctx.run_pass(raw, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
                    });
                });
                out.textures_delta.clear();
                found = visible_text_rects(&out, rect)
                    .iter()
                    .any(|(text, _)| text == t(key));
            }
            found
        };
        assert!(shows(&mut screen, "plugin_auth.needs_confirm"));
        assert!(shows(&mut screen, "setup.plugins_install"));
        let (_tx, rx) = std::sync::mpsc::channel();
        screen.loading = Some((super::super::PluginJob::Authorize, rx));
        assert!(shows(&mut screen, "plugin_auth.waiting"));
    }

    /// 기본값이 아닌 배율과 모션 감소를 가진 앱 테마.
    fn app_theme(text: &str) -> Theme {
        let mut theme = {
            let sample = tasty_themes::ThemeFile::parse(text).unwrap();
            let (partial, light) = sample.to_partial();
            let mut colors = tasty_themes::mocha_fallback_colors();
            colors.apply_partial(&partial);
            Theme::with_colors_and_zoom(colors, light.unwrap_or_default(), 1.25)
        };
        theme.reduced_motion = true;
        theme
    }
    /// `Theme`은 비교할 수 없어 색 몇 개와 밝기·배율·모션 감소로 비교한다.
    fn traits(theme: &Theme) -> (egui::Color32, egui::Color32, egui::Color32, bool, f32, bool) {
        (
            theme.base.to_egui(),
            theme.text.to_egui(),
            theme.blue.to_egui(),
            theme.is_light,
            theme.ui_zoom,
            theme.reduced_motion,
        )
    }
    fn settings_in(theme: &str) -> Settings {
        let mut settings = Settings::default();
        tasty_themes::apply_theme(&mut settings.appearance, theme);
        settings
    }
    const MOCHA: &str = tasty_themes::BUILTIN_MOCHA_ID;
    const LATTE: &str = tasty_themes::BUILTIN_LATTE_ID;

    #[test]
    fn the_wizard_is_drawn_in_the_selected_theme_at_the_apps_scale() {
        let mocha = app_theme(tasty_themes::MOCHA_TOML_TEXT);
        let latte = app_theme(tasty_themes::LATTE_TOML_TEXT);
        assert_ne!(traits(&mocha), traits(&latte));
        let pick = |screen: &mut Screen, id: &str| screen.edit(SetupEdit::Theme(id.into()));

        let mut screen = Screen::new(WizardOrigin::Reopen, settings_in(MOCHA));
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&mocha));
        pick(&mut screen, LATTE);
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&latte));
        // 언어 변경과 Hub 설치·제거가 목록을 비운다.
        screen.themes = None;
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&latte));
        screen.reviewing = Some(0);
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&mocha));
        screen.reviewing = None;
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&latte));

        // 저장하지 않은 초안의 테마가 앱과 다른 채로 열었다.
        let mut screen = Screen::new(WizardOrigin::Reopen, settings_in(LATTE));
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&latte));
        pick(&mut screen, MOCHA);
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&mocha));
        pick(&mut screen, LATTE);
        assert_eq!(traits(&screen.wizard_theme(&mocha)), traits(&latte));
    }

    #[test]
    fn edited_colors_stay_until_another_theme_is_picked_and_survive_a_theme_update() {
        let mocha = app_theme(tasty_themes::MOCHA_TOML_TEXT);
        let mut settings = settings_in(MOCHA);
        // 파일과 다른 기본 색은 Hub에서 업데이트하기 전의 옛 파일이고, blue는 사용자가 고친 색이다.
        settings.appearance.theme_base.text = mocha.green;
        settings.appearance.theme_overrides.blue = Some(mocha.red);
        let mut screen = Screen::new(WizardOrigin::Reopen, settings);
        let drawn = screen.wizard_theme(&mocha);
        assert_eq!(drawn.text.to_egui(), mocha.green.to_egui());
        assert_eq!(drawn.blue.to_egui(), mocha.red.to_egui());

        screen.edit(SetupEdit::Theme(LATTE.into()));
        assert_ne!(
            screen.wizard_theme(&mocha).blue.to_egui(),
            mocha.red.to_egui()
        );
        screen.edit(SetupEdit::Theme(MOCHA.into()));
        assert_eq!(
            screen.wizard_theme(&mocha).blue.to_egui(),
            mocha.red.to_egui()
        );

        screen.opened_theme_updated = true;
        let drawn = screen.wizard_theme(&mocha);
        assert_eq!(drawn.text.to_egui(), mocha.text.to_egui());
        assert_eq!(drawn.blue.to_egui(), mocha.red.to_egui());
    }

    /// 파일이 일부 색만 정하고 밝기를 정하지 않으면 나머지는 지금 설정의 값으로 남는다. 마법사는 완료한 뒤와 같은 색으로
    /// 그린다. 테마 목록이 프로세스 전역이라 혼자 돈다.
    #[test]
    fn a_partial_theme_is_drawn_with_the_colors_finishing_will_apply() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_partial_theme_is_drawn_with_the_colors_finishing_will_apply",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let dir = tasty_themes::themes_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let partial = "[accent]\nblue = \"#123456\"\n";
        std::fs::write(dir.join_local("partial.toml"), partial).unwrap();
        tasty_themes::rescan().unwrap();

        let app = app_theme(tasty_themes::LATTE_TOML_TEXT);
        for start in [LATTE, MOCHA] {
            let mut settings = settings_in(start);
            settings.appearance.theme_overrides.red = Some(app.green);
            let mut screen = Screen::new(WizardOrigin::Reopen, settings);
            screen.edit(SetupEdit::Theme("partial".into()));
            let drawn = screen.wizard_theme(&app);
            let card = screen
                .theme_choices(&screen.wizard.preview().appearance)
                .into_iter()
                .find(|choice| choice.id == "partial")
                .unwrap()
                .theme;

            let mut finished = screen.wizard.preview().appearance;
            crate::view::hub_themes::apply_wizard_theme(start, &mut finished);
            assert_eq!(finished.theme, "partial");
            assert_eq!(finished.theme_is_light, start == LATTE);
            let expected = |ui_zoom, reduced_motion| {
                let runtime = tasty_themes::ThemeRuntime {
                    ui_zoom,
                    reduced_motion,
                };
                format!(
                    "{:?}",
                    tasty_themes::resolve_with_runtime(&finished, runtime)
                )
            };
            assert_eq!(
                format!("{drawn:?}"),
                expected(app.ui_zoom, app.reduced_motion)
            );
            assert_eq!(format!("{card:?}"), expected(1.0, false));
            assert_eq!(drawn.blue.to_egui(), card.blue.to_egui());
            assert_ne!(drawn.blue.to_egui(), app.blue.to_egui());
        }
    }

    /// 외관 단계를 한 번 그린 뒤, 화면이 들고 있는 선택된 카드와 같은 배율의 마법사가 같은 색인지 보고 그 테마를 돌려준다.
    /// `Theme`은 비교할 수 없어 모든 필드가 든 Debug 문자열로 비교한다.
    fn selected_card_matches_the_wizard(screen: &mut Screen) -> Theme {
        while screen.wizard.step() != SetupStep::Appearance {
            screen.wizard.next();
        }
        tasty_egui_theme::new_context()
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
                });
            })
            .textures_delta
            .clear();
        let mut plain = app_theme(tasty_themes::MOCHA_TOML_TEXT);
        plain.ui_zoom = 1.0;
        plain.reduced_motion = false;
        let wizard = screen.wizard_theme(&plain);
        let selected = screen.wizard.preview().appearance.theme;
        let card = screen
            .themes
            .as_ref()
            .expect("the cards were drawn")
            .iter()
            .find(|choice| choice.id == selected)
            .expect("the selected theme has a card");
        assert_eq!(
            format!("{:?}", card.theme),
            format!("{wizard:?}"),
            "the selected card and the wizard differ"
        );
        wizard
    }
    /// 격리한 홈에 `id` 테마의 파일을 쓰고 목록을 다시 읽는다.
    fn write_theme(id: &str, text: &str) {
        let dir = tasty_themes::themes_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join_local(format!("{id}.toml")), text).unwrap();
        tasty_themes::rescan().unwrap();
    }
    /// Hub의 작업이 `outcome`으로 끝난 상태를 만든다. 파일은 시험이 먼저 바꾼다.
    fn end_hub_change(screen: &mut Screen, outcome: Result<Finished, tasty_hub::HubError>) {
        screen.hub.as_mut().expect("hub area").end_change(outcome);
    }

    /// 테마 목록이 프로세스 전역이라 혼자 돈다.
    #[test]
    fn the_selected_card_shows_the_edited_colors_the_wizard_is_drawn_in() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "the_selected_card_shows_the_edited_colors_the_wizard_is_drawn_in",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
        let mocha = app_theme(tasty_themes::MOCHA_TOML_TEXT);
        let mut settings = settings_in("ocean");
        settings.appearance.theme_overrides.blue = Some(mocha.red);
        let own = mocha.red.to_egui();
        let mut screen = Screen::new(WizardOrigin::Reopen, settings);

        let opened = selected_card_matches_the_wizard(&mut screen);
        assert_eq!(opened.blue.to_egui(), own);

        screen.edit(SetupEdit::Theme(LATTE.into()));
        let other = selected_card_matches_the_wizard(&mut screen);
        assert_ne!(other.blue.to_egui(), own);
        screen.edit(SetupEdit::Theme("ocean".into()));
        let back = selected_card_matches_the_wizard(&mut screen);
        assert_eq!(format!("{back:?}"), format!("{opened:?}"));

        write_theme("ocean", "[palette]\ncrust = \"#405060\"\n");
        end_hub_change(&mut screen, Ok(Finished::Installed("ocean".into())));
        let updated = selected_card_matches_the_wizard(&mut screen);
        assert_ne!(updated.crust.to_egui(), opened.crust.to_egui());
        assert_eq!(updated.blue.to_egui(), own);
    }

    /// Hub 업데이트가 테마 파일만 바꾸고 설치 기록을 쓰지 못한 경우. 고른 테마는 그대로다.
    #[test]
    fn a_failed_hub_change_still_refreshes_the_theme_cards() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_failed_hub_change_still_refreshes_the_theme_cards",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
        let mut screen = Screen::new(WizardOrigin::Reopen, settings_in(MOCHA));
        screen.edit(SetupEdit::Theme("ocean".into()));
        let before = selected_card_matches_the_wizard(&mut screen);

        write_theme("ocean", "[palette]\ncrust = \"#405060\"\n");
        end_hub_change(
            &mut screen,
            Err(std::io::Error::other("the record was not written").into()),
        );
        let after = selected_card_matches_the_wizard(&mut screen);
        assert_ne!(after.crust.to_egui(), before.crust.to_egui());
        assert_eq!(screen.wizard.preview().appearance.theme, "ocean");
        assert!(screen.hub.as_ref().expect("hub area").change_failed());
    }

    /// 제거하는 동안 고른 테마가 없어지면 제거를 시작할 때 고른 카드로 돌아간다.
    #[test]
    fn a_theme_picked_while_it_is_removed_gives_way_to_the_earlier_card() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_theme_picked_while_it_is_removed_gives_way_to_the_earlier_card",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let ocean = tasty_themes::themes_dir().unwrap().join_local("ocean.toml");
        write_theme("mocha", tasty_themes::MOCHA_TOML_TEXT);
        write_theme("latte", tasty_themes::LATTE_TOML_TEXT);
        let mocha = app_theme(tasty_themes::MOCHA_TOML_TEXT);
        let mut settings = settings_in(MOCHA);
        settings.appearance.theme_overrides.blue = Some(mocha.red);
        for before in [MOCHA, LATTE] {
            for failed in [false, true] {
                write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
                let mut screen = Screen::new(WizardOrigin::Reopen, settings.clone());
                screen.edit(SetupEdit::Theme(before.into()));
                let opened = selected_card_matches_the_wizard(&mut screen);
                let at_start = screen.wizard.preview().appearance;
                let finish = screen
                    .hub
                    .as_mut()
                    .expect("hub area")
                    .begin_removal("ocean", &at_start);

                // 제거하는 동안에도 여러 번 그린다.
                screen.edit(SetupEdit::Theme("ocean".into()));
                selected_card_matches_the_wizard(&mut screen);
                std::fs::remove_file(&ocean).unwrap();
                // 파일은 지웠지만 기록을 쓰지 못한 제거도 같다.
                let outcome = if failed {
                    Err(std::io::Error::other("the record was not written").into())
                } else {
                    Ok(Finished::Removed)
                };
                finish(outcome);
                let after = selected_card_matches_the_wizard(&mut screen);
                assert_eq!(screen.wizard.preview().appearance.theme, before);
                assert_eq!(format!("{after:?}"), format!("{opened:?}"));
            }
        }
    }

    /// 첫 실행의 완료를 받아 결과를 넣을 때까지 저장을 미루는 설정 소유자.
    struct HeldOwner(Settings);
    impl super::super::SettingsOwnerPort for HeldOwner {
        fn latest(&self) -> Settings {
            self.0.clone()
        }
        fn submit_wizard(&mut self, _: Settings) -> Result<u64, String> {
            Ok(1)
        }
    }

    /// 화면을 한 번 그리고 그린 글자를 돌려준다.
    fn drawn_texts(screen: &mut Screen) -> Vec<String> {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                _ => {}
            }
        }
        let mut out = tasty_egui_theme::new_context().run_pass(Default::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
            });
        });
        out.textures_delta.clear();
        let mut drawn = Vec::new();
        for clipped in &out.shapes {
            texts(&clipped.shape, &mut drawn);
        }
        drawn
    }

    /// 저장을 기다리는 동안 끝난 제거도, 저장이 되지 않아 마법사가 남으면 제거를 시작할 때 고른 카드로 돌아간다.
    #[test]
    fn a_removal_that_ends_during_a_save_is_applied_once_the_save_fails() {
        use crate::app::settings::settings_change::{SettingsOutcome, pair};
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_removal_that_ends_during_a_save_is_applied_once_the_save_fails",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("mocha", tasty_themes::MOCHA_TOML_TEXT);
        write_theme("latte", tasty_themes::LATTE_TOML_TEXT);
        let settings = settings_in(MOCHA);
        let failed = SettingsOutcome::Applied {
            changed: true,
            saved: Err("disk".into()),
            settings: Box::new(settings.clone()),
        };
        for (case, outcome) in [
            ("failed", failed),
            ("superseded", SettingsOutcome::Superseded),
        ] {
            write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings.clone());
            screen.edit(SetupEdit::Theme(LATTE.into()));
            selected_card_matches_the_wizard(&mut screen);
            let at_start = screen.wizard.preview().appearance;
            let hub = screen.hub.as_mut().expect("hub area");
            let finish_removal = hub.begin_removal("ocean", &at_start);
            screen.edit(SetupEdit::Theme("ocean".into()));
            selected_card_matches_the_wizard(&mut screen);

            while screen.wizard.step() != SetupStep::Done {
                screen.wizard.next();
            }
            let summary = |screen: &mut Screen, theme: &str| {
                let start = format!("{theme} · ");
                drawn_texts(screen)
                    .iter()
                    .any(|text| text.starts_with(&start))
            };
            assert!(summary(&mut screen, "ocean"), "{case}");
            let ticket = screen
                .wizard
                .commit(&mut HeldOwner(settings.clone()), |_| {})
                .expect("the save is accepted");
            let (done, wait) = pair(std::sync::Arc::new(|| {}));
            screen.wait = Some((ticket, wait));

            let ocean = tasty_themes::themes_dir().unwrap().join_local("ocean.toml");
            std::fs::remove_file(ocean).unwrap();
            finish_removal(Ok(Finished::Removed));
            // 결과를 거두는 화면과 그다음 화면 모두 저장을 기다린다.
            for _ in 0..2 {
                assert!(summary(&mut screen, "ocean"), "{case}");
                assert!(screen.wizard.is_pending(), "{case}");
                assert_eq!(screen.wizard.preview().appearance.theme, "ocean", "{case}");
                assert!(screen.error.is_none(), "{case}: {:?}", screen.error);
            }

            done.finish(outcome);
            let ctx = tasty_egui_theme::new_context();
            assert!(screen.advance_reopened(&ctx).is_none(), "{case}");
            assert!(!screen.wizard.is_pending(), "{case}");
            assert!(summary(&mut screen, LATTE), "{case}");
            assert_eq!(screen.wizard.preview().appearance.theme, LATTE, "{case}");
            while screen.wizard.step() != SetupStep::Appearance {
                screen.wizard.back();
            }
            selected_card_matches_the_wizard(&mut screen);
            assert_eq!(screen.wizard.preview().appearance.theme, LATTE, "{case}");

            // 되돌리기는 한 번뿐이다. 다시 고른 테마를 덮지 않는다.
            screen.edit(SetupEdit::Theme(MOCHA.into()));
            selected_card_matches_the_wizard(&mut screen);
            assert_eq!(screen.wizard.preview().appearance.theme, MOCHA);
        }
    }

    /// 첫 실행을 제거 중인 테마로 완료하면 제거가 끝난 뒤에 저장한다. 파일이 없어졌으면 앞서 고른 테마가, 사용자가 고쳐
    /// 파일이 남았으면 고른 테마가 저장된다. 기다리는 동안 뒤로 가면 저장하지 않는다.
    #[test]
    fn finishing_the_first_run_waits_for_the_removal_of_the_picked_theme() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "finishing_the_first_run_waits_for_the_removal_of_the_picked_theme",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let ocean = tasty_themes::themes_dir().unwrap().join_local("ocean.toml");
        for case in ["gone", "kept", "back"] {
            write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
            let saved = |services: &crate::app::services::AppServices| {
                let settings = services.latest_settings()?;
                Some(settings.appearance.theme.clone())
            };
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings_in(MOCHA));
            screen.edit(SetupEdit::Theme(LATTE.into()));
            let at_start = screen.wizard.preview().appearance;
            let hub = screen.hub.as_mut().expect("hub area");
            let finish_removal = hub.begin_removal("ocean", &at_start);
            screen.finish_for_test(Some("ocean"));
            for _ in 0..2 {
                drawn_texts(&mut screen);
                assert!(screen.drive(&mut services).is_none(), "{case}");
                assert_eq!(saved(&services), None, "{case}");
                assert!(!screen.busy(), "{case}");
                // 남은 입력이 있으면 호출부가 화면을 쉬지 않고 다시 그린다.
                assert_eq!(screen.action, SetupAction::None, "{case}");
            }
            if case == "back" {
                screen.action = SetupAction::Back;
                assert!(screen.drive(&mut services).is_none());
                assert_eq!(screen.wizard.step(), SetupStep::Plugins);
            }
            if case != "kept" {
                std::fs::remove_file(&ocean).unwrap();
            }
            finish_removal(Ok(Finished::Removed));
            drawn_texts(&mut screen);
            assert!(screen.drive(&mut services).is_none(), "{case}");
            let expected = match case {
                "gone" => Some(LATTE),
                "kept" => Some("ocean"),
                _ => None,
            };
            assert_eq!(saved(&services).as_deref(), expected, "{case}");
            assert_eq!(screen.wizard.is_pending(), expected.is_some(), "{case}");
        }
    }

    /// 기다리는 첫 실행에서 뒤로를 누르고 있는 동안 제거가 끝나도 완료하지 않고, 떼면 앞 단계로 간다. 버튼이 아닌 곳을
    /// 눌렀으면 뗀 뒤에 완료한다.
    #[test]
    fn a_waiting_first_run_does_not_finish_while_a_button_is_held() {
        use crate::view::plugins::ui::text_probe::visible_text_rects;
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_waiting_first_run_does_not_finish_while_a_button_is_held",
        ) {
            return;
        }
        tasty_i18n::init("en");
        let _home = crate::test_support::IsolatedHome::new();
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        for back in [true, false] {
            write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings_in(MOCHA));
            screen.edit(SetupEdit::Theme(LATTE.into()));
            let at_start = screen.wizard.preview().appearance;
            let hub = screen.hub.as_mut().expect("hub area");
            let finish_removal = hub.begin_removal("ocean", &at_start);
            screen.finish_for_test(Some("ocean"));
            let ctx = tasty_egui_theme::new_context();
            let mut pass = |screen: &mut Screen, events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_pass(raw, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
                    });
                });
                out.textures_delta.clear();
                assert!(screen.drive(&mut services).is_none());
                let theme = |s: &Settings| s.appearance.theme.clone();
                (out, services.latest_settings().map(theme))
            };
            pass(&mut screen, Vec::new());
            let (out, _) = pass(&mut screen, Vec::new());
            let at = if back {
                visible_text_rects(&out, area)
                    .iter()
                    .find(|(text, _)| text == t("setup.back"))
                    .expect("the back button")
                    .1
                    .center()
            } else {
                egui::pos2(2.0, 2.0)
            };
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            pass(&mut screen, vec![egui::Event::PointerMoved(at)]);
            pass(&mut screen, vec![button(true)]);
            let ocean = tasty_themes::themes_dir().unwrap().join_local("ocean.toml");
            std::fs::remove_file(ocean).unwrap();
            finish_removal(Ok(Finished::Removed));
            for _ in 0..3 {
                assert_eq!(pass(&mut screen, Vec::new()).1, None, "back {back}");
            }
            let (_, saved) = pass(&mut screen, vec![button(false)]);
            let expected = (!back).then_some(LATTE);
            assert_eq!(saved.as_deref(), expected, "back {back}");
            if back {
                assert_eq!(screen.wizard.step(), SetupStep::Plugins);
                assert_eq!(pass(&mut screen, Vec::new()).1, None);
            }
        }
    }

    /// 기다리는 첫 실행을 누른 채 창 포커스를 잃거나 포인터가 사라져 뗌이 오지 않아도, 제거가 끝나면 완료한다.
    #[test]
    fn a_waiting_first_run_finishes_when_the_release_never_comes() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_waiting_first_run_finishes_when_the_release_never_comes",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        for (lost, focused) in [
            (egui::Event::WindowFocused(false), false),
            (egui::Event::PointerGone, true),
        ] {
            write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings_in(MOCHA));
            screen.edit(SetupEdit::Theme(LATTE.into()));
            let at_start = screen.wizard.preview().appearance;
            let hub = screen.hub.as_mut().expect("hub area");
            let finish_removal = hub.begin_removal("ocean", &at_start);
            screen.finish_for_test(Some("ocean"));
            let ctx = tasty_egui_theme::new_context();
            let mut pass = |focused: bool, events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    focused,
                    events,
                    ..Default::default()
                };
                // 이유: 저장된 설정만 본다. 그린 결과는 다른 시험이 본다.
                ctx.run_pass(raw, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
                    });
                })
                .textures_delta
                .clear();
                assert!(screen.drive(&mut services).is_none());
                let theme = |s: &Settings| s.appearance.theme.clone();
                services.latest_settings().map(theme)
            };
            let at = egui::pos2(2.0, 2.0);
            pass(true, vec![egui::Event::PointerMoved(at)]);
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            };
            pass(true, vec![press]);
            assert_eq!(pass(focused, vec![lost.clone()]), None, "{lost:?}");
            let ocean = tasty_themes::themes_dir().unwrap().join_local("ocean.toml");
            std::fs::remove_file(ocean).unwrap();
            finish_removal(Ok(Finished::Removed));
            let saved = pass(focused, Vec::new());
            assert_eq!(saved.as_deref(), Some(LATTE), "{lost:?}");
        }
    }

    /// 뗌을 잃은 왼쪽 누름은 다른 버튼을 눌렀다 떼도 누르고 있는 것으로 돌아오지 않는다. 잃은 것과 다른 버튼의 누름이 한
    /// 패스에 모여도 같다.
    #[test]
    fn a_lost_press_stays_lost_after_another_button_is_clicked() {
        let button = |button, pressed| egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        use egui::PointerButton::{Primary, Secondary};
        let back = egui::Event::PointerMoved(egui::pos2(5.0, 5.0));
        for lost in [egui::Event::PointerGone, egui::Event::WindowFocused(false)] {
            for passes in [
                vec![
                    vec![lost.clone()],
                    vec![back.clone(), button(Secondary, true)],
                ],
                vec![vec![lost.clone(), back.clone(), button(Secondary, true)]],
            ] {
                let ctx = tasty_egui_theme::new_context();
                let held = |events: Vec<egui::Event>| {
                    let mut held = None;
                    let raw = egui::RawInput {
                        events,
                        ..Default::default()
                    };
                    // 이유: 판정만 본다. 그리는 것이 없다.
                    ctx.run_pass(raw, |ctx| held = Some(pointer_held(ctx)))
                        .textures_delta
                        .clear();
                    held.expect("the pass ran")
                };
                assert!(held(vec![back.clone(), button(Primary, true)]));
                let after: Vec<bool> = passes.into_iter().map(&held).collect();
                assert_eq!(after.last(), Some(&true), "{lost:?}");
                assert!(!held(vec![button(Secondary, false)]), "{lost:?} {after:?}");
                assert!(held(vec![button(Primary, true)]), "{lost:?}");
                assert!(!held(vec![button(Primary, false)]), "{lost:?}");
            }
        }
    }

    /// 되돌아갈 dune의 파일도 없어졌으면 첫 실행도 Mocha로 그리고 저장한다.
    #[test]
    fn the_first_run_falls_back_when_the_earlier_theme_is_gone_too() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "the_first_run_falls_back_when_the_earlier_theme_is_gone_too",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("mocha", tasty_themes::MOCHA_TOML_TEXT);
        for opened in [MOCHA, "dune"] {
            write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
            write_theme("dune", "[palette]\ncrust = \"#405060\"\n");
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings_in(opened));
            screen.edit(SetupEdit::Theme("dune".into()));
            let at_start = screen.wizard.preview().appearance;
            let hub = screen.hub.as_mut().expect("hub area");
            let finish_removal = hub.begin_removal("ocean", &at_start);
            screen.edit(SetupEdit::Theme("ocean".into()));
            let dir = tasty_themes::themes_dir().unwrap();
            for id in ["ocean", "dune"] {
                std::fs::remove_file(dir.join_local(format!("{id}.toml"))).unwrap();
            }
            finish_removal(Ok(Finished::Removed));
            drawn_texts(&mut screen);
            assert_eq!(screen.wizard.preview().appearance.theme, MOCHA, "{opened}");
            selected_card_matches_the_wizard(&mut screen);
            screen.finish_for_test(None);
            assert!(screen.drive(&mut services).is_none(), "{opened}");
            let saved = services.latest_settings().expect("the finish is saved");
            assert_eq!(saved.appearance.theme, MOCHA, "{opened}");
        }
    }

    /// 첫 실행은 고른 테마의 id와 함께 그 테마의 색과 밝기를 저장한다. 연 때의 테마를 그대로 두었으면 고친 색을 남기고,
    /// 여는 동안 업데이트한 기본색을 넣는다.
    #[test]
    fn the_first_run_saves_the_colors_of_the_theme_it_shows() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "the_first_run_saves_the_colors_of_the_theme_it_shows",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let mut failed = Vec::new();
        for (opened, picked) in [
            (MOCHA, Some(LATTE)),
            (MOCHA, Some("ocean")),
            ("ocean", None),
        ] {
            write_theme("ocean", "is_light = true\n[palette]\ncrust = \"#102331\"\n");
            let mut settings = settings_in(opened);
            settings.appearance.theme_overrides.blue = Some(settings.appearance.theme_base.red);
            let own = settings.appearance.theme_overrides.clone();
            let mut expected = settings.appearance.clone();
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
            let mut screen = Screen::new(WizardOrigin::FirstRun, settings);
            if picked.is_none() {
                write_theme("ocean", "is_light = true\n[palette]\ncrust = \"#405060\"\n");
                end_hub_change(&mut screen, Ok(Finished::Installed("ocean".into())));
            }
            screen.finish_for_test(picked);
            drawn_texts(&mut screen);
            assert!(screen.drive(&mut services).is_none());
            let saved = services.latest_settings().expect("the finish is saved");
            let saved = &saved.appearance;
            let theme = picked.unwrap_or(opened);
            assert_eq!(saved.theme, theme);
            // 테마 파일에 없는 색은 설정 창에서 고를 때처럼 앞 값을 남긴다.
            tasty_themes::apply_theme(&mut expected, theme);
            if picked.is_none() {
                expected.theme_overrides = own;
            }
            let colors = |it: &AppearanceSettings| {
                format!(
                    "{:?} {:?} {:?}",
                    it.theme_is_light, it.theme_base, it.theme_overrides
                )
            };
            if colors(saved) != colors(&expected) {
                failed.push(format!("{opened} to {theme}"));
            }
        }
        assert!(failed.is_empty(), "saved with other colors: {failed:?}");
    }

    /// 첫 저장만 실패하는 저장소.
    struct FailsFirst(std::sync::atomic::AtomicBool);

    impl tasty_settings::SettingsStorage for FailsFirst {
        fn load(&self) -> Settings {
            Settings::default()
        }
        fn save(&self, _: &Settings) -> anyhow::Result<()> {
            if self.0.swap(false, std::sync::atomic::Ordering::SeqCst) {
                anyhow::bail!("disk full");
            }
            Ok(())
        }
    }

    /// 첫 실행은 마법사가 보인 테마와 색을 저장한다. 앞 저장이 실패하면 그 시도의 설정은 제출한 설정으로 남지 않는다. 테마
    /// 밖의 값은 최신 설정의 것을 지킨다.
    #[test]
    fn the_first_run_saves_the_theme_it_shows_after_a_failed_save() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "the_first_run_saves_the_theme_it_shows_after_a_failed_save",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
        let mut opened = settings_in(MOCHA);
        opened.appearance.theme_overrides.blue = Some(opened.appearance.theme_base.red);
        let theme = |it: &AppearanceSettings| {
            format!(
                "{} {:?} {:?} {:?}",
                it.theme, it.theme_is_light, it.theme_base, it.theme_overrides
            )
        };
        let mut failed = Vec::new();
        for (fails_with, picked) in [
            (Some(LATTE), Some("ocean")),
            (Some(LATTE), Some(MOCHA)),
            (None, None),
        ] {
            let case = format!("{fails_with:?} then {picked:?}");
            let storage = FailsFirst(fails_with.is_some().into());
            let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core_builder()
                .with_settings_storage(std::sync::Arc::new(storage))
                .build()
                .expect("test AppServices");
            let mut screen = Screen::new(WizardOrigin::FirstRun, opened.clone());
            screen.edit(SetupEdit::FontSize(21.0));
            let mut latest = opened.clone();
            if fails_with.is_some() {
                screen.finish_for_test(fails_with);
                drawn_texts(&mut screen);
                assert!(screen.drive(&mut services).is_none(), "{case}");
                crate::intent::headless::settle_settings_saves(&mut services);
                assert!(screen.drive(&mut services).is_none(), "{case}");
                assert!(screen.error.is_some() && !screen.busy(), "{case}");
                assert!(
                    services.latest_settings().is_none(),
                    "{case}: a failed save must not stay as the submitted settings"
                );
            }
            latest.appearance.tab_width = 321.0;
            services.submit_settings_save(latest, None, None);

            let mut expected = opened.appearance.clone();
            if let Some(other) = picked.filter(|picked| *picked != MOCHA) {
                tasty_themes::apply_theme(&mut expected, other);
            }
            screen.finish_for_test(picked);
            drawn_texts(&mut screen);
            let shown = screen.wizard.preview().appearance;
            let shown = screen.theme_look(&shown, &shown.theme);
            assert_eq!(theme(&shown), theme(&expected), "{case}");
            assert!(screen.drive(&mut services).is_none(), "{case}");
            crate::intent::headless::settle_settings_saves(&mut services);
            let saved = screen.drive(&mut services).expect("the finish is saved");
            assert_eq!(saved.appearance.tab_width, 321.0, "{case}");
            assert_eq!(saved.appearance.default_font.font_size, 21.0, "{case}");
            if theme(&saved.appearance) != theme(&expected) {
                failed.push(format!("{case} saved {}", saved.appearance.theme));
            }
        }
        assert!(failed.is_empty(), "saved another theme: {failed:?}");
    }

    /// 제거하던 스레드가 결과 없이 죽어도 첫 실행 화면을 깨워, 입력이 없어도 완료가 이어진다.
    #[test]
    fn a_worker_that_dies_lets_the_first_run_finish() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_worker_that_dies_lets_the_first_run_finish",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        write_theme("ocean", "[palette]\ncrust = \"#102331\"\n");
        let mut services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
        let mut screen = Screen::new(WizardOrigin::FirstRun, settings_in(MOCHA));
        let at_start = screen.wizard.preview().appearance;
        let ctx = tasty_egui_theme::new_context();
        let (tx, repaints) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |_| tx.send(()).expect("the test listens"));
        let hub = screen.hub.as_mut().expect("hub area");
        let die = hub.begin_crashing_removal("ocean", &at_start, &ctx);
        screen.finish_for_test(Some("ocean"));
        drawn_texts(&mut screen);
        assert!(screen.drive(&mut services).is_none());
        assert!(services.latest_settings().is_none());
        die.send(()).expect("the worker waits");
        repaints
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the first-run screen is redrawn");
        drawn_texts(&mut screen);
        assert!(screen.drive(&mut services).is_none());
        let saved = services.latest_settings().expect("the finish is saved");
        assert_eq!(saved.appearance.theme, "ocean");
    }

    /// 첫 실행에서 시작한 제거는 마법사가 닫힌 뒤에 연 설정 창도 안다.
    #[test]
    fn a_removal_left_by_the_first_run_is_known_to_a_later_window() {
        let _home = crate::test_support::IsolatedHome::new();
        let mut settings = settings_in(MOCHA);
        let mut screen = Screen::new(WizardOrigin::FirstRun, settings.clone());
        let hub = screen.hub.as_mut().expect("hub area");
        let _finish_removal = hub.begin_removal("ocean", &settings.appearance);
        drop(screen);
        settings.appearance.theme = "ocean".into();
        let later = HubThemes::new(MOCHA).expect("hub area");
        assert!(later.is_removing(&settings.appearance.theme));
    }

    /// 고른 테마는 마법사에만 쓰고, 설정 창이 이어 쓰는 egui 스타일과 앱 테마는 그대로 둔다.
    #[test]
    fn drawing_a_picked_theme_leaves_the_host_style_and_the_app_theme_alone() {
        fn fills(shape: &egui::Shape, out: &mut Vec<egui::Color32>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| fills(s, out)),
                egui::Shape::Rect(rect) => out.push(rect.fill),
                _ => {}
            }
        }
        let app = crate::theme::theme().clone();
        let other = if app.is_light { MOCHA } else { LATTE };
        for origin in [WizardOrigin::Reopen, WizardOrigin::FirstRun] {
            let mut screen = Screen::new(origin, Settings::default());
            screen.edit(SetupEdit::Theme(other.into()));
            screen.wizard.next();
            assert_eq!(screen.wizard.step(), SetupStep::Appearance);
            let drawn = screen.wizard_theme(&app);
            assert_ne!(drawn.is_light, app.is_light);
            let ctx = tasty_egui_theme::new_context();
            tasty_egui_theme::apply_theme_to_egui(&app, &ctx);
            let before = ctx.global_style();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
                });
            });
            out.textures_delta.clear();
            assert!(
                *ctx.global_style() == *before,
                "the host style must be restored"
            );
            assert_eq!(crate::theme::theme().is_light, app.is_light);
            let mut painted = Vec::new();
            for clipped in &out.shapes {
                fills(&clipped.shape, &mut painted);
            }
            let ground = if origin == WizardOrigin::Reopen {
                drawn.bg_panel()
            } else {
                drawn.bg_app()
            };
            assert!(painted.contains(&ground.to_egui()));
        }
    }
}
