//! 이동 대기 대상 표시. 대상 rect 안쪽의 대시 링과, 대상이 보이지 않을 때
//! 가장 가까운 보이는 컨테이너에 두는 move 글리프를 그린다.
//! 다른 테두리는 모두 실선이므로 대시 패턴으로 구분한다. 링은 대상 rect에서 가장 마지막에 그려
//! 대시가 아래 테두리를 덮고 간격으로 아래가 보이게 한다. 정적 표시이며 입력을 받지 않는다.

use tasty_type_appearance::theme::Theme;

/// 링의 윗변이 시작하는 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveRingTop {
    /// rect 윗변. 서피스처럼 위에 탭 칸이 없는 대상과, 막대가 없는 Dot·Fill 활성 탭 표시에 쓴다.
    RectEdge,
    /// 활성 탭의 Underline 막대 아래. 탭 칸이 위에 있는 대상(탭 칸·페인)에 쓰며,
    /// 활성 탭과 비활성 탭에서 같아 대시가 막대를 가로지르지 않는다.
    UnderTabIndicator,
}

/// rect 안쪽에 대시 링을 그린다. 이웃과 공유하는 divider를 덮지 않도록 선 전체를 rect 안에 둔다.
/// 변마다 대시 위상을 새로 시작한다. 가로 변은 폭 전체, 세로 변은 높이 전체를 덮어 모서리를 비우지 않는다.
pub fn paint_move_source_ring(
    painter: &egui::Painter,
    theme: &Theme,
    mut rect: egui::Rect,
    top: MoveRingTop,
) {
    if top == MoveRingTop::UnderTabIndicator {
        rect.min.y += theme.tab_indicator_width().value();
    }
    let width = theme.move_source_ring_width().value();
    if rect.width() < width || rect.height() < width {
        return;
    }
    let stroke = egui::Stroke::new(width, theme.move_source_ring());
    let dash = theme.move_source_dash().value();
    let gap = theme.move_source_dash_gap().value();
    let inner = rect.shrink(width * 0.5);
    let edges = [
        [
            egui::pos2(rect.min.x, inner.min.y),
            egui::pos2(rect.max.x, inner.min.y),
        ],
        [
            egui::pos2(inner.max.x, rect.min.y),
            egui::pos2(inner.max.x, rect.max.y),
        ],
        [
            egui::pos2(rect.max.x, inner.max.y),
            egui::pos2(rect.min.x, inner.max.y),
        ],
        [
            egui::pos2(inner.min.x, rect.max.y),
            egui::pos2(inner.min.x, rect.min.y),
        ],
    ];
    for edge in edges {
        painter.extend(egui::Shape::dashed_line(&edge, stroke, dash, gap));
    }
}

/// 탭 칸과 워크스페이스 행에 두는 move 글리프의 한 변 길이.
pub fn move_source_glyph_size(theme: &Theme) -> f32 {
    theme.move_source_glyph_size().value()
}

