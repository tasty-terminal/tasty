//! 벽시계, 단조 시계 및 시험용 시계.
#[path = "time_api.rs"]
mod api;
pub use crate::batch_writer::{Clock, ManualClock, SystemClock};
pub use api::*;

/// days-since-epoch → (year, month, day). Howard Hinnant 의 `civil_from_days`
/// 알고리즘(public domain) — 윤년/윤세기를 분기 없이 처리한다.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = i128::from(z) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y } as i64, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn civil_calendar() {
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11016), (2000, 2, 29));
        assert_eq!(civil_from_days(47541), (2100, 3, 1));
    }

    #[test]
    fn epoch_boundaries() {
        let delta = Duration::from_millis(1501);
        assert_eq!(
            unix_millis(UNIX_EPOCH - delta).unwrap_err().duration(),
            delta
        );
        assert_eq!(unix_seconds(UNIX_EPOCH).unwrap(), 0);
        assert_eq!(unix_millis(UNIX_EPOCH + delta).unwrap(), 1501);
        assert_eq!(unix_seconds(UNIX_EPOCH + delta).unwrap(), 1);
    }

    #[test]
    fn manual_sleep_advances_only_virtual_time() {
        let clock = ManualClock::default();
        let start = clock.now();
        clock.sleep(Duration::from_secs(5));
        assert_eq!(clock.now() - start, Duration::from_secs(5));
    }
}
