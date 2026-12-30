#![cfg(target_os = "windows")]
//! Windows 최소화·최대화/복원·닫기 버튼. 화면 입력과 Theme만 받아 그린다.

use super::view::{TitlebarAction, TitlebarProps};
use crate::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 글리프 스트로크 굵기 (logical points). UI kit 1px 보더 관습과 동일.
const GLYPH_STROKE: LogicalPx = LogicalPx(1.0);

/// 캡션 클러스터(min·max·close 3버튼) 전체 폭 (logical points).
/// `view.rs` 의 우측 슬롯 carve-out + 드래그 rect 계산에 쓰인다.
pub fn cluster_width(theme: &Theme) -> f32 {
    theme.caption_width.value() * 3.0
}

/// [`draw_caption_buttons`] 의 반환값 — 클릭 액션 + 가장자리 리사이즈 우선권 판정.
pub struct CaptionDrawResult {
    pub actions: Vec<TitlebarAction>,
    /// 마우스가 3버튼(min/max/close) 중 하나 위인지 — `view.rs` 가
    /// `TitlebarDrawResult::resize_priority_hovered` 로 합성한다.
    pub hovered: bool,
    /// 닫기 버튼 칸. `TitlebarDrawResult::close_rect` 로 합성한다.
    pub close_rect: Option<egui::Rect>,
}

