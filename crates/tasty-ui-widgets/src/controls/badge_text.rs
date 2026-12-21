//! 배지 안 글자의 자리. 글자 상자가 아니라 숫자의 잉크를 배지 가운데에 맞춘다.
//!
//! 글자 상자는 줄 간격과 내림 부분을 담아 숫자의 가운데보다 아래에 중심이 있다. 어긋남은 글꼴 메트릭과 여러 번의
//! 픽셀 반올림에서 나와 배율과 시작 좌표마다 다르므로, 글꼴에서 잉크 위치를 재고 tessellator가 맞출 물리 픽셀
//! 위에서 자리를 고른다.

use egui::emath::GuiRounding as _;

/// 잉크를 잴 때 글꼴을 키우는 배수. 글리프 사각형은 정수 픽셀이라 작은 크기에서는 잉크보다 한 픽셀까지 크다.
/// 키워서 재고 배지 크기로 되돌리면 그 오차가 이 배수만큼 줄어든다.
const INK_PROBE_SCALE: f32 = 8.0;

/// 세로 가운데의 기준 글자. 라벨마다 제 잉크를 쓰면 개수가 바뀔 때 기준선이 움직이므로 모든 라벨이 이 글자를 쓴다.
const HEIGHT_REFERENCE: char = '0';

/// 배지 크기의 글자 하나가 기준선 위 펜 자리에서 차지하는 잉크 범위(포인트, 아래가 양수).
fn glyph_ink(painter: &egui::Painter, font: &egui::FontId, c: char) -> Option<egui::Rect> {
    let probe = egui::FontId::new(font.size * INK_PROBE_SCALE, font.family.clone());
    let galley = painter.layout_no_wrap(c.to_string(), probe, egui::Color32::PLACEHOLDER);
    let glyph = galley.rows.first()?.glyphs.first()?;
    // 글리프 크기는 정수 픽셀로 반올림되므로 글꼴 크기의 비가 아니라 실제 전진 폭의 비로 되돌린다.
    let scale = painter.fonts_mut(|f| f.glyph_width(font, c)) / glyph.advance_width;
    if glyph.uv_rect.is_nothing() || !scale.is_finite() {
        return None;
    }
    Some(egui::Rect::from_min_size(
        (glyph.uv_rect.offset * scale).to_pos2(),
        glyph.uv_rect.size * scale,
    ))
}

/// 물리 픽셀에 맞춘 좌표.
fn snap(painter: &egui::Painter, at: f32) -> f32 {
    at.round_to_pixels(painter.pixels_per_point())
}

/// 숫자 잉크의 세로 가운데가 `badge`의 가운데에 오는 galley의 위쪽 y.
pub(crate) fn centered_top(
    painter: &egui::Painter,
    font: &egui::FontId,
    galley: &egui::Galley,
    badge: egui::Rect,
) -> f32 {
    let middle = badge.round_to_pixels(painter.pixels_per_point()).center().y;
    let baseline = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .map(|glyph| glyph.pos.y);
    match (baseline, glyph_ink(painter, font, HEIGHT_REFERENCE)) {
        (Some(baseline), Some(ink)) => snap(painter, middle - ink.center().y - baseline),
        _ => middle - galley.size().y * 0.5,
    }
}

/// 라벨 잉크의 가로 가운데가 `badge`의 가운데에 오는 galley의 왼쪽 x.
pub(crate) fn centered_left(
    painter: &egui::Painter,
    font: &egui::FontId,
    galley: &egui::Galley,
    badge: egui::Rect,
) -> f32 {
    let middle = badge.round_to_pixels(painter.pixels_per_point()).center().x;
    let ends = galley.rows.first().and_then(|row| {
        let (first, last) = (row.glyphs.first()?, row.glyphs.last()?);
        let left = first.pos.x + glyph_ink(painter, font, first.chr)?.left();
        let right = last.pos.x + glyph_ink(painter, font, last.chr)?.right();
        Some((left + right) * 0.5)
    });
    match ends {
        Some(center) => snap(painter, middle - center),
        None => middle - galley.size().x * 0.5,
    }
}
