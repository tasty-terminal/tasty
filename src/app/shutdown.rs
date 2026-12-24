//! 종료 절차와 종료 중 대기.

#[cfg(feature = "gui")]
pub(super) mod preboot_quit;
pub(crate) mod process_exit;
#[cfg(feature = "gui")]
pub(crate) mod shutdown_cascade;
#[cfg(feature = "gui")]
pub(crate) mod shutdown_machine;
#[cfg(feature = "gui")]
pub(super) mod shutdown_observers;
#[cfg(feature = "gui")]
pub(crate) mod shutdown_trace;
pub(crate) mod writer_drain;

#[cfg(test)]
#[path = "shutdown/tests/stop_order_tests.rs"]
pub(crate) mod stop_order_tests;
