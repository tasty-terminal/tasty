//! Static views of the plugin-owned integration setup popup. No settings are written.
use crate::catalog::{
    icons,
    spec::{StageVariant, stage},
};
use crate::i18n::{t, t_fmt};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, Ground, IconButton, Input, Spinner, checkbox,
};

#[derive(Clone, Copy, PartialEq)]
enum State {
    New,
    Selected,
    Applying,
    Partial,
    Saved,
    Unreadable,
}

pub fn draw(ui: &mut egui::Ui, th: &Theme) {
    stage(ui, th, StageVariant::Column, |ui| {
        for state in [
            State::New,
            State::Selected,
            State::Applying,
            State::Partial,
            State::Saved,
            State::Unreadable,
        ] {
            ui.push_id(state as u8, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(
                        th.account_popup_width()
                            .value()
                            .min(ui.available_width().max(0.)),
                    );
                    panel(ui, th, state);
                });
            });
        }
    });
}

fn panel(ui: &mut egui::Ui, th: &Theme, state: State) {
    let busy = state == State::Applying;
    let pad = th.account_pad_x().value();
    let width = (ui.available_width() - 2. * pad).max(0.);
    egui::Frame::new()
        .fill(th.bg_panel().to_egui())
        .stroke(egui::Stroke::new(
            th.border_width.value(),
            th.border_default().to_egui(),
        ))
        .corner_radius(th.corner_radius.value())
        .inner_margin(egui::Margin::symmetric(
            pad as i8,
            th.account_header_pad_y().value() as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = th.account_gap().value();
            ui.horizontal(|ui| {
                ui.heading(t("gallery_plugin_setup.title"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    IconButton::new()
                        .size(ControlSize::Sm)
                        .show(ui, th, &|ui, r, c| {
                            icons::CLOSE.image(r.width(), c).paint_at(ui, r)
                        })
                        .on_hover_text(t("gallery_plugin_setup.close"));
                });
            });
            ui.separator();
            ui.colored_label(
                th.text_secondary().to_egui(),
                t("gallery_plugin_setup.description"),
            );
            if state != State::Unreadable {
                ui.small(t("gallery_plugin_setup.file"));
                let mut path = String::from("~/.codex/config.toml");
                Input::new()
                    .mono(true)
                    .enabled(!busy)
                    .width(ui.available_width())
                    .show(ui, th, &mut path);
                let mut enabled = state != State::New;
                checkbox(
                    ui,
                    th,
                    &mut enabled,
                    t("gallery_plugin_setup.shell"),
                    !busy,
                    Ground::Panel,
                );
                ui.horizontal(|ui| {
                    ui.add_space(th.checkbox_size().value());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(t("gallery_plugin_setup.help")).small(),
                        )
                        .wrap(),
                    );
                });
            }
            ui.separator();
            if !matches!(state, State::Saved | State::Unreadable) {
                ui.horizontal(|ui| {
                    if busy {
                        Spinner::new().show(ui, th);
                    }
                    Button::new(t("gallery_plugin_setup.apply"))
                        .size(ControlSize::Sm)
                        .enabled(!busy)
                        .variant(ButtonVariant::Primary)
                        .show(ui, th);
                });
            }
            let note = match state {
                State::Saved => t("gallery_plugin_setup.written").to_owned(),
                State::Partial => t_fmt(
                    "gallery_plugin_setup.partial",
                    "unmanaged Codex shell integration",
                ),
                State::Unreadable => t("gallery_plugin_setup.home_absolute").to_owned(),
                _ => return,
            };
            let (icon, color) = if state == State::Saved {
                (icons::INFO, th.text_secondary())
            } else {
                (icons::ALERT_CIRCLE, th.accent_danger_raised())
            };
            ui.horizontal_top(|ui| {
                ui.add(icon.image(th.icon_glyph_size_sm.value(), color.to_egui()));
                ui.add(egui::Label::new(egui::RichText::new(note).color(color.to_egui())).wrap());
            });
        });
}
