//! 플러그인 매니저와 App을 잇는 기능.

#[cfg(feature = "gui")]
pub(super) mod plugin_copied_texts;
#[cfg(feature = "gui")]
pub(crate) mod plugin_display;
#[cfg(feature = "gui")]
pub(super) mod plugin_edit_holds;
pub(crate) mod plugin_events;
pub(crate) mod plugin_failure_notice;
pub(crate) mod plugin_file_lifecycle;
#[cfg(feature = "gui")]
pub(crate) mod plugin_glue;
pub(crate) mod plugin_lifecycle;
#[cfg(feature = "gui")]
pub(super) mod plugin_popup_edit;
pub(crate) mod plugin_settings_conform;
pub(crate) mod plugin_settings_notice;
#[cfg(feature = "gui")]
pub(super) mod plugin_surface_dirty;
#[cfg(feature = "gui")]
pub(crate) mod plugin_windows;
