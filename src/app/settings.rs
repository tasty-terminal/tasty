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
#[cfg(feature = "gui")]
pub(crate) mod settings_files;
pub(crate) mod settings_import;
pub(crate) mod task_report;
