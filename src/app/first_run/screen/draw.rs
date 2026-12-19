use super::super::{plugins_step::AuthState, wizard::SetupEdit};
use super::{Finished, HubThemes, Screen, SetupAction, SetupStep, WizardOrigin, t, t_fmt};
use egui::Ui;
use tasty_host_plugin::install_approval::AuthResult;
use tasty_settings::{KeybindingSettings, ShellIntegrationStatus, ShellPathStatus};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Ground, Input, SetupPanel, checkbox, hub_themes_rule, setup_choice, setup_theme_card,
    setup_wizard_panel, setup_wizard_size,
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

impl Screen {
    pub fn draw(&mut self, ui: &mut Ui) {
        self.poll_hub();
        let th = crate::theme::theme();
        let area = ui.available_rect_before_wrap();
        let rect =
            egui::Rect::from_center_size(area.center(), setup_wizard_size(&th).min(area.size()));
        if self.wizard.origin() == WizardOrigin::Reopen {
            ui.painter().rect_filled(area, 0.0, th.scrim().to_egui());
            let frame = egui::Frame::new()
                .fill(th.bg_panel().to_egui())
                .stroke(egui::Stroke::new(
                    th.border_width.value(),
                    th.border_frame().to_egui(),
                ))
                .corner_radius(th.corner_radius.value())
                .shadow(th.shadow_modal().to_egui());
            ui.painter().add(frame.paint(rect));
        }
        let mut panel = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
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
                super::PluginJob::Install if self.os_auth.approved() => t("plugin_auth.installing"),
                super::PluginJob::Install => t("plugin_auth.waiting"),
            })
        } else if install && !self.os_auth.approved() {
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
    /// 끝난 테마 설치·제거를 거둔다. 설치한 테마는 바로 고른다.
    fn poll_hub(&mut self) {
        let Some(finished) = self.hub.as_mut().and_then(HubThemes::poll) else {
            return;
        };
        self.themes = None;
        if let Finished::Installed(theme) = finished
            && !self.wizard.is_pending()
        {
            self.edit(SetupEdit::Theme(theme));
        }
    }
    fn appearance(&mut self, ui: &mut Ui, th: &Theme) {
        let mut appearance = self.wizard.preview().appearance;
        ui.label(t("setup.theme_label"));
        let themes = self.themes.get_or_insert_with(theme_choices);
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
        let preview = themes
            .iter()
            .find(|choice| choice.id == appearance.theme)
            .unwrap_or(&themes[0]);
        self.settings_ui
            .get_or_insert_with(|| Box::new(crate::settings_ui::SettingsUiState::new()))
            .draw_setup_font(ui, &mut appearance, &preview.theme);
        if let Some(hub) = &mut self.hub {
            // 줄 사이 간격과 합쳐 선 위아래로 spacing_md를 둔다.
            let gap = (th.spacing_md - th.setup_gap()).value();
            ui.add_space(gap);
            hub_themes_rule(ui, th);
            ui.add_space(gap);
            let heading = egui::RichText::new(t("hub.themes.title"));
            hub.show(ui, th, heading, &appearance.theme);
        }
        if let Some(id) = picked {
            self.edit(SetupEdit::Theme(id));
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

/// 내장 테마 둘과 테마 폴더의 나머지 테마. 첫 실행에는 폴더가 비어 있으므로 내장 테마는 앱에 든 것을 쓴다.
fn theme_choices() -> Vec<ThemeChoice> {
    let builtin = [
        (
            tasty_themes::BUILTIN_MOCHA_ID,
            "settings.appearance.theme.dark",
            tasty_themes::MOCHA_TOML_TEXT,
        ),
        (
            tasty_themes::BUILTIN_LATTE_ID,
            "settings.appearance.theme.light",
            tasty_themes::LATTE_TOML_TEXT,
        ),
    ];
    let mut choices = builtin
        .map(|(id, label, text)| {
            let file = tasty_themes::ThemeFile::parse(text).expect("embedded theme");
            ThemeChoice {
                id: id.to_owned(),
                label: t(label).to_owned(),
                theme: theme_sample(&file),
            }
        })
        .into_iter()
        .collect::<Vec<_>>();
    choices.extend(
        tasty_themes::scan_themes()
            .into_iter()
            .filter(|entry| builtin.iter().all(|(id, ..)| *id != entry.id))
            .map(|entry| ThemeChoice {
                theme: theme_sample(&entry.file),
                id: entry.id,
                label: entry.label,
            }),
    );
    choices
}

fn theme_sample(file: &tasty_themes::ThemeFile) -> Theme {
    let (partial, light) = file.to_partial();
    let mut colors = tasty_themes::mocha_fallback_colors();
    colors.apply_partial(&partial);
    Theme::with_colors(colors, light.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::super::super::bundle::Bundle;
    use super::*;
    use crate::settings::{PluginSettingValue, Settings};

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
        let ctx = egui::Context::default();
        let advance = |s: &mut Screen, action| {
            s.action = action;
            assert!(s.advance_reopened(&ctx).is_none());
        };
        let draw = |s: &mut Screen| {
            drop(ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| s.review(ui));
            }));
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

    /// 이 창에서 인증에 성공한 뒤에는 설치 버튼 옆에 시스템 확인을 안내하지 않는다.
    #[test]
    fn an_approved_window_does_not_announce_a_system_confirmation() {
        use crate::view::plugins::ui::text_probe::visible_text_rects;
        use tasty_host_plugin::install_approval::{Operation, Origin, Request};
        use tasty_utils::local_path::LocalPathExt as _;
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
            let ctx = egui::Context::default();
            let mut found = false;
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                };
                let out = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| screen.draw(ui));
                });
                found = visible_text_rects(&out, rect)
                    .iter()
                    .any(|(text, _)| text == t(key));
            }
            found
        };
        assert!(shows(&mut screen, "plugin_auth.needs_confirm"));
        assert!(shows(&mut screen, "setup.plugins_install"));
        let request = Request::new(
            Operation::Install,
            Origin::Host,
            [("a".into(), "1".into())].into(),
        );
        screen
            .os_auth_grant()
            .authorize(request, |r| r.finish(AuthResult::Approved));
        assert!(!shows(&mut screen, "plugin_auth.needs_confirm"));
        assert!(shows(&mut screen, "setup.plugins_install"));
        let (_tx, rx) = std::sync::mpsc::channel();
        screen.loading = Some((super::super::PluginJob::Install, rx));
        assert!(shows(&mut screen, "plugin_auth.installing"));
        assert!(!shows(&mut screen, "plugin_auth.waiting"));
    }
}
