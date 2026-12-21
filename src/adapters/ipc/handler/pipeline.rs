//! 요청이 핸들러에 닿기 전후의 공통 단계: 진입 검사, 게이트, 멱등성, 지연 응답.

pub(super) mod checked;
pub(crate) mod deferred;
pub(crate) mod gate;
#[cfg(test)]
pub(crate) mod gate_faults;
pub(crate) mod idempotency;
pub(crate) mod params;
pub(super) mod run_result;
