// reason: Test fixtures intentionally discard setup/cleanup results; production builds retain the must-use lint.
#![cfg_attr(test, allow(clippy::let_underscore_must_use))]
//! Task execution and completion ownership. TaskStore remains the sole durable task source.
//! Stopping a runner or dropping an engine scope neither cancels tasks nor kills running children.
pub mod agent_task;
pub mod agent_turns;
pub mod budget;
pub mod completion;
pub mod event_feed;
pub mod hook_wait;
pub mod pool;
#[cfg(all(test, unix))]
mod process_gone_tests_support;
pub mod question_watch;
pub mod reason;
mod report;
pub mod run_card;
mod run_watch;
pub(crate) mod runner_host;
pub(crate) mod runner_thread;
pub mod script_exec;
mod service;
mod store_call;
pub mod task;
pub mod task_runs;
mod task_tx;
pub mod task_waker;
#[cfg(test)]
#[path = "tests/terminal_cleanup_tests.rs"]
mod terminal_cleanup_tests;
mod terminal_recovery;
#[cfg(test)]
#[path = "tests/terminal_recovery_tests.rs"]
mod terminal_recovery_tests;
#[cfg(test)]
#[path = "tests/runs.rs"]
pub(crate) mod test_runs;
pub mod workflow_workspace;
pub use question_watch::{Place, QuestionPlace};
pub use run_watch::RunWatcher;
pub use runner_host::network::PlacedKey;
/// 다른 크레이트의 시험 바이너리가 자기를 `run` 의 감독으로 다시 띄울 때 쓴다.
#[cfg(any(test, feature = "test-support"))]
pub use runner_host::supervised::test_child;
pub use runner_thread::{RunnerRegistry, RunnerStatus, RunnerStopObservation, RunnerStopReceipt};
pub use service::{TaskAwaiter, TaskScope, TaskService};
pub use store_call::FromBlocked;
pub use task_tx::{HandoffCaller, TaskEffects, TaskTx};
pub use terminal_recovery::TerminalRecovery;
