//! 넘침 표본: 바보다 긴 위젯의 가로 스크롤, 바보다 짧은 위젯의 시작 정렬, 위젯 길이의 UI 배율.

use super::*;
use crate::catalog::components::chrome::sidebar::with_zoom;
use crate::catalog::components::primitives::painted::paint;
use tasty_sidebar::{SidebarAnchor, bar_content_width, bar_slots};

const ZOOMS: [f32; 3] = [0.85, 1.0, 1.2];

fn theme(zoom: f32) -> Theme {
    with_zoom(&crate::host_shell::latte_theme(), zoom)
}

/// Stage의 상단바(폭 520)는 위젯이 바보다 길어 가로로 스크롤한다. 바 높이는 `band-height`다.
#[test]
fn the_stage_band_scrolls_across_when_its_widgets_are_longer() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let items = many(BaySide::Top);
        let summary = band::summary(COUNTS, false, false);
        let mut seen = None;
        drop(paint(|ui| {
            let slots = [Slot::logo(), Slot::notifications(), Slot::toolbar(&items)];
            let content = bar_content_width(&th, &band::resolve(ui, &th, &summary, &slots));
            let (bar, _) = ui.allocate_exact_size(
                egui::vec2(BAND_W.value(), th.band_height().value()),
                egui::Sense::hover(),
            );
            let result = band::paint_band(
                ui,
                &th,
                bar,
                &Band {
                    scope: SidebarScope("gallery.bars.test.fit_stage"),
                    bar: "top",
                    side: BaySide::Top,
                    slots: &slots,
                    summary: &summary,
                    open_tools: None,
                },
            );
            seen = Some((content, result.scrolls, bar));
        }));
        let (content, scrolls, bar) = seen.expect("drawn");
        assert!(content > BAND_W.value(), "{zoom}: {content}");
        assert!(scrolls, "{zoom}");
        assert_eq!(bar.height(), th.band_height().value(), "{zoom}");
    }
}

/// 하단바(폭 720)의 짧은 도구 모음은 바 시작(`band-pad-x`)에서부터 서고 나머지는 바 바탕이다. 위젯이 하나라 위젯
/// 사이 선은 없다. 구분선은 작업 영역 쪽(바 위 변)이다.
#[test]
fn a_short_widget_stands_from_the_bar_start() {
    let th = theme(1.0);
    let items = [band::tools(), band::collapse(BaySide::Bottom)];
    let summary = band::summary(NONE_UNREAD, false, false);
    let mut seen = None;
    let painted = paint(|ui| {
        let slots = [Slot::toolbar(&items)];
        let widgets = band::resolve(ui, &th, &summary, &slots);
        let bar = band::framed_band(
            ui,
            &th,
            WIDE_BAND_W,
            &Band {
                scope: SidebarScope("gallery.bars.test.fit_room"),
                bar: "bottom",
                side: BaySide::Bottom,
                slots: &slots,
                summary: &summary,
                open_tools: None,
            },
        );
        seen = Some((
            bar_slots(&th, &widgets),
            bar_content_width(&th, &widgets),
            bar,
        ));
    });
    let ((slots, splits), content, bar) = seen.expect("drawn");
    assert_eq!(slots[0].0, th.band_pad_x().value());
    assert!(splits.is_empty());
    assert!(content < WIDE_BAND_W.value(), "{content}");
    let color = th.separator.to_egui_premultiplied();
    let y = bar.top() + th.border_width.value() / 2.0;
    let on_top = painted.shapes.iter().any(|s| match s {
        egui::Shape::LineSegment { points, stroke } => {
            stroke.color == color && points[0].y == y && points[1].y == y
        }
        _ => false,
    });
    assert!(on_top, "no separator on the bottom bar's top edge");
}

/// 정본이 준 위젯 길이(알림 120, 도구 모음 160)는 UI 배율 안쪽 값이라 배율을 곱해 바에 놓인다.
#[test]
fn a_set_length_follows_the_ui_scale() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let toolbar = band::default_toolbar(0);
        let summary = band::summary(COUNTS, false, false);
        let mut lengths = Vec::new();
        drop(paint(|ui| {
            let slots = [
                Slot::notifications().at(NOTIF_LEN),
                Slot::toolbar(&toolbar).at(TOOLBAR_LEN),
            ];
            lengths = band::resolve(ui, &th, &summary, &slots)
                .iter()
                .map(|w| w.length)
                .collect();
        }));
        assert_eq!(
            lengths,
            vec![NOTIF_LEN.value() * zoom, TOOLBAR_LEN.value() * zoom],
            "{zoom}"
        );
    }
}

/// 정본 `sidebar-scrolls`: 워크스페이스 길이 140과 여섯 항목의 도구 모음이 높이 300보다 길어 사이드바가 세로로
/// 스크롤한다. 워크스페이스 위젯은 받은 길이(UI 배율을 곱한 값)를 차지한다.
#[test]
fn the_sidebar_scrolls_down_when_its_widgets_are_longer() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let mut seen = None;
        drop(paint(|ui| {
            let (bar, scrolls) = sidebar_scrolls(ui, &th);
            let list = SidebarAnchor::Workspaces.rect_in(ui.ctx(), SCROLLS_SCOPE);
            seen = Some((bar, scrolls, list));
        }));
        let (bar, scrolls, list) = seen.expect("drawn");
        assert!(scrolls, "{zoom}: the sidebar did not scroll");
        let list = list.expect("the workspace widget was drawn");
        assert!(
            (list.height() - WORKSPACES_LEN.value() * zoom).abs() <= 1.0,
            "{zoom}: workspaces {}",
            list.height()
        );
        assert!(bar.contains_rect(list), "{zoom}: {list:?} {bar:?}");
    }
}

/// 정본 `widget-content-fit`의 사이드바 액자: 도구 모음 길이 64에서 첫 행(Tools)은 다 그려지고 셋째 행(Settings)은
/// 위젯 끝에서 잘린다(배율에 따라 안 보이거나 윗부분만 보인다). 위젯 합이 바보다 짧아 스크롤하지 않는다.
#[test]
fn a_short_sidebar_toolbar_cuts_its_third_row_at_the_widget_end() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let mut seen = None;
        drop(paint(|ui| {
            let (bar, scrolls) = sidebar_cut(ui, &th);
            let ctx = ui.ctx();
            seen = Some((
                bar,
                scrolls,
                SidebarAnchor::Tools.rect_in(ctx, CUT_SCOPE),
                SidebarAnchor::Plugins.rect_in(ctx, CUT_SCOPE),
                SidebarAnchor::Settings.rect_in(ctx, CUT_SCOPE),
            ));
        }));
        let (bar, scrolls, tools, plugins, settings) = seen.expect("drawn");
        assert!(!scrolls, "{zoom}");
        let end = bar.top() + SIDE_TOOLBAR_LEN.value() * zoom;
        let tools = tools.expect("Tools is inside the widget");
        assert!(tools.bottom() <= end + 0.5, "{zoom}: Tools {tools:?}");
        assert!(
            plugins.is_none_or(|p| p.bottom() <= end + 0.5),
            "{zoom}: Plugins {plugins:?} past {end}"
        );
        // 배율에 따라 셋째 행의 윗부분이 위젯 끝 앞에 조금 보일 수 있다. 보이는 부분은 위젯 끝에서 잘린다.
        assert!(
            settings.is_none_or(|s| s.bottom() <= end + 0.5 && s.height() < tools.height()),
            "{zoom}: Settings {settings:?} is not cut at {end}"
        );
    }
}
