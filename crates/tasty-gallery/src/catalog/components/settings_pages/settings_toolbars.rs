//! Overlays · Windows › Settings › `settings-toolbars-edit-a-toolbars-items`. 정본 `overlays-windows/settings-bars.jsx`의
//! `ToolbarsSpec`(View)을 옮긴다. 섹션은 본체 설정 창과 같은 공용 그리기(`tasty_sidebar::bars_editor`)로 그린다. 한
//! 초안 위의 실제 편집은 Bars Spec의 Stage가 Bars와 함께 보인다. View는 툴바에서 고른 테마로 그린다.

use std::collections::BTreeMap;

use tasty_settings::{BarEdge, BarsSettings};
use tasty_sidebar::bars_editor::{
    ToolbarsFrame, ToolbarsPaneProps, ToolbarsPaneState, ToolbarsView, draw_toolbars_pane,
    toolbar_options,
};
use tasty_type_appearance::theme::Theme;

use crate::catalog::spec::{self, TokenChip};
use crate::i18n::t_lang_key;

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// 정본 `DEFAULT_BARS`·`DEFAULT_TOOLBARS`: 왼쪽 사이드바의 도구 모음 1.
fn default_view() -> ToolbarsView {
    ToolbarsView::from_settings(&BarsSettings::default())
}

/// 정본 `TWO`: 위 바에 도구 모음 2. `items`는 도구 모음 2의 항목이다.
fn two(items: &[&str]) -> ToolbarsView {
    let mut view = default_view();
    view.places.push((2, BarEdge::Top));
    view.items = BTreeMap::from([(1, view.items[&1].clone()), (2, ids(items))]);
    view
}

/// 정본 `TWO_ITEMS`의 도구 모음 2.
const TWO_ITEMS: [&str; 2] = ["settings", "collapse"];

/// 정본 `LONG_ID`: 손으로 적은 긴 id(표본).
const LONG_ID: &str = "acme-cloud-dashboard-plugin/open-deployments-panel-for-the-current-cluster";

/// 정본 `UNKNOWN_ITEMS`의 도구 모음 2: 앱 항목 사이에 앱이 모르는 id 둘(플러그인 id 하나, 긴 id 하나).
const UNKNOWN_ITEMS: [&str; 4] = ["tools", "git-helper/git", LONG_ID, "collapse"];

/// 정본 `NO_TOOLBAR`: 기본 배치에서 도구 모음 위젯을 뺐다.
fn no_toolbar() -> ToolbarsView {
    let mut bars = BarsSettings::default();
    bars.remove_widget(BarEdge::Left, 3);
    ToolbarsView::from_settings(&bars)
}

/// 열어 둔 Add item 메뉴의 높이: 앱 항목 다섯과 패널 여백·테두리, 버튼과의 틈.
fn menu_room(th: &Theme, frame: &ToolbarsFrame<'_>) -> f32 {
    if !frame.add_open {
        return 0.0;
    }
    tasty_settings::APP_TOOLBAR_ITEMS.len() as f32 * th.menu_item_height().value()
        + th.spacing_xs.value() * 3.0
        + th.border_width.value() * 2.0
}

/// 정본 `Pane`: 창 콘텐츠 열처럼 panel 바탕, space-lg 안쪽, 콘텐츠 최대 폭.
pub(in super::super) fn pane(
    ui: &mut egui::Ui,
    th: &Theme,
    label: &str,
    lang: &str,
    view: &ToolbarsView,
    frame: ToolbarsFrame<'_>,
) {
    let room = menu_room(th, &frame);
    ui.push_id(label, |ui| {
        ui.label(
            egui::RichText::new(label)
                .size(th.font_size_micro.value())
                .color(th.text_muted()),
        );
        let width = th
            .settings_content_max_width()
            .value()
            .min(ui.available_width());
        egui::Frame::new()
            .fill(th.bg_panel().to_egui())
            .stroke(egui::Stroke::new(
                th.border_width.value(),
                th.border_frame().to_egui(),
            ))
            .corner_radius(th.corner_radius.value())
            .inner_margin(th.spacing_lg.value())
            .show(ui, |ui| {
                ui.set_width(
                    (width - 2.0 * (th.spacing_lg.value() + th.border_width.value())).max(0.0),
                );
                let copy = |key: &str| t_lang_key(lang, key);
                let props = ToolbarsPaneProps {
                    view,
                    copy: &copy,
                    lang,
                    frame,
                };
                let mut state = ToolbarsPaneState::default();
                // 고정 프레임이라 조작은 버린다(정본 `inert`).
                drop(draw_toolbars_pane(ui, th, &props, &mut state));
                ui.add_space(room);
            });
    });
}

fn en(ui: &mut egui::Ui, th: &Theme, label: &str, view: &ToolbarsView, frame: ToolbarsFrame<'_>) {
    pane(ui, th, label, "en", view, frame);
}

