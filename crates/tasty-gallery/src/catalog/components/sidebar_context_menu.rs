//! 워크스페이스 카테고리를 켰을 때 사이드바 우클릭 메뉴. 커서 아래 대상에 따라 네 구성이 된다.
//! 시안 `overlays-popups.jsx`의 "Sidebar context menu" Spec(`CatMenu`)을 공용 메뉴 항목으로 옮긴다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{IconPainter, MenuItemVariant, menu_item, menu_separator};

use crate::catalog::icons::{EDIT, MOVE, MockGlyph, PLUS, TRASH};
use crate::catalog::spec::{StageVariant, TokenChip, meta, note, stage, wrap_item};
use crate::catalog::widgets::menu_submenu::{
    MENU_MIN_W, ParentLook, menu_box, parent_menu_width, parent_row, with_submenu,
};

/// 캡션과 메뉴 사이 간격 6, 메뉴 사이 간격 22(시안 stage gap).
const CAPTION_GAP: LogicalPx = LogicalPx(6.0);
const MENU_GAP: LogicalPx = LogicalPx(22.0);

/// 메뉴 한 줄.
#[derive(Clone, Copy)]
enum Row {
    /// (glyph, label, danger)
    Item(MockGlyph, &'static str, bool),
    /// 하위 메뉴를 여는 행과 그 하위 메뉴의 대상 카테고리. 대상이 없으면 꺼진 채 남는다.
    Parent(MockGlyph, &'static str, &'static [&'static str]),
    /// 아이콘 없는 행의 번역 키와 활성 여부(강제 끊기). 본체와 같은 lang 문구를 읽는다.
    Plain(&'static str, bool),
    Sep,
}

const BACKGROUND: &[Row] = &[Row::Item(PLUS, "New category", false)];
const CATEGORY: &[Row] = &[
    Row::Item(PLUS, "Add workspace", false),
    Row::Sep,
    Row::Item(EDIT, "Rename category", false),
    Row::Item(TRASH, "Delete category", true),
    Row::Sep,
    Row::Item(PLUS, "New category", false),
];
/// 기본 카테고리는 이름 바꾸기·삭제를 영구히 할 수 없어 두 행을 끄지 않고 뺀다.
const RESERVED: &[Row] = &[
    Row::Item(PLUS, "Add workspace", false),
    Row::Sep,
    Row::Item(PLUS, "New category", false),
];
/// 현재 카테고리를 뺀 이동 대상. 카테고리 순서를 따르고 기본 카테고리는 "Workspaces"로 쓴다.
const TARGETS: &[&str] = &["Workspaces", "Services"];
/// 이동 대상은 "Move to category"의 하위 메뉴에만 있다.
const WORKSPACE: &[Row] = &[
    Row::Parent(MOVE, "Move to category", TARGETS),
    Row::Sep,
    Row::Item(PLUS, "New category", false),
    Row::Sep,
    Row::Plain("attach.force_detach", false),
];
/// 이 Tasty 가 그 workspace 를 다른 client 에 내보이는 중이면 강제 끊기가 켜진다.
const WORKSPACE_SERVED: &[Row] = &[
    Row::Parent(MOVE, "Move to category", TARGETS),
    Row::Sep,
    Row::Item(PLUS, "New category", false),
    Row::Sep,
    Row::Plain("attach.force_detach", true),
];
/// 다른 카테고리가 없으면 "Move to category"는 제자리에 꺼진 채 남고 펼쳐지지 않는다.
const WORKSPACE_NO_TARGET: &[Row] = &[
    Row::Parent(MOVE, "Move to category", &[]),
    Row::Sep,
    Row::Item(PLUS, "New category", false),
    Row::Sep,
    Row::Plain("attach.force_detach", false),
];

/// 메뉴 하나를 그리고 "카테고리로 이동" 행의 자리를 돌려준다. `look`은 대상이 있는 그 행의 모습이다.
fn menu(ui: &mut egui::Ui, theme: &Theme, rows: &[Row], look: ParentLook) -> Option<egui::Rect> {
    // 시안은 아이콘이 있는 행이 하나라도 있으면 모든 행에 아이콘 자리를 둔다.
    let slot: IconPainter<'_> = &|_, _, _| {};
    let width = rows
        .iter()
        .find_map(|row| match row {
            Row::Parent(_, label, _) => Some(parent_menu_width(ui.ctx(), theme, true, label)),
            _ => None,
        })
        .unwrap_or(MENU_MIN_W);
    menu_box(ui, theme, width, |ui| {
        let mut parent = None;
        for row in rows {
            match *row {
                Row::Sep => menu_separator(ui, theme),
                Row::Item(g, label, danger) => {
                    let variant = if danger {
                        MenuItemVariant::Danger
                    } else {
                        MenuItemVariant::Normal
                    };
                    menu_item(
                        ui,
                        theme,
                        Some(&|ui, rect, c| g.image(rect.height(), c).paint_at(ui, rect)),
                        label,
                        None,
                        variant,
                        false,
                        true,
                    );
                }
                Row::Parent(g, label, targets) => {
                    parent = Some(parent_row(
                        ui,
                        theme,
                        Some(&|ui, rect, c| g.image(rect.height(), c).paint_at(ui, rect)),
                        label,
                        if targets.is_empty() {
                            ParentLook::Off
                        } else {
                            look
                        },
                    ));
                }
                Row::Plain(key, enabled) => {
                    menu_item(
                        ui,
                        theme,
                        Some(slot),
                        crate::i18n::t(key),
                        None,
                        MenuItemVariant::Normal,
                        false,
                        enabled,
                    );
                }
            }
        }
        parent
    })
    .flatten()
}

fn caption(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .monospace()
            .size(theme.font_size_micro.value())
            .color(egui::Color32::from(theme.text_muted_raised())),
    );
}

/// Overlays › Workspace categories — 커서 아래 대상에 따라 바뀌는 사이드바 우클릭 메뉴.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    stage(ui, theme, StageVariant::Wrap, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(MENU_GAP.value(), MENU_GAP.value());
        // 시안 무대는 `alignItems: flex-start` 라 높이가 다른 메뉴도 위쪽을 맞춘다.
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                for (text, rows) in [
                    ("target: background (cwd)", BACKGROUND),
                    ("target: category header", CATEGORY),
                    ("target: reserved (normal)", RESERVED),
                    ("target: local workspace row", WORKSPACE),
                    (
                        "target: local workspace row · served to another client",
                        WORKSPACE_SERVED,
                    ),
                    (
                        "target: local workspace row · no other category",
                        WORKSPACE_NO_TARGET,
                    ),
                ] {
                    wrap_item(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = CAPTION_GAP.value();
                        caption(ui, theme, text);
                        menu(ui, theme, rows, ParentLook::Rest);
                    });
                }
            },
        );
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(MENU_GAP.value(), MENU_GAP.value());
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                for (text, look, marked) in [
                    (
                        "pointer on Move to category · submenu open beside it",
                        ParentLook::Marked,
                        None,
                    ),
                    (
                        "in the submenu · Services marked, the parent keeps the hover tint",
                        ParentLook::Open,
                        Some(1),
                    ),
                ] {
                    wrap_item(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = CAPTION_GAP.value();
                        caption(ui, theme, text);
                        with_submenu(ui, theme, TARGETS, marked, |ui| {
                            menu(ui, theme, WORKSPACE, look)
                        });
                    });
                }
            },
        );
    });
    meta(
        ui,
        theme,
        &[
            ("trigger", "right-click, no dedicated button"),
            ("width", "176px min"),
            ("background", "New category"),
            ("category", "Add ws · Rename · Delete · New"),
            (
                "reserved",
                "Add ws · New (additive-only) · Rename / Delete left out, not disabled",
            ),
            (
                "workspace",
                "Move to category (parent, opens a submenu) | New | Force detach (enabled only while this Tasty serves the workspace to another client, otherwise disabled, no reason)",
            ),
            (
                crate::i18n::t("attach.force_detach"),
                "local workspace menus only · not on a mirror (a saved remote row or an agent mirror): no other client can hold one, so the item and its separator are left out, not disabled",
            ),
            (
                "submenu",
                "the target categories, and only there · opens on hover or click · drawn, placed and folded by the OS, as this is the OS menu · the frames here only show the rows",
            ),
            (
                "targets",
                "every category except the current one, in category order · normal = “Workspaces” · none → Move to category stays in its place, disabled, and does not open",
            ),
        ],
        &[
            TokenChip::new("menu-bg", "menu fill", egui::Color32::from(theme.menu_bg())),
            TokenChip::new(
                "menu-border",
                "edge → border-strong",
                egui::Color32::from(theme.menu_border()),
            ),
            TokenChip::without_color("popup-content-margin", "inner ring 4"),
            TokenChip::new(
                "accent-danger",
                "delete row",
                egui::Color32::from(theme.accent_danger()),
            ),
            TokenChip::without_color("shadow-popover", "lift"),
        ],
    );
    note(
        ui,
        theme,
        "\"Move to category\" is a parent row: its submenu holds the target categories (current category omitted), so the menu keeps its length however many categories there are. Every OS menu Tasty opens has submenus (Windows, macOS, GTK). Drag-and-drop reorder stays the primary path; this is the menu fallback. New strings: workspace_category.add_workspace · collapse · expand. Existing: new_category · rename_category · delete_category · move_to_category.",
    );
}
