//! 우클릭 메뉴와 메뉴 항목의 동작.

pub(super) mod category_menu;
#[cfg(debug_assertions)]
pub(crate) mod debug_menu;
pub(super) mod display_menu;
pub(super) mod explorer_create;
pub(super) mod explorer_history;
pub(super) mod explorer_os_items;
pub(super) mod explorer_show_in_folder;
pub(super) mod link_actions;
pub(super) mod link_menu;
#[cfg(target_os = "linux")]
pub(crate) mod menu_reopen;
pub(super) mod menu_target;
pub(super) mod move_menu;
pub(crate) mod plugin_menu;
pub(super) mod preset_actions;
pub(crate) mod queued_menu;
pub(super) mod saved_row_menu;
pub(super) mod window_number_menu;
