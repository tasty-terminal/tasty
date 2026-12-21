//! 원격 attach의 App 쪽 연결·입력·재연결.

pub(crate) mod attach_activation;
#[cfg(feature = "gui")]
pub(crate) mod attach_client;
pub(crate) mod attach_heartbeat;
#[cfg(feature = "gui")]
pub(super) mod attach_input;
#[cfg(feature = "gui")]
pub(crate) mod attach_poll;
#[cfg(feature = "gui")]
pub(crate) mod auto_attach;
#[cfg(feature = "gui")]
pub(crate) mod image_upload;
