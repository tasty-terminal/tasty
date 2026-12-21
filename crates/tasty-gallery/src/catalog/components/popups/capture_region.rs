//! The sampler uses synthetic pictures only. Windows draws the live picker in WinForms.
use crate::catalog::{
    self,
    spec::{self, StageVariant},
};
use crate::i18n::{current_language, t_lang};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{CaptureInks, Ground, KbdKey, kbd_parts_at};

pub fn section() -> catalog::Section {
    catalog::section(
        "captureregion",
        "Capture region select",
        vec![
            catalog::spec(
                "capture-region-select",
                "Drag to choose the crop",
                Some("Click or drag below the minimum to keep the idle state."),
                interactive,
            ),
            catalog::spec(
                "capture-region-fit",
                "Fit and center the source picture",
                None,
                fit,
            ),
            catalog::spec(
                "capture-region-any-picture",
                "Selection edges on light, dark and patterned pixels",
                None,
                contrast,
            ),
        ],
    )
}

const WIDTH: LogicalPx = LogicalPx(640.);
const HEIGHT: LogicalPx = LogicalPx(300.);

#[derive(Clone, Copy, PartialEq)]
enum Preview {
    Idle,
    Drag,
    Minimum,
    Wide,
    Tall,
    Small,
    Edge,
    Narrow,
    Light,
    Gray,
    Checker,
}

fn interactive(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        sample(ui, theme, Preview::Idle);
        sample(ui, theme, Preview::Drag);
        let entries = tasty_i18n::BUILTIN_CODES
            .into_iter()
            .enumerate()
            .map(|(i, lang)| tasty_ui_widgets::ToastEntryView {
                id: i as _,
                kind: crate::catalog::toast_card::ToastKind::Info,
                message: t_lang(lang, "toast.screenshot_cancelled").into(),
                hint: Vec::new(),
                alpha: 1.,
            })
            .collect();
        super::super::chrome::toast::frame_case(
            ui,
            theme,
            WIDTH.value().min(ui.available_width()),
            HEIGHT.value(),
            entries,
        );
        sample(ui, theme, Preview::Minimum);
    });
}

fn fit(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        for preview in [
            Preview::Wide,
            Preview::Tall,
            Preview::Small,
            Preview::Edge,
            Preview::Narrow,
        ] {
            sample(ui, theme, preview);
        }
        for lang in tasty_i18n::BUILTIN_CODES {
            for size in [None, Some(egui::vec2(1690., 1037.))] {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(
                        WIDTH.value().min(ui.available_width()),
                        theme.capture_band_height().value(),
                    ),
                    egui::Sense::hover(),
                );
                draw_band(ui, theme, rect, lang, size);
            }
        }
    });
}

fn contrast(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        for preview in [
            Preview::Drag,
            Preview::Light,
            Preview::Gray,
            Preview::Checker,
        ] {
            sample(ui, theme, preview);
        }
    });
}