/// `slot` 가운데에 move 글리프를 그린다. 텍스트는 두지 않는다.
pub fn paint_move_source_glyph(ui: &egui::Ui, theme: &Theme, slot: egui::Rect) {
    let size = move_source_glyph_size(theme);
    let rect = egui::Rect::from_center_size(slot.center(), egui::vec2(size, size));
    tasty_icons::MOVE
        .image(size, theme.move_source_glyph().into())
        .paint_at(ui, rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: impl FnOnce(&egui::Ui, &Theme)) -> Vec<egui::epaint::ClippedShape> {
        let ctx = tasty_egui_theme::new_context();
        let theme = tasty_themes::mocha_fallback();
        let mut f = Some(f);
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    if let Some(f) = f.take() {
                        f(ui, &theme);
                    }
                })
            });
        });
        out.textures_delta.clear();
        out.shapes
    }

    fn ring_segments(rect: egui::Rect, top: MoveRingTop) -> Vec<egui::Shape> {
        let ctx = tasty_egui_theme::new_context();
        let theme = tasty_themes::mocha_fallback();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            paint_move_source_ring(&painter, &theme, rect, top);
        });
        out.textures_delta.clear();
        out.shapes.into_iter().map(|c| c.shape).collect()
    }

    #[test]
    fn ring_stays_inside_the_rect() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 40.0));
        let shapes = ring_segments(rect, MoveRingTop::RectEdge);
        assert!(!shapes.is_empty());
        for shape in &shapes {
            let egui::Shape::LineSegment { points, stroke } = shape else {
                panic!("dashes are line segments: {shape:?}");
            };
            let half = stroke.width * 0.5;
            for p in points {
                // 선의 바깥 가장자리까지 rect 안에 있어야 이웃 divider를 덮지 않는다.
                assert!(p.x >= rect.min.x - 0.01 && p.x <= rect.max.x + 0.01);
                assert!(p.y >= rect.min.y - 0.01 && p.y <= rect.max.y + 0.01);
            }
            let horizontal = (points[0].y - points[1].y).abs() < 0.01;
            if horizontal {
                assert!(points[0].y - half >= rect.min.y - 0.01);
                assert!(points[0].y + half <= rect.max.y + 0.01);
            } else {
                assert!(points[0].x - half >= rect.min.x - 0.01);
                assert!(points[0].x + half <= rect.max.x + 0.01);
            }
        }
    }

    #[test]
    fn ring_is_dashed_not_solid() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(64.0, 32.0));
        // 4px 대시와 4px 간격이면 64px 변 하나에 대시가 8개 나온다.
        assert!(ring_segments(rect, MoveRingTop::RectEdge).len() > 4);
    }

    #[test]
    fn ring_skips_rects_thinner_than_the_stroke() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1.0, 40.0));
        assert!(ring_segments(rect, MoveRingTop::RectEdge).is_empty());
    }

    /// 대시의 바깥 가장자리까지 포함한 링 전체의 경계.
    fn ring_bounds(shapes: &[egui::Shape]) -> egui::Rect {
        let mut bounds = egui::Rect::NOTHING;
        for shape in shapes {
            let egui::Shape::LineSegment { points, stroke } = shape else {
                panic!("dashes are line segments: {shape:?}");
            };
            let half = stroke.width * 0.5;
            let across = if (points[0].y - points[1].y).abs() < 0.01 {
                egui::vec2(0.0, half)
            } else {
                egui::vec2(half, 0.0)
            };
            for p in points {
                bounds.extend_with(*p - across);
                bounds.extend_with(*p + across);
            }
        }
        bounds
    }

    #[test]
    fn ring_under_the_tab_indicator_lowers_only_the_top_edge() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 40.0));
        let indicator = tasty_themes::mocha_fallback().tab_indicator_width().value();
        let full = ring_bounds(&ring_segments(rect, MoveRingTop::RectEdge));
        let lowered = ring_bounds(&ring_segments(rect, MoveRingTop::UnderTabIndicator));
        assert!((full.min.y - rect.min.y).abs() < 0.01, "{full:?}");
        assert!(
            (lowered.min.y - (rect.min.y + indicator)).abs() < 0.01,
            "{lowered:?}"
        );
        for (got, want) in [
            (lowered.min.x, rect.min.x),
            (lowered.max.x, rect.max.x),
            (lowered.max.y, rect.max.y),
        ] {
            assert!((got - want).abs() < 0.01, "{lowered:?}");
        }
    }

    #[test]
    fn lowered_ring_skips_rects_with_no_room_left_for_the_stroke() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40.0, 3.0));
        assert!(!ring_segments(rect, MoveRingTop::RectEdge).is_empty());
        assert!(ring_segments(rect, MoveRingTop::UnderTabIndicator).is_empty());
    }

    #[test]
    fn glyph_paints_without_panic() {
        let shapes = run(|ui, theme| {
            let slot = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(12.0, 12.0));
            paint_move_source_glyph(ui, theme, slot);
        });
        assert!(!shapes.is_empty());
    }
}
