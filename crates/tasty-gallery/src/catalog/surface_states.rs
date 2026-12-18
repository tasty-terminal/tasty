//! Gallery counterparts of vendor/gallery/layouts/surface-states.jsx.
//! Buttons illustrate available actions. Gallery examples never change occupancy.
use crate::catalog::{
    icons,
    spec::{StageVariant, stage},
};
use egui::{Rect, Ui, vec2};
use tasty_i18n::{t, t_fmt};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ButtonVariant::Secondary, Spinner, StateGlyph, StateScreenView, state_screen,
};

#[derive(Clone, Copy)]
enum Screen {
    Paused(bool, bool),
    Lost,
    Off,
    Failed,
}

fn bed(ui: &mut Ui, th: &Theme, size: egui::Vec2, focused: bool) -> Rect {
    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let color = if focused {
        th.surface_focus_edge_focused()
    } else {
        th.surface_focus_edge_unfocused()
    };
    ui.painter().rect_filled(
        r,
        0.,
        if focused {
            th.bg_app()
        } else {
            th.bg_sidebar()
        }
        .to_egui(),
    );
    ui.painter().rect_stroke(
        r,
        0.,
        egui::Stroke::new(th.surface_focus_edge_width().value(), color.to_egui()),
        egui::StrokeKind::Inside,
    );
    r.shrink(th.surface_focus_edge_width().value())
}
fn state(ui: &mut Ui, th: &Theme, r: Rect, s: Screen, summary: &str) {
    let ui = &mut ui.new_child(
        egui::UiBuilder::new()
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    let mut actions = Vec::new();
    let (icon, title, sub) = match s {
        Screen::Paused(show, reverse) => {
            if show {
                actions.push((t("surface_state.show_screen"), Secondary));
            }
            if reverse {
                actions.push((t("surface_state.stop_remote_display"), Secondary));
            }
            (
                icons::EYE_OFF,
                t("surface_state.minimized_title"),
                Some(t("surface_state.minimized_body")),
            )
        }
        Screen::Lost => (
            icons::GLOBE_OFF,
            t("surface_state.disconnected_title"),
            Some(t("surface_state.disconnected_body")),
        ),
        Screen::Off => {
            actions.push((t("surface_state.turn_on"), Secondary));
            (
                icons::POWER,
                t("surface_state.off_title"),
                Some(t("surface_state.off_body")),
            )
        }
        Screen::Failed => (
            icons::ALERT_TRIANGLE,
            t("surface_state.create_failed_title"),
            None,
        ),
    };
    let error = matches!(s, Screen::Failed).then(|| th.surface_state_error_fg().to_egui());
    ui.scope(|ui| {
        ui.shrink_clip_rect(r);
        state_screen(
            ui,
            th,
            r,
            &StateScreenView {
                glyph: StateGlyph::Paint(&|ui, rect, c| {
                    icon.image(rect.height(), c).paint_at(ui, rect)
                }),
                glyph_color: error.unwrap_or(th.text_muted().to_egui()),
                title,
                title_color: error.unwrap_or(th.text_secondary().to_egui()),
                sub,
                reason: Some(summary),
                actions: &actions,
            },
        );
    });
}

pub fn screens(ui: &mut Ui, th: &Theme) {
    stage(ui, th, StageVariant::Wrap, |ui| {
        for (s, target, w, h) in [
            (Screen::Paused(true, false), "~/workspace", 320., 230.),
            (Screen::Paused(true, true), "~/workspace", 480., 230.),
            (Screen::Paused(false, true), "~/workspace", 320., 230.),
            (Screen::Paused(false, false), "~/workspace", 180., 260.),
            (Screen::Lost, "build-02", 300., 230.),
            (Screen::Lost, t("attach.mirror_pill_label"), 300., 230.),
            (Screen::Off, "~/workspace", 300., 230.),
            (
                Screen::Failed,
                "No such file or directory (os error 2)",
                300.,
                230.,
            ),
            (Screen::Off, "~/workspace", 420., 92.),
        ] {
            let r = bed(ui, th, vec2(w, h), true);
            state(ui, th, r, s, target);
        }
    });
}
pub fn kinds(ui: &mut Ui, th: &Theme) {
    stage(ui, th, StageVariant::Wrap, |ui| {
        for target in [
            "Terminal  ~/workspace",
            "Explorer  ~/Documents",
            "Markdown  README.md",
            "Image  screen.png",
            "HTML  localhost",
            "Mesh  model.obj",
        ] {
            for focused in [true, false] {
                let r = bed(ui, th, vec2(294., 225.), focused);
                state(
                    ui,
                    th,
                    r,
                    if focused {
                        Screen::Paused(true, false)
                    } else {
                        Screen::Off
                    },
                    target,
                );
            }
        }
    });
}

fn wait(ui: &mut Ui, th: &Theme, r: Rect, dim: bool, text: Option<&str>, progress: bool) {
    let ui = &mut ui.new_child(
        egui::UiBuilder::new()
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    ui.shrink_clip_rect(r);
    let pad = th.surface_state_card_padding().value();
    let gap = th.spacing_sm.value();
    let size = th.icon_glyph_size_md.value();
    let font = egui::FontId::proportional(th.font_size_body.value());
    let width = th
        .surface_state_line_width()
        .value()
        .min(r.width() - 4. * pad)
        .max(size);
    let compact = r.height() < th.explorer_state_compact_below().value();
    let height =
        size + if text.is_some() && !compact {
            gap + font.size
        } else {
            0.
        } + if progress {
            gap + th.progress_height().value()
        } else {
            0.
        };
    let inner = Rect::from_center_size(r.center(), vec2(width, height));
    let mut ink = th.text_secondary().to_egui();
    if dim {
        ui.painter().text(
            r.left_top() + vec2(gap, gap),
            egui::Align2::LEFT_TOP,
            "$ cargo build",
            font.clone(),
            ink,
        );
        ui.painter().rect_filled(r, 0., th.scrim().to_egui());
        ui.painter().rect(
            inner.expand(pad),
            th.corner_radius.value(),
            th.surface_state_card_bg().to_egui(),
            egui::Stroke::new(
                th.border_width.value(),
                th.surface_state_card_border().to_egui(),
            ),
            egui::StrokeKind::Inside,
        );
        ink = th.surface_state_card_fg().to_egui();
    }
    let point = if compact && text.is_some() {
        inner.left_top() + vec2(size, size) * 0.5
    } else {
        inner.center_top() + vec2(0., size * 0.5)
    };
    Spinner::new()
        .color(ink)
        .paint_in(ui, th, Rect::from_center_size(point, vec2(size, size)));
    if let Some(msg) = text {
        let mut line = inner;
        if compact {
            line.min.x += size + gap;
        } else {
            line.min.y += size + gap;
        }
        line.max.y = line.min.y + size;
        ui.put(
            line,
            egui::Label::new(egui::RichText::new(msg).font(font).color(ink)).truncate(),
        )
        .on_hover_text(msg);
    }
    if progress {
        let mut bar = inner;
        bar.min.y = bar.max.y - th.progress_height().value();
        ui.painter()
            .rect_filled(bar, 0., th.progress_track_bg().to_egui());
        bar.max.x = bar.left() + bar.width() * 0.62;
        ui.painter()
            .rect_filled(bar, 0., th.progress_fill_bg().to_egui());
    }
}
pub fn loading(ui: &mut Ui, th: &Theme) {
    stage(ui, th, StageVariant::Wrap, |ui| {
        for dim in [false, true] {
            for (text, progress) in [(false, false), (true, false), (true, true), (false, true)] {
                let r = bed(ui, th, vec2(300., 200.), true);
                wait(
                    ui,
                    th,
                    r,
                    dim,
                    text.then(|| t("surface_state.turning_on")),
                    progress,
                );
            }
        }
        for (w, h, dim) in [(160., 200., true), (300., 90., false)] {
            let r = bed(ui, th, vec2(w, h), true);
            wait(ui, th, r, dim, Some(t("surface_state.turning_off")), true);
        }
    });
}
pub fn power(ui: &mut Ui, th: &Theme) {
    stage(ui, th, StageVariant::Column, |ui| {
        ui.label(t("surface_state.minimize_display"));
        for (cmd, msg, dim, error) in [
            (
                t("surface_state.turn_off"),
                t("surface_state.turning_off"),
                true,
                t_fmt("toast.surface_turn_off_failed", "EIO"),
            ),
            (
                t("surface_state.turn_on"),
                t("surface_state.turning_on"),
                false,
                t_fmt("toast.surface_turn_on_failed", "EIO"),
            ),
        ] {
            ui.label(cmd);
            let r = bed(ui, th, vec2(360., 200.), true);
            wait(ui, th, r, dim, Some(msg), false);
            ui.colored_label(th.surface_state_error_fg().to_egui(), error);
        }
    });
}
pub fn scopes(ui: &mut Ui, th: &Theme) {
    stage(ui, th, StageVariant::Column, |ui| {
        for (i, name) in [
            "View",
            t("preset.tab.workspace"),
            t("preset.tab.pane"),
            t("preset.tab.tab"),
            t("settings.keybindings.subtab.surface"),
        ]
        .into_iter()
        .enumerate()
        {
            ui.label(name);
            let r = bed(ui, th, vec2(660., 170.), true);
            let mut affected = r;
            if i > 0 {
                affected.min.x += th.measure_sm.value() * 0.45;
            }
            if i > 1 {
                affected.max.x = r.center().x + th.spacing_xl.value();
            }
            if i > 2 {
                affected.min.y += th.spacing_xl.value();
            }
            if i > 3 {
                affected.min.y += th.spacing_xl.value();
            }
            ui.painter().text(
                r.right_center() - vec2(th.spacing_lg.value(), 0.),
                egui::Align2::RIGHT_CENTER,
                "~/workspace  $",
                egui::FontId::monospace(th.font_size_body.value()),
                th.text_primary().to_egui(),
            );
            wait(
                ui,
                th,
                affected,
                true,
                Some(t("surface_state.turning_on")),
                true,
            );
        }
    });
}