fn sample(ui: &mut egui::Ui, theme: &Theme, preview: Preview) {
    let image = match preview {
        Preview::Wide => egui::vec2(7680., 2160.),
        Preview::Tall => egui::vec2(2160., 3840.),
        Preview::Small => egui::vec2(160., 88.),
        _ => egui::vec2(3840., 2160.),
    };
    let width = if preview == Preview::Narrow {
        LogicalPx(240.)
    } else {
        WIDTH
    };
    let inks = CaptureInks::for_theme(theme).expect("capture tokens");
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width.value().min(ui.available_width()), HEIGHT.value()),
        egui::Sense::drag(),
    );
    let painter = ui.painter_at(rect);
    let mut band = rect;
    band.set_height(theme.capture_band_height().value());
    let mut area = rect;
    area.min.y = band.bottom();
    area = area.shrink(theme.capture_stage_inset().value());
    let scale = (area.width() / image.x)
        .min(area.height() / image.y)
        .min(1.);
    let picture = egui::Rect::from_center_size(area.center(), (image * scale).round());
    painter.rect_filled(rect, 0., theme.bg_app().to_egui());
    if !ui.is_rect_visible(rect) {
        return;
    }
    painter.rect_filled(
        picture.expand(theme.border_width.value()),
        0.,
        theme.border_frame().to_egui(),
    );
    painter.rect_filled(picture, 0., inks.dark.to_egui());
    let edge = theme.capture_edge_width().value();
    match preview {
        Preview::Gray => {
            // White over black at this alpha reproduces FLAT_MID (0x76 per channel) in capture-region.jsx.
            const FLAT_MID_ALPHA: u8 = 118;
            painter.rect_filled(picture, 0., inks.light.with_alpha(FLAT_MID_ALPHA).to_egui());
        }
        Preview::Checker => {
            let id = egui::Id::new("capture-checker");
            let handle = ui
                .ctx()
                .data_mut(|d| d.get_temp::<egui::TextureHandle>(id))
                .unwrap_or_else(|| {
                    let (a, b) = (inks.dark.to_egui(), inks.light.to_egui());
                    let texture = ui.ctx().load_texture(
                        "capture-checker",
                        egui::ColorImage {
                            size: [2, 2],
                            pixels: vec![a, b, b, a],
                        },
                        egui::TextureOptions::NEAREST_REPEAT,
                    );
                    ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
                    texture
                });
            painter.image(
                handle.id(),
                picture,
                egui::Rect::from_min_size(egui::Pos2::ZERO, picture.size() / 2.),
                inks.light.to_egui(),
            );
        }
        Preview::Light => desktop(
            &painter,
            picture,
            inks.light.to_egui(),
            &crate::host_shell::latte_theme(),
        ),
        _ => desktop(
            &painter,
            picture,
            inks.dark.to_egui(),
            &tasty_themes::mocha_fallback(),
        ),
    }
    let selection = if response.dragged() {
        ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
            .map(|(a, b)| egui::Rect::from_two_pos(a, b).intersect(picture))
    } else {
        let sub = |x, y, w, h| {
            Some(egui::Rect::from_min_size(
                picture.min + picture.size() * egui::vec2(x, y),
                picture.size() * egui::vec2(w, h),
            ))
        };
        match preview {
            Preview::Idle => None,
            Preview::Minimum => Some(egui::Rect::from_center_size(
                picture.center(),
                egui::Vec2::splat(theme.capture_min_drag().value()),
            )),
            Preview::Wide => sub(0.30, 0.24, 0.30, 0.52),
            Preview::Tall => sub(0.10, 0.20, 0.90, 0.30),
            Preview::Small => sub(0.20, 0.20, 0.60, 0.60),
            Preview::Edge => sub(0.50, 0., 0.50, 1.),
            _ => sub(0.24, 0.22, 0.44, 0.48),
        }
    }
    .filter(|s| s.width().min(s.height()) >= theme.capture_min_drag().value());
    let dim = inks
        .dim
        .with_alpha((inks.opacity * 255.).round() as u8)
        .to_egui();
    if let Some(sel) = selection {
        let shade = |x: std::ops::RangeInclusive<f32>, y: std::ops::RangeInclusive<f32>| {
            painter.rect_filled(egui::Rect::from_x_y_ranges(x, y), 0., dim);
        };
        shade(picture.left()..=picture.right(), picture.top()..=sel.top());
        shade(
            picture.left()..=picture.right(),
            sel.bottom()..=picture.bottom(),
        );
        shade(picture.left()..=sel.left(), sel.top()..=sel.bottom());
        shade(sel.right()..=picture.right(), sel.top()..=sel.bottom());
        painter.rect_stroke(
            sel.expand(edge),
            0.,
            (edge, inks.light.to_egui()),
            egui::StrokeKind::Outside,
        );
        painter.rect_stroke(
            sel,
            0.,
            (edge, inks.dark.to_egui()),
            egui::StrokeKind::Outside,
        );
    } else {
        painter.rect_filled(picture, 0., dim);
    }
    draw_band(
        ui,
        theme,
        band,
        current_language(),
        selection.map(|sel| sel.size() / picture.size() * image),
    );
}

