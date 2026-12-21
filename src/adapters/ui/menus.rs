//! 메뉴와 메뉴에서 여는 작은 팝업.

pub(crate) mod category_actions;
pub(crate) mod dialog;
pub(crate) mod fallback_menu;
pub(crate) mod file_open_tool;
pub(crate) mod menu_keys;
#[cfg(all(test, feature = "gui"))]
pub(crate) mod menu_test_support;
pub(crate) mod mouse_capture_menu;
pub(crate) mod new_tab_picker;
pub(crate) mod rename_popup;
pub(crate) mod tools_menu;
pub(crate) mod workspace_action_popup;
