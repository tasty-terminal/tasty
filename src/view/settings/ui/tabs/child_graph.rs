//! Misc › Child graph. 자식 그래프가 처음부터 전체 트리를 보일지 정한다.

use crate::i18n::t;
use crate::settings::Settings;
use tasty_ui_widgets::{SettingsRow, settings_label_column, vspace};

pub fn draw_child_graph_tab(ui: &mut egui::Ui, settings: &mut Settings) {
    let th = crate::theme::theme();
    vspace(ui, th.spacing_sm);
    let row = SettingsRow::new(t("settings.child_graph.show_full_tree"))
        .hint(t("settings.child_graph.show_full_tree_desc"));
    let col = settings_label_column(ui, &th, [&row]);
    row.show(ui, &th, col, |ui| {
        tasty_ui_widgets::switch(
            ui,
            &th,
            &mut settings.child_graph.show_full_tree,
            None,
            true,
        );
    });
}
