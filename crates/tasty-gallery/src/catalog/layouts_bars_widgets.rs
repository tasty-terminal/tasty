//! Layouts › Bars and widgets › `bar-widgets-logo-notifications-toolbar`. 정본 `layouts/bars.jsx`의 `WidgetsSpec`을
//! 옮긴다: Stage(사이드바 아래로, 상단바 가로로)와 네 View(`notifications-forms`, `toolbar-items-down`,
//! `toolbar-items-across`, `dropdown-directions`).
//!
//! 가로 바는 `tasty_sidebar::draw_bar_view`, 세로 사이드바는 `tasty_sidebar::SidebarFullProps::draw_with`가 그린다
//! (`layouts_bars_band.rs`). 드롭다운 메뉴 자리는 본체와 같은 `tasty_sidebar::place_dropdown`이 정하고, 메뉴는
//! Tools 메뉴 표본(`components/tools_menu.rs`)이 그린다.

use tasty_bay_layout::BaySide;
use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_sidebar::{
    BayWidget, ItemLook, SidebarAnchor, SidebarScope, ToolbarItemSpec, WorkAreaSide,
    paint_bay_separator, place_dropdown,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::NotificationSummary;

use crate::catalog::components::tools_menu;
use crate::catalog::layouts_bars_band::{
    self as band, Band, COUNTS, Column, NONE_UNREAD, Slot, view,
};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 정본 Stage의 상단바 폭 760.
const STAGE_BAND_W: LogicalPx = LogicalPx(760.0);
/// 정본 `DropFrame`의 창 480 × 400.
const DROP_W: LogicalPx = LogicalPx(480.0);
const DROP_H: LogicalPx = LogicalPx(400.0);

/// 정본 `FORCE_STATES`와 드롭다운의 open.
const STATES: [(ItemLook, &str); 4] = [
    (ItemLook::Rest, "rest"),
    (ItemLook::Hover, "hover"),
    (ItemLook::Press, "press"),
    (ItemLook::Open, "open"),
];

/// 정본 Stage: 사이드바 아래로 놓은 위젯과 상단바에 가로로 놓은 위젯.
fn stage(ui: &mut egui::Ui, th: &Theme) {
    let down = band::summary(COUNTS, true, false);
    let across = band::summary(COUNTS, false, false);
    let items = [
        band::tools(),
        band::plugins(2),
        band::settings(),
        band::collapse(BaySide::Top),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(th.spacing_lg.value(), th.spacing_lg.value());
        spec::cluster(ui, th, "down a sidebar", |ui| {
            band::widget_column(
                ui,
                th,
                &Column {
                    scope: SidebarScope("gallery.bars.widgets.down"),
                    side: BaySide::Left,
                    width: th.sidebar_width_medium(),
                    widgets: &[
                        BayWidget::Header,
                        BayWidget::Notifications,
                        BayWidget::Toolbar,
                    ],
                    summary: &down,
                    lengths: &[],
                    items: None,
                    plugin_alert: 2,
                    tools_open: false,
                },
            );
        });
        spec::cluster(ui, th, "across a top bar", |ui| {
            band::framed_band(
                ui,
                th,
                STAGE_BAND_W,
                &Band {
                    scope: SidebarScope("gallery.bars.widgets.across"),
                    bar: "top",
                    side: BaySide::Top,
                    slots: &[Slot::logo(), Slot::notifications(), Slot::toolbar(&items)],
                    summary: &across,
                    open_tools: None,
                },
            );
        });
    });
}

