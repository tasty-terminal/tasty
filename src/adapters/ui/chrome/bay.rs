//! 메인 창의 Bay 배치와, 그 배치로 구하는 작업 영역. 사이드바 자리와 작업 영역이 같은 배치에서 나온다.

use tasty_bay_layout::{Bay, BayCorners, BayLayout, BaySide, CornerOwner, solve};

use crate::model::{LogicalPx, PhysicalPx, PhysicalRect};
use crate::settings::Settings;

/// 메인 창의 최소 크기(논리 px). 첫 창과 새 창이 같은 값을 쓴다. 좌·우에 wide 사이드바를 함께 두어도 가운데가
/// 남는 크기다(시험 `the_minimum_window_keeps_a_center_between_two_wide_sidebars`).
pub(crate) const MIN_WINDOW_SIZE: (u32, u32) = (640, 480);

/// 사이드바가 설 수 있는 변. 사이드바마다 둔 창 상태 배열(`MainViewState::sidebar_visible` 등)의 순서이기도 하다.
pub(crate) const SIDEBAR_SIDES: [BaySide; 2] = [BaySide::Left, BaySide::Right];

/// `side` 사이드바의 창 상태 배열 자리: 왼쪽 0, 오른쪽 1. 상·하 변은 사이드바가 아니다.
pub(crate) fn sidebar_slot(side: BaySide) -> usize {
    match side {
        BaySide::Right => 1,
        _ => 0,
    }
}

/// 창 상태가 정하는 바마다의 보임. 꺼진 바(`on` 거짓)는 이 값과 무관하게 배치에 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BarsShown {
    pub(crate) left: bool,
    pub(crate) right: bool,
    pub(crate) top: bool,
    pub(crate) bottom: bool,
}

impl BarsShown {
    /// 새 창과 부팅의 시작 값: 모두 보임.
    pub(crate) const ALL: Self = Self {
        left: true,
        right: true,
        top: true,
        bottom: true,
    };
}

/// 상·하 바의 두께. `band_height()`(UI 배율을 곱해 반올림한 논리 px)이고, 배율은 같은 설정 스냅샷의
/// `appearance.ui_scale_factor()`에서 읽는다.
pub(crate) fn band_thickness(settings: &Settings) -> LogicalPx {
    let th = crate::theme::theme();
    tasty_type_appearance::theme::Theme::with_colors_and_zoom(
        th.to_colors(),
        th.is_light,
        settings.appearance.ui_scale_factor(),
    )
    .band_height()
}

/// 두 사이드바에 같은 보임을 주어 메인 창의 배치를 만든다. 상·하 바는 보임으로 둔다(시험·부팅용 단축).
pub(crate) fn main_layout(sidebars_visible: bool, settings: &Settings) -> BayLayout {
    main_layout_shown(
        BarsShown {
            left: sidebars_visible,
            right: sidebars_visible,
            ..BarsShown::ALL
        },
        settings,
    )
}

/// 바마다의 보임과 설정에서 메인 창의 배치를 만든다. 사이드바는 켜진(`on`) 좌·우 변마다의 Bay이고 두께는 그 변의
/// 폭 단계 px(UI 배율과 무관)다. 상·하 바는 켜졌을 때(`on`)만 Bay가 있고 두께는 [`band_thickness`]다. 모서리는
/// `[bars.corners]`에서 옮긴다.
pub(crate) fn main_layout_shown(shown: BarsShown, settings: &Settings) -> BayLayout {
    let bars = &settings.bars;
    let sidebar = |bar: &crate::settings::BarSettings, visible: bool| {
        bar.on.then(|| Bay {
            thickness: bar.width_px(),
            hidden: !visible,
        })
    };
    let band = |on: bool, visible: bool| {
        on.then(|| Bay {
            thickness: band_thickness(settings),
            hidden: !visible,
        })
    };
    let owner = |held: bool| {
        if held {
            CornerOwner::TopBottom
        } else {
            CornerOwner::LeftRight
        }
    };
    let [top_left, top_right, bottom_left, bottom_right] = bars.corners.held_by_bands();
    BayLayout {
        left: sidebar(&bars.left, shown.left),
        right: sidebar(&bars.right, shown.right),
        top: band(bars.top.on, shown.top),
        bottom: band(bars.bottom.on, shown.bottom),
        corners: BayCorners {
            top_left: owner(top_left),
            top_right: owner(top_right),
            bottom_left: owner(bottom_left),
            bottom_right: owner(bottom_right),
        },
    }
}