/// 정본 View `settings-toolbars-picker`: Toolbar Select의 항목을 글자로.
fn picker(ui: &mut egui::Ui, th: &Theme) {
    let copy = |key: &str| t_lang_key("en", key);
    ui.label(
        egui::RichText::new("options of the Toolbar select")
            .size(th.font_size_micro.value())
            .color(th.text_muted()),
    );
    ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
    for option in toolbar_options(&copy, &two(&TWO_ITEMS)) {
        ui.label(
            egui::RichText::new(option)
                .size(th.font_size_body.value())
                .color(th.text_secondary()),
        );
    }
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let th = theme;
    view(
        ui,
        th,
        "settings-toolbars-default · the default: Toolbar 1 on the left sidebar · Tools (Menu), Plugins, Accounts, Settings · preview down the sidebar",
        |ui| {
            en(
                ui,
                th,
                "Appearance › Toolbars · default",
                &default_view(),
                ToolbarsFrame::default(),
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-two · two toolbars · Toolbar 2 on the top bar chosen · Settings, Collapse · preview across the bar",
        |ui| {
            en(
                ui,
                th,
                "Toolbar 2 · Top bar · Settings, Collapse",
                &two(&TWO_ITEMS),
                ToolbarsFrame {
                    toolbar: Some(2),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-unknown-id · ids that are not app items (git-helper/git and a long one) in Toolbar 2 · the preview draws the unknownItem glyph for each, a press does nothing · the rows: the glyph and the id in mono",
        |ui| {
            en(
                ui,
                th,
                "Toolbar 2 · Top bar · two unknown ids",
                &two(&UNKNOWN_ITEMS),
                ToolbarsFrame {
                    toolbar: Some(2),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-unknown-id-tooltip · the long unknown id's row, cut with an ellipsis, with its tooltip open: the whole id",
        |ui| {
            en(
                ui,
                th,
                "Toolbar 2 · the long id's tooltip open",
                &two(&UNKNOWN_ITEMS),
                ToolbarsFrame {
                    toolbar: Some(2),
                    id_tip: Some(LONG_ID),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-picker · the Toolbar select names each toolbar with its bar (the options, as text)",
        |ui| picker(ui, th),
    );
    view(
        ui,
        th,
        "settings-toolbars-add-item · Add item open · Tools, Plugins, Accounts and Settings already in this toolbar, disabled · the tooltip on Tools open",
        |ui| {
            en(
                ui,
                th,
                "Add item · Toolbar 1",
                &default_view(),
                ToolbarsFrame {
                    toolbar: Some(1),
                    add_open: true,
                    tip: Some("tools"),
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-empty · a toolbar just added, with no items · no toolbar placed at all",
        |ui| {
            en(
                ui,
                th,
                "Toolbar 2 · Top bar · no items",
                &two(&[]),
                ToolbarsFrame {
                    toolbar: Some(2),
                    ..Default::default()
                },
            );
            en(
                ui,
                th,
                "no toolbar on any bar",
                &no_toolbar(),
                ToolbarsFrame::default(),
            );
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-keyboard · keyboard: Add item with focus",
        |ui| {
            en(
                ui,
                th,
                "focus on Add item",
                &default_view(),
                ToolbarsFrame {
                    focus_add: true,
                    ..Default::default()
                },
            )
        },
    );
    view(
        ui,
        th,
        "settings-toolbars-languages · ko, ja and zh-Hans · Toolbar 2 on the top bar",
        |ui| {
            for lang in ["ko", "ja", "zh-Hans"] {
                pane(
                    ui,
                    th,
                    lang,
                    lang,
                    &two(&TWO_ITEMS),
                    ToolbarsFrame {
                        toolbar: Some(2),
                        ..Default::default()
                    },
                );
            }
        },
    );
    spec::meta(
        ui,
        th,
        &[
            ("place", "Appearance › Toolbars, after Bars"),
            (
                "which toolbar",
                "Toolbar select (field-width-lg): Toolbar N · the bar it is on · toolbars numbered in the order they were added",
            ),
            (
                "preview",
                "the bar kit's Toolbar inside its Bar, down a sidebar or across a band · border-default (partition) · a picture: no pointer, no keys",
            ),
            (
                "item row",
                "index · icon icon-size-sm · name · Menu tag (dropdown items) · up · down · remove",
            ),
            (
                crate::i18n::t("settings.toolbars.add_item"),
                "the app's items only: Tools, Plugins, Accounts, Settings, Collapse · one already in this toolbar: disabled, tooltip Already in this toolbar",
            ),
            (
                "unknown id",
                "an id that is not an app item, as written in the settings, shown only · bar and preview: the unknownItem glyph as the icon button (IconButton sm, as Collapse), the id as its tooltip and name, a press does nothing · row: the unknownItem glyph · the id in font-mono, one line, ellipsis, the whole id as its tooltip · up · down · remove · the settings keep it as written",
            ),
            (
                "empty",
                "No items in this toolbar. · with no toolbar placed: No toolbar is placed. Add one to a bar in Bars.",
            ),
            (
                crate::i18n::t("sidebar.collapse_button"),
                "an app item like the others; its glyph follows the side its toolbar is on",
            ),
            (
                "save",
                "draft: the preview and the list follow each edit; the main window takes them on Save",
            ),
        ],
        &[TokenChip::without_color("font-mono", "unknown id")],
    );
    spec::note(
        ui,
        th,
        "Copy. settings.toolbars.* and settings.appearance.subtab.toolbars; the app's item names keep their keys (Tools, Plugins, Settings, Collapse), and Accounts is accounts_window.title. The unknown item's tooltip is its id alone, with no copy of its own; the ids drawn are examples.",
    );
    spec::dont(
        ui,
        th,
        "Don't show a toolbar without the bar it is on, or put the same item twice in one toolbar.",
    );
}

#[cfg(test)]
#[path = "tests/settings_toolbars_tests.rs"]
mod tests;

/// 정본 View 한 칸. 공용 칸의 줄바꿈 줄은 라벨과 창 콘텐츠 열을 옆으로 놓으므로, 본문을 세로로 쌓아 라벨 아래에 열이
/// 서고 열이 칸 폭을 받게 한다.
fn view(ui: &mut egui::Ui, th: &Theme, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    crate::catalog::layouts_bars_band::view(ui, th, name, |ui| {
        ui.vertical(body);
    });
}
