//! Queue and history share the thumbnail frame and order captions with the app.
use crate::catalog::{
    spec::{self, StageVariant},
    widgets::dialog,
};
use tasty_i18n::t;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, capture_tile_size, paint_capture_tile};

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        dialog::frame_card_popover(
            ui,
            theme,
            theme.capq_popup_width(),
            theme.bg_panel().into(),
            |ui| {
                egui::Frame::new()
                    .inner_margin(theme.capq_pad().value())
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(theme.capq_gap().value());
                        ui.strong(t("screenshot_queue.title"));
                        for (name, count, queued) in [
                            ("screenshot_queue.queue_heading", 3, true),
                            ("screenshot_queue.history_heading", 2, false),
                        ] {
                            let suffix = if queued {
                                count.to_string()
                            } else {
                                format!("{count} / 10")
                            };
                            ui.label(format!("{}  {suffix}", t(name)));
                            ui.horizontal(|ui| {
                                for idx in 1..=count {
                                    let (rect, response) = ui.allocate_exact_size(
                                        capture_tile_size(theme),
                                        egui::Sense::hover(),
                                    );
                                    let caption = if queued {
                                        idx.to_string()
                                    } else {
                                        String::new()
                                    };
                                    let bed = paint_capture_tile(
                                        ui,
                                        theme,
                                        rect,
                                        response.hovered() || (queued && idx == 2),
                                        &caption,
                                    );
                                    ui.painter().rect_filled(bed, 0., theme.bg_panel());
                                    for row in 1..=4 {
                                        let origin = bed.min
                                            + egui::vec2(
                                                theme.capq_gap().value(),
                                                row as f32 * bed.height() / 6.,
                                            );
                                        let width =
                                            bed.width() * (0.3 + 0.1 * ((idx + row) % 5) as f32);
                                        ui.painter().line_segment(
                                            [origin, origin + egui::vec2(width, 0.)],
                                            egui::Stroke::new(
                                                theme.capq_drop_mark_width().value(),
                                                if row == 1 {
                                                    theme.accent_primary()
                                                } else {
                                                    theme.text_secondary()
                                                },
                                            ),
                                        );
                                    }
                                }
                            });
                        }
                        Button::new(t("screenshot_queue.delete"))
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Sm)
                            .show(ui, theme);
                    });
            },
        );
    });
}

/// The selector floats above a frozen desktop. Its strip never contains history items.
pub fn selector(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        dialog::frame_card_popover(
            ui,
            theme,
            theme.capq_popup_width(),
            theme.bg_panel().into(),
            |ui| {
                egui::Frame::new()
                    .inner_margin(theme.capq_pad().value())
                    .show(ui, |ui| {
                        ui.strong(t("screenshot_queue.capture_title"));
                        ui.label(t("screenshot_queue.capture_hint"));
                        ui.label(crate::i18n::t_fmt("screenshot_queue.queue_count", "3"));
                        ui.horizontal(|ui| {
                            for i in 1..=3 {
                                let (rect, _) = ui.allocate_exact_size(
                                    capture_tile_size(theme),
                                    egui::Sense::hover(),
                                );
                                let bed =
                                    paint_capture_tile(ui, theme, rect, i == 2, &i.to_string());
                                ui.painter().rect_filled(bed, 0., theme.bg_panel());
                            }
                        });
                        ui.horizontal(|ui| {
                            Button::new(t("screenshot_queue.delete"))
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Sm)
                                .show(ui, theme);
                            Button::new(t("screenshot_queue.end_capture"))
                                .size(ControlSize::Sm)
                                .show(ui, theme);
                        });
                    });
            },
        );
    });
}
