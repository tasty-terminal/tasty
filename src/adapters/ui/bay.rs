//! 메인 창의 Bay 배치와, 그 배치로 구하는 작업 영역. 사이드바 자리와 작업 영역이 같은 배치에서 나온다.

use tasty_bay_layout::{Bay, BayLayout, BaySide, solve};

use crate::model::{LogicalPx, PhysicalPx, PhysicalRect};
use crate::settings::AppearanceSettings;

/// 접힌 사이드바의 폭.
const COLLAPSED_SIDEBAR_WIDTH: LogicalPx = LogicalPx(48.0);

/// 사이드바의 숨김·접힘 상태와 설정에서 메인 창의 배치를 만든다. 지금은 좌측 Bay 하나다.
pub(crate) fn main_layout(
    sidebar_visible: bool,
    sidebar_collapsed: bool,
    appearance: &AppearanceSettings,
) -> BayLayout {
    let thickness = if sidebar_collapsed {
        COLLAPSED_SIDEBAR_WIDTH
    } else {
        appearance.scaled_sidebar_width()
    };
    BayLayout {
        left: Some(Bay {
            thickness,
            hidden: !sidebar_visible,
        }),
        ..BayLayout::default()
    }
}

/// 부팅은 사이드바를 펼친 상태로 시작한다. 첫 터미널 격자를 이 배치로 계산한다.
pub(crate) fn boot_layout(appearance: &AppearanceSettings) -> BayLayout {
    main_layout(true, false, appearance)
}

/// 사이드바가 차지하는 논리 폭. 숨겼으면 0이다. 창 폭에 맞춰 줄어든 값이 아니라 배치에 적힌 값이다.
pub(crate) fn sidebar_width(layout: &BayLayout) -> LogicalPx {
    layout.shown_thickness(BaySide::Left)
}

/// 타이틀바 아래에서 Bay가 차지하고 남은 영역에서 상태바를 뺀 작업 영역.
pub(crate) fn work_area(
    surface_width: PhysicalPx,
    surface_height: PhysicalPx,
    layout: &BayLayout,
    top_inset: PhysicalPx,
    bottom_inset: PhysicalPx,
    scale_factor: f32,
) -> PhysicalRect {
    let below_titlebar = PhysicalRect {
        x: PhysicalPx(0.0),
        y: top_inset,
        width: surface_width,
        height: surface_height - top_inset,
    };
    let center = solve(layout, below_titlebar, scale_factor).center;
    PhysicalRect {
        // 1px 하한은 상태바까지 뺀 최종 높이에 건다.
        height: (center.height - bottom_inset).max(PhysicalPx(1.0)),
        ..center
    }
}

