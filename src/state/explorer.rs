//! Explorer의 클립보드·이력·메뉴 판정.

#[cfg(feature = "gui")]
pub(crate) mod explorer_clipboard_slot;
#[cfg(feature = "gui")]
pub(crate) mod explorer_history;
#[cfg(feature = "gui")]
pub(crate) mod explorer_menu;
#[cfg(feature = "gui")]
pub(super) mod explorer_ops;
#[cfg(feature = "gui")]
pub(crate) mod explorer_os_clipboard;
#[cfg(feature = "gui")]
pub(super) mod explorer_path;
