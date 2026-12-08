//! 자리 계산 규칙(숨김, 모서리 소유, 배율, 가운데 보호)과 실제 창 골격을 배치로 적을 수 있는지를 검사한다.

use tasty_type_geometry::length::{LogicalPx, PhysicalPx};
use tasty_type_geometry::rect::PhysicalRect;

use crate::{Bay, BayCorners, BayLayout, BaySide, CornerOwner, SolvedLayout, solve};

fn bounds(x: f32, y: f32, width: f32, height: f32) -> PhysicalRect {
    PhysicalRect {
        x: PhysicalPx(x),
        y: PhysicalPx(y),
        width: PhysicalPx(width),
        height: PhysicalPx(height),
    }
}

fn shown(thickness: f32) -> Option<Bay> {
    Some(Bay::shown(LogicalPx(thickness)))
}

fn xywh(rect: PhysicalRect) -> (f32, f32, f32, f32) {
    (
        rect.x.value(),
        rect.y.value(),
        rect.width.value(),
        rect.height.value(),
    )
}

fn bay(out: &SolvedLayout, side: BaySide) -> (f32, f32, f32, f32) {
    xywh(
        out.bay(side)
            .unwrap_or_else(|| panic!("{side:?} bay has no rect")),
    )
}

/// 네 변에 모두 Bay가 있는 배치. 두께는 변마다 달라 사각형을 서로 구분할 수 있다.
fn four_bays(corners: BayCorners) -> BayLayout {
    BayLayout {
        left: shown(100.0),
        right: shown(60.0),
        top: shown(40.0),
        bottom: shown(20.0),
        corners,
    }
}

#[test]
fn an_empty_layout_gives_the_whole_bounds_to_the_center() {
    let out = solve(&BayLayout::default(), bounds(10.0, 20.0, 800.0, 600.0), 1.0);

    assert_eq!(xywh(out.center), (10.0, 20.0, 800.0, 600.0));
    for side in [BaySide::Left, BaySide::Right, BaySide::Top, BaySide::Bottom] {
        assert!(out.bay(side).is_none(), "{side:?}");
    }
}

#[test]
fn a_left_bay_matches_the_single_sidebar_formula() {
    // 사이드바 하나만 빼던 계산: x = min(폭 × 배율, 창 폭 − 1), 폭 = max(창 폭 − x, 1).
    let cases = [
        (1920.0, 1080.0, 200.0, 1.0),
        (1920.0, 1080.0, 100.0, 2.0),
        (800.0, 600.0, 0.0, 1.5),
        (100.0, 100.0, 200.0, 1.0),
        (641.0, 480.0, 180.0, 1.25),
    ];
    for (width, height, sidebar, scale) in cases {
        let layout = BayLayout {
            left: shown(sidebar),
            ..BayLayout::default()
        };
        let out = solve(&layout, bounds(0.0, 0.0, width, height), scale);

        let expected_x = (sidebar * scale).min(width - 1.0);
        let expected_width = (width - expected_x).max(1.0);
        assert_eq!(
            xywh(out.center),
            (expected_x, 0.0, expected_width, height),
            "{width}x{height} sidebar {sidebar} scale {scale}"
        );
        assert_eq!(bay(&out, BaySide::Left), (0.0, 0.0, expected_x, height));
    }
}

#[test]
fn thickness_is_scaled_and_bounds_origin_is_kept() {
    let layout = BayLayout {
        left: shown(100.0),
        top: shown(30.0),
        ..BayLayout::default()
    };
    let out = solve(&layout, bounds(5.0, 36.0, 1000.0, 800.0), 2.0);

    assert_eq!(bay(&out, BaySide::Left), (5.0, 36.0, 200.0, 800.0));
    assert_eq!(xywh(out.center), (205.0, 96.0, 800.0, 740.0));
}

#[test]
fn left_and_right_bays_own_every_corner_by_default() {
    let out = solve(
        &four_bays(BayCorners::default()),
        bounds(0.0, 0.0, 1000.0, 800.0),
        1.0,
    );

    assert_eq!(bay(&out, BaySide::Left), (0.0, 0.0, 100.0, 800.0));
    assert_eq!(bay(&out, BaySide::Right), (940.0, 0.0, 60.0, 800.0));
    assert_eq!(bay(&out, BaySide::Top), (100.0, 0.0, 840.0, 40.0));
    assert_eq!(bay(&out, BaySide::Bottom), (100.0, 780.0, 840.0, 20.0));
    assert_eq!(xywh(out.center), (100.0, 40.0, 840.0, 740.0));
}

