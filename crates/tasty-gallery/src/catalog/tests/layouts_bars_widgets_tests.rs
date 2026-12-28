//! 위젯 표본: 가로 바 높이와 위젯 사이 선, 내용 길이 위젯, 고정 상태 항목의 바탕, 드롭다운 메뉴 자리.

use super::*;
use crate::catalog::components::chrome::sidebar::with_zoom;
use crate::catalog::components::primitives::painted::{Painted, paint};

const ZOOMS: [f32; 3] = [0.85, 1.0, 1.2];

fn theme(zoom: f32) -> Theme {
    with_zoom(&crate::host_shell::latte_theme(), zoom)
}

/// Stage의 상단바(로고·알림·도구 모음)를 그려 바 사각형과 도형을 돌려준다.
fn stage_band(th: &Theme) -> (egui::Rect, Painted) {
    let items = [
        band::tools(),
        band::plugins(2),
        band::accounts(),
        band::settings(),
        band::collapse(BaySide::Top),
    ];
    let summary = band::summary(COUNTS, false, false);
    let mut bar = None;
    let painted = paint(|ui| {
        bar = Some(band::framed_band(
            ui,
            th,
            STAGE_BAND_W,
            &Band {
                scope: SidebarScope("gallery.bars.test.stage"),
                bar: "top",
                side: BaySide::Top,
                slots: &[Slot::logo(), Slot::notifications(), Slot::toolbar(&items)],
                summary: &summary,
                open_tools: None,
            },
        ));
    });
    (bar.expect("drawn"), painted)
}

/// 위젯 사이 세로 선(separator 색, 위아래 끝이 바 안쪽).
fn splits(th: &Theme, bar: egui::Rect, painted: &Painted) -> Vec<[egui::Pos2; 2]> {
    let color = th.separator.to_egui_premultiplied();
    painted
        .shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color
                    && points[0].x == points[1].x
                    && points[0].y > bar.top()
                    && points[1].y < bar.bottom() =>
            {
                Some(*points)
            }
            _ => None,
        })
        .collect()
}

/// 가로 바 높이는 모든 배율에서 `band-height`이고, 위젯 사이 선은 위젯 수 − 1개이며 위아래로
/// `band-separator-inset`만큼 들어간다.
#[test]
fn the_band_is_one_step_tall_with_one_split_fewer_than_its_widgets() {
    for zoom in ZOOMS {
        let th = theme(zoom);
        let (bar, painted) = stage_band(&th);
        assert_eq!(bar.height(), th.band_height().value(), "{zoom}");
        let lines = splits(&th, bar, &painted);
        assert_eq!(lines.len(), 2, "{zoom}: {lines:?}");
        let inset = th.band_separator_inset().value();
        for line in lines {
            assert_eq!(line[0].y, bar.top() + inset, "{zoom}");
            assert_eq!(line[1].y, bar.bottom() - inset, "{zoom}");
        }
    }
}

/// 상단바 구분선은 작업 영역 쪽(바 아래 변)에 바 폭 전체로 선다.
#[test]
fn the_top_bar_draws_its_separator_on_its_bottom_edge() {
    let th = theme(1.0);
    let (bar, painted) = stage_band(&th);
    let color = th.separator.to_egui_premultiplied();
    let y = bar.bottom() - th.border_width.value() / 2.0;
    let found = painted.shapes.iter().any(|s| match s {
        egui::Shape::LineSegment { points, stroke } => {
            stroke.color == color
                && points[0].y == y
                && points[1].y == y
                && points[0].x == bar.left()
                && points[1].x == bar.right()
        }
        _ => false,
    });
    assert!(found, "no separator at y {y}");
}

/// 길이를 주지 않은 위젯은 내용 길이다. 배율 1의 Stage 바(860)에는 셋이 다 들어가 스크롤하지 않고, 도구 모음의
/// 마지막 항목(Collapse)은 위젯 끝에서 여백 `space-xs`만 남긴다(라벨이 줄지도, 남는 자리도 없다).
#[test]
fn content_length_widgets_end_on_their_content() {
    let th = theme(1.0);
    let items = default_items();
    let summary = band::summary(COUNTS, false, false);
    let mut seen = None;
    drop(paint(|ui| {
        let slots = [Slot::logo(), Slot::notifications(), Slot::toolbar(&items)];
        let widgets = band::resolve(ui, &th, &summary, &slots);
        let content = tasty_sidebar::bar_content_width(&th, &widgets);
        let (ends, _) = tasty_sidebar::bar_slots(&th, &widgets);
        let scope = SidebarScope("gallery.bars.test.content");
        let bar = band::framed_band(
            ui,
            &th,
            STAGE_BAND_W,
            &Band {
                scope,
                bar: "top",
                side: BaySide::Top,
                slots: &slots,
                summary: &summary,
                open_tools: None,
            },
        );
        let collapse = SidebarAnchor::Collapse.bar_rect(ui.ctx(), scope, "top", 2);
        seen = Some((content, ends[2].1, bar, collapse));
    }));
    let (content, toolbar_end, bar, collapse) = seen.expect("drawn");
    assert!(content <= STAGE_BAND_W.value(), "{content}");
    let collapse = collapse.expect("the Collapse item was drawn");
    let gap = bar.left() + toolbar_end - collapse.right();
    assert!(
        (gap - th.spacing_xs.value()).abs() <= 0.5,
        "the toolbar ends {gap} after its last item"
    );
}

