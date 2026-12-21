//! Bars and widgets 표본: 사이드바 폭이 단계 px인지, 오른쪽 구분선의 자리·색, 좁은 단계에서도 수·배지가 크기를 지키는지.

use super::*;
use crate::catalog::components::primitives::painted::{Painted, paint};

/// 표본 창 하나를 그려 그 사각형과 그린 도형을 돌려준다.
fn painted_window(side: BaySide, step: &str, scale: &str) -> (WindowRects, Painted) {
    let theme = crate::host_shell::latte_theme();
    let mut rects = None;
    let painted = paint(|ui| {
        rects = Some(window(
            ui,
            &theme,
            SidebarScope("gallery.bars.test"),
            side,
            step,
            scale,
            egui::vec2(
                sidebar_width_for(step).value() + STEP_WORK_W.value(),
                VIEW_H.value(),
            ),
        ));
    });
    (rects.expect("drawn"), painted)
}

/// 사이드바 폭은 모든 배율에서 단계의 px이다.
#[test]
fn the_sidebar_is_its_step_wide_at_every_scale() {
    for side in [BaySide::Left, BaySide::Right] {
        for step in SIDEBAR_WIDTH_CHOICES {
            for scale in SCALES {
                let (rects, _) = painted_window(side, step, scale);
                assert_eq!(
                    rects.sidebar.width(),
                    sidebar_width_for(step).value(),
                    "{side:?} {step} {scale}"
                );
            }
        }
    }
}

/// 오른쪽 변의 구분선은 사이드바 왼쪽(작업 영역과 만나는 변)에 `separator` 색으로 선다. 왼쪽 변이면 오른쪽이다.
#[test]
fn the_separator_stands_toward_the_work_area_in_the_separator_color() {
    let theme = crate::host_shell::latte_theme();
    let half = theme.border_width.value() / 2.0;
    let color = theme.separator.to_egui_premultiplied();
    for side in [BaySide::Right, BaySide::Left] {
        let (rects, painted) = painted_window(side, "medium", "medium");
        let expect = match side {
            BaySide::Right => rects.sidebar.left() + half,
            _ => rects.sidebar.right() - half,
        };
        let drawn = painted.shapes.iter().any(|s| match s {
            egui::Shape::LineSegment { points, stroke } => {
                points[0].x == expect
                    && points[1].x == expect
                    && stroke.color == color
                    && stroke.width == theme.border_width.value()
            }
            _ => false,
        });
        assert!(drawn, "{side:?}: no separator line at {}", expect);
    }
}

/// 좁은 단계에서도 수·배지·REMOTE 줄 글자는 넓은 단계와 같은 크기로 그려진다. 줄어드는 것은 이름뿐이다.
#[test]
fn the_narrow_step_keeps_the_counts_and_badges_at_their_size() {
    let theme = crate::host_shell::latte_theme();
    // 숫자 칸의 넘침 표기. 본체는 lang 키가 아니라 COUNT_DISPLAY_MAX 뒤에 + 를 붙여 그린다.
    let overflow = "99+";
    for scale in SCALES {
        let th = sidebar::with_zoom(&theme, theme.ui_zoom * ui_zoom_for(scale));
        let sizes = |step: &str| {
            let width = sidebar_width_for(step).value();
            let painted = paint(|ui| sidebar_running_count::least_room_rows(ui, &th, width));
            let mut found: Vec<(String, egui::Vec2)> = painted
                .texts
                .iter()
                .filter(|t| {
                    [overflow, "3", "12", "14", "1"].contains(&t.text.as_str())
                        || t.text.eq_ignore_ascii_case("remote")
                })
                .map(|t| (t.text.clone(), t.rect.size()))
                .collect();
            found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.x.total_cmp(&b.1.x)));
            found
        };
        let narrow = sizes("narrow");
        assert!(
            narrow.iter().any(|(t, _)| *t == overflow),
            "{scale}: {narrow:?}"
        );
        assert_eq!(narrow, sizes("wide"), "{scale}");
    }
}
