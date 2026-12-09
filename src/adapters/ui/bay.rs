//! 메인 창의 Bay 배치와, 그 배치로 구하는 작업 영역. 사이드바 자리와 작업 영역이 같은 배치에서 나온다.

use tasty_bay_layout::{Bay, BayLayout, BaySide, solve};

use crate::model::{LogicalPx, PhysicalPx, PhysicalRect};
use crate::settings::BarsSettings;

/// 사이드바의 숨김 상태와 바 설정에서 메인 창의 배치를 만든다. 지금은 좌측 Bay 하나이고, 두께는 그 변의 폭
/// 단계(UI 배율과 무관한 px)다.
pub(crate) fn main_layout(sidebar_visible: bool, bars: &BarsSettings) -> BayLayout {
    BayLayout {
        left: Some(Bay {
            thickness: bars.left.width_px(),
            hidden: !sidebar_visible,
        }),
        ..BayLayout::default()
    }
}

/// 부팅은 사이드바를 보이는 상태로 시작한다. 첫 터미널 격자를 이 배치로 계산한다.
pub(crate) fn boot_layout(bars: &BarsSettings) -> BayLayout {
    main_layout(true, bars)
}

/// 이 배치에서 사이드바가 보이는지. 한 프레임의 사이드바·다시 여는 탭·작업 영역은 프레임 앞에서 확정한 이 배치를
/// 함께 읽는다. 프레임 중에 바뀐 `sidebar_visible`은 다음 프레임 배치부터 반영된다.
pub(crate) fn sidebar_shown(layout: &BayLayout) -> bool {
    layout.left.is_some_and(|bay| !bay.hidden)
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

/// 다시 여는 탭이 기준으로 삼는 작업 영역(egui 논리 좌표). 타이틀바 아래에서 Bay가 차지하고 남은 영역이며,
/// 상태바를 뺀 터미널 영역과 달리 상태바 줄을 포함한다.
pub(crate) fn reopen_area(
    screen: egui::Rect,
    layout: &BayLayout,
    top_inset: PhysicalPx,
    scale_factor: f32,
) -> egui::Rect {
    let area = work_area(
        LogicalPx(screen.width()).to_physical(scale_factor),
        LogicalPx(screen.height()).to_physical(scale_factor),
        layout,
        top_inset,
        PhysicalPx(0.0),
        scale_factor,
    );
    super::to_egui_rect(area, scale_factor).translate(screen.min.to_vec2())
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
        let bars = BarsSettings::default();
        let full = bars.left.width_px();

        let shown = main_layout(true, &bars);
        assert_eq!(sidebar_width(&shown), full);

        // 숨기면 자리를 차지하지 않는다. 두 상태 말고 다른 폭은 없다.
        let hidden = main_layout(false, &bars);
        assert_eq!(sidebar_width(&hidden), LogicalPx(0.0));
        let r = work_area(px(800.0), px(600.0), &hidden, px(0.0), px(0.0), 1.0);
        assert_eq!(xywh(r), (0.0, 0.0, 800.0, 600.0));

        assert!(shown.right.is_none() && shown.top.is_none() && shown.bottom.is_none());
    }

    /// 배치의 폭은 고른 단계 px이고 UI 배율과 관계없다. 같은 배율에서 사이드바 안쪽 토큰은 배율을 탄다.
    #[test]
    fn the_layout_width_is_the_step_whatever_the_ui_scale() {
        for scale in crate::settings::UI_SCALE_CHOICES {
            let zoom = crate::settings::AppearanceSettings::ui_scale_factor_for(scale);
            let theme = tasty_type_appearance::theme::Theme::with_colors_and_zoom(
                tasty_themes::mocha_fallback().to_colors(),
                false,
                zoom,
            );
            for (step, width) in [("narrow", 176.0), ("medium", 212.0), ("wide", 256.0)] {
                let mut bars = BarsSettings::default();
                bars.left.width = step.to_string();
                let layout = main_layout(true, &bars);
                assert_eq!(sidebar_width(&layout), LogicalPx(width), "{scale} {step}");
            }
            assert_eq!(
                theme.item_height_interactive,
                LogicalPx((28.0 * zoom).round()),
                "{scale}"
            );
        }
        // 모르는 단계는 기본 단계로 읽는다.
        let mut bars = BarsSettings::default();
        bars.left.width = "huge".to_string();
        assert_eq!(sidebar_width(&main_layout(true, &bars)), LogicalPx(212.0));
    }

    #[test]
    fn the_reopen_area_starts_below_the_titlebar_and_keeps_the_status_bar_row() {
        let bars = BarsSettings::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));

        let hidden = main_layout(false, &bars);
        let r = reopen_area(screen, &hidden, px(72.0), 2.0);
        assert_eq!(
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 36.0), egui::pos2(800.0, 600.0))
        );

        let shown = main_layout(true, &bars);
        let width = bars.left.width_px().value();
        let r = reopen_area(screen, &shown, px(36.0), 1.0);
        assert_eq!(
            r,
            egui::Rect::from_min_max(egui::pos2(width, 36.0), egui::pos2(800.0, 600.0))
        );
    }

    #[test]
    fn boot_area_subtracts_only_the_expanded_sidebar() {
        let bars = BarsSettings::default();
        let width = bars.left.width_px().value();
        let layout = boot_layout(&bars);

        let r = boot_area(px(1280.0), px(800.0), &layout, 1.0);
        assert_eq!(xywh(r), (width, 0.0, 1280.0 - width, 800.0));

        let r = boot_area(px(1280.0), px(800.0), &layout, 2.0);
        assert_eq!(xywh(r), (width * 2.0, 0.0, 1280.0 - width * 2.0, 800.0));

        // 창이 사이드바보다 좁아도 폭은 1px 아래로 내려가지 않는다.
        let r = boot_area(px(50.0), px(800.0), &layout, 1.0);
        assert_eq!(r.width.value(), 1.0);
    }
}
