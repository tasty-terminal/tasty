//! 사이드바 Tools 버튼에 붙는 팝오버 예제. 배경을 어둡게 하지 않는다.
//! 항목은 본체 `tools_menu.rs` 의 내장 도구 순서와 번들 플러그인이 기여하는 도구(order_hint 순)다.

use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{MenuBody, MenuBodyItem};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

/// Keep the same keys and order as the app's built-in actions.
const BUILTIN: [&str; 12] = [
    "command_palette.tools_menu_item",
    "display_window.new",
    "display_window.list_menu_item",
    "port_scanner.tools_menu_item",
    "remote_tool.tools_menu_item",
    "preset.tools.menu_item",
    "setup.tools_menu_item",
    "tutorial.tools_menu_item",
    "workflow_list.tools_menu_item",
    "child_graph.tools_menu_item",
    "filepicker.tools_menu_item",
    "screenshot_queue.menu_item",
];
/// 번들 플러그인이 기여하는 도구 — clipboard-viewer(order_hint 100), git-viewer(130).
const PLUGIN: &[&str] = &["Clipboard Viewer", "Git"];

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        tools_card(ui, theme, BoxEdge::NORMAL, egui::Vec2::INFINITY);
    });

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
                "one · follows the pointer and the keys · no separate hover tint",
            ),
            (
                "keys",
                "↓ Tab next · ↑ Shift+Tab previous · wraps at both ends · Enter Space run",
            ),
            ("built-in", "12 — fixed order"),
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

/// Tools 메뉴 한 장. `room`은 테두리를 포함한 메뉴가 쓸 수 있는 크기다. 모자라면 본체처럼 잘리고 행을 스크롤한다.
pub fn tools_card(ui: &mut egui::Ui, theme: &Theme, edge: BoxEdge, room: egui::Vec2) {
    tools_card_of(ui, theme, edge, room, &BUILTIN, PLUGIN);
}

/// 내장 도구 `builtin`(i18n 키)과 플러그인 도구 `plugin`만 보이는 Tools 메뉴 한 장.
/// 크기와 행은 본체와 같은 공용 본문이 그린다. 포인터로 활성 행을 옮겨 볼 수 있다.
pub fn tools_card_of(
    ui: &mut egui::Ui,
    theme: &Theme,
    edge: BoxEdge,
    room: egui::Vec2,
    builtin: &[&'static str],
    plugin: &[&str],
) {
    let mut items: Vec<_> = builtin
        .iter()
        .map(|key| MenuBodyItem::row(crate::i18n::t(key), true))
        .collect();
    items.push(MenuBodyItem::Separator);
    items.extend(plugin.iter().map(|label| MenuBodyItem::row(label, true)));
    let body = MenuBody::tools(theme, &items);
    let size = body.size(ui.ctx(), theme, room);
    kit::frame_card_menu_edge(ui, theme, LogicalPx(size.x), edge, |ui| {
        kit::menu_body(ui, theme, &body, size, None);
    });
}
