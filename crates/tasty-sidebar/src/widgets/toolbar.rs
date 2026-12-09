//! 도구 모음 위젯: 구분선 아래에 항목 목록의 버튼을 차례로 놓는다.

use super::super::view::{
    DropdownTail, SidebarFullAction, SidebarFullProps, btn_height, draw_ghost_block_item,
    paint_alert_badge,
};
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::tokens::STRUCT_GAP_2;
use tasty_ui_widgets::vspace;

/// 구분선이 차지하는 세로 길이. egui `Separator`의 기본값과 같다.
const SEPARATOR_SPACING: LogicalPx = LogicalPx(6.0);

/// 도구 모음에 넣는 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarItem {
    /// 도구 메뉴를 여는 드롭다운 버튼.
    ToolsMenu,
    /// 플러그인 창을 여는 동작 버튼. 확인이 필요한 플러그인 수를 배지로 보인다.
    Plugins,
    /// 설정 창을 여는 동작 버튼.
    Settings,
}

/// 메인 창 도구 모음의 항목. 위에서 아래 순서다.
pub(crate) const DEFAULT_ITEMS: [ToolbarItem; 3] = [
    ToolbarItem::ToolsMenu,
    ToolbarItem::Plugins,
    ToolbarItem::Settings,
];

/// 도구 모음의 길이: 구분선, 항목마다 위 간격과 버튼 높이, 아래 여백.
pub(crate) fn length(th: &Theme, items: &[ToolbarItem]) -> LogicalPx {
    LogicalPx(
        SEPARATOR_SPACING.value()
            + items.len() as f32 * (STRUCT_GAP_2.value() + btn_height(th))
            + th.spacing_sm.value(),
    )
}

pub(crate) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    items: &[ToolbarItem],
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
) {
    let th = props.theme;
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add(egui::Separator::default().spacing(SEPARATOR_SPACING.value()));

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
            ToolbarItem::Settings => (
                icons::SETTINGS,
                props.settings_label,
                crate::SidebarAnchor::Settings,
            ),
        };
        // Tools는 메뉴를 여는 드롭다운 항목이다. 메뉴가 열린 동안 누름 바탕으로 그린다.
        let dropdown = (*item == ToolbarItem::ToolsMenu).then_some(DropdownTail {
            open: props.tools_open,
        });
        let response = draw_ghost_block_item(ui, th, Some(icon), label, dropdown);
        anchor.record(ui, props.scope, response.rect);
        *resize_priority_hovered |= response.hovered();
        if response.clicked() {
            actions.push(match item {
                // 메뉴는 버튼 자리를 기준으로 열린다.
                ToolbarItem::ToolsMenu => SidebarFullAction::ToolsClicked(response.rect),
                ToolbarItem::Plugins => SidebarFullAction::Plugins,
                ToolbarItem::Settings => SidebarFullAction::Settings,
            });
        }
        if *item == ToolbarItem::Plugins && props.plugin_alert > 0 {
            paint_alert_badge(ui, th, response.rect, props.plugin_alert);
        }
    }
    vspace(ui, th.spacing_sm);
}
