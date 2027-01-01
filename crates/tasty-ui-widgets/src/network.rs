//! 독립 네트워크 창. 조회와 실행은 호스트가 맡고 이 모듈은 스냅샷과 사용자 입력만 다룬다.
mod budget;
mod configure;
mod copy;
mod graph;
mod marks;
mod model;
mod nodes;
mod resources;
#[cfg(test)]
mod tests;
mod topology;
mod window;
use crate::{Button, ControlSize, HelpHint, IconButton, TagVariant, tag};
pub use budget::*;
pub use copy::NetworkWindowCopy;
use egui::{Align, Color32, Key, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
pub use marks::{MarkGround, reach_mark};
pub use model::*;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx as Px;
pub use topology::*;
pub use window::*;

fn caption(t: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text)
        .size(t.font_size_caption.value())
        .color(t.text_muted().to_egui())
}
fn child(ui: &mut Ui, r: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Ui {
    let mut u = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    u.shrink_clip_rect(r);
    u
}
fn rule(ui: &Ui, t: &Theme, y: f32) {
    ui.painter().hline(
        ui.max_rect().x_range(),
        y,
        Stroke::new(t.border_width.value(), t.separator.to_egui_premultiplied()),
    );
}
fn spinner(ui: &mut Ui, t: &Theme, still: bool) {
    let s = crate::Spinner::new()
        .size(t.icon_glyph_size_sm.value())
        .reduced_motion(t.reduced_motion);
    if still { s.still_arc() } else { s }.show(ui, t);
}
fn key(ui: &Ui, k: Key) -> bool {
    ui.is_enabled() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k))
}
fn scroll(id: impl std::hash::Hash + std::fmt::Debug) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
}
fn padded<R>(ui: &mut Ui, t: &Theme, body: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    egui::Frame::NONE
        .inner_margin(crate::margin_sym(t.spacing_lg, t.spacing_md))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui)
        })
}
// CSS grid처럼 같은 시작선에서 그리고 가장 높은 셀만큼 다음 행을 내린다.
fn columns(ui: &mut Ui, widths: &[f32], gap: Px, mut cell: impl FnMut(&mut Ui, usize)) -> Rect {
    let area = ui.available_rect_before_wrap();
    let mut x = area.left();
    let mut bottom = area.top();
    let row = ui.next_auto_id();
    for (i, &width) in widths.iter().enumerate() {
        let slot = area.with_min_x(x).with_max_x(x + width);
        let mut u = ui.new_child(
            UiBuilder::new()
                .id_salt((row, i))
                .max_rect(slot)
                .layout(Layout::top_down(Align::Min)),
        );
        u.shrink_clip_rect(ui.clip_rect().with_min_x(x).with_max_x(x + width));
        cell(&mut u, i);
        bottom = bottom.max(u.min_rect().bottom());
        x += width + gap.value();
    }
    let r = area.with_max_y(bottom);
    ui.advance_cursor_after_rect(r);
    r
}
