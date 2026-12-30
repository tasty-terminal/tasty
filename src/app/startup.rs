//! 부팅과 창 생성.

#[cfg(feature = "gui")]
pub(crate) mod boot_machine;
#[cfg(feature = "gui")]
pub(super) mod external_activation;
#[cfg(feature = "gui")]
pub(crate) mod first_run;
#[cfg(feature = "gui")]
pub(super) mod offview_window_events;
#[cfg(feature = "gui")]
pub(crate) mod setup_window;
#[cfg(feature = "gui")]
pub(crate) mod window_lifecycle;