/// 알림 위젯: 미확인 없음, 수, 수와 최신. 사이드바 아래로와 바 가로로.
fn notifications_forms(ui: &mut egui::Ui, th: &Theme) {
    let columns: [(&str, &str, [usize; 3], bool); 3] = [
        (
            "sidebar · none unread",
            "gallery.bars.notif.none",
            NONE_UNREAD,
            false,
        ),
        (
            "sidebar · counts",
            "gallery.bars.notif.counts",
            COUNTS,
            false,
        ),
        (
            "sidebar · counts and the latest",
            "gallery.bars.notif.latest",
            COUNTS,
            true,
        ),
    ];
    for (label, scope, counts, latest) in columns {
        let summary = band::summary(counts, latest, false);
        spec::cluster(ui, th, label, |ui| {
            band::widget_column(
                ui,
                th,
                &Column {
                    scope: SidebarScope(scope),
                    side: BaySide::Left,
                    width: th.sidebar_width_medium(),
                    widgets: &[BayWidget::Notifications],
                    summary: &summary,
                    lengths: &[],
                    items: None,
                    plugin_alert: 0,
                    tools_open: false,
                },
            );
        });
    }
    // 정본 순서: 미확인 없음, 수(최신은 그리지 않음), hover, 팝업 열림.
    let rows: [(&str, [usize; 3], bool, bool, bool); 4] = [
        ("top bar · none unread", NONE_UNREAD, false, false, false),
        (
            "top bar · counts (the latest is not drawn)",
            COUNTS,
            true,
            false,
            false,
        ),
        ("top bar · hover", COUNTS, false, false, true),
        ("top bar · popup open", COUNTS, false, true, false),
    ];
    for (i, (label, counts, latest, open, hover)) in rows.into_iter().enumerate() {
        let summary = NotificationSummary {
            hover,
            ..band::summary(counts, latest, open)
        };
        spec::cluster(ui, th, label, |ui| {
            ui.push_id(("gallery.bars.notif.row", i), |ui| {
                band::widget_row(
                    ui,
                    th,
                    SidebarScope("gallery.bars.notif.rows"),
                    "top",
                    Slot::notifications(),
                    &summary,
                );
            });
        });
    }
}

/// 정본 `ItemStates`의 종류: 동작, 수가 있는 동작, 드롭다운, 아이콘만(Collapse). `side`는 Collapse 글리프의 변이다.
fn item_kinds(side: BaySide) -> [(&'static str, ToolbarItemSpec<'static>); 4] {
    [
        ("action", band::settings()),
        ("action with a count", band::plugins(3)),
        ("dropdown", band::tools()),
        ("icon only (Collapse)", band::collapse(side)),
    ]
}

/// 세로 상태 액자마다의 scope. 액자 높이를 직전 프레임에서 재므로 액자마다 다르다. 종류 × 상태 순서다.
const DOWN_SCOPES: [[&str; 4]; 4] = [
    [
        "gallery.bars.items_down.0.rest",
        "gallery.bars.items_down.0.hover",
        "gallery.bars.items_down.0.press",
        "gallery.bars.items_down.0.open",
    ],
    [
        "gallery.bars.items_down.1.rest",
        "gallery.bars.items_down.1.hover",
        "gallery.bars.items_down.1.press",
        "gallery.bars.items_down.1.open",
    ],
    [
        "gallery.bars.items_down.2.rest",
        "gallery.bars.items_down.2.hover",
        "gallery.bars.items_down.2.press",
        "gallery.bars.items_down.2.open",
    ],
    [
        "gallery.bars.items_down.3.rest",
        "gallery.bars.items_down.3.hover",
        "gallery.bars.items_down.3.press",
        "gallery.bars.items_down.3.open",
    ],
];

/// 세로 상태 액자 하나: 폭 176(narrow)의 사이드바 열에 항목 하나를 `look` 상태로 고정한 도구 모음. 열의 안쪽
/// 사각형을 돌려준다.
pub(crate) fn item_down(
    ui: &mut egui::Ui,
    th: &Theme,
    scope: &'static str,
    item: ToolbarItemSpec<'static>,
    look: ItemLook,
) -> egui::Rect {
    let summary = band::summary(NONE_UNREAD, false, false);
    let forced = [ToolbarItemSpec {
        look: Some(look),
        ..item
    }];
    band::widget_column(
        ui,
        th,
        &Column {
            scope: SidebarScope(scope),
            side: BaySide::Left,
            width: th.sidebar_width_narrow(),
            widgets: &[BayWidget::Toolbar],
            lengths: &[],
            items: Some(&forced),
            summary: &summary,
            plugin_alert: 0,
            tools_open: false,
        },
    )
}

/// 사이드바 아래로의 도구 모음 항목: 종류마다 rest·hover·press, 드롭다운은 open까지(정본 `ItemStates` 세로).
fn toolbar_items_down(ui: &mut egui::Ui, th: &Theme) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = th.spacing_md.value();
        for (k, (name, item)) in item_kinds(BaySide::Left).into_iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = th.spacing_md.value();
                for (s, (look, state)) in STATES.into_iter().enumerate() {
                    if look == ItemLook::Open && !item.dropdown {
                        continue;
                    }
                    spec::cluster(ui, th, &format!("{name} · {state}"), |ui| {
                        item_down(ui, th, DOWN_SCOPES[k][s], item, look);
                    });
                }
            });
        }
    });
}