/// 부팅은 사이드바를 보이는 상태로 시작한다. 첫 터미널 격자를 이 배치로 계산한다.
pub(crate) fn boot_layout(settings: &Settings) -> BayLayout {
    main_layout(true, settings)
}

/// 이 배치에서 사이드바가 선 변들(왼쪽, 오른쪽 순). 꺼진 사이드바는 Bay가 없어 빠진다.
pub(crate) fn sidebar_sides(layout: &BayLayout) -> impl Iterator<Item = BaySide> + '_ {
    SIDEBAR_SIDES
        .into_iter()
        .filter(|side| layout.bay(*side).is_some())
}

/// 이 배치에서 사이드바가 선 첫 변(왼쪽이 먼저). 사이드바가 하나인 시험이 읽는다.
#[cfg(test)]
pub(crate) fn sidebar_side(layout: &BayLayout) -> Option<BaySide> {
    sidebar_sides(layout).next()
}

/// 이 배치에서 `side` 사이드바가 보이는지. 한 프레임의 사이드바·다시 여는 탭·작업 영역은 프레임 앞에서 확정한 이
/// 배치를 함께 읽는다. 프레임 중에 바뀐 `sidebar_visible`은 다음 프레임 배치부터 반영된다.
pub(crate) fn sidebar_shown(layout: &BayLayout, side: BaySide) -> bool {
    layout.is_shown(side)
}

/// `side` 사이드바가 차지하는 논리 폭. 없거나 숨겼으면 0이다. 창 폭에 맞춰 줄어든 값이 아니라 배치에 적힌 값이다.
/// 디버그 정보(debug 빌드)와 시험만 읽는다.
#[cfg(any(test, debug_assertions))]
pub(crate) fn sidebar_width(layout: &BayLayout, side: BaySide) -> LogicalPx {
    layout.shown_thickness(side)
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
    super::super::to_egui_rect(area, scale_factor).translate(screen.min.to_vec2())
}

/// 타이틀바 아래 영역에서 `side` 변의 Bay가 차지하는 사각형(egui 논리 좌표). 그 Bay가 자리를 차지하지 않으면
/// `None`이다. 바는 이 사각형 안에 그린다.
pub(crate) fn bay_rect(
    screen: egui::Rect,
    layout: &BayLayout,
    side: BaySide,
    top_inset: PhysicalPx,
    scale_factor: f32,
) -> Option<egui::Rect> {
    let width = LogicalPx(screen.width()).to_physical(scale_factor);
    let height = LogicalPx(screen.height()).to_physical(scale_factor);
    let below_titlebar = PhysicalRect {
        x: PhysicalPx(0.0),
        y: top_inset,
        width,
        height: height - top_inset,
    };
    let rect = solve(layout, below_titlebar, scale_factor).bay(side)?;
    Some(super::super::to_egui_rect(rect, scale_factor).translate(screen.min.to_vec2()))
}

/// 시험에서 바 설정 하나만 바꾼 설정을 만든다.
#[cfg(test)]
pub(crate) fn with_bars(bars: &crate::settings::BarsSettings) -> Settings {
    Settings {
        bars: bars.clone(),
        ..Settings::default()
    }
}

