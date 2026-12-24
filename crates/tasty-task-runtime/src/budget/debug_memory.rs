//! debug 빌드에서 메모리 측정값을 환경변수로 고정한다. 예산을 정한 호스트를 띄우는 시험이 그 장비의 실제 가용
//! 메모리에 따라 메모리 압박 보류에 걸리지 않게 한다. 이 모듈은 release 빌드에 없다.

use std::sync::OnceLock;

use tasty_agent::budget::PressureReading;

/// 고정할 값. `<가용 MiB>/<전체 MiB>`로 적는다. 읽을 수 없는 값이면 경고를 남기고 실제로 잰다.
pub const ENV: &str = "TASTY_DEBUG_MEMORY_MIB";

/// 고정한 측정값. 변수가 없으면 없다. 처음 잴 때 한 번 읽는다.
pub(super) fn fixed() -> Option<PressureReading> {
    static FIXED: OnceLock<Option<PressureReading>> = OnceLock::new();
    *FIXED.get_or_init(|| {
        let raw = std::env::var(ENV).ok()?;
        let reading = parse(&raw);
        if reading.is_some() {
            tracing::warn!("{ENV}={raw} replaces the measured memory (debug build)");
        } else {
            tracing::warn!("{ENV}={raw:?} is not <available>/<total> in MiB, ignored");
        }
        reading
    })
}

fn parse(raw: &str) -> Option<PressureReading> {
    let (available, total) = raw.split_once('/')?;
    let available_mib = available.trim().parse().ok()?;
    let total_mib = total.trim().parse().ok().filter(|total| *total > 0)?;
    Some(PressureReading::Measured {
        available_mib,
        total_mib,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_numbers_with_a_total_fix_the_reading() {
        assert_eq!(
            parse("1024/16384"),
            Some(PressureReading::Measured {
                available_mib: 1024,
                total_mib: 16384
            })
        );
        for raw in ["", "1024", "1024/", "/16384", "1024/0", "1Gi/16Gi"] {
            assert_eq!(parse(raw), None, "{raw:?}");
        }
    }
}