/// 첫 터미널 격자를 계산할 영역. 타이틀바와 상태바를 빼지 않은 창 전체에서 Bay만 뺀다.
pub(crate) fn boot_area(
    surface_width: PhysicalPx,
    surface_height: PhysicalPx,
    layout: &BayLayout,
    scale_factor: f32,
) -> PhysicalRect {
    let window = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: surface_width,
        height: surface_height,
    };
    solve(layout, window, scale_factor).center
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(value: f32) -> PhysicalPx {
        PhysicalPx(value)
    }

    /// 좌측 Bay 하나에 주어진 폭을 준 배치.
    fn left(width: f32) -> BayLayout {
        BayLayout {
            left: Some(Bay::shown(LogicalPx(width))),
            ..BayLayout::default()
        }
    }

    fn xywh(rect: PhysicalRect) -> (f32, f32, f32, f32) {
        (
            rect.x.value(),
            rect.y.value(),
            rect.width.value(),
            rect.height.value(),
        )
    }

    #[test]
    fn work_area_basic() {
        let r = work_area(px(1920.0), px(1080.0), &left(200.0), px(0.0), px(0.0), 1.0);
        assert_eq!(xywh(r), (200.0, 0.0, 1720.0, 1080.0));
    }

    #[test]
    fn work_area_with_scale() {
        let r = work_area(px(1920.0), px(1080.0), &left(100.0), px(0.0), px(0.0), 2.0);
        assert_eq!(xywh(r), (200.0, 0.0, 1720.0, 1080.0));
    }

    #[test]
    fn work_area_sidebar_clamped() {
        // 사이드바가 창보다 넓으면 x는 창 폭 − 1px에서 멈추고 폭은 1px이다.
        let r = work_area(px(100.0), px(100.0), &left(200.0), px(0.0), px(0.0), 1.0);
        assert_eq!(xywh(r), (99.0, 0.0, 1.0, 100.0));
    }

    #[test]
    fn work_area_zero_sidebar() {
        let r = work_area(px(800.0), px(600.0), &left(0.0), px(0.0), px(0.0), 1.5);
        assert_eq!(xywh(r), (0.0, 0.0, 800.0, 600.0));
    }

    #[test]
    fn work_area_with_top_inset() {
        let r = work_area(px(1920.0), px(1080.0), &left(200.0), px(36.0), px(0.0), 1.0);
        assert_eq!(xywh(r), (200.0, 36.0, 1720.0, 1044.0));
    }

    #[test]
    fn work_area_with_bottom_inset() {
        let r = work_area(
            px(1920.0),
            px(1080.0),
            &left(200.0),
            px(36.0),
            px(24.0),
            1.0,
        );
        assert_eq!(xywh(r), (200.0, 36.0, 1720.0, 1020.0));
    }

    #[test]
    fn work_area_height_floor_applies_after_the_status_bar() {
        // 타이틀바와 상태바가 창 높이를 다 쓰면 높이는 0이나 음수가 아니라 1px이다.
        for height in [0.0, 10.0, 36.0, 59.0, 60.0] {
            let r = work_area(px(800.0), px(height), &left(200.0), px(36.0), px(24.0), 1.0);
            assert_eq!(r.height.value(), 1.0, "window height {height}");
        }
        let r = work_area(px(800.0), px(61.0), &left(200.0), px(36.0), px(24.0), 1.0);
        assert_eq!(r.height.value(), 1.0);
        // 창이 타이틀바보다 낮아도 작업 영역은 타이틀바 아래에서 시작한다.
        let r = work_area(px(800.0), px(0.0), &left(200.0), px(36.0), px(24.0), 1.0);
        assert_eq!((r.x.value(), r.y.value()), (200.0, 36.0));
        let r = work_area(px(0.0), px(0.0), &left(200.0), px(36.0), px(24.0), 1.0);
        assert_eq!((r.x.value(), r.y.value()), (0.0, 36.0));
        let r = work_area(px(800.0), px(62.0), &left(200.0), px(36.0), px(24.0), 1.0);
        assert_eq!(r.height.value(), 2.0);
    }

    #[test]
    fn main_layout_follows_the_sidebar_state() {
        let appearance = AppearanceSettings::default();
        let full = appearance.scaled_sidebar_width();

        let shown = main_layout(true, false, &appearance);
        assert_eq!(sidebar_width(&shown), full);

        let collapsed = main_layout(true, true, &appearance);
        assert_eq!(sidebar_width(&collapsed), COLLAPSED_SIDEBAR_WIDTH);

        // 숨기면 접힘 여부와 관계없이 자리를 차지하지 않는다.
        for collapsed in [false, true] {
            let hidden = main_layout(false, collapsed, &appearance);
            assert_eq!(sidebar_width(&hidden), LogicalPx(0.0));
            let r = work_area(px(800.0), px(600.0), &hidden, px(0.0), px(0.0), 1.0);
            assert_eq!(xywh(r), (0.0, 0.0, 800.0, 600.0));
        }

        assert!(shown.right.is_none() && shown.top.is_none() && shown.bottom.is_none());
    }

    #[test]
    fn boot_area_subtracts_only_the_expanded_sidebar() {
        let appearance = AppearanceSettings::default();
        let width = appearance.scaled_sidebar_width().value();
        let layout = boot_layout(&appearance);

        let r = boot_area(px(1280.0), px(800.0), &layout, 1.0);
        assert_eq!(xywh(r), (width, 0.0, 1280.0 - width, 800.0));

        let r = boot_area(px(1280.0), px(800.0), &layout, 2.0);
        assert_eq!(xywh(r), (width * 2.0, 0.0, 1280.0 - width * 2.0, 800.0));

        // 창이 사이드바보다 좁아도 폭은 1px 아래로 내려가지 않는다.
        let r = boot_area(px(50.0), px(800.0), &layout, 1.0);
        assert_eq!(r.width.value(), 1.0);
    }
}
