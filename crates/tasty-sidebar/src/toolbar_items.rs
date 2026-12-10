//! 도구 모음의 항목 id를 그리기 항목으로(정본 `settings_bars.jsx` `APP_ITEMS`·`itemView`). 본체 바와 설정 창
//! Toolbars 미리보기가 같은 함수를 쓴다.

use super::bar::{ItemAction, ToolbarItemSpec};
use super::view::WorkAreaSide;

/// 앱 항목의 이름(사전 번역). 본체는 앱 문구, 갤러리는 고른 언어의 문구를 준다.
#[derive(Debug, Clone, Copy)]
pub struct ItemLabels<'a> {
    pub tools: &'a str,
    pub plugins: &'a str,
    pub settings: &'a str,
    pub collapse: &'a str,
}

/// 앱 항목 하나의 그리기 항목. 앱이 모르는 id는 `None`이다.
pub fn app_item_spec<'a>(
    id: &str,
    work_area: WorkAreaSide,
    plugin_alert: usize,
    labels: &ItemLabels<'a>,
) -> Option<ToolbarItemSpec<'a>> {
    let (action, icon, label, dropdown, count, icon_only) = match id {
        "tools" => (
            ItemAction::Tools,
            tasty_icons::TOOLS,
            labels.tools,
            true,
            0,
            false,
        ),
        "plugins" => (
            ItemAction::Plugins,
            tasty_icons::PLUG,
            labels.plugins,
            false,
            plugin_alert,
            false,
        ),
        "settings" => (
            ItemAction::Settings,
            tasty_icons::SETTINGS,
            labels.settings,
            false,
            0,
            false,
        ),
        // Collapse 글리프는 도구 모음이 선 변을 따른다(정본 `collapseItem(side)`).
        "collapse" => (
            ItemAction::Collapse,
            work_area.collapse_glyph(),
            labels.collapse,
            false,
            0,
            true,
        ),
        _ => return None,
    };
    Some(ToolbarItemSpec {
        action,
        icon,
        label,
        dropdown,
        count,
        icon_only,
        look: None,
    })
}

/// 도구 모음의 항목 id 목록을 그리기 항목으로. 앱 항목은 Tools(드롭다운)·Plugins(배지)·Settings·Collapse(아이콘만,
/// 놓인 변의 접기 글리프)다. 앱이 모르는 id는 저장 목록에만 남고 아직 그리지 않는다.
pub fn toolbar_item_specs<'a>(
    ids: &[String],
    work_area: WorkAreaSide,
    plugin_alert: usize,
    labels: &ItemLabels<'a>,
) -> Vec<ToolbarItemSpec<'a>> {
    ids.iter()
        .filter_map(|id| app_item_spec(id, work_area, plugin_alert, labels))
        .collect()
}
