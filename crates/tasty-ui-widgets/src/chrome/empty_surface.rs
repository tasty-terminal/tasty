//! 빈 surface(EmptySurface)의 본문. 시안 `ui_kits/terminal/empty_surface.jsx`의 `EmptySurface`.
//! 포커스를 보이는 바탕 위 가운데에 Surface Type 버튼(Button secondary md) 하나를 둔다.
//! 빈 자리가 된 사유가 있으면 그 문장을 버튼 위에 두고, 문장·간격·버튼을 한 덩어리로 세로 가운데에
//! 놓는다. 사방에 `empty-surface-padding`을 비운다. 사유가 없으면 영역도 툴팁도 없이 버튼만 있다.
//! 문장은 `empty-surface-reason-max-width`와 바탕 폭에서 양쪽 여백을 뺀 폭 중 좁은 폭 안에서 고르게
//! 줄을 바꾸고, 한 낱말이 줄보다 길 때만 낱말 안에서 끊는다. 버튼 위에 들어가는 줄 수만 보이며
//! 잘리면 마지막 줄이 …로 끝난다. 문장 전체는 글자의 툴팁이고, 한 줄도 들어가지 않으면 글자 없이
//! 버튼의 툴팁이 된다. 번역은 호출자가 맡아 문장과 버튼 라벨을 넘긴다.

use std::sync::Arc;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::{LogicalPx, PhysicalPx};

use crate::drawing::balanced_wrap::balanced_layout;
use crate::{Button, ButtonVariant, ControlSize};

/// 빈 surface 한 칸을 그리는 데 필요한 값.
pub struct EmptySurfaceView<'a> {
    /// 바탕이 포커스를 보이는지.
    pub focused: bool,
    /// 버튼 라벨(`convert_popup.title`).
    pub button_label: &'a str,
    /// 빈 자리가 된 사유 문장. 없으면 버튼만 그린다.
    pub reason: Option<&'a str>,
}

/// 그린 결과.
pub struct EmptySurfaceOutput {
    /// Surface Type 버튼.
    pub button: egui::Response,
    /// 보인 사유 줄 수. 사유가 없거나 한 줄도 들어가지 않으면 0이다.
    pub reason_lines: usize,
    /// 사유 문장이 잘려 마지막 줄이 …로 끝났는지.
    pub reason_cut: bool,
    /// 사유 글자 영역. 보이지 않으면 `None`.
    pub reason_rect: Option<egui::Rect>,
}

/// 높이 `height`의 바탕에서 버튼 위에 들어가는 사유 줄 수. 위아래 여백, 버튼, 간격을 뺀 자리에
/// `n`줄 글자 영역의 높이([`reason_block_height`])가 들어가는 가장 큰 `n`이다.
pub fn empty_reason_line_fit(theme: &Theme, height: f32, pixels_per_point: f32) -> usize {
    let room = height
        - 2.0 * theme.empty_surface_padding().value()
        - theme.button_height().value()
        - theme.empty_surface_reason_gap().value();
    if room <= 0.0 || drawn_line_height(theme, pixels_per_point) <= 0.0 {
        return 0;
    }
    let mut lines = 0;
    while reason_block_height(theme, lines + 1, pixels_per_point) <= room {
        lines += 1;
    }
    lines
}

/// egui 가 `lines`줄 사유 글자 영역(galley rect)에 주는 높이. 줄마다 화면 픽셀에 맞춘 줄 높이를
/// 더하며 누적 위치를 다시 화면 픽셀에 맞추고, 끝 높이를 GUI 좌표 단위(`round_ui`)로 반올림한다.
fn reason_block_height(theme: &Theme, lines: usize, pixels_per_point: f32) -> f32 {
    let line = drawn_line_height(theme, pixels_per_point);
    let mut y = 0.0;
    for _ in 0..lines {
        y = round_to_device(y + line, pixels_per_point);
    }
    egui::emath::GuiRounding::round_ui(y)
}

/// egui 가 한 줄을 그리는 높이: 본문 줄 높이를 화면 픽셀에 맞춰 반올림한 값.
fn drawn_line_height(theme: &Theme, pixels_per_point: f32) -> f32 {
    round_to_device(reason_line_height(theme), pixels_per_point)
}

