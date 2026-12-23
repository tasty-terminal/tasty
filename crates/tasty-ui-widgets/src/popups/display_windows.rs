//! Display picker shared by the host and gallery. A delete is confirmed only for a still-closed row.
use crate::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use tasty_type_appearance::theme::Theme;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayRow<I> {
    pub id: I,
    pub name: String,
    pub subtitle: String,
    pub open: bool,
    pub busy: bool,
    /// 지울 수 있는 줄인가. 아니면 지우기 버튼을 그리지 않는다.
    pub deletable: bool,
}

pub enum Choice<I> {
    New,
    Open(I),
    Delete(I),
}
pub fn picker<I: Copy + Eq + std::hash::Hash + std::fmt::Debug>(
    ui: &mut egui::Ui,
    th: &Theme,
    rows: &[DisplayRow<I>],
    delete: &mut Option<I>,
    t: fn(&'static str) -> &'static str,
    t_fmt: fn(&'static str, &str) -> String,
    trash: impl Fn(&mut egui::Ui, egui::Rect, egui::Color32),
) -> Option<Choice<I>> {
    let mut result = None;
    egui::Frame::new()
        .inner_margin(th.spacing_md.value())
        .show(ui, |ui| {
            if let Some(row) = rows
                .iter()
                .find(|row| *delete == Some(row.id) && row.deletable && !row.open && !row.busy)
            {
                ui.strong(t("display_window.delete_title"));
                ui.label(t_fmt("display_window.delete_body", &row.name));
                ui.horizontal(|ui| {
                    if Button::new(t("button.cancel"))
                        .variant(ButtonVariant::Secondary)
                        .show(ui, th)
                        .clicked()
                    {
                        *delete = None;
                    }
                    if Button::new(t("display_window.delete_confirm"))
                        .variant(ButtonVariant::Danger)
                        .show(ui, th)
                        .clicked()
                    {
                        result = Some(Choice::Delete(row.id));
                        *delete = None;
                    }
                });
                return;
            }
            *delete = None;
            let available =
                ui.available_height() - th.kb_record_height().value() - th.spacing_md.value();
            egui::ScrollArea::vertical()
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .max_height(available.max(0.))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if rows.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.strong(t("display_window.list_empty_title"));
                            ui.label(t("display_window.list_empty_body"));
                        });
                    }
                    for row in rows {
                        ui.push_id(row.id, |ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), 42.),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if row.deletable {
                                        let trash = IconButton::new()
                                            .variant(IconButtonVariant::Ghost)
                                            .size(ControlSize::Sm)
                                            .enabled(!row.open && !row.busy)
                                            .show(ui, th, &trash);
                                        if trash
                                            .on_disabled_hover_text(t(
                                                "display_window.list_delete_disabled",
                                            ))
                                            .on_hover_text(t("display_window.list_delete"))
                                            .clicked()
                                        {
                                            *delete = Some(row.id);
                                        }
                                    }
                                    let action = if row.open {
                                        t("display_window.list_show")
                                    } else {
                                        t("display_window.list_open")
                                    };
                                    if Button::new(action)
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Sm)
                                        .enabled(!row.busy)
                                        .show(ui, th)
                                        .clicked()
                                    {
                                        result = Some(Choice::Open(row.id));
                                    }
                                    if row.open {
                                        ui.weak(t("display_window.list_state_open"));
                                    }
                                    if row.subtitle.is_empty() {
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(egui::Label::new(&row.name).truncate());
                                            },
                                        );
                                        return;
                                    }
                                    ui.vertical(|ui| {
                                        ui.add(egui::Label::new(&row.name).truncate());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&row.subtitle)
                                                    .monospace()
                                                    .small()
                                                    .weak(),
                                            )
                                            .truncate(),
                                        );
                                    });
                                },
                            );
                            ui.separator();
                        });
                    }
                });
            if Button::new(t("display_window.new"))
                .variant(ButtonVariant::Secondary)
                .show(ui, th)
                .clicked()
            {
                result = Some(Choice::New);
            }
        });
    result
}
