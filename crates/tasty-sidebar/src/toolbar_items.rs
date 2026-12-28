//! 도구 모음의 항목 id를 그리기 항목으로(정본 `settings_bars.jsx` `APP_ITEMS`·`itemView`). 본체 바와 설정 창
//! Toolbars 미리보기가 같은 함수를 쓴다.

use super::bar::{ItemAction, ToolbarItemSpec};
use super::view::WorkAreaSide;

/// 앱 항목의 이름(사전 번역). 본체는 앱 문구, 갤러리는 고른 언어의 문구를 준다.
#[derive(Debug, Clone, Copy)]
pub struct ItemLabels<'a> {
    pub tools: &'a str,
    pub plugins: &'a str,
    pub accounts: &'a str,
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
        "accounts" => (
            ItemAction::Accounts,
            tasty_icons::USER,
            labels.accounts,
            false,
            0,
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
        unknown: false,
    })
}

/// 앱이 모르는 항목 id(정본 `itemView`의 unknown): `unknownItem` 글리프만 있는 아이콘 항목이고, 툴팁은 적힌 그대로의
/// id다. 누르면 아무것도 하지 않는다.
pub fn unknown_item_spec(id: &str) -> ToolbarItemSpec<'_> {
    ToolbarItemSpec {
        action: ItemAction::None,
        icon: tasty_icons::UNKNOWN_ITEM,
        label: id,
        dropdown: false,
        count: 0,
        icon_only: true,
        look: None,
        unknown: true,
    }
}

/// 도구 모음의 항목 id 목록을 저장 목록 순서 그대로 그리기 항목으로. 앱 항목은 Tools(드롭다운)·Plugins(배지)·
/// Accounts·Settings·Collapse(아이콘만, 놓인 변의 접기 글리프)이고, 앱이 모르는 id는 [`unknown_item_spec`]이다.
pub fn toolbar_item_specs<'a>(
    ids: &'a [String],
    work_area: WorkAreaSide,
    plugin_alert: usize,
    labels: &ItemLabels<'a>,
) -> Vec<ToolbarItemSpec<'a>> {
    ids.iter()
        .map(|id| {
            app_item_spec(id, work_area, plugin_alert, labels)
                .unwrap_or_else(|| unknown_item_spec(id))
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/toolbar_items_tests.rs"]
mod tests;
