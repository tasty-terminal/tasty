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

// GUI에서 이 도우미를 부르는 시험은 Linux에서만 컴파일한다.
#[cfg(all(test, any(target_os = "linux", not(feature = "gui"))))]
#[path = "shutdown/tests/stop_order_tests.rs"]
pub(crate) mod stop_order_tests;
