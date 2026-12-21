//! 자동 실행 조건이 없는 스크립트를 덮어쓰는 확인 화면.
use crate::catalog::{
    spec::{self, StageVariant},
    widgets::dialog as kit,
};
use crate::i18n::t;
use tasty_type_appearance::theme::Theme;

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        kit::frame_card(
            ui,
            theme,
            theme.graph_child_popup_width(),
            kit::panel_fill(theme),
            |ui| {
                ui.heading("Reload panes");
                ui.label("script · 1.0.0 · Tasty");
                ui.label("scripts/reload-panes.lua");
                ui.strong(t("hub.install.warning"));
                ui.label("None");
                let mut overwrite = ui.data(|d| d.get_temp(ui.scope_id())).unwrap_or(false);
                ui.checkbox(&mut overwrite, t("hub.install.overwrite"));
                ui.data_mut(|d| d.insert_temp(ui.scope_id(), overwrite));
                ui.horizontal(|ui| {
                    let _cancel = ui.button(t("hub.install.cancel"));
                    ui.add_enabled(overwrite, egui::Button::new(t("hub.install.accept")));
                });
            },
        );
    });
}
