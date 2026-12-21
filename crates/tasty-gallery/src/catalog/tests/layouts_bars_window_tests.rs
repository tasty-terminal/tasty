//! 메인 창 표본: 네 변의 사각형은 `solve`가 정하고, 상·하 바는 `band-height`, 하단바는 상태바 아래다.

use super::*;
use crate::catalog::components::primitives::painted::paint;

const ZOOMS: [f32; 3] = [0.85, 1.0, 1.2];

fn theme(zoom: f32) -> Theme {
    with_zoom(&crate::host_shell::latte_theme(), zoom)
}

fn drawn(th: &Theme, win: &MainWindow) -> WindowRects {
    let mut seen = None;
    drop(paint(|ui| seen = Some(main_window(ui, th, win))));
    seen.expect("drawn")
}

fn window(bars: Bars, corners: BayCorners, title_bar: bool) -> MainWindow {
    MainWindow {
        bars,
        corners,
        step: "narrow",
        size: egui::vec2(CORNERS_W.value(), CORNERS_H.value()),
        title_bar,
        scopes: scopes!("test"),
    }
}

/// 섞인 모서리(왼쪽 위 상단, 오른쪽 위 오른쪽, 왼쪽 아래 왼쪽, 오른쪽 아래 하단)의 네 바는 `solve`가 낸 사각형에
/// 그려지고, 모서리를 가진 바가 창 끝까지 간다.
#[test]
fn mixed_corners_draw_the_bars_where_solve_puts_them() {
    let th = theme(1.0);
    let win = window(ALL_OPEN, MIXED, false);
    let rects = drawn(&th, &win);
    let layout = layout(
        ALL_OPEN,
        MIXED,
        sidebar_width_for("narrow"),
        th.band_height(),
    );
    let solved = solve_in(&layout, rects.bounds);
    for side in SIDES {
        let want = solved.bay(side).map(|r| to_rect(r, rects.bounds));
        assert_eq!(rects.bay(side), want, "{side:?}");
    }
    assert_eq!(rects.work, to_rect(solved.center, rects.bounds));
    let b = rects.bounds;
    let [left, right, top, bottom] = rects.bays.map(|r| r.expect("open"));
    assert_eq!(top.left(), b.left());
    assert_eq!(top.right(), right.left());
    assert_eq!(right.top(), b.top());
    assert_eq!(right.bottom(), bottom.top());
    assert_eq!(bottom.right(), b.right());
    assert_eq!(left.top(), top.bottom());
    assert_eq!(left.bottom(), b.bottom());
}

/// 상·하 바의 두께는 UI 배율마다 `band_height()`다.
#[test]
fn top_and_bottom_bars_are_one_band_height() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let rects = drawn(&th, &window(ALL_OPEN, SIDES_OWN, true));
        for side in [BaySide::Top, BaySide::Bottom] {
            let bar = rects.bay(side).expect("open");
            assert_eq!(bar.height(), th.band_height().value(), "{zoom} {side:?}");
        }
    }
}

/// 하단바는 작업 영역의 상태바 아래에 서고, 타이틀바는 모든 바 위에 남는다.
#[test]
fn the_bottom_bar_sits_below_the_status_bar() {
    let th = theme(1.0);
    let bars = Bars {
        left: Edge::Open,
        bottom: Edge::Open,
        ..Bars::default()
    };
    let rects = drawn(&th, &window(bars, SIDES_OWN, true));
    let bottom = rects.bay(BaySide::Bottom).expect("open");
    assert_eq!(rects.status.bottom(), rects.work.bottom());
    assert!(rects.status.bottom() <= bottom.top());
    assert_eq!(
        rects.bounds.top() - th.titlebar_height.value(),
        rects.bay(BaySide::Left).expect("open").top() - th.titlebar_height.value()
    );
}

/// 모서리를 가진 왼쪽 사이드바가 접히면 상단바가 왼쪽 끝까지 가고, 탭은 작업 영역 위 끝에서
/// `space-md - band-height`에 선다(정본 `corner-collapse` 셋째 표본).
#[test]
fn a_collapsed_corner_sidebar_tab_moves_with_the_work_area_edge() {
    let th = theme(1.0);
    let bars = Bars {
        left: Edge::Collapsed,
        top: Edge::Open,
        ..Bars::default()
    };
    let rects = drawn(&th, &window(bars, SIDES_OWN, false));
    assert_eq!(rects.bay(BaySide::Left), None);
    assert_eq!(
        rects.bay(BaySide::Top).expect("open").left(),
        rects.bounds.left()
    );
    let layout = layout(
        bars,
        SIDES_OWN,
        sidebar_width_for("narrow"),
        th.band_height(),
    );
    let along = sidebar_tab_along(
        &layout,
        rects.bounds,
        BaySide::Left,
        rects.work,
        th.spacing_md.value(),
    );
    assert_eq!(
        along,
        Some(th.spacing_md.value() - th.band_height().value())
    );
}
