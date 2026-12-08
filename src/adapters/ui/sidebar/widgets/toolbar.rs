//! 도구 모음 위젯: 구분선 아래에 도구·플러그인·설정 버튼을 놓는다.

use super::super::view::{
    SidebarFullAction, SidebarFullProps, draw_ghost_block_button, paint_alert_badge,
};
use crate::adapters::ui::icons;
use tasty_ui_widgets::tokens::STRUCT_GAP_2;
use tasty_ui_widgets::vspace;

pub(in crate::adapters::ui::sidebar) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
) {
    let th = props.theme;
    ui.separator();
    vspace(ui, STRUCT_GAP_2);

    let tools_resp = draw_ghost_block_button(ui, th, Some(icons::TOOLS), props.tools_label);
    *resize_priority_hovered |= tools_resp.hovered();
    if tools_resp.clicked() {
        actions.push(SidebarFullAction::ToolsClicked(tools_resp.rect));
    }
    vspace(ui, STRUCT_GAP_2);

    let plug_resp = draw_ghost_block_button(ui, th, Some(icons::PLUG), props.plugins_label);
    *resize_priority_hovered |= plug_resp.hovered();
    if plug_resp.clicked() {
        actions.push(SidebarFullAction::Plugins);
    }
    if props.plugin_alert > 0 {
        paint_alert_badge(ui, th, plug_resp.rect, props.plugin_alert, true);
    }
    vspace(ui, STRUCT_GAP_2);

    let settings_resp =
        draw_ghost_block_button(ui, th, Some(icons::SETTINGS), props.settings_label);
    *resize_priority_hovered |= settings_resp.hovered();
    if settings_resp.clicked() {
        actions.push(SidebarFullAction::Settings);
    }
    vspace(ui, th.spacing_sm);
}
