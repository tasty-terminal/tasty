//! 설정 변경의 적용.

pub(crate) mod anomaly_settings;
pub(crate) mod budget_settings;
#[cfg(feature = "gui")]
pub(crate) mod font_rejection;
#[cfg(feature = "gui")]
pub(crate) mod hub_installs;
pub(crate) mod session_budget;
#[cfg(feature = "gui")]
mod settings_apply;
pub(crate) mod settings_change;
#[cfg(feature = "gui")]
pub(crate) mod settings_edit;
pub(crate) mod settings_export;
pub(crate) mod settings_import;
#[cfg(feature = "gui")]
pub(crate) mod settings_share;
#[cfg(feature = "gui")]
pub(crate) mod settings_slot_save;
pub(crate) mod task_report;
