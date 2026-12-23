//! The same picker and confirmation used by the display window menu.
use crate::catalog::icons;
use crate::i18n::{t, t_fmt};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{DisplayRow, display_picker as picker};

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let rows = [
        (1, "Editor", "~/workspace", false, false),
        (2, "Logs", "", true, false),
        (3, "Build", "", false, true),
    ]
    .map(|(id, name, path, open, busy)| DisplayRow {
        id,
        name: name.into(),
        subtitle: path.into(),
        open,
        busy,
        deletable: true,
    });
    for (index, items) in [&rows[..0], &rows[..], &rows[..]].into_iter().enumerate() {
        ui.push_id(index, |ui| {
            let id = ui.scope_id().with("delete");
            let mut delete = ui
                .data(|d| d.get_temp(id))
                .unwrap_or((index == 2).then_some(1));
            ui.allocate_ui(egui::vec2(theme.info_modal_width().value(), 260.), |ui| {
                ui.vertical_centered(|ui| ui.strong(t("display_window.list_title")));
                // 갤러리에서는 확인 화면만 전환하고 실제 창을 열거나 삭제하지 않는다.
                let _ = picker(ui, theme, items, &mut delete, t, t_fmt, |ui, rect, c| {
                    icons::TRASH.image(rect.height(), c).paint_at(ui, rect)
                });
            });
            ui.data_mut(|d| d.insert_temp(id, delete));
        });
    }
}