/// 상단바·하단바 가로의 도구 모음 항목: 종류마다 rest·hover·press, 드롭다운은 open까지.
fn toolbar_items_across(ui: &mut egui::Ui, th: &Theme) {
    let summary = band::summary(NONE_UNREAD, false, false);
    let kinds = item_kinds(BaySide::Top);
    // 정본 `ItemStates`: 종류마다 한 줄(줄 안은 줄바꿈), 줄은 `space-md` 간격으로 아래로 쌓는다.
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = th.spacing_md.value();
        for (k, (name, item)) in kinds.into_iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = th.spacing_md.value();
                for (look, state) in STATES {
                    if look == ItemLook::Open && !item.dropdown {
                        continue;
                    }
                    let forced = [ToolbarItemSpec {
                        look: Some(look),
                        ..item
                    }];
                    spec::cluster(ui, th, &format!("{name} · {state}"), |ui| {
                        ui.push_id(("gallery.bars.items_across", k, state), |ui| {
                            band::widget_row(
                                ui,
                                th,
                                SidebarScope("gallery.bars.items_across"),
                                "top",
                                Slot::toolbar(&forced),
                                &summary,
                            );
                        });
                    });
                }
            });
        }
    });
}

/// 직전 프레임에 그린 메뉴 크기. 첫 프레임은 Tools 메뉴 최대 폭과 열 높이 어림이다.
fn menu_size(ui: &egui::Ui, th: &Theme, key: egui::Id) -> egui::Vec2 {
    ui.data(|d| d.get_temp::<egui::Vec2>(key))
        .unwrap_or(egui::vec2(
            th.tools_menu_max_width().value(),
            band::COLUMN_H_GUESS.value(),
        ))
}

/// 정본 `DropFrame`: 작은 창의 `side` 변에 도구 모음을 든 바 하나와, `place_dropdown`이 놓은 Tools 메뉴.
/// 사이드바는 도구 모음을 바 아래 끝에 둔다(정본 `justifyContent: flex-end`). 그렸으면 Tools 항목과 메뉴의 사각형을
/// 돌려준다.
pub(crate) fn drop_frame(
    ui: &mut egui::Ui,
    th: &Theme,
    side: BaySide,
    label: &str,
    scope: SidebarScope,
) -> Option<(egui::Rect, egui::Rect)> {
    let mut placed = None;
    spec::cluster(ui, th, label, |ui| {
        let border = th.border_width.value();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(DROP_W.value(), DROP_H.value()) + egui::vec2(border, border) * 2.0,
            egui::Sense::hover(),
        );
        let room = frame.shrink(border);
        ui.painter()
            .rect_filled(room, 0.0, th.surface_bed_focused().to_egui());
        let anchor = match side {
            BaySide::Left | BaySide::Right => {
                let width = th.sidebar_width_narrow().value();
                let bar = if side == BaySide::Left {
                    egui::Rect::from_min_size(room.min, egui::vec2(width, room.height()))
                } else {
                    egui::Rect::from_min_max(egui::pos2(room.right() - width, room.top()), room.max)
                };
                ui.painter()
                    .rect_filled(bar, 0.0, th.bg_sidebar().to_egui());
                let height = band::column_height(ui, scope);
                let foot = egui::Rect::from_min_max(
                    egui::pos2(bar.left(), bar.bottom() - height),
                    bar.max,
                );
                let summary = band::summary(NONE_UNREAD, false, false);
                let content = band::paint_column(
                    ui,
                    th,
                    foot,
                    &Column {
                        scope,
                        side,
                        width: th.sidebar_width_narrow(),
                        widgets: &[BayWidget::Toolbar],
                        summary: &summary,
                        lengths: &[],
                        items: None,
                        plugin_alert: 0,
                        tools_open: true,
                    },
                );
                band::store_column_height(ui, scope, content.height());
                paint_bay_separator(
                    &ui.painter_at(bar),
                    bar,
                    WorkAreaSide::facing(side),
                    egui::Stroke::new(border, th.separator.to_egui_premultiplied()),
                );
                SidebarAnchor::Tools.rect_in(ui.ctx(), scope)
            }
            BaySide::Top | BaySide::Bottom => {
                let h = th.band_height().value();
                let bar = if side == BaySide::Top {
                    egui::Rect::from_min_size(room.min, egui::vec2(room.width(), h))
                } else {
                    egui::Rect::from_min_max(egui::pos2(room.left(), room.bottom() - h), room.max)
                };
                let items = [band::tools(), band::settings()];
                let summary = band::summary(NONE_UNREAD, false, false);
                let name = if side == BaySide::Top {
                    "top"
                } else {
                    "bottom"
                };
                drop(band::paint_band(
                    ui,
                    th,
                    bar,
                    &Band {
                        scope,
                        bar: name,
                        side,
                        slots: &[Slot::toolbar(&items)],
                        summary: &summary,
                        open_tools: Some(0),
                    },
                ));
                SidebarAnchor::Tools.bar_rect(ui.ctx(), scope, name, 0)
            }
        };
        if let Some(anchor) = anchor {
            let key = egui::Id::new(("gallery.bars.drop_menu", scope));
            let at = place_dropdown(side, anchor, menu_size(ui, th, key), room);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(key)
                    .max_rect(at)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(room.intersect(ui.clip_rect()));
            tools_menu::tools_card(&mut child, th, BoxEdge::NORMAL);
            let size = child.min_rect().size();
            ui.data_mut(|d| d.insert_temp(key, size));
            placed = Some((anchor, at));
        }
        band::frame_stroke(ui, th, frame);
    });
    placed
}

