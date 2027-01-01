//! 사이드바 Tools 버튼에 붙는 팝오버 예제. 배경을 어둡게 하지 않는다.
//! 항목은 본체 `tools_menu.rs` 의 내장 도구 순서와 번들 플러그인이 기여하는 도구(order_hint 순)다.

use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{MenuBody, MenuBodyItem};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

/// 내장 행 하나의 문구 키와, 하위 메뉴로 여는 행이면 그 하위 도구의 문구 키.
pub type BuiltinRow = (&'static str, &'static [&'static str]);

/// 앱의 내장 도구와 같은 키와 순서다.
pub(crate) const BUILTIN: [BuiltinRow; 12] = [
    ("command_palette.tools_menu_item", &[]),
    (
        "display_window.list_title",
        &["display_window.new", "display_window.list_menu_item"],
    ),
    ("port_scanner.tools_menu_item", &[]),
    ("remote_tool.tools_menu_item", &[]),
    ("network_window.tools_menu_item", &[]),
    ("preset.tools.menu_item", &[]),
    ("setup.tools_menu_item", &[]),
    ("tutorial.tools_menu_item", &[]),
    ("workflow_list.tools_menu_item", &[]),
    ("child_graph.tools_menu_item", &[]),
    ("filepicker.tools_menu_item", &[]),
    ("screenshot_queue.menu_item", &[]),
];
/// 하위 메뉴를 여는 "디스플레이 윈도우" 행의 번호.
const DISPLAY_WINDOWS: usize = 1;
/// 번들 플러그인이 기여하는 도구 — clipboard-viewer(order_hint 100), git-viewer(130).
pub(crate) const PLUGIN: &[&str] = &["Clipboard Viewer", "Git"];

/// 하위 메뉴 예제 창의 높이(시안 ToolsMenuFrame).
const SUBMENU_WINDOW_H: LogicalPx = LogicalPx(440.0);

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        tools_card(ui, theme, BoxEdge::NORMAL, egui::Vec2::INFINITY);
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| submenus(ui, theme));

    spec::meta(
        ui,
        theme,
        &[
            (
                "width",
                "fit content · min 160 tools-menu-min-width · max 240 tools-menu-max-width",
            ),
            ("overflow", "end ellipsis past max"),
            ("anchor", "above button, left-aligned"),
            ("rows", "28px MenuItem, flush, no icons"),
            (
                "label",
                "menu-item-fg → text-secondary · active surface-active, menu-item-fg-hover → text-on-active",
            ),
            (
                "active row",
                "one · follows the pointer and the keys · no hover tint, except on the parent of a marked submenu row",
            ),
            (
                "keys",
                "↓ Tab next · ↑ Shift+Tab previous · wraps at both ends · Enter Space run",
            ),
            (
                "submenu",
                "Right Enter click, or the pointer resting 150 · Left Esc closes it · same room as the menu",
            ),
            ("built-in", "12 rows — fixed order"),
            ("inner ring", "4 · popup-content-margin"),
            ("scrim", "none"),
            ("dismiss", "outside click · Esc"),
        ],
        &[
            TokenChip::new("menu-bg", "menu fill", theme.menu_bg().to_egui()),
            TokenChip::new(
                "menu-border",
                "edge → border-strong",
                theme.menu_border().to_egui(),
            ),
            TokenChip::without_color("popup-content-margin", "→ space-xs 4"),
            TokenChip::without_color("tools-menu-min-width", "→ size-160"),
            TokenChip::without_color("tools-menu-max-width", "→ size-240"),
            TokenChip::without_color("shadow-popover", "lift"),
        ],
    );

    spec::note(
        ui,
        theme,
        "Plugins extend the list below the separator only — built-in order is fixed. This is a popover, not a dialog: it never dims the app.",
    );
}

pub(crate) fn items<'a>(builtin: &[BuiltinRow], plugin: &[&'a str]) -> Vec<MenuBodyItem<'a>> {
    let row = |key: &&'static str| MenuBodyItem::row(crate::i18n::t(key), true);
    let mut items: Vec<_> = builtin
        .iter()
        .map(|(key, tools)| match tools {
            [] => row(key),
            tools => MenuBodyItem::parent(crate::i18n::t(key), tools.iter().map(row).collect()),
        })
        .collect();
    items.push(MenuBodyItem::Separator);
    items.extend(plugin.iter().map(|label| MenuBodyItem::row(label, true)));
    items
}

/// 펼친 하위 메뉴(시안 tools-menu-submenu-*). 도구 메뉴는 창 가장자리에 여백을 두지 않는다.
fn submenus(ui: &mut egui::Ui, theme: &Theme) {
    use kit::MenuCorner::{BottomLeft, BottomRight};
    let items = items(&BUILTIN, PLUGIN);
    for (caption, width, corner, path) in [
        (
            "pointer on Display windows · no row in the submenu is marked",
            380.0,
            BottomLeft,
            &[DISPLAY_WINDOWS][..],
        ),
        (
            "New display window marked · the parent keeps the hover tint",
            380.0,
            BottomLeft,
            &[DISPLAY_WINDOWS, 0],
        ),
        (
            "right sidebar · opens on the left",
            380.0,
            BottomRight,
            &[DISPLAY_WINDOWS, 0],
        ),
        (
            "window 260 wide · over the menu",
            260.0,
            BottomLeft,
            &[DISPLAY_WINDOWS, 0],
        ),
    ] {
        spec::wrap_item(ui, |ui| {
            kit::MenuWindow {
                caption,
                size: egui::vec2(width, SUBMENU_WINDOW_H.value()),
                margin: LogicalPx(0.0),
                corner,
                start: kit::MenuStart { path, open: 1 },
            }
            .show(ui, theme, &MenuBody::tools(theme, &items));
        });
    }
}

/// Tools 메뉴 한 장. `room`은 테두리를 포함한 메뉴가 쓸 수 있는 크기다. 모자라면 본체처럼 잘리고 행을 스크롤한다.
pub fn tools_card(ui: &mut egui::Ui, theme: &Theme, edge: BoxEdge, room: egui::Vec2) {
    tools_card_of(ui, theme, edge, room, &BUILTIN, PLUGIN);
}

/// 내장 행 `builtin`과 플러그인 도구 `plugin`만 보이는 Tools 메뉴 한 장.
/// 크기와 행은 본체와 같은 공용 본문이 그린다. 포인터로 활성 행을 옮겨 볼 수 있다.
pub fn tools_card_of(
    ui: &mut egui::Ui,
    theme: &Theme,
    edge: BoxEdge,
    room: egui::Vec2,
    builtin: &[BuiltinRow],
    plugin: &[&str],
) {
    let items = items(builtin, plugin);
    let body = MenuBody::tools(theme, &items);
    let size = body.size(ui.ctx(), theme, room);
    kit::frame_card_menu_edge(ui, theme, LogicalPx(size.x), edge, |ui| {
        kit::menu_body(ui, theme, &body, size, kit::MenuStart::default());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted;

    /// 펼친 예제 넷이 저마다 하위 상자를 그리고 위젯 ID가 겹치지 않는다.
    #[test]
    fn every_open_sample_draws_its_own_submenu() {
        for (name, theme) in painted::mocha_latte() {
            let painted = painted::paint(|ui| draw(ui, &theme));
            assert!(
                painted.id_clashes().is_empty(),
                "{name}: {:?}",
                painted.id_clashes()
            );
            assert_eq!(
                painted.count(crate::i18n::t("display_window.new")),
                4,
                "{name}"
            );
        }
    }
}
