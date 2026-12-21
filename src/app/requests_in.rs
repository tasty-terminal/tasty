//! IPC 회차와 요청의 대상 찾기.

pub(crate) mod halted_requests;
#[cfg(feature = "gui")]
pub(crate) mod ipc;
pub(crate) mod ipc_round;
pub(crate) mod request_gate;
#[cfg(feature = "gui")]
pub(crate) mod request_owner;
#[cfg(feature = "gui")]
pub(crate) mod requests;
pub(crate) mod terminal_input;
#[cfg(feature = "gui")]
pub(super) mod view_requests;