fn default_items() -> [ToolbarItemSpec<'static>; 5] {
    [
        band::tools(),
        band::plugins(2),
        band::accounts(),
        band::settings(),
        band::collapse(BaySide::Top),
    ]
}

/// 고정 상태로 그린 가로 항목: hover는 `hover-overlay`, press와 open은 `active-overlay` 바탕을 깐다. rest는 깔지 않는다.
#[test]
fn forced_item_looks_lay_the_state_wash() {
    let th = theme(1.0);
    let summary = band::summary(NONE_UNREAD, false, false);
    let hover = th.hover_overlay.to_egui_premultiplied();
    let active = th.active_overlay.to_egui_premultiplied();
    for (look, wash) in [
        (ItemLook::Rest, None),
        (ItemLook::Hover, Some(hover)),
        (ItemLook::Press, Some(active)),
        (ItemLook::Open, Some(active)),
    ] {
        let forced = [ToolbarItemSpec {
            look: Some(look),
            ..band::tools()
        }];
        let painted = paint(|ui| {
            band::widget_row(
                ui,
                &th,
                SidebarScope("gallery.bars.test.look"),
                "top",
                Slot::toolbar(&forced),
                &summary,
            );
        });
        let fills = |c: egui::Color32| !painted.rects_filled_all(c).is_empty();
        match wash {
            Some(c) => assert!(fills(c), "{look:?}"),
            None => assert!(!fills(hover) && !fills(active), "{look:?}"),
        }
    }
}

/// 드롭다운 메뉴는 바마다 작업 영역 쪽에 열리고 항목 변에 맞춘다(정본 `dropdown-directions`): 사이드바·하단바는
/// 항목 위, 상단바는 항목 아래. 오른쪽 사이드바만 오른쪽 끝을, 나머지는 왼쪽 끝을 항목에 맞춘다.
#[test]
fn each_bar_opens_its_dropdown_toward_the_work_area() {
    let th = theme(1.0);
    for side in [BaySide::Left, BaySide::Right, BaySide::Top, BaySide::Bottom] {
        let mut seen = None;
        drop(paint(|ui| {
            seen = drop_frame(
                ui,
                &th,
                side,
                "frame",
                SidebarScope("gallery.bars.test.drop"),
            );
        }));
        let (item, menu) = seen.expect("the Tools item and its menu were drawn");
        if side == BaySide::Top {
            assert_eq!(menu.top(), item.bottom(), "{side:?}");
        } else {
            assert_eq!(menu.bottom(), item.top(), "{side:?}");
        }
        if side == BaySide::Right {
            assert_eq!(menu.right(), item.right(), "{side:?}");
        } else {
            assert_eq!(menu.left(), item.left(), "{side:?}");
        }
    }
}

/// 사이드바 아래로의 고정 상태 항목(정본 `toolbar-items-down`): 행 항목은 hover에 `hover-overlay`, press와 open에
/// `active-overlay` 바탕을 깔고 rest는 깔지 않는다. 아이콘만 있는 Collapse는 IconButton의 hover·active 바탕이다.
#[test]
fn forced_item_looks_down_a_sidebar_lay_the_state_wash() {
    let th = theme(1.0);
    let hover = th.hover_overlay.to_egui_premultiplied();
    let active = th.active_overlay.to_egui_premultiplied();
    let icon_hover = th.icon_button_overlay_hover().to_egui_premultiplied();
    let icon_active = th.icon_button_bg_active().to_egui_premultiplied();
    for (name, item) in item_kinds(BaySide::Left) {
        let (hover, active) = if item.icon_only {
            (icon_hover, icon_active)
        } else {
            (hover, active)
        };
        for (look, wash) in [
            (ItemLook::Rest, None),
            (ItemLook::Hover, Some(hover)),
            (ItemLook::Press, Some(active)),
            (ItemLook::Open, Some(active)),
        ] {
            let mut column = egui::Rect::NOTHING;
            let painted = paint(|ui| {
                column = item_down(ui, &th, "gallery.bars.test.look_down", item, look);
            });
            let inside = |c: egui::Color32| {
                painted
                    .rects_filled_all(c)
                    .iter()
                    .any(|r| column.contains_rect(*r))
            };
            match wash {
                Some(c) => assert!(inside(c), "{name} {look:?}"),
                None => assert!(!inside(hover) && !inside(active), "{name} {look:?}"),
            }
        }
    }
}
