//! 도구 모음 위젯: 위 여백 아래에 항목 목록의 버튼을 차례로 놓는다. 위젯 사이 선은 사이드바 목록이 긋는다.

use super::super::view::{
    DrawSink, DropdownTail, SidebarFullAction, SidebarFullProps, btn_height, draw_ghost_block_item,
    draw_ghost_block_item_with, paint_plugin_alert,
};
use super::WidgetPlace;
use crate::{ItemAction, ItemLook, ToolbarItemSpec};
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::tokens::STRUCT_GAP_2;
use tasty_ui_widgets::{ControlSize, vspace};

/// 항목 앞 위 여백. 예전 egui `Separator`가 차지하던 길이(기본값)와 같다.
const TOP_SPACE: LogicalPx = LogicalPx(6.0);

/// 도구 모음에 넣는 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarItem {
    /// 도구 메뉴를 여는 드롭다운 버튼.
    ToolsMenu,
    /// 플러그인 창을 여는 동작 버튼. 확인이 필요한 플러그인 수를 배지로 보인다.
    Plugins,
    /// 계정 창을 여는 동작 버튼.
    Accounts,
    /// 설정 창을 여는 동작 버튼.
    Settings,
}

/// 메인 창 도구 모음의 항목. 위에서 아래 순서다.
pub(crate) const DEFAULT_ITEMS: [ToolbarItem; 4] = [
    ToolbarItem::ToolsMenu,
    ToolbarItem::Plugins,
    ToolbarItem::Accounts,
    ToolbarItem::Settings,
];

/// 도구 모음의 길이: 위 여백, 항목마다 위 간격과 버튼 높이, 아래 여백.
pub(crate) fn length(th: &Theme, items: &[ToolbarItem]) -> LogicalPx {
    LogicalPx(
        TOP_SPACE.value()
            + items.len() as f32 * (STRUCT_GAP_2.value() + btn_height(th))
            + th.spacing_sm.value(),
    )
}

pub(crate) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    items: &[ToolbarItem],
    tools_open: bool,
    place: WidgetPlace,
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
) {
    let th = props.theme;
    ui.spacing_mut().item_spacing.y = 0.0;
    vspace(ui, TOP_SPACE);

    for item in items {
        vspace(ui, STRUCT_GAP_2);
        let (icon, label, anchor) = match item {
            ToolbarItem::ToolsMenu => {
                (icons::TOOLS, props.tools_label, crate::SidebarAnchor::Tools)
            }
            ToolbarItem::Plugins => (
                icons::PLUG,
                props.plugins_label,
                crate::SidebarAnchor::Plugins,
            ),
            ToolbarItem::Accounts => (
                icons::USER,
                props.accounts_label,
                crate::SidebarAnchor::Accounts,
            ),
            ToolbarItem::Settings => (
                icons::SETTINGS,
                props.settings_label,
                crate::SidebarAnchor::Settings,
            ),
        };
        // Tools는 메뉴를 여는 드롭다운 항목이다. 메뉴가 열린 동안 누름 바탕으로 그린다.
        let dropdown =
            (*item == ToolbarItem::ToolsMenu).then_some(DropdownTail { open: tools_open });
        let response = draw_ghost_block_item(ui, th, Some(icon), label, dropdown);
        record_anchor(ui, props, anchor, place, response.rect);
        *resize_priority_hovered |= response.hovered();
        if response.clicked() {
            actions.push(match item {
                // 메뉴는 버튼 자리를 기준으로 열린다.
                ToolbarItem::ToolsMenu => {
                    SidebarFullAction::ToolsClicked(response.rect, place.index)
                }
                ToolbarItem::Plugins => SidebarFullAction::Plugins,
                ToolbarItem::Accounts => SidebarFullAction::Accounts,
                ToolbarItem::Settings => SidebarFullAction::Settings,
            });
        }
        if *item == ToolbarItem::Plugins && props.plugin_alert > 0 {
            paint_plugin_alert(ui, th, response.rect, props.plugin_alert);
        }
    }
    vspace(ui, th.spacing_sm);
}

