//! Appearance › Toolbars. 그리기는 공용 크레이트(`tasty_sidebar::bars_editor`)가 하고, 이 모듈은 초안 ↔ 그림 값 변환과
//! 조작 적용만 맡는다. Bars와 같은 초안을 읽으므로 Bars에서 더한 도구 모음이 바로 보인다.

use tasty_settings::BarsSettings;
use tasty_sidebar::bars_editor::{
    ToolbarsAction, ToolbarsFrame, ToolbarsPaneProps, ToolbarsPaneState, ToolbarsView,
    draw_toolbars_pane,
};

use crate::i18n::t;
use crate::settings::Settings;

/// 섹션 조작 하나를 초안에 적용한다.
fn apply_toolbars_action(bars: &mut BarsSettings, action: ToolbarsAction) {
    match action {
        ToolbarsAction::Swap { n, row, with } => bars.swap_toolbar_items(n, row, with),
        ToolbarsAction::Remove { n, row } => bars.remove_toolbar_item(n, row),
        ToolbarsAction::Add { n, id } => {
            // 메뉴가 이미 있는 항목을 비활성으로 두므로 거절은 일어나지 않는다. 일어나도 초안은 그대로다.
            if !bars.add_toolbar_item(n, id) {
                tracing::debug!("toolbar {n} already has {id}");
            }
        }
    }
}

/// Appearance › Toolbars를 그린다.
pub fn draw_toolbars_tab(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    state: &mut ToolbarsPaneState,
) {
    let th = crate::theme::theme();
    tasty_ui_widgets::vspace(ui, th.spacing_sm);
    let view = ToolbarsView::from_settings(&settings.bars);
    let copy = |key: &str| t(key).to_string();
    let props = ToolbarsPaneProps {
        view: &view,
        copy: &copy,
        lang: crate::i18n::current_language(),
        frame: ToolbarsFrame::default(),
    };
    for action in draw_toolbars_pane(ui, &th, &props, state) {
        apply_toolbars_action(&mut settings.bars, action);
    }
}
