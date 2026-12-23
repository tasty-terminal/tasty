//! 설정 변경의 적용.

pub(crate) mod anomaly_settings;
pub(crate) mod budget_settings;
#[cfg(feature = "gui")]
pub(crate) mod font_rejection;
#[cfg(feature = "gui")]
pub(crate) mod hub_installs;
pub(crate) mod session_budget;
pub(crate) mod settings_change;
#[cfg(feature = "gui")]
pub(crate) mod settings_edit;
#[cfg(feature = "gui")]
pub(crate) mod settings_files;
pub(crate) mod task_report;
