use std::time::Instant;

/// 실패한 재연결의 다음 시도 시각과 누적 횟수. 첫 시도는 슬롯 없이 즉시 수행한다.
pub struct ReconnectSlot<B> {
    pub backoff: B,
    pub next_attempt: Instant,
    pub attempts: u32,
    /// 이 재연결 구간이 시작된 시각. 재연결 시간 상한은 여기서부터 센다.
    pub started: Instant,
    /// 슬롯을 지우면 첫 시도로 취급하므로 중단 상태를 별도로 보존한다.
    pub given_up: bool,
}

impl<B: Default> ReconnectSlot<B> {
    pub fn at(now: Instant) -> Self {
        Self {
            backoff: B::default(),
            next_attempt: now,
            attempts: 0,
            started: now,
            given_up: false,
        }
    }
    pub fn new() -> Self {
        Self::at(Instant::now())
    }
}
impl<B: Default> Default for ReconnectSlot<B> {
    fn default() -> Self {
        Self::new()
    }
}

pub fn reconnect_due<B>(slot: Option<&ReconnectSlot<B>>, now: Instant) -> bool {
    match slot {
        Some(slot) if slot.given_up => false,
        Some(slot) => now >= slot.next_attempt,
        None => true,
    }
}

/// 다음 재연결을 예약할 시각. 슬롯이 없는 첫 시도는 현재 프레임에서 처리한다.
pub fn reconnect_wakeup_at<B>(slot: Option<&ReconnectSlot<B>>) -> Option<Instant> {
    match slot {
        Some(slot) if slot.given_up => None,
        Some(slot) => Some(slot.next_attempt),
        None => None,
    }
}

/// 재연결 구간이 시작된 뒤 재연결 시간이 지났는지.
pub fn reconnect_window_elapsed<B>(
    slot: &ReconnectSlot<B>,
    now: Instant,
    window: std::time::Duration,
) -> bool {
    now.saturating_duration_since(slot.started) >= window
}

/// A dial already in flight suppresses retries but cannot postpone the end
/// of the reconnect window.
pub fn next_deadline<B>(
    slot: Option<&ReconnectSlot<B>>,
    window: std::time::Duration,
    active: bool,
) -> Option<Instant> {
    let deadline = slot?.started + window;
    Some(
        reconnect_wakeup_at(slot)
            .filter(|_| !active)
            .map_or(deadline, |at| at.min(deadline)),
    )
}
