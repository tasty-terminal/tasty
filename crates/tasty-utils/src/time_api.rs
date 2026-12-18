//! 벽시계와 단조 시계를 구분한다. epoch 이전의 값은 오류로 돌려준다.
use std::time::{Duration, Instant, SystemTime, SystemTimeError, UNIX_EPOCH};

// reason: 운영체제 벽시계 진입점
#[allow(clippy::disallowed_methods, reason = "운영체제 벽시계 진입점")]
/// 운영체제의 벽시계를 읽는다.
pub fn now_system() -> SystemTime {
    SystemTime::now()
}

/// 경과 시간 측정에 쓰는 단조 시계를 읽는다.
pub fn monotonic_now() -> Instant {
    Instant::now()
}

// reason: 벽시계 역행 오류를 호출자에게 전달
#[allow(
    clippy::disallowed_methods,
    reason = "벽시계 역행 오류를 호출자에게 전달"
)]
/// 두 벽시계 시각의 차이를 구한다. 시각이 역행하면 오류를 반환한다.
pub fn duration_since(at: SystemTime, earlier: SystemTime) -> Result<Duration, SystemTimeError> {
    at.duration_since(earlier)
}

/// 주어진 시각부터 현재까지의 차이를 구한다.
pub fn elapsed(at: SystemTime) -> Result<Duration, SystemTimeError> {
    duration_since(now_system(), at)
}

/// Unix epoch 이전이면 오류를 반환한다.
pub fn since_epoch(at: SystemTime) -> Result<Duration, SystemTimeError> {
    duration_since(at, UNIX_EPOCH)
}

/// Unix epoch 이후의 밀리초를 구한다.
pub fn unix_millis(at: SystemTime) -> Result<u128, SystemTimeError> {
    since_epoch(at).map(|d| d.as_millis())
}

/// Unix epoch 이후의 초를 구한다.
pub fn unix_seconds(at: SystemTime) -> Result<u64, SystemTimeError> {
    since_epoch(at).map(|d| d.as_secs())
}

// reason: 동기식 대기 진입점
#[allow(clippy::disallowed_methods, reason = "동기식 대기 진입점")]
/// 현재 스레드를 지정한 시간 동안 정지한다.
pub fn sleep(duration: Duration) {
    std::thread::sleep(duration)
}
