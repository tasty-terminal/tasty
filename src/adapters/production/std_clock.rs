//! SystemClock — `std::time` 기반 production Clock.

use std::time::{Instant, SystemTime};

use crate::ports::clock::Clock;

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_instant(&self) -> Instant {
        tasty_utils::time::monotonic_now()
    }

    fn now_system(&self) -> SystemTime {
        tasty_utils::time::now_system()
    }
}
