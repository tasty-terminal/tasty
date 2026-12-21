//! 툴팁·좁은 창 표본: 넓은 팝업이 제 크기로 창 안에 들어와 연 바 위에 놓이는지, 왼쪽 변 툴팁 창의 구분선 자리.

use super::*;
use crate::catalog::components::primitives::painted::paint;

/// 정본 `popup-in-a-narrow-window`: 640 창, 오른쪽 넓은 사이드바, UI 배율 1.2. 알림 팝업은 작업 영역보다 넓고, 제
/// 크기를 지킨 채 창 왼쪽 끝으로 당겨져 사이드바 위에 놓인다.
#[test]
fn a_popup_wider_than_the_work_area_keeps_its_size_inside_the_window() {
    let base = crate::host_shell::latte_theme();
    let zoom = crate::catalog::layouts_bars::ui_zoom_for("large");
    let th = sidebar::with_zoom(&base, base.ui_zoom * zoom);
    let size = egui::vec2(
        th.notifications_popup_width().value(),
        (NARROW_POPUP_H.value() * th.ui_zoom).round(),
    );
    let mut rects = None;
    drop(paint(|ui| {
        rects = Some(window(
            ui,
            &base,
            SidebarScope("gallery.bars.test.narrow"),
            BaySide::Right,
            "wide",
            "large",
            egui::vec2(NARROW_W.value(), NARROW_H.value()),
        ));
    }));
    let WindowRects { frame, sidebar } = rects.expect("drawn");
    let room = frame.shrink(base.border_width.value());
    let work = sidebar.left() - room.left();
    assert!(size.x > work, "popup {} work area {work}", size.x);
    let popup = narrow_popup_rect(&base, room, sidebar, size);
    assert_eq!(popup.size(), size);
    assert!(room.contains_rect(popup), "{popup:?} {room:?}");
    assert_eq!(popup.left(), room.left());
    assert!(
        popup.right() > sidebar.left(),
        "the popup lies over the sidebar"
    );
}

/// 왼쪽 변의 툴팁 창은 사이드바 오른쪽 변(작업 영역 쪽)에 `separator` 색 구분선을 긋는다.
#[test]
fn a_left_edge_tip_draws_its_separator_toward_the_work_area() {
    let theme = crate::host_shell::latte_theme();
    let mut bar = None;
    let painted = paint(|ui| {
        edge_tip(
            ui,
            &theme,
            BaySide::Left,
            "left",
            TipText {
                text: t("sidebar.collapse_button"),
                second: None,
            },
            TIP_WORK_W,
            Align::End,
            TIP_H,
            |ui, rect| {
                bar = Some(rect);
                collapse_button(ui, &theme, BaySide::Left)
            },
        );
    });
    let bar = bar.expect("drawn");
    let x = bar.right() - theme.border_width.value() / 2.0;
    let color = theme.separator.to_egui_premultiplied();
    let drawn = painted.shapes.iter().any(|s| match s {
        egui::Shape::LineSegment { points, stroke } => {
            points[0].x == x && points[1].x == x && stroke.color == color
        }
        _ => false,
    });
    assert!(drawn, "no separator at {x}");
}