#[test]
fn top_and_bottom_bays_span_the_width_when_they_own_the_corners() {
    let out = solve(
        &four_bays(BayCorners::all(CornerOwner::TopBottom)),
        bounds(0.0, 0.0, 1000.0, 800.0),
        1.0,
    );

    assert_eq!(bay(&out, BaySide::Top), (0.0, 0.0, 1000.0, 40.0));
    assert_eq!(bay(&out, BaySide::Bottom), (0.0, 780.0, 1000.0, 20.0));
    assert_eq!(bay(&out, BaySide::Left), (0.0, 40.0, 100.0, 740.0));
    assert_eq!(bay(&out, BaySide::Right), (940.0, 40.0, 60.0, 740.0));
    assert_eq!(xywh(out.center), (100.0, 40.0, 840.0, 740.0));
}

#[test]
fn each_corner_is_decided_on_its_own() {
    let corners = BayCorners {
        top_left: CornerOwner::LeftRight,
        top_right: CornerOwner::TopBottom,
        bottom_left: CornerOwner::TopBottom,
        bottom_right: CornerOwner::LeftRight,
    };
    let out = solve(&four_bays(corners), bounds(0.0, 0.0, 1000.0, 800.0), 1.0);

    assert_eq!(bay(&out, BaySide::Left), (0.0, 0.0, 100.0, 780.0));
    assert_eq!(bay(&out, BaySide::Right), (940.0, 40.0, 60.0, 760.0));
    assert_eq!(bay(&out, BaySide::Top), (100.0, 0.0, 900.0, 40.0));
    assert_eq!(bay(&out, BaySide::Bottom), (0.0, 780.0, 940.0, 20.0));
}

#[test]
fn a_hidden_bay_takes_no_room_and_gives_its_corners_away() {
    let mut layout = four_bays(BayCorners::default());
    layout.left = Some(Bay {
        thickness: LogicalPx(100.0),
        hidden: true,
    });
    let out = solve(&layout, bounds(0.0, 0.0, 1000.0, 800.0), 1.0);

    assert!(out.left.is_none());
    // 좌측 Bay가 갖던 두 모서리를 상·하 Bay가 차지한다.
    assert_eq!(bay(&out, BaySide::Top), (0.0, 0.0, 940.0, 40.0));
    assert_eq!(bay(&out, BaySide::Bottom), (0.0, 780.0, 940.0, 20.0));
    assert_eq!(xywh(out.center), (0.0, 40.0, 940.0, 740.0));
}

#[test]
fn a_missing_bay_gives_its_corners_away_like_a_hidden_one() {
    let mut hidden = four_bays(BayCorners::all(CornerOwner::TopBottom));
    hidden.top = hidden.top.map(|bay| Bay {
        hidden: true,
        ..bay
    });
    let mut missing = hidden;
    missing.top = None;

    let from_hidden = solve(&hidden, bounds(0.0, 0.0, 1000.0, 800.0), 1.0);
    let from_missing = solve(&missing, bounds(0.0, 0.0, 1000.0, 800.0), 1.0);

    assert_eq!(bay(&from_hidden, BaySide::Left), (0.0, 0.0, 100.0, 780.0));
    for side in [BaySide::Left, BaySide::Right, BaySide::Bottom] {
        assert_eq!(
            bay(&from_hidden, side),
            bay(&from_missing, side),
            "{side:?}"
        );
    }
    assert!(from_hidden.top.is_none() && from_missing.top.is_none());
    assert_eq!(xywh(from_hidden.center), xywh(from_missing.center));
}

#[test]
fn the_center_keeps_one_pixel_when_bays_do_not_fit() {
    let out = solve(
        &four_bays(BayCorners::default()),
        bounds(0.0, 0.0, 120.0, 50.0),
        1.0,
    );

    // 좌·상 Bay가 먼저 자리를 얻고 우·하 Bay는 남은 길이만 얻는다.
    assert_eq!(bay(&out, BaySide::Left), (0.0, 0.0, 100.0, 50.0));
    assert_eq!(bay(&out, BaySide::Right), (101.0, 0.0, 19.0, 50.0));
    assert_eq!(xywh(out.center), (100.0, 40.0, 1.0, 1.0));
}

