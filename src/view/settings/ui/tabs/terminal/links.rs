use super::*;
use tasty_settings::link_handlers::LinkHandler;

pub(super) fn draw(ui: &mut egui::Ui, rules: &mut Vec<LinkHandler>) {
    let th = crate::theme::theme();
    settings_info_note(ui, &th, t("settings.terminal.links_help"));
    let mut remove = None;
    for (i, rule) in rules.iter_mut().enumerate() {
        ui.push_id(("link_handler", i), |ui| {
            let schemes = SettingsRow::new(t("settings.terminal.links_schemes"));
            let category = SettingsRow::new(t("settings.terminal.links_category"));
            let workspace = SettingsRow::new(t("settings.terminal.links_workspace"));
            let action = SettingsRow::new(t("settings.terminal.links_action"));
            let program = SettingsRow::new(t("settings.terminal.links_path"));
            let label = SettingsRow::new(t("settings.terminal.links_label"));
            let col = settings_label_column(
                ui,
                &th,
                [&schemes, &category, &workspace, &action, &program, &label],
            );
            schemes.show(ui, &th, col, |ui| field(ui, &mut rule.schemes));
            category.show(ui, &th, col, |ui| field(ui, &mut rule.category));
            workspace.show(ui, &th, col, |ui| field(ui, &mut rule.workspace));
            action.show(ui, &th, col, |ui| {
                choice_select(
                    ui,
                    &th,
                    "link_action",
                    &mut rule.action,
                    &[
                        Choice {
                            value: "system",
                            label: t("terminal_context_menu.link_system"),
                        },
                        Choice {
                            value: "ask",
                            label: t("settings.terminal.links_ask"),
                        },
                        Choice {
                            value: "clipboard",
                            label: t("terminal_context_menu.link_address"),
                        },
                        Choice {
                            value: "program",
                            label: t("settings.terminal.links_program"),
                        },
                    ],
                    th.field_width_md,
                );
            });
            if rule.action == "program" {
                program.show(ui, &th, col, |ui| field(ui, &mut rule.program));
                label.show(ui, &th, col, |ui| field(ui, &mut rule.label));
            }
            if Button::new(t("settings.file_handler.common.remove"))
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .show(ui, &th)
                .clicked()
            {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        rules.remove(i);
    }
    if Button::new(t("settings.terminal.links_add"))
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .show(ui, &th)
        .clicked()
    {
        rules.push(LinkHandler::default());
    }
}

fn field(ui: &mut egui::Ui, value: &mut String) {
    ui.add(tasty_egui_theme::TextField::new(
        egui::TextEdit::singleline(value),
    ));
}

#[test]
fn link_action_add_choose_program_and_remove() {
    use crate::view::settings::ui::select_probe as probe;
    let ctx = tasty_egui_theme::new_context();
    let mut rules = vec![];
    let mut show = |ui: &mut egui::Ui| draw(ui, &mut rules);
    let out = probe::frame(&ctx, &mut show);
    let add = probe::text_rects(&out, t("settings.terminal.links_add"))[0];
    probe::click(&ctx, add.center(), &mut show);
    let out = probe::pick(
        &ctx,
        &mut show,
        t("terminal_context_menu.link_system"),
        t("settings.terminal.links_program"),
    );
    assert!(!probe::text_rects(&out, t("settings.terminal.links_path")).is_empty());
    let remove = probe::text_rects(&out, t("settings.file_handler.common.remove"))[0];
    probe::click(&ctx, remove.center(), &mut show);
    assert!(rules.is_empty());
}