/// 바마다 드롭다운 메뉴가 열리는 자리.
fn dropdown_directions(ui: &mut egui::Ui, th: &Theme) {
    let frames = [
        (
            BaySide::Left,
            "left sidebar · above the item, left-aligned (as today)",
            "gallery.bars.drop.left",
        ),
        (
            BaySide::Right,
            "right sidebar · above the item, right-aligned",
            "gallery.bars.drop.right",
        ),
        (
            BaySide::Top,
            "top bar · below the item, left-aligned",
            "gallery.bars.drop.top",
        ),
        (
            BaySide::Bottom,
            "bottom bar · above the item, left-aligned",
            "gallery.bars.drop.bottom",
        ),
    ];
    for (side, label, scope) in frames {
        drop_frame(ui, th, side, label, SidebarScope(scope));
    }
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| stage(ui, theme));
    view(
        ui,
        theme,
        "notifications-forms · notifications: none unread, counts, counts and the latest; down a sidebar and across a bar",
        |ui| notifications_forms(ui, theme),
    );
    view(
        ui,
        theme,
        "toolbar-items-down · toolbar items down a sidebar: action, action with a count, dropdown, icon only; rest, hover, press, open",
        |ui| toolbar_items_down(ui, theme),
    );
    view(
        ui,
        theme,
        "toolbar-items-across · toolbar items across a top or bottom bar: the same kinds and states",
        |ui| toolbar_items_across(ui, theme),
    );
    view(
        ui,
        theme,
        "dropdown-directions · where a dropdown's menu opens, by bar",
        |ui| dropdown_directions(ui, theme),
    );
    spec::meta(
        ui,
        theme,
        &[
            ("logo", "mark 22 and wordmark, one row in every bar"),
            (
                "notifications",
                "sidebar: the two-line block · top or bottom bar: line 1, as wide as its content",
            ),
            ("workspaces", "sidebars only"),
            (
                "toolbar down a sidebar",
                "full-width ghost rows, label at the start, gap toolbar-item-gap 2",
            ),
            (
                "toolbar across a bar",
                "ghost buttons as wide as icon and label, gap toolbar-item-gap-inline 4",
            ),
            ("action", "runs on a press"),
            (
                "dropdown",
                "chevronDown 12 after the label (at the row's end down a sidebar); the press wash while open",
            ),
            (
                "count",
                "danger Badge at the item's end, before a dropdown's chevron",
            ),
            (
                t("sidebar.collapse_button"),
                "icon-only item, label as tooltip and accessible name",
            ),
            (
                "menu",
                "left sidebar above, left-aligned · right sidebar above, right-aligned · top bar below · bottom bar above; kept inside the room, a sidebar item near the top opens below",
            ),
            (
                "focus",
                "none in the app: out of the Tab order (tabIndex -1), no ring drawn",
            ),
        ],
        &[
            TokenChip::without_color("toolbar-item-gap", "2, down a sidebar"),
            TokenChip::without_color("toolbar-item-gap-inline", "4, across a bar"),
            TokenChip::without_color("toolbar-dropdown-glyph-size", "12, the dropdown's chevron"),
        ],
    );
    spec::do_(
        ui,
        theme,
        "Do keep the label on toolbar items across a top or bottom bar: the bar is as wide as the window, and a label tells Tools from Plugins without a hover.",
    );
    spec::dont(
        ui,
        theme,
        "Don't open a dropdown's menu toward the window's edge: it opens toward the work area, from the item's edge that faces it.",
    );
}

#[cfg(test)]
#[path = "layouts_bars_widgets_tests.rs"]
mod tests;