/// 항목 하나의 높이. 아이콘만 있는 항목(Collapse)은 sm IconButton, 나머지는 사이드바 버튼 행이다.
fn spec_height(th: &Theme, item: &ToolbarItemSpec<'_>) -> f32 {
    if item.icon_only {
        ControlSize::Sm.height(th)
    } else {
        btn_height(th)
    }
}

/// 항목 목록을 받은 도구 모음의 길이: 위 여백, 항목마다 위 간격과 항목 높이, 아래 여백.
pub(crate) fn spec_length(th: &Theme, items: &[ToolbarItemSpec<'_>]) -> LogicalPx {
    LogicalPx(
        TOP_SPACE.value()
            + items
                .iter()
                .map(|item| STRUCT_GAP_2.value() + spec_height(th, item))
                .sum::<f32>()
            + th.spacing_sm.value(),
    )
}

/// 항목 목록을 받은 도구 모음(정본 키트 `Toolbar` 세로). 항목은 전폭 행이고, 아이콘만 있는 항목은 행 끝(`space-xs`
/// 들여)의 sm IconButton이며 라벨은 작업 영역 쪽 툴팁이다. 항목의 `look`이 있으면 그 상태로 고정해 그린다. 빈 목록은
/// 바탕과 받은 길이만 차지하고 아무것도 그리지 않는다.
pub(crate) fn draw_specs(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    items: &[ToolbarItemSpec<'_>],
    tools_open: bool,
    place: WidgetPlace,
    sink: &mut DrawSink,
) {
    let frame = ItemsFrame {
        theme: props.theme,
        scope: props.scope,
        work_area: props.work_area,
    };
    draw_items(ui, frame, items, tools_open, place, sink);
}

/// 항목을 그리는 데 쓰는 사이드바 입력: Theme, 앵커 범위, 툴팁 방향.
#[derive(Clone, Copy)]
struct ItemsFrame<'a> {
    theme: &'a Theme,
    scope: crate::SidebarScope,
    work_area: crate::WorkAreaSide,
}

/// 설정 창 Toolbars 미리보기: 사이드바 도구 모음 위젯과 같은 그리기로 항목을 그린다. 앵커를 적지 않고 동작을 버린다
/// (입력을 받지 않는 층에 그리는 것은 호출부다). 길이는 [`spec_length`]다.
pub(crate) fn draw_preview(
    ui: &mut egui::Ui,
    th: &Theme,
    work_area: crate::WorkAreaSide,
    items: &[ToolbarItemSpec<'_>],
) {
    let frame = ItemsFrame {
        theme: th,
        scope: crate::SidebarScope::PREVIEW,
        work_area,
    };
    let place = WidgetPlace {
        index: 0,
        bar: "preview",
        header_collapse: false,
    };
    draw_items(ui, frame, items, false, place, &mut DrawSink::default());
}

fn draw_items(
    ui: &mut egui::Ui,
    frame: ItemsFrame<'_>,
    items: &[ToolbarItemSpec<'_>],
    tools_open: bool,
    place: WidgetPlace,
    sink: &mut DrawSink,
) {
    if items.is_empty() {
        return;
    }
    let th = frame.theme;
    ui.spacing_mut().item_spacing.y = 0.0;
    vspace(ui, TOP_SPACE);
    for (index, item) in items.iter().enumerate() {
        vspace(ui, STRUCT_GAP_2);
        let open = item.action == ItemAction::Tools && tools_open;
        let response = if item.icon_only {
            draw_icon_item(ui, frame, index, item, open, sink)
        } else {
            draw_ghost_block_item_with(
                ui,
                th,
                Some(item.icon),
                item.label,
                item.dropdown.then_some(DropdownTail { open }),
                item.look,
                item.count,
            )
        };
        if let Some(anchor) = anchor_of(item.action) {
            anchor.record(ui, frame.scope, response.rect);
            anchor.record_in_bar(ui, frame.scope, place.bar, place.index, response.rect);
        }
        sink.resize_priority_hovered |= response.hovered();
        if response.clicked() {
            match item.action {
                ItemAction::Tools => sink
                    .actions
                    .push(SidebarFullAction::ToolsClicked(response.rect, place.index)),
                ItemAction::Plugins => sink.actions.push(SidebarFullAction::Plugins),
                ItemAction::Accounts => sink.actions.push(SidebarFullAction::Accounts),
                ItemAction::Settings => sink.actions.push(SidebarFullAction::Settings),
                ItemAction::Collapse => sink.actions.push(SidebarFullAction::Collapse),
                ItemAction::None => {}
            }
        }
    }
    vspace(ui, th.spacing_sm);
}

/// 항목 앵커를 사이드바 범위(그 패스의 첫 것)와 위젯 자리(바 이름·목록 위치) 둘로 적는다.
fn record_anchor(
    ui: &egui::Ui,
    props: &SidebarFullProps<'_>,
    anchor: crate::SidebarAnchor,
    place: WidgetPlace,
    rect: egui::Rect,
) {
    anchor.record(ui, props.scope, rect);
    anchor.record_in_bar(ui, props.scope, place.bar, place.index, rect);
}

fn anchor_of(action: ItemAction) -> Option<crate::SidebarAnchor> {
    match action {
        ItemAction::Tools => Some(crate::SidebarAnchor::Tools),
        ItemAction::Plugins => Some(crate::SidebarAnchor::Plugins),
        ItemAction::Accounts => Some(crate::SidebarAnchor::Accounts),
        ItemAction::Settings => Some(crate::SidebarAnchor::Settings),
        ItemAction::Collapse => Some(crate::SidebarAnchor::Collapse),
        ItemAction::None => None,
    }
}

/// 세로 도구 모음 행 `row` 안의 아이콘 항목 자리. 아이콘 항목은 행 끝에, 앱이 모르는 항목은 행 시작에 선다(둘 다
/// `space-xs` 들임, 정본 `ToolbarItem iconOnly`).
pub(crate) fn icon_item_rect(th: &Theme, row: egui::Rect, unknown: bool) -> egui::Rect {
    let size = ControlSize::Sm.height(th);
    let x = if unknown {
        row.left() + th.spacing_xs.value()
    } else {
        row.right() - th.spacing_xs.value() - size
    };
    egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::vec2(size, size))
}

/// 아이콘만 있는 항목: 행 끝(앱이 모르는 항목은 행 시작)에서 `space-xs` 들인 sm IconButton(정본 키트 `ToolbarItem
/// iconOnly` 세로).
fn draw_icon_item(
    ui: &mut egui::Ui,
    frame: ItemsFrame<'_>,
    index: usize,
    item: &ToolbarItemSpec<'_>,
    open: bool,
    sink: &mut DrawSink,
) -> egui::Response {
    let th = frame.theme;
    let size = ControlSize::Sm.height(th);
    let (row, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), size), egui::Sense::hover());
    let rect = icon_item_rect(th, row, item.unknown);
    let response = ui.interact(
        rect,
        ui.scope_id().with(("toolbar-icon-item", index)),
        egui::Sense::CLICK,
    );
    let look = item.look.unwrap_or(if open {
        ItemLook::Open
    } else if response.is_pointer_button_down_on() {
        ItemLook::Press
    } else if response.hovered() {
        ItemLook::Hover
    } else {
        ItemLook::Rest
    });
    let color = tasty_ui_widgets::paint_icon_button_state(
        ui.painter(),
        th,
        rect,
        tasty_ui_widgets::IconButtonState::ghost(
            look != ItemLook::Rest,
            matches!(look, ItemLook::Press | ItemLook::Open),
        ),
    );
    let glyph = ControlSize::Sm.icon_glyph(th);
    let icon = egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph));
    item.icon.image(glyph, color).paint_at(ui, icon);
    // 미리보기는 그림이라 툴팁을 띄우지 않는다. 모르는 항목만은 미리보기에서도 hover에 id를 보인다(누름·포커스·앵커는
    // 미리보기 영역이 받지 않는다).
    // 이 항목의 메뉴가 열려 있으면 툴팁이 메뉴와 겹치므로 띄우지 않는다.
    if !open && (frame.scope != crate::SidebarScope::PREVIEW || item.unknown) {
        sink.tooltips.extend(tasty_ui_widgets::hover_tooltip_toward(
            ui,
            th,
            &response,
            item.label,
            frame.work_area.tooltip_placement(),
        ));
    }
    response
}
