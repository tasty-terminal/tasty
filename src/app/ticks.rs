//! 타이머와 주기 작업.

/// GUI와 헤드리스에서 공통으로 이벤트 큐를 비운다.
pub(crate) mod agent_events;
#[cfg(feature = "gui")]
pub(crate) mod busy;
#[cfg(feature = "gui")]
pub(super) mod egui_repaint;
#[cfg(feature = "gui")]
pub(crate) mod global_hooks;
#[cfg(feature = "gui")]
pub(crate) mod idle_hooks;
pub(super) mod memory_changes;
#[cfg(feature = "gui")]
pub(super) mod shell_integration_hint_poll;
#[cfg(feature = "gui")]
pub(crate) mod stream_round;
#[cfg(feature = "gui")]
pub(super) mod surface_poll;
#[cfg(feature = "gui")]
pub(crate) mod sweeps;
/// GUI와 헤드리스에서 공통으로 질문의 알림과 훅을 처리한다.
pub(crate) mod task_questions;
pub(crate) mod timer_report;
pub(crate) mod timers;
