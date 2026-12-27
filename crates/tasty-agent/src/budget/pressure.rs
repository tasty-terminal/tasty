//! 실제 메모리 압박 보류의 문턱. 예산이 설정된 장비에서만, 대기열 요청의 새 승인에만 건다.
//!
//! 진입선 E = max(4 GiB, 전체의 10%) 아래로 가용 메모리가 내려가면 보류하고, 해제선
//! R = min(1.5 × E, E + (전체 − E) / 2) 이상으로 회복하면 푼다. 전체가 E 이하인 장비는 늘
//! 진입선을 밑돌아 영구 보류가 되므로 압박 보류를 하지 않는다. 커널이 압박 수준을 주는 OS 는 문턱 대신
//! 그 수준으로 판정한다.

use serde::{Deserialize, Serialize};

const FLOOR_MIB: u64 = 4 * 1024;

/// 새 승인을 보류하기 시작하는 커널 압박 수준(warning).
const KERNEL_WARNING: u32 = 2;

/// 이 장비의 메모리를 잰 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressureReading {
    Measured {
        available_mib: u64,
        total_mib: u64,
    },
    /// 커널이 직접 판정한 압박 수준. macOS `kern.memorystatus_vm_pressure_level` 의 1 normal,
    /// 2 warning, 4 critical 이다. 측정기는 1 이상만 싣는다.
    KernelLevel(u32),
    /// 이 OS·환경에서 잴 수 없다.
    Unmeasured,
}

/// 조회에 싣는 압박 판정 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PressureStatus {
    /// 판정했고 보류하지 않는다.
    Normal,
    /// 가용 메모리가 진입선 아래로 내려갔거나 커널 압박 수준이 warning 이상이라 새 승인을 보류하는 중이다.
    Hold,
    /// 잴 수 없어 판정하지 않는다.
    PressureUnmeasured,
    /// 전체 메모리가 진입선 이하라 판정하지 않는다.
    PressureDisabledSmallMemory,
}

/// (진입선, 해제선) MiB. 전체가 진입선 이하면 `None`(판정하지 않음).
pub fn thresholds(total_mib: u64) -> Option<(u64, u64)> {
    let enter = FLOOR_MIB.max(total_mib / 10);
    if total_mib <= enter {
        return None;
    }
    let release = (enter * 3 / 2).min(enter + (total_mib - enter) / 2);
    Some((enter, release))
}

/// 지난 보류 여부와 새로 잰 값으로 다음 보류 여부와 상태를 정한다.
pub fn next(reading: PressureReading, was_hold: bool) -> (bool, PressureStatus) {
    let hold = match reading {
        PressureReading::Measured {
            available_mib,
            total_mib,
        } => {
            let Some((enter, release)) = thresholds(total_mib) else {
                return (false, PressureStatus::PressureDisabledSmallMemory);
            };
            available_mib < if was_hold { release } else { enter }
        }
        PressureReading::KernelLevel(level) => level >= KERNEL_WARNING,
        PressureReading::Unmeasured => return (false, PressureStatus::PressureUnmeasured),
    };
    let status = if hold {
        PressureStatus::Hold
    } else {
        PressureStatus::Normal
    };
    (hold, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024;

    fn at(available_gib_tenths: u64, total_gib: u64) -> PressureReading {
        PressureReading::Measured {
            available_mib: available_gib_tenths * GIB / 10,
            total_mib: total_gib * GIB,
        }
    }

    #[test]
    fn the_hold_starts_below_the_entry_line_and_ends_at_the_release_line() {
        // 전체 64 GiB: E = max(4, 6.4) = 6.4 GiB, R = min(9.6, 6.4 + 28.8) = 9.6 GiB.
        assert_eq!(thresholds(64 * GIB), Some((6553, 9829)));
        assert_eq!(next(at(70, 64), false), (false, PressureStatus::Normal));
        assert_eq!(next(at(60, 64), false), (true, PressureStatus::Hold));
        assert_eq!(next(at(90, 64), true), (true, PressureStatus::Hold));
        assert_eq!(next(at(97, 64), true), (false, PressureStatus::Normal));
    }

    #[test]
    fn a_five_gib_machine_can_leave_the_hold() {
        // 전체 5 GiB: E = 4 GiB, R = min(6, 4 + 0.5) = 4.5 GiB 로 전체보다 작다.
        assert_eq!(thresholds(5 * GIB), Some((4 * GIB, 4 * GIB + GIB / 2)));
        assert_eq!(next(at(39, 5), false), (true, PressureStatus::Hold));
        assert_eq!(next(at(44, 5), true), (true, PressureStatus::Hold));
        assert_eq!(next(at(45, 5), true), (false, PressureStatus::Normal));
    }

    #[test]
    fn a_machine_at_or_under_the_entry_line_is_not_held() {
        assert_eq!(thresholds(4 * GIB), None);
        assert_eq!(
            next(at(1, 4), true),
            (false, PressureStatus::PressureDisabledSmallMemory)
        );
        assert_eq!(
            next(PressureReading::Unmeasured, true),
            (false, PressureStatus::PressureUnmeasured)
        );
    }

    #[test]
    fn a_kernel_level_holds_from_warning_and_releases_at_normal() {
        for was_hold in [false, true] {
            assert_eq!(
                next(PressureReading::KernelLevel(1), was_hold),
                (false, PressureStatus::Normal)
            );
            for level in [2, 3, 4] {
                assert_eq!(
                    next(PressureReading::KernelLevel(level), was_hold),
                    (true, PressureStatus::Hold),
                    "level {level}"
                );
            }
        }
    }
}
