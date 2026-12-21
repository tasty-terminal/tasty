//! 알림과 토스트로 옮기는 기록.

#[cfg(feature = "gui")]
pub(crate) mod auxiliary_toasts;
pub(crate) mod queue_notice_writer;
#[cfg(feature = "gui")]
pub(super) mod recovery_notices;
pub(crate) mod storage_notice;
#[cfg(feature = "gui")]
pub(super) mod system_notices;