/// `side` 사이드바와 작업 영역이 만나는 x(egui 논리 좌표). 그 사이드바가 보이지 않으면 `None`이다. 구분선이 이
/// 경계에 서므로 egui 패널의 사각형이 아니라 작업 영역과 같은 `solve` 결과에서 읽는다.
#[cfg(test)]
pub(crate) fn sidebar_edge_x(
    screen: egui::Rect,
    layout: &BayLayout,
    side: BaySide,
    scale_factor: f32,
) -> Option<f32> {
    if !sidebar_shown(layout, side) {
        return None;
    }
    let center = reopen_area(screen, layout, PhysicalPx(0.0), scale_factor);
    Some(match side {
        BaySide::Right => center.right(),
        _ => center.left(),
    })
}

/// CPU 부팅, GPU 초기화와 매 프레임에서 같은 창 경계를 사용한다.
pub(crate) fn window_work_area(
    width: PhysicalPx,
    height: PhysicalPx,
    layout: &BayLayout,
    scale: f32,
) -> PhysicalRect {
    work_area(
        width,
        height,
        layout,
        super::super::titlebar::top_inset(scale),
        super::super::status_bar_bottom_inset(scale),
        scale,
    )
}

/// 분할 전 첫 터미널도 탭 줄 아래에서 시작한다.
pub(crate) fn initial_terminal_area(
    width: PhysicalPx,
    height: PhysicalPx,
    layout: &BayLayout,
    scale: f32,
) -> PhysicalRect {
    let area = window_work_area(width, height, layout, scale);
    let tabs = crate::theme::theme().tab_bar_height.to_physical(scale);
    PhysicalRect {
        y: area.y + tabs,
        height: (area.height - tabs).max(PhysicalPx(1.0)),
        ..area
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::BarsSettings;

    fn bars_only(w: PhysicalPx, h: PhysicalPx, layout: &BayLayout, scale: f32) -> PhysicalRect {
        work_area(w, h, layout, px(0.), px(0.), scale)
    }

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

        let shown = main_layout(true, &with_bars(&bars));
        assert_eq!(sidebar_width(&shown, BaySide::Left), full);

        // 숨기면 자리를 차지하지 않는다. 두 상태 말고 다른 폭은 없다.
        let hidden = main_layout(false, &with_bars(&bars));
        assert_eq!(sidebar_width(&hidden, BaySide::Left), LogicalPx(0.0));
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
                let layout = main_layout(true, &with_bars(&bars));
                assert_eq!(
                    sidebar_width(&layout, BaySide::Left),
                    LogicalPx(width),
                    "{scale} {step}"
                );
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
        assert_eq!(
            sidebar_width(&main_layout(true, &with_bars(&bars)), BaySide::Left),
            LogicalPx(212.0)
        );
    }

    fn bars_on(side: &str, width: &str) -> BarsSettings {
        let mut bars = crate::adapters::ui::chrome::bars::sidebar_on(side);
        bars.left.width = width.to_string();
        bars.right.width = width.to_string();
        bars
    }

    /// 켜진(`on`) 좌·우 변마다 사이드바 Bay가 서고 두께는 그 변의 폭 단계다. 보임은 변마다 따로이고, 꺼진 변은
    /// 보임과 무관하게 Bay가 없다. 좌만·우만·둘 다·둘 다 꺼짐 × 좌·우 보임 조합을 모두 본다.
    #[test]
    fn main_layout_stands_a_sidebar_on_each_edge_that_is_on() {
        for (left_on, right_on) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut bars = bars_on("left", "medium");
            bars.left.on = left_on;
            bars.right.on = right_on;
            bars.left.width = "narrow".to_string();
            bars.right.width = "wide".to_string();
            let settings = with_bars(&bars);
            for left in [true, false] {
                for right in [true, false] {
                    let layout = main_layout_shown(
                        BarsShown {
                            left,
                            right,
                            ..BarsShown::ALL
                        },
                        &settings,
                    );
                    let case = format!("on {left_on} {right_on}, shown {left} {right}");
                    assert!(layout.top.is_none() && layout.bottom.is_none(), "{case}");
                    for (side, on, shown, width) in [
                        (BaySide::Left, left_on, left, 176.0),
                        (BaySide::Right, right_on, right, 256.0),
                    ] {
                        assert_eq!(
                            layout.bay(side),
                            on.then_some(Bay {
                                thickness: LogicalPx(width),
                                hidden: !shown,
                            }),
                            "{case} {side:?}"
                        );
                        assert_eq!(sidebar_shown(&layout, side), on && shown, "{case}");
                        assert_eq!(
                            sidebar_width(&layout, side),
                            LogicalPx(if on && shown { width } else { 0.0 }),
                            "{case}"
                        );
                    }
                    let sides: Vec<BaySide> = sidebar_sides(&layout).collect();
                    let expected: Vec<BaySide> =
                        [(BaySide::Left, left_on), (BaySide::Right, right_on)]
                            .into_iter()
                            .filter_map(|(side, on)| on.then_some(side))
                            .collect();
                    assert_eq!(sides, expected, "{case}");
                    // 가운데는 보이는 사이드바 둘을 함께 뺀다.
                    let r = work_area(px(1280.0), px(720.0), &layout, px(0.0), px(0.0), 1.0);
                    let left_px = if left_on && left { 176.0 } else { 0.0 };
                    let right_px = if right_on && right { 256.0 } else { 0.0 };
                    assert_eq!(
                        xywh(r),
                        (left_px, 0.0, 1280.0 - left_px - right_px, 720.0),
                        "{case}"
                    );
                }
            }
        }
    }

    /// 오른쪽 사이드바의 작업 영역은 x 0에서 시작하고 폭은 창 폭에서 사이드바 폭을 뺀 값이다. 숨기면 창 전체다.
    #[test]
    fn a_right_sidebar_leaves_the_work_area_on_the_left() {
        let layout = main_layout(true, &with_bars(&bars_on("right", "medium")));
        let r = work_area(px(1280.0), px(720.0), &layout, px(36.0), px(24.0), 1.0);
        assert_eq!(xywh(r), (0.0, 36.0, 1068.0, 660.0));
        let r = work_area(px(2560.0), px(1440.0), &layout, px(72.0), px(48.0), 2.0);
        assert_eq!(xywh(r), (0.0, 72.0, 2136.0, 1320.0));
        let hidden = main_layout(false, &with_bars(&bars_on("right", "medium")));
        let r = work_area(px(1280.0), px(720.0), &hidden, px(36.0), px(24.0), 1.0);
        assert_eq!(xywh(r), (0.0, 36.0, 1280.0, 660.0));

        // 부팅 격자 영역의 폭은 왼쪽과 같고 x만 다르다.
        let left = bars_only(
            px(1280.0),
            px(800.0),
            &boot_layout(&with_bars(&bars_on("left", "medium"))),
            1.0,
        );
        let right = bars_only(
            px(1280.0),
            px(800.0),
            &boot_layout(&with_bars(&bars_on("right", "medium"))),
            1.0,
        );
        assert_eq!(xywh(right), (0.0, 0.0, left.width.value(), 800.0));

        // 다시 여는 탭의 영역은 오른쪽 사이드바 자리를 뺀다.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let r = reopen_area(screen, &layout, px(36.0), 1.0);
        assert_eq!(
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 36.0), egui::pos2(588.0, 600.0))
        );
    }

    /// 구분선이 서는 경계는 `solve`의 사이드바·가운데 경계다(분수 배율에서도 작업 영역의 끝과 같다). 두 사이드바가
    /// 함께 서면 왼쪽·오른쪽 경계가 각각 가운데 사각형의 왼쪽·오른쪽 끝이다.
    #[test]
    fn the_sidebar_edge_is_the_work_area_edge() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        for scale in [1.0, 1.5] {
            let mut both = bars_on("left", "medium");
            both.right.on = true;
            let layout = main_layout(true, &with_bars(&both));
            let area = reopen_area(screen, &layout, px(0.0), scale);
            assert_eq!(
                sidebar_edge_x(screen, &layout, BaySide::Left, scale),
                Some(area.left())
            );
            assert_eq!(
                sidebar_edge_x(screen, &layout, BaySide::Right, scale),
                Some(area.right())
            );
            for side in ["left", "right"] {
                let edge_side = if side == "right" {
                    BaySide::Right
                } else {
                    BaySide::Left
                };
                let layout = main_layout(true, &with_bars(&bars_on(side, "medium")));
                let edge = sidebar_edge_x(screen, &layout, edge_side, scale).expect("shown");
                let area = reopen_area(screen, &layout, px(0.0), scale);
                let expected = if side == "right" {
                    area.right()
                } else {
                    area.left()
                };
                assert_eq!(edge, expected, "{side} {scale}");
                let width = if side == "right" { 1280.0 - edge } else { edge };
                assert!((width - 212.0).abs() < 1.0, "{side} {scale}: {width}");
            }
            let hidden = main_layout(false, &with_bars(&bars_on("right", "medium")));
            assert_eq!(sidebar_edge_x(screen, &hidden, BaySide::Right, scale), None);
        }
    }

    /// 최소 창에서도 좌·우 wide 사이드바(256 + 256)가 줄지 않고 가운데가 128 남는다. 높이는 타이틀바·상태바를 뺀
    /// 값이다. 실제 설정으로 만든 네 변 배치(두 wide 사이드바와 상·하 바)도 가운데가 남는다.
    #[test]
    fn the_minimum_window_keeps_a_center_between_two_wide_sidebars() {
        let (w, h) = MIN_WINDOW_SIZE;
        let (w, h) = (w as f32, h as f32);
        let wide = LogicalPx(256.0);
        let both = BayLayout {
            left: Some(Bay::shown(wide)),
            right: Some(Bay::shown(wide)),
            ..BayLayout::default()
        };
        let bounds = PhysicalRect {
            x: px(0.0),
            y: px(0.0),
            width: px(w),
            height: px(h),
        };
        let solved = solve(&both, bounds, 1.0);
        assert_eq!(solved.left.map(|r| r.width.value()), Some(256.0));
        assert_eq!(solved.right.map(|r| r.width.value()), Some(256.0));
        assert_eq!(solved.center.width.value(), 128.0);
        let r = work_area(px(w), px(h), &both, px(36.0), px(24.0), 1.0);
        assert_eq!(xywh(r), (256.0, 36.0, 128.0, h - 36.0 - 24.0));

        let one = main_layout(true, &with_bars(&bars_on("right", "wide")));
        let r = work_area(px(w), px(h), &one, px(36.0), px(24.0), 1.0);
        assert_eq!(xywh(r), (0.0, 36.0, 384.0, 420.0));

        // 상·하 바를 배율 1.2의 두께(38)로 더해도 가운데가 남는다(정본 계산 2 × 38.4를 반올림 접근자 값으로).
        let band = LogicalPx(38.0);
        let four = BayLayout {
            top: Some(Bay::shown(band)),
            bottom: Some(Bay::shown(band)),
            ..both
        };
        let r = work_area(px(w), px(h), &four, px(36.0), px(0.0), 1.0);
        assert_eq!(xywh(r), (256.0, 36.0 + 38.0, 128.0, 368.0));
        let r = work_area(px(w), px(h), &four, px(36.0), px(24.0), 1.0);
        assert_eq!(r.height.value(), 344.0);

        // 설정으로 만들 수 있는 최악: 좌·우 wide 사이드바와 배율 1.2의 상·하 바.
        let mut settings = with_bars(&bars_on("right", "wide"));
        settings.appearance.ui_scale = "large".to_string();
        settings.bars.left.on = true;
        settings.bars.top.on = true;
        settings.bars.bottom.on = true;
        let layout = boot_layout(&settings);
        assert!(layout.left.is_some() && layout.right.is_some());
        let r = work_area(px(w), px(h), &layout, px(36.0), px(24.0), 1.0);
        assert_eq!(xywh(r), (256.0, 36.0 + 38.0, 128.0, 344.0));
    }

    /// 두 사이드바 설정에서 첫 격자 영역은 켜진 두 사이드바를 함께 뺀다(첫 창·새 창의 첫 격자).
    #[test]
    fn boot_area_subtracts_both_sidebars_that_are_on() {
        let mut bars = bars_on("left", "narrow");
        bars.right.on = true;
        bars.right.width = "wide".to_string();
        let layout = boot_layout(&with_bars(&bars));
        let r = bars_only(px(1280.0), px(800.0), &layout, 1.0);
        assert_eq!(xywh(r), (176.0, 0.0, 1280.0 - 176.0 - 256.0, 800.0));
        let r = bars_only(px(2560.0), px(1600.0), &layout, 2.0);
        assert_eq!(xywh(r), (352.0, 0.0, 2560.0 - 352.0 - 512.0, 1600.0));
    }

    /// 상·하 바 두께는 UI 배율을 곱해 반올림한 밴드 높이(27·32·38)다. 켜진 바만 Bay가 있고, 숨김은 자리를 차지하지
    /// 않는다. 사이드바 읽기는 상·하 Bay와 무관하다.
    #[test]
    fn the_top_and_bottom_bays_take_the_band_height_when_on() {
        for (scale, height) in [("small", 27.0), ("medium", 32.0), ("large", 38.0)] {
            let mut settings = Settings::default();
            settings.appearance.ui_scale = scale.to_string();
            assert!(main_layout(true, &settings).top.is_none(), "{scale}");
            assert!(main_layout(true, &settings).bottom.is_none(), "{scale}");
            settings.bars.top.on = true;
            settings.bars.bottom.on = true;
            for top in [true, false] {
                for bottom in [true, false] {
                    let layout = main_layout_shown(
                        BarsShown {
                            top,
                            bottom,
                            ..BarsShown::ALL
                        },
                        &settings,
                    );
                    let expect = |shown: bool| LogicalPx(if shown { height } else { 0.0 });
                    assert_eq!(layout.shown_thickness(BaySide::Top), expect(top), "{scale}");
                    assert_eq!(
                        layout.shown_thickness(BaySide::Bottom),
                        expect(bottom),
                        "{scale}"
                    );
                    assert_eq!(sidebar_side(&layout), Some(BaySide::Left));
                    assert!(sidebar_shown(&layout, BaySide::Left));
                    assert_eq!(
                        sidebar_width(&layout, BaySide::Left),
                        settings.bars.left.width_px(),
                        "{scale}"
                    );
                }
            }
        }
    }

    /// 모서리 설정이 배치의 모서리 소유로 옮겨진다. 상단바가 왼쪽 위를 가지면 사이드바는 밴드 아래에서 시작한다.
    #[test]
    fn the_corner_settings_give_the_corners_to_the_bars() {
        let mut settings = Settings::default();
        settings.bars.top.on = true;
        settings.bars.bottom.on = true;
        assert_eq!(
            main_layout(true, &settings).corners,
            BayCorners::all(CornerOwner::LeftRight)
        );
        settings.bars.corners.top_left = "top".to_string();
        settings.bars.corners.bottom_right = "bottom".to_string();
        let layout = main_layout(true, &settings);
        assert_eq!(layout.corners.top_left, CornerOwner::TopBottom);
        assert_eq!(layout.corners.top_right, CornerOwner::LeftRight);
        assert_eq!(layout.corners.bottom_left, CornerOwner::LeftRight);
        assert_eq!(layout.corners.bottom_right, CornerOwner::TopBottom);
        let band = band_thickness(&settings).value();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let sidebar = bay_rect(screen, &layout, BaySide::Left, px(36.0), 1.0).expect("shown");
        assert_eq!(sidebar.top(), 36.0 + band);
        assert_eq!(sidebar.bottom(), 600.0);
        let top = bay_rect(screen, &layout, BaySide::Top, px(36.0), 1.0).expect("shown");
        assert_eq!((top.left(), top.top(), top.height()), (0.0, 36.0, band));
        assert_eq!(top.right(), 800.0);
        let bottom = bay_rect(screen, &layout, BaySide::Bottom, px(36.0), 1.0).expect("shown");
        assert_eq!(bottom.left(), sidebar.right());
        assert_eq!(bottom.right(), 800.0);
    }

    /// 하단바를 켜면 상태바가 그 위에 서고(작업 영역 아래 끝 = 창 아래 − 밴드 − 상태바), 다시 여는 탭 기준 영역은
    /// 밴드 위까지다. 상단바를 켜면 작업 영역이 타이틀바와 밴드 아래에서 시작한다.
    #[test]
    fn the_work_area_stands_between_the_top_and_bottom_bars() {
        let mut settings = Settings::default();
        settings.bars.top.on = true;
        settings.bars.bottom.on = true;
        let band = band_thickness(&settings).value();
        let layout = main_layout(false, &settings);
        let r = work_area(px(800.0), px(600.0), &layout, px(36.0), px(24.0), 1.0);
        assert_eq!(
            xywh(r),
            (0.0, 36.0 + band, 800.0, 600.0 - 36.0 - 2.0 * band - 24.0)
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let r = reopen_area(screen, &layout, px(36.0), 1.0);
        assert_eq!(r.top(), 36.0 + band);
        assert_eq!(r.bottom(), 600.0 - band);
    }

    #[test]
    fn the_reopen_area_starts_below_the_titlebar_and_keeps_the_status_bar_row() {
        let bars = BarsSettings::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));

        let hidden = main_layout(false, &with_bars(&bars));
        let r = reopen_area(screen, &hidden, px(72.0), 2.0);
        assert_eq!(
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 36.0), egui::pos2(800.0, 600.0))
        );

        let shown = main_layout(true, &with_bars(&bars));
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
        let layout = boot_layout(&with_bars(&bars));

        let r = bars_only(px(1280.0), px(800.0), &layout, 1.0);
        assert_eq!(xywh(r), (width, 0.0, 1280.0 - width, 800.0));

        let r = bars_only(px(1280.0), px(800.0), &layout, 2.0);
        assert_eq!(xywh(r), (width * 2.0, 0.0, 1280.0 - width * 2.0, 800.0));

        // 창이 사이드바보다 좁아도 폭은 1px 아래로 내려가지 않는다.
        let r = bars_only(px(50.0), px(800.0), &layout, 1.0);
        assert_eq!(r.width.value(), 1.0);
    }

    /// 상단바·하단바를 켜면 첫 격자 영역의 높이가 두 밴드만큼 줄고, 꺼진 바는 높이를 빼지 않는다.
    #[test]
    fn boot_area_subtracts_the_top_and_bottom_bars_that_are_on() {
        let mut settings = Settings::default();
        let band = band_thickness(&settings).value();
        let r = bars_only(px(1280.0), px(800.0), &boot_layout(&settings), 1.0);
        assert_eq!(r.height.value(), 800.0);
        settings.bars.top.on = true;
        settings.bars.bottom.on = true;
        let r = bars_only(px(1280.0), px(800.0), &boot_layout(&settings), 2.0);
        assert_eq!(xywh(r).1, band * 2.0);
        assert_eq!(r.height.value(), 800.0 - band * 4.0);
    }
}