/// 논리 길이 `v`를 화면 픽셀에 맞춰 반올림한다(egui `round_to_pixel`). 배율이 없으면 그대로다.
fn round_to_device(v: f32, pixels_per_point: f32) -> f32 {
    if pixels_per_point > 0.0 {
        let device = LogicalPx(v).to_physical(pixels_per_point).value().round();
        PhysicalPx(device).to_logical(pixels_per_point).value()
    } else {
        v
    }
}

fn reason_line_height(theme: &Theme) -> f32 {
    theme.font_size_body.value() * theme.line_height_ui
}

/// 사유 문장을 폭 `w` 에 배치한다. `max_rows` 가 있으면 그 줄 수에서 …로 끊는다.
fn reason_galley(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    w: f32,
    max_rows: Option<usize>,
) -> Arc<egui::Galley> {
    let format = egui::TextFormat {
        font_id: egui::FontId::proportional(theme.font_size_body.value()),
        color: theme.empty_surface_reason_fg().to_egui(),
        line_height: Some(reason_line_height(theme)),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = w;
    if let Some(rows) = max_rows {
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
    }
    job.halign = egui::Align::Center;
    ctx.fonts_mut(|f| f.layout_job(job))
}

/// `rect` 를 바탕으로 빈 surface 를 그린다.
pub fn empty_surface(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    view: &EmptySurfaceView<'_>,
) -> EmptySurfaceOutput {
    ui.painter()
        .rect_filled(rect, 0.0, crate::surface_bed(theme, view.focused));

    let pad = theme.empty_surface_padding().value();
    let gap = theme.empty_surface_reason_gap().value();
    let button_h = theme.button_height().value();
    let line_w = theme
        .empty_surface_reason_max_width()
        .value()
        .min(rect.width() - 2.0 * pad)
        .max(0.0);
    let fit = empty_reason_line_fit(theme, rect.height(), ui.ctx().pixels_per_point());

    // 문장: 다 들어가면 고르게 줄을 바꾸고, 넘치면 들어가는 줄에서 …로 끊는다.
    let mut cut = false;
    let galley = match view.reason {
        Some(text) if fit > 0 && line_w > 0.0 => {
            let ctx = ui.ctx().clone();
            let balanced = balanced_layout(line_w, |w| reason_galley(&ctx, theme, text, w, None));
            if balanced.rows.len() <= fit {
                Some(balanced)
            } else {
                cut = true;
                Some(reason_galley(&ctx, theme, text, line_w, Some(fit)))
            }
        }
        _ => None,
    };

    let text_h = galley.as_ref().map_or(0.0, |g| g.rect.height());
    let block_h = if galley.is_some() {
        text_h + gap + button_h
    } else {
        button_h
    };
    let top = rect.center().y - block_h * 0.5;
    let clip = rect.intersect(ui.clip_rect());

    let mut reason_rect = None;
    let mut reason_lines = 0;
    if let Some(g) = galley {
        // 가운데 정렬 job 의 원점은 줄 가운데다.
        let origin = egui::pos2(rect.center().x, top);
        let text_rect = g.rect.translate(origin.to_vec2());
        reason_lines = g.rows.len();
        ui.painter().with_clip_rect(clip).galley(
            origin,
            g,
            theme.empty_surface_reason_fg().to_egui(),
        );
        if let Some(text) = view.reason {
            // 한 ui 에 빈 surface 가 여럿일 수 있어(분할·갤러리) 바탕 자리로 id 를 가른다.
            let id = ui.scope_id().with((
                "empty_surface_reason",
                rect.min.x.to_bits(),
                rect.min.y.to_bits(),
            ));
            ui.interact(text_rect, id, egui::Sense::hover())
                .on_hover_text(text);
        }
        reason_rect = Some(text_rect);
    }

    let button_top = if reason_rect.is_some() {
        top + text_h + gap
    } else {
        top
    };
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.left(), button_top),
                egui::pos2(rect.right(), (button_top + button_h).max(rect.bottom())),
            ))
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    row.set_clip_rect(clip);
    let mut button = Button::new(view.button_label)
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Md)
        .show(&mut row, theme);
    if let (Some(text), None) = (view.reason, reason_rect) {
        button = button.on_hover_text(text);
    }
    ui.advance_cursor_after_rect(rect);

    EmptySurfaceOutput {
        button,
        reason_lines,
        reason_cut: cut,
        reason_rect,
    }
}

#[cfg(test)]
#[path = "tests/empty_surface_tests.rs"]
mod tests;