#[test]
fn bounds_smaller_than_one_pixel_do_not_move_the_center_origin() {
    // 타이틀바가 창 높이를 다 쓰면 bounds의 높이가 0이나 음수로 들어온다.
    for (width, height) in [(0.0, 0.0), (0.5, 0.5), (-36.0, -36.0), (800.0, 0.0)] {
        for layout in [BayLayout::default(), four_bays(BayCorners::default())] {
            let out = solve(&layout, bounds(10.0, 36.0, width, height), 1.0);

            assert!(out.center.x.value() >= 10.0, "{width}x{height}");
            assert!(out.center.y.value() >= 36.0, "{width}x{height}");
            assert!(out.center.width.value() >= 1.0, "{width}x{height}");
            assert!(out.center.height.value() >= 1.0, "{width}x{height}");
        }
        let empty = solve(
            &BayLayout::default(),
            bounds(10.0, 36.0, width, height),
            1.0,
        );
        assert_eq!(
            (empty.center.x.value(), empty.center.y.value()),
            (10.0, 36.0)
        );
    }
}

#[test]
fn bays_and_center_tile_the_bounds_without_overlap() {
    let b = bounds(7.0, 11.0, 1000.0, 800.0);
    for corners in [
        BayCorners::default(),
        BayCorners::all(CornerOwner::TopBottom),
        BayCorners {
            top_left: CornerOwner::TopBottom,
            ..BayCorners::default()
        },
    ] {
        let out = solve(&four_bays(corners), b, 1.5);
        let rects = [out.left, out.right, out.top, out.bottom, Some(out.center)];
        let area: f32 = rects
            .iter()
            .flatten()
            .map(|r| r.width.value() * r.height.value())
            .sum();
        assert_eq!(area, 1000.0 * 800.0, "{corners:?}");

        // 창 안의 표본 점마다 정확히 한 사각형에 든다.
        for step_x in 0..20 {
            for step_y in 0..20 {
                let x = PhysicalPx(7.0 + 25.0 + 50.0 * step_x as f32);
                let y = PhysicalPx(11.0 + 20.0 + 40.0 * step_y as f32);
                let hits = rects.iter().flatten().filter(|r| r.contains(x, y)).count();
                assert_eq!(hits, 1, "{corners:?} at {x:?} {y:?}");
            }
        }
    }
}

// ── 실제 창 골격을 배치로 적을 수 있는지 ──

#[test]
fn the_settings_window_skeleton_can_be_written_as_a_layout() {
    // 헤더가 전체 폭, 그 아래 좌측 메뉴가 바닥까지, 푸터는 메뉴 오른쪽에만 놓인다.
    let layout = BayLayout {
        top: shown(48.0),
        left: shown(200.0),
        bottom: shown(56.0),
        right: None,
        corners: BayCorners {
            top_left: CornerOwner::TopBottom,
            top_right: CornerOwner::TopBottom,
            bottom_left: CornerOwner::LeftRight,
            bottom_right: CornerOwner::LeftRight,
        },
    };
    let out = solve(&layout, bounds(0.0, 0.0, 900.0, 640.0), 1.0);

    assert_eq!(bay(&out, BaySide::Top), (0.0, 0.0, 900.0, 48.0));
    assert_eq!(bay(&out, BaySide::Left), (0.0, 48.0, 200.0, 592.0));
    assert_eq!(bay(&out, BaySide::Bottom), (200.0, 584.0, 700.0, 56.0));
    assert_eq!(xywh(out.center), (200.0, 48.0, 700.0, 536.0));
}

#[test]
fn the_plugins_window_skeleton_can_be_written_as_a_layout() {
    // 헤더가 전체 폭, 그 아래 좌측 목록.
    let layout = BayLayout {
        top: shown(48.0),
        left: shown(240.0),
        corners: BayCorners::all(CornerOwner::TopBottom),
        ..BayLayout::default()
    };
    let out = solve(&layout, bounds(0.0, 0.0, 800.0, 600.0), 1.0);

    assert_eq!(bay(&out, BaySide::Top), (0.0, 0.0, 800.0, 48.0));
    assert_eq!(bay(&out, BaySide::Left), (0.0, 48.0, 240.0, 552.0));
    assert_eq!(xywh(out.center), (240.0, 48.0, 560.0, 552.0));
}

#[test]
fn the_quit_window_skeleton_can_be_written_as_a_layout() {
    // 하단 버튼 줄 하나.
    let layout = BayLayout {
        bottom: shown(52.0),
        ..BayLayout::default()
    };
    let out = solve(&layout, bounds(0.0, 0.0, 420.0, 200.0), 1.0);

    assert_eq!(bay(&out, BaySide::Bottom), (0.0, 148.0, 420.0, 52.0));
    assert_eq!(xywh(out.center), (0.0, 0.0, 420.0, 148.0));
}
