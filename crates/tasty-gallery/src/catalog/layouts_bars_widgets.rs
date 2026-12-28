//! Layouts › Bars and widgets › `bar-widgets-logo-notifications-toolbar`. 정본 `layouts/bars.jsx`의 `WidgetsSpec`을
//! 옮긴다: Stage(사이드바 아래로, 상단바 가로로)와 일곱 View(`default-sidebar-from-widgets`, `sidebar-widget-splits`, `notifications-forms`,
//! `toolbar-items-down`, `toolbar-items-across`, `toolbar-unknown-item`, `dropdown-directions`).
//!
//! 가로 바는 `tasty_sidebar::draw_bar_view`, 세로 사이드바는 `tasty_sidebar::SidebarFullProps::draw_with`가 그린다
//! (`layouts_bars_band.rs`). 드롭다운 메뉴 자리는 본체와 같은 `tasty_sidebar::place_dropdown`이 정하고, 메뉴는
//! Tools 메뉴 표본(`components/chrome/tools_menu.rs`)이 그린다.

use tasty_bay_layout::BaySide;
use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_sidebar::{
    BayWidget, ItemLook, SidebarAnchor, SidebarScope, ToolbarItemSpec, WorkAreaSide,
    paint_bay_separator, place_dropdown,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::NotificationSummary;

use crate::catalog::components::chrome::tools_menu;
use crate::catalog::layouts_bars_band::{
    self as band, Band, COUNTS, Column, NONE_UNREAD, Slot, view,
};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 정본 `UNKNOWN_ITEM("git-helper/git")`: 설정에 손으로 적은, 앱이 모르는 항목 id(표본).
const UNKNOWN_ID: &str = "git-helper/git";

/// 정본 `toolbar-unknown-item` 상단바 액자의 높이(primitive size-96).
const UNKNOWN_FRAME_H: LogicalPx = LogicalPx(96.0);

/// 정본 Stage의 상단바 폭 860.
const STAGE_BAND_W: LogicalPx = LogicalPx(860.0);
/// 정본 `DropFrame` 액자 480×400.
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
        band::accounts(),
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

/// 정본 `SplitFrame`·기본 사이드바 액자의 높이 480.
const SPLIT_FRAME_H: LogicalPx = LogicalPx(480.0);

/// 정본 `default-sidebar-from-widgets`: 기본 사이드바(머리 행에 Collapse)와 같은 네 위젯(로고, 워크스페이스, 알림, 도구
/// 모음)을 놓은 바. 둘 다 공용 사이드바 뷰가 위젯으로 그리므로 구분선이 같다(로고 줄 아래와 워크스페이스 위에는 없다).
fn default_sidebar_from_widgets(ui: &mut egui::Ui, th: &Theme) {
    let summary = band::summary(COUNTS, true, false);
    let widgets = [
        BayWidget::Header,
        BayWidget::Workspaces,
        BayWidget::Notifications,
        BayWidget::Toolbar,
    ];
    for (label, scope) in [
        (
            "default sidebar (kit Sidebar), its head row with Collapse",
            "gallery.bars.widgets.default_sidebar",
        ),
        (
            "a bar of Logo, Workspaces, Notifications, toolbar",
            "gallery.bars.widgets.default_split",
        ),
    ] {
        spec::wrap_item(ui, |ui| {
            ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
            band::caption(ui, th, label);
            band::framed_column(
                ui,
                th,
                SPLIT_FRAME_H,
                &Column {
                    scope: SidebarScope(scope),
                    side: BaySide::Left,
                    width: th.sidebar_width_medium(),
                    widgets: &widgets,
                    summary: &summary,
                    lengths: &[],
                    items: None,
                    plugin_alert: 0,
                    tools_open: false,
                },
            );
        });
    }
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

/// 정본 View `toolbar-unknown-item`: Tools, 모르는 항목, Settings를 든 도구 모음. 상단바에서는 모르는 항목의 툴팁(id)을
/// 열어 두고, 왼쪽 사이드바에서는 쉬는 모양이다. 항목은 본체와 같은 `tasty_sidebar::unknown_item_spec`이다.
fn toolbar_unknown_item(ui: &mut egui::Ui, th: &Theme) {
    let summary = band::summary(NONE_UNREAD, false, false);
    let items = [
        band::tools(),
        tasty_sidebar::unknown_item_spec(UNKNOWN_ID),
        band::settings(),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = th.spacing_lg.value();
        spec::cluster(
            ui,
            th,
            "top bar · Tools, git-helper/git (unknown), Settings · the tooltip open",
            |ui| {
                let row = band::widget_row(
                    ui,
                    th,
                    SidebarScope("gallery.bars.unknown_across"),
                    "top",
                    Slot::toolbar(&items),
                    &summary,
                );
                // 모르는 항목 자리: 바 여백, 도구 모음 여백, Tools 항목, 항목 사이 간격 뒤.
                let xs = th.spacing_xs.value();
                let tools = tasty_sidebar::across_content_length(
                    ui,
                    th,
                    tasty_sidebar::BarWidgetKind::Toolbar,
                    &items[..1],
                    "",
                    [0; 3],
                ) - xs * 2.0;
                let size = tasty_ui_widgets::ControlSize::Sm.height(th);
                let x = row.left()
                    + th.band_pad_x().value()
                    + xs
                    + tools
                    + th.toolbar_item_gap_inline().value();
                let item = egui::Rect::from_min_size(
                    egui::pos2(x, row.center().y - size / 2.0),
                    egui::vec2(size, size),
                );
                tasty_ui_widgets::Tooltip::new(UNKNOWN_ID)
                    .placement(tasty_ui_widgets::TooltipPlacement::Bottom)
                    .id_source("gallery.bars.unknown_tip")
                    .show(ui, th, item);
                // 정본 액자 높이(`size-96`)까지 자리를 두어 열어 둔 툴팁이 다음 표본을 덮지 않게 한다.
                ui.allocate_space(egui::vec2(
                    0.0,
                    (UNKNOWN_FRAME_H.value() - row.height()).max(0.0),
                ));
            },
        );
        spec::cluster(
            ui,
            th,
            "left sidebar · the same toolbar down the bar · at rest",
            |ui| {
                band::widget_column(
                    ui,
                    th,
                    &Column {
                        scope: SidebarScope("gallery.bars.unknown_down"),
                        side: BaySide::Left,
                        width: th.sidebar_width_medium(),
                        widgets: &[BayWidget::Toolbar],
                        lengths: &[],
                        items: Some(&items),
                        summary: &summary,
                        plugin_alert: 0,
                        tools_open: false,
                    },
                );
            },
        );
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
            let key = egui::Id::unique(("gallery.bars.drop_menu", scope));
            // 정본처럼 메뉴는 항목에서 창 끝까지만 쓴다. 모자라면 행이 스크롤한다.
            let free = match side {
                BaySide::Top => room.bottom() - anchor.bottom(),
                _ => anchor.top() - room.top(),
            };
            let at = place_dropdown(side, anchor, menu_size(ui, th, key), room);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(key)
                    .max_rect(at)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(room.intersect(ui.clip_rect()));
            tools_menu::tools_card(
                &mut child,
                th,
                BoxEdge::NORMAL,
                egui::vec2(room.width(), free),
            );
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

/// 여섯 액자는 같은 구분선 규칙을 서로 다른 순서로 보여 준다.
fn sidebar_widget_splits(ui: &mut egui::Ui, th: &Theme) {
    use crate::catalog::components::chrome::sidebar::{self, SidebarSample};
    use tasty_sidebar::SidebarWidgetSpec as Spec;
    let items = [band::collapse(BaySide::Left)];
    let collapse = Spec {
        items: Some(&items),
        n: Some(1),
        ..Spec::of(BayWidget::Toolbar)
    };
    let toolbar = Spec {
        n: Some(0),
        ..Spec::of(BayWidget::Toolbar)
    };
    let logo = Spec::of(BayWidget::Header);
    let ws = Spec::of(BayWidget::Workspaces);
    let notices = Spec::of(BayWidget::Notifications);
    let workspaces = sidebar::flat_entries();
    let border = th.border_width.value();
    let width = th.sidebar_width_narrow().value();
    const FRAME_HEIGHT: LogicalPx = LogicalPx(300.0);
    const PLUGIN_HEIGHT: LogicalPx = LogicalPx(48.0);
    for (label, id, specs, plugin, latest) in [
        (
            "toolbar first, then Logo, then Workspaces: a line above the logo, none above Workspaces",
            "gallery.bars.splits.0",
            &[toolbar, logo, ws][..],
            false,
            false,
        ),
        (
            "Workspaces first: its heading at the bar's top, no line above it; a line above the notifications and above the plugin's widget",
            "gallery.bars.splits.1",
            &[ws, notices][..],
            true,
            false,
        ),
        (
            "Notifications first: no line at the bar's top; a line above the toolbar",
            "gallery.bars.splits.2",
            &[notices, toolbar, collapse][..],
            false,
            true,
        ),
        (
            "Workspaces last: no line above it, none at the bar's end",
            "gallery.bars.splits.3",
            &[logo, toolbar, ws][..],
            false,
            false,
        ),
        (
            "one widget: no line",
            "gallery.bars.splits.4",
            &[toolbar][..],
            false,
            false,
        ),
        (
            "no widget: the bar's ground and its edge line only",
            "gallery.bars.splits.5",
            &[][..],
            false,
            false,
        ),
    ] {
        spec::wrap_item(ui, |ui| {
            ui.set_max_width(width + border * 2.0);
            ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
            band::caption(ui, th, label);
            let (frame, _) = ui.allocate_exact_size(
                egui::vec2(width, FRAME_HEIGHT.value()) + egui::Vec2::splat(border * 2.0),
                egui::Sense::hover(),
            );
            let bar = frame.shrink(border);
            ui.painter()
                .rect_filled(bar, 0.0, th.bg_sidebar().to_egui());
            let body = if plugin {
                let (body, slot) = bar.split_top_bottom_at_y(bar.bottom() - PLUGIN_HEIGHT.value());
                tasty_sidebar::paint_split(ui, th, slot);
                let radius = th.status_dot_size().value() * 0.5;
                let pos = egui::pos2(
                    slot.left() + th.spacing_md.value() + radius,
                    slot.center().y,
                );
                let painter = ui.painter_at(slot);
                painter.circle_filled(pos, radius, th.accent_success().to_egui());
                painter.text(
                    pos + egui::vec2(radius + th.spacing_sm.value(), 0.),
                    egui::Align2::LEFT_CENTER,
                    "prod · 12 pods",
                    egui::FontId::proportional(th.font_size_body.value()),
                    th.text_secondary().to_egui(),
                );
                body
            } else {
                bar
            };
            let sample = SidebarSample {
                specs: Some(specs),
                widgets: &[],
                lengths: &[],
                toolbar: None,
                notifications: &band::summary(COUNTS, latest, false),
                plugin_alert: 0,
                tools_open: false,
            };
            sidebar::sidebar_contents_with(
                ui,
                th,
                SidebarScope(id),
                BaySide::Left,
                body,
                &workspaces[..2],
                None,
                &sample,
            );
            paint_bay_separator(
                &ui.painter_at(bar),
                bar,
                WorkAreaSide::facing(BaySide::Left),
                egui::Stroke::new(border, th.separator.to_egui_premultiplied()),
            );
            band::frame_stroke(ui, th, frame);
        });
    }
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| stage(ui, theme));
    view(
        ui,
        theme,
        "default-sidebar-from-widgets · the default sidebar (kit Sidebar) and the same four widgets laid in a bar: the same lines, none under the logo row",
        |ui| default_sidebar_from_widgets(ui, theme),
    );
    view(
        ui,
        theme,
        "sidebar-widget-splits · the split rule down a sidebar: a line between two neighbours, none above Workspaces, none before the first widget or after the last",
        |ui| sidebar_widget_splits(ui, theme),
    );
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
        "toolbar-unknown-item · an item the app does not know (an id written by hand in the settings): the unknownItem glyph alone, the id as its tooltip; a press does nothing",
        |ui| toolbar_unknown_item(ui, theme),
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
                "unknown item",
                "an id the app does not know (written by hand): the unknownItem glyph as an icon-only item, the id as its tooltip and accessible name · shown only: a press does nothing · at the start of the row down a sidebar",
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
        "Do keep the label on the app's toolbar items across a top or bottom bar: the bar is as wide as the window, and a label tells Tools from Plugins without a hover. An unknown item has no label of its own and draws its glyph alone.",
    );
    spec::dont(
        ui,
        theme,
        "Don't open a dropdown's menu toward the window's edge: it opens toward the work area, from the item's edge that faces it.",
    );
}

#[cfg(test)]
#[path = "tests/layouts_bars_widgets_tests.rs"]
mod tests;

#[cfg(test)]
#[test]
fn six_sidebar_samples_split_only_between_the_specified_neighbours() {
    use crate::catalog::components::primitives::painted::{mocha_latte, paint};
    for (_, th) in mocha_latte() {
        let painted = paint(|ui| sidebar_widget_splits(ui, &th));
        let width = th.sidebar_width_narrow().value();
        let stroke = egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        );
        let frames = painted.shapes.iter().filter_map(|shape| match shape {
            egui::Shape::Rect(r)
                if r.fill == th.bg_sidebar().to_egui()
                    && r.rect.height() == 300.
                    && r.rect.width() == width =>
            {
                Some(r.rect)
            }
            _ => None,
        });
        let counts:Vec<_>=frames.map(|frame| painted.shapes.iter().filter(|shape|matches!(shape,
            egui::Shape::LineSegment{points,stroke:s} if *s==stroke && points[0].y==points[1].y && (points[1].x-points[0].x).abs()>=width-0.5 && frame.contains(points[0].lerp(points[1],0.5))
        )).count()).collect();
        assert_eq!(counts, [1, 2, 2, 1, 0, 0]);
    }
}
