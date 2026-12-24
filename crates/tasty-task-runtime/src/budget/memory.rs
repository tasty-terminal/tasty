//! 이 장비의 가용 메모리를 재는 측정기. Linux 는 `/proc/meminfo` 의 `MemAvailable`·`MemTotal`,
//! 다른 OS 는 `sysinfo` 의 가용·전체 메모리를 읽는다. 읽지 못하면 잴 수 없음으로 둔다.

use tasty_agent::budget::PressureReading;

use super::MemoryProbe;

/// 실제 장비를 재는 측정기. App 이 시작할 때 넣는다.
pub struct SystemMemory;

impl MemoryProbe for SystemMemory {
    fn read(&self) -> PressureReading {
        #[cfg(debug_assertions)]
        if let Some(fixed) = super::debug_memory::fixed() {
            return fixed;
        }
        read_system()
    }
}

#[cfg(target_os = "linux")]
fn read_system() -> PressureReading {
    std::fs::read_to_string("/proc/meminfo")
        .map(|text| parse_meminfo(&text))
        .unwrap_or(PressureReading::Unmeasured)
}

#[cfg(not(target_os = "linux"))]
fn read_system() -> PressureReading {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    from_sysinfo(system.available_memory(), system.total_memory())
}

/// `sysinfo` 의 바이트 값을 MiB 로 읽는다. 가용 값을 주지 않는 OS 는 0 을 돌려주므로 가용 0 은 잴 수
/// 없음으로 둔다. 0 을 그대로 쓰면 늘 보류가 된다.
// 이유: Linux 는 /proc/meminfo 를 kB 로 읽어 sysinfo 바이트 환산을 쓰지 않는다.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn from_sysinfo(available_bytes: u64, total_bytes: u64) -> PressureReading {
    const MIB: u64 = 1024 * 1024;
    if available_bytes / MIB == 0 {
        return PressureReading::Unmeasured;
    }
    reading(available_bytes / MIB, total_bytes / MIB)
}

/// 전체가 0 이면 잴 수 없음이다. 가용 0 은 잰 값이다.
fn reading(available_mib: u64, total_mib: u64) -> PressureReading {
    if total_mib == 0 {
        return PressureReading::Unmeasured;
    }
    PressureReading::Measured {
        available_mib,
        total_mib,
    }
}

/// `/proc/meminfo` 본문에서 `MemAvailable`·`MemTotal`(kB)을 MiB 로 읽는다. `MemAvailable` 이 있으면
/// 0(1 MiB 미만)도 잰 값이다. 필드가 없을 때만 잴 수 없음이다.
// 이유: Linux 밖에서는 시험만 이 해석기를 부른다.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_meminfo(text: &str) -> PressureReading {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            let kib = rest.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()?;
            Some(kib / 1024)
        })
    };
    match (field("MemAvailable"), field("MemTotal")) {
        (Some(available), Some(total)) => reading(available, total),
        _ => PressureReading::Unmeasured,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_gives_available_and_total_in_mib() {
        let text = "MemTotal:       16384000 kB\nMemFree:         1000000 kB\nMemAvailable:    4096000 kB\n";
        assert_eq!(
            parse_meminfo(text),
            PressureReading::Measured {
                available_mib: 4000,
                total_mib: 16000
            }
        );
    }

    #[test]
    fn meminfo_without_mem_available_is_unmeasured() {
        let text = "MemTotal:       16384000 kB\nMemFree:         1000000 kB\n";
        assert_eq!(parse_meminfo(text), PressureReading::Unmeasured);
        assert_eq!(parse_meminfo(""), PressureReading::Unmeasured);
    }

    #[test]
    fn a_mem_available_of_zero_is_a_measured_zero() {
        for available in ["0", "500"] {
            let text = format!("MemTotal:       16384000 kB\nMemAvailable:    {available} kB\n");
            assert_eq!(
                parse_meminfo(&text),
                PressureReading::Measured {
                    available_mib: 0,
                    total_mib: 16000
                },
                "{available} kB"
            );
        }
        let no_total = "MemTotal:       0 kB\nMemAvailable:    0 kB\n";
        assert_eq!(parse_meminfo(no_total), PressureReading::Unmeasured);
    }

    #[test]
    fn a_sysinfo_zero_is_unmeasured() {
        assert_eq!(from_sysinfo(0, 16 << 30), PressureReading::Unmeasured);
        assert_eq!(from_sysinfo(1 << 30, 0), PressureReading::Unmeasured);
        assert_eq!(
            from_sysinfo(1 << 30, 16 << 30),
            PressureReading::Measured {
                available_mib: 1024,
                total_mib: 16384
            }
        );
    }

    #[test]
    fn a_positive_request_is_held_when_nothing_is_available() {
        use tasty_agent::budget::{self, Amount, Budget, GateDecision, Ledger, WaitReason};
        let pressure = parse_meminfo("MemTotal:       16384000 kB\nMemAvailable:    0 kB\n");
        let ctx = budget::Context {
            budget: Budget {
                cpu_millis: None,
                memory_mib: Some(8192),
            },
            now_ms: 1,
            pressure,
            probe: &budget::SystemProbe,
        };
        let mut ledger = Ledger::default();
        let one_gib = Amount {
            cpu_millis: 0,
            memory_mib: 1024,
        };
        assert_eq!(
            budget::runner_request(&mut ledger, 1, "t", one_gib, &ctx),
            GateDecision::Waiting(vec![WaitReason::MemoryPressure])
        );
    }
}
