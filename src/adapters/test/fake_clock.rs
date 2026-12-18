//! 시험용 시계를 생성 시각에 고정한다.

use std::time::{Instant, SystemTime};

use crate::ports::clock::Clock;

pub struct FakeClock {
    base_instant: Instant,
    base_system: SystemTime,
}

impl FakeClock {
    pub fn new() -> Self {
        Self {
            base_instant: tasty_utils::time::monotonic_now(),
            base_system: tasty_utils::time::now_system(),
        }
    }
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for FakeClock {
    fn now_instant(&self) -> Instant {
        self.base_instant
    }

    fn now_system(&self) -> SystemTime {
        self.base_system
    }
}
