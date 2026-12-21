//! Shared geometry for queue and history thumbnails.
use tasty_type_appearance::theme::Theme;

pub fn capture_tile_size(theme: &Theme) -> egui::Vec2 {
    let pad = theme.capq_tile_pad().value();
    egui::vec2(
        theme.capq_thumb_width().value() + 2. * pad,
        theme.capq_thumb_height().value() + 3. * pad + theme.capq_tile_caption_height().value(),
    )
}

pub fn paint_capture_tile(
    ui: &egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    highlighted: bool,
    caption: &str,
) -> egui::Rect {
    let pad = theme.capq_tile_pad().value();
    let border = if highlighted {
        theme.accent_primary()
    } else {
        theme.border_frame()
    };
    ui.painter().rect_filled(rect, pad, theme.surface_raised());
    ui.painter().rect_stroke(
        rect,
        pad,
        egui::Stroke::new(theme.border_width.value(), border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.left_bottom() + egui::vec2(pad, -pad),
        egui::Align2::LEFT_BOTTOM,
        caption,
        egui::FontId::monospace(theme.font_size_caption.value()),
        theme.text_secondary().into(),
    );
    egui::Rect::from_min_size(
        rect.min + egui::Vec2::splat(pad),
        egui::vec2(
            theme.capq_thumb_width().value(),
            theme.capq_thumb_height().value(),
        ),
    )
}