fn draw_band(
    ui: &mut egui::Ui,
    theme: &Theme,
    band: egui::Rect,
    lang: &str,
    size: Option<egui::Vec2>,
) {
    let painter = ui.painter_at(band);
    painter.rect_filled(band, 0., theme.bg_sidebar().to_egui());
    painter.hline(
        band.x_range(),
        band.bottom(),
        (
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );
    let pad = theme.spacing_sm.value();
    let gap = theme.spacing_md.value();
    let y = band.center().y;
    let body = egui::FontId::proportional(theme.font_size_body.value());
    let cancel = painter.text(
        egui::pos2(band.right() - pad, y),
        egui::Align2::RIGHT_CENTER,
        t_lang(lang, "button.cancel"),
        body.clone(),
        theme.text_secondary().to_egui(),
    );
    let right = cancel.left() - pad;
    let mut x = right
        - kbd_parts_at(ui, theme, &[KbdKey::Text("Esc")], right, y, Ground::Panel).value()
        - gap;
    let hint = if let Some(px) = size {
        x = painter
            .text(
                egui::pos2(x, y),
                egui::Align2::RIGHT_CENTER,
                format!("{:.0} × {:.0}", px.x, px.y),
                egui::FontId::monospace(body.size),
                theme.text_primary().to_egui(),
            )
            .left()
            - gap;
        t_lang(lang, "screenshot_region.hint_dragging")
    } else {
        t_lang(lang, "screenshot_region.hint_idle")
    };
    let text =
        egui::Rect::from_min_max(band.min + egui::vec2(pad, 0.), egui::pos2(x, band.bottom()));
    let mut label = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    label.add(
        egui::Label::new(
            egui::RichText::new(hint)
                .font(body)
                .color(theme.text_primary().to_egui()),
        )
        .truncate(),
    );
}

// Ratios from the capture-region gallery's two sample terminal windows.
// Picture colors stay independent of the surrounding picker theme.
fn desktop(painter: &egui::Painter, picture: egui::Rect, bed: egui::Color32, theme: &Theme) {
    let part = |r: egui::Rect, x, y, w, h| {
        egui::Rect::from_min_size(
            r.min + r.size() * egui::vec2(x, y),
            r.size() * egui::vec2(w, h),
        )
    };
    painter.rect_filled(picture, 0., theme.bg_panel().to_egui());
    let windows = if picture.height() > picture.width() {
        [(0.08, 0.04, 0.84, 0.38), (0.08, 0.54, 0.84, 0.38)]
    } else {
        [(0.06, 0.10, 0.56, 0.66), (0.48, 0.28, 0.46, 0.62)]
    };
    for (x, y, w, h) in windows {
        let win = part(picture, x, y, w, h);
        painter.rect_filled(win, 0., bed);
        painter.rect_filled(part(win, 0., 0., 1., 0.10), 0., theme.bg_app().to_egui());
        painter.rect_filled(
            part(win, 0., 0.10, 0.22, 0.90),
            0.,
            theme.bg_sidebar().to_egui(),
        );
        for (i, width) in [0.14, 0.10, 0.12].into_iter().enumerate() {
            painter.rect_filled(
                part(win, 0.04, 0.18 + i as f32 * 0.10, width, 0.04),
                0.,
                theme.text_secondary().to_egui(),
            );
        }
        for (i, width) in [0.52, 0.38, 0.60, 0.28, 0.46].into_iter().enumerate() {
            painter.rect_filled(
                part(win, 0.27, 0.20 + i as f32 * 0.10, width, 0.04),
                0.,
                theme.accent_success().to_egui(),
            );
        }
    }
}
