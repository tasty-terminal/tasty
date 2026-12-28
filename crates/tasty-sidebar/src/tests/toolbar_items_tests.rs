//! 항목 id → 그리기 항목: 저장 목록 순서, 모르는 id의 아이콘 항목, 가로 바에서 누름 없음과 id 툴팁.

use super::*;
use crate::{BarProps, BarWidgetKind, BarWidgetSpec, SidebarScope, draw_bar_view};
use tasty_type_appearance::theme::Theme;

const LABELS: ItemLabels<'static> = ItemLabels {
    tools: "Tools",
    plugins: "Plugins",
    accounts: "Accounts",
    settings: "Settings",
    collapse: "Collapse",
};

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// 모르는 id(플러그인 모양 포함)는 건너뛰지 않고 제자리에서 `unknownItem` 아이콘 항목이 된다. 라벨은 id 그대로이고
/// 누름은 아무 동작도 아니다.
#[test]
fn an_unknown_id_keeps_its_place_as_the_unknown_item_glyph() {
    let list = ids(&["tools", "git-helper/git", "zoom", "collapse"]);
    let specs = toolbar_item_specs(&list, WorkAreaSide::Below, 0, &LABELS);
    let seen: Vec<(&str, bool, &str)> = specs
        .iter()
        .map(|s| (s.label, s.unknown, s.icon.uri))
        .collect();
    assert_eq!(
        seen,
        [
            ("Tools", false, tasty_icons::TOOLS.uri),
            ("git-helper/git", true, tasty_icons::UNKNOWN_ITEM.uri),
            ("zoom", true, tasty_icons::UNKNOWN_ITEM.uri),
            ("Collapse", false, tasty_icons::CHEVRON_UP.uri),
        ]
    );
    assert!(specs[1].icon_only && specs[1].action == ItemAction::None);
}

fn theme() -> Theme {
    let mut theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
    theme.reduced_motion = true;
    theme
}

/// 가로 바의 모르는 항목: 누르면 아무 동작이 없고, 포인터를 올리면 id를 작업 영역 쪽 툴팁으로 보인다.
#[test]
fn an_unknown_item_on_a_bar_does_nothing_and_shows_its_id() {
    let th = theme();
    let ctx = tasty_egui_theme::new_context();
    tasty_egui_theme::apply_theme_to_egui(&th, &ctx);
    let list = ids(&["git-helper/git"]);
    let items = toolbar_item_specs(&list, WorkAreaSide::Below, 0, &LABELS);
    let widgets = [BarWidgetSpec {
        kind: BarWidgetKind::Toolbar,
        length: 200.0,
        items: &items,
    }];
    let summary = tasty_ui_widgets::NotificationSummary {
        counts: [0; 3],
        label: "",
        tooltip: "",
        level_labels: ["", "", ""],
        latest: None,
        open: false,
        hover: false,
    };
    let props = BarProps {
        theme: &th,
        scope: SidebarScope::MAIN,
        bar: "top",
        work_area: WorkAreaSide::Below,
        widgets: &widgets,
        notifications: &summary,
        open_tools: None,
    };
    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(600.0, 32.0));
    let size = tasty_ui_widgets::ControlSize::Sm.height(&th);
    let at = egui::pos2(
        th.band_pad_x().value() + th.spacing_xs.value() + size / 2.0,
        bar.center().y,
    );
    let delay = th.tooltip_delay().to_secs_f64();
    let mut tips = Vec::new();
    let mut actions = Vec::new();
    let mut shown = false;
    for step in 0..8 {
        let mut events = vec![egui::Event::PointerMoved(at)];
        if step == 1 {
            for pressed in [true, false] {
                events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                time: Some(f64::from(step) * delay),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            let mut child = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(bar)
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                            );
                            child.set_clip_rect(bar);
                            let result = draw_bar_view(&mut child, &props);
                            tips = result.tooltips;
                            actions.extend(result.actions);
                        })
                });
            },
        );
        output.textures_delta.clear();
        shown |= output.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(text) => text.galley.text() == "git-helper/git",
            _ => false,
        });
    }
    assert!(actions.is_empty(), "{actions:?}");
    assert_eq!(tips.len(), 1, "{tips:?}");
    assert!(tips[0].top() >= bar.bottom() - 0.5, "{tips:?}");
    assert!(shown, "the tooltip is the id");
}

/// 세로 바에서 아이콘 항목(Collapse)은 행 끝, 모르는 항목은 행 시작에 선다(정본 `ToolbarItem` 세로).
#[test]
fn down_a_sidebar_an_unknown_item_stands_at_the_row_start() {
    let th = theme();
    let row = egui::Rect::from_min_size(egui::pos2(10.0, 0.0), egui::vec2(200.0, 40.0));
    let xs = th.spacing_xs.value();
    let unknown = crate::widgets::toolbar::icon_item_rect(&th, row, true);
    let collapse = crate::widgets::toolbar::icon_item_rect(&th, row, false);
    assert_eq!(unknown.left(), row.left() + xs);
    assert_eq!(collapse.right(), row.right() - xs);
}