/// 우측 캡션 슬롯(`rect`)에 3버튼을 그리고 클릭 액션을 보고한다.
/// `rect.width()` 는 `cluster_width(props.theme)` 와 같다고 가정한다.
pub fn draw_caption_buttons(
    ui: &egui::Ui,
    rect: egui::Rect,
    props: &TitlebarProps,
) -> CaptionDrawResult {
    let th = props.theme;
    let w = th.caption_width.value();
    let mut actions = Vec::new();
    let mut hovered = false;
    let mut close_rect = None;

    for (idx, kind) in [Glyph::Minimize, Glyph::Maximize, Glyph::Close]
        .into_iter()
        .enumerate()
    {
        let cell = egui::Rect::from_min_size(
            egui::pos2(rect.left() + w * idx as f32, rect.top()),
            egui::vec2(w, rect.height()),
        );
        let resp = ui.interact(
            cell,
            egui::Id::unique(("tasty_caption_btn", idx)),
            // 메인 창 캡션 버튼은 키보드 정지점이 아니다(키 입력은 터미널로 간다). 포인터 클릭만 받는다.
            egui::Sense::CLICK,
        );
        let btn_hovered = resp.hovered();
        hovered |= btn_hovered;
        let pressed = resp.is_pointer_button_down_on();
        let is_close = matches!(kind, Glyph::Close);
        if is_close {
            close_rect = Some(cell);
        }

        let painter = ui.painter();
        if is_close && btn_hovered {
            painter.rect_filled(cell, 0.0, th.accent_window_close().to_egui());
        } else if pressed {
            painter.rect_filled(cell, 0.0, th.overlay_active().to_egui_premultiplied());
        } else if btn_hovered {
            painter.rect_filled(cell, 0.0, th.overlay_hover().to_egui_premultiplied());
        }

        let glyph_color = if is_close && btn_hovered {
            th.text_on_window_close().to_egui()
        } else if btn_hovered {
            th.titlebar_button_fg_hover().to_egui()
        } else if props.active {
            th.titlebar_button_fg().to_egui()
        } else {
            th.titlebar_fg_inactive().to_egui()
        };
        // 글리프 크기는 캡션 칸처럼 UI 배율을 따르지 않는다(`titlebar-caption-glyph-size`).
        let glyph = th.titlebar_caption_glyph_size();
        paint_glyph(
            painter,
            cell.center(),
            glyph,
            kind,
            props.maximized,
            glyph_color,
        );

        if resp.clicked() {
            actions.push(match kind {
                Glyph::Minimize => TitlebarAction::Minimize,
                Glyph::Maximize => TitlebarAction::ToggleMaximize,
                Glyph::Close => TitlebarAction::Close,
            });
        }
    }

    CaptionDrawResult {
        actions,
        hovered,
        close_rect,
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Minimize,
    Maximize,
    Close,
}

/// 중심 `c` 기준으로 한 변 `size`인 캡션 글리프를 벡터 스트로크로 그린다.
/// maximize 는 `maximized` 면 restore(겹친 두 사각형) 글리프로 토글한다.
fn paint_glyph(
    painter: &egui::Painter,
    c: egui::Pos2,
    size: LogicalPx,
    kind: Glyph,
    maximized: bool,
    color: egui::Color32,
) {
    let h = size / 2.0;
    let stroke = egui::Stroke::new(GLYPH_STROKE.value(), color);
    match kind {
        Glyph::Minimize => {
            painter.line_segment(
                [
                    egui::pos2(c.x - h.value(), c.y),
                    egui::pos2(c.x + h.value(), c.y),
                ],
                stroke,
            );
        }
        Glyph::Maximize if !maximized => {
            painter.rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(size.value(), size.value())),
                0.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        Glyph::Maximize => {
            // restore: 앞 사각형(좌하) + 뒤 사각형(우상)으로 겹침을 표현.
            let s = size - LogicalPx(2.0);
            let off = 2.0;
            let front = egui::Rect::from_min_size(
                egui::pos2(c.x - h.value(), c.y - h.value() + off),
                egui::vec2(s.value(), s.value()),
            );
            painter.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
            // 뒤 사각형은 우상단 모서리만 보이도록 ㄱ자 두 선분으로 그린다.
            let bx0 = LogicalPx(front.left() + off);
            let bx1 = bx0 + s;
            let by0 = front.top() - off;
            let by1 = front.top();
            painter.line_segment(
                [egui::pos2(bx0.value(), by0), egui::pos2(bx1.value(), by0)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(bx1.value(), by0), egui::pos2(bx1.value(), by1)],
                stroke,
            );
        }
        Glyph::Close => {
            painter.line_segment(
                [
                    egui::pos2(c.x - h.value(), c.y - h.value()),
                    egui::pos2(c.x + h.value(), c.y + h.value()),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - h.value(), c.y + h.value()),
                    egui::pos2(c.x + h.value(), c.y - h.value()),
                ],
                stroke,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `theme`으로 캡션 3버튼을 한 프레임 그려 최소화 글리프(첫 선분)의 가로 길이를 잰다.
    fn minimize_glyph_width(theme: &Theme) -> f32 {
        let props = TitlebarProps {
            theme,
            active: true,
            title: None,
            close_disabled: false,
            height: theme.titlebar_height.value(),
            left_inset: 0.0,
            controls: None,
            maximized: false,
            keyboard_focus: false,
            primary_drag_only: false,
            popup_owns_keys: false,
        };
        let ctx = tasty_egui_theme::new_context();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let rect = egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(cluster_width(theme), props.height),
                    );
                    drop(draw_caption_buttons(ui, rect, &props));
                })
            });
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, .. } => Some(points[1].x - points[0].x),
                _ => None,
            })
            .expect("the minimize glyph is a line segment")
    }

    /// 글리프 크기는 `titlebar-caption-glyph-size` 토큰 값이고, Theme의 그 값이 바뀌면 글리프가 따라 바뀐다.
    /// UI 배율은 캡션 칸처럼 따르지 않는다.
    #[test]
    fn the_caption_glyph_follows_the_glyph_size_token() {
        let theme = tasty_themes::mocha_fallback();
        assert_eq!(
            minimize_glyph_width(&theme),
            theme.titlebar_caption_glyph_size().value()
        );
        let mut larger = theme.clone();
        larger.caption_glyph_size = theme.caption_glyph_size + theme.caption_glyph_size;
        assert_eq!(
            minimize_glyph_width(&larger),
            larger.caption_glyph_size.value()
        );
        let zoomed = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.5);
        assert_eq!(
            minimize_glyph_width(&zoomed),
            theme.titlebar_caption_glyph_size().value()
        );
    }
}
