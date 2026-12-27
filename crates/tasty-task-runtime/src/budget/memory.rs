//! 이 장비의 가용 메모리를 재는 측정기. Linux 는 `/proc/meminfo` 의 `MemAvailable`·`MemTotal`,
//! macOS 는 커널의 압박 수준(못 읽으면 `sysinfo`), 그 밖의 OS 는 `sysinfo` 의 가용·전체 메모리를 읽는다.
//! 읽지 못하면 잴 수 없음으로 둔다.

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

#[cfg(target_os = "macos")]
fn read_system() -> PressureReading {
    macos_reading(kernel_pressure_level(), || {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        (system.available_memory(), system.total_memory())
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_system() -> PressureReading {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    from_sysinfo(system.available_memory(), system.total_memory())
}

/// `kern.memorystatus_vm_pressure_level` 의 값. 읽지 못하면 없다.
#[cfg(target_os = "macos")]
fn kernel_pressure_level() -> Option<i32> {
    let name = c"kern.memorystatus_vm_pressure_level".as_ptr();
    let mut level = 0i32;
    let mut len = size_of::<i32>();
    let out = (&raw mut level).cast::<libc::c_void>();
    let out_len = &raw mut len;
    // SAFETY: name 은 NUL 로 끝나는 정적 문자열이고, out 은 out_len 이 가리키는 길이(4 바이트)만큼 쓸 수
    // 있는 지역 변수다. 새 값은 넘기지 않는다.
    let rc = unsafe { libc::sysctlbyname(name, out, out_len, std::ptr::null_mut(), 0) };
    (rc == 0 && len == size_of::<i32>()).then_some(level)
}

/// macOS 의 판정 입력. 커널 압박 수준을 읽었으면 그 값이고, 못 읽었을 때만 `sysinfo` 의 (가용, 전체)
/// 바이트를 쓴다. macOS 의 `sysinfo` 는 압축기 페이지를 빼서 가장 부족할 때 가용 0 을 주므로 0 도 잰 값이다.
#[cfg(any(target_os = "macos", test))]
fn macos_reading(level: Option<i32>, sysinfo: impl FnOnce() -> (u64, u64)) -> PressureReading {
    const MIB: u64 = 1024 * 1024;
    match level.and_then(|level| u32::try_from(level).ok()) {
        Some(level) if level >= 1 => PressureReading::KernelLevel(level),
        _ => {
            let (available_bytes, total_bytes) = sysinfo();
            reading(available_bytes / MIB, total_bytes / MIB)
        }
    }
}

/// 이 장비의 전체 메모리(MiB). 설정 창이 보인다.
pub fn total_memory_mib() -> Option<u64> {
    total_of(SystemMemory.read(), sysinfo_total_mib)
}

/// 압박 수준에는 전체 메모리가 없으므로 그때만 `sysinfo_total` 로 읽는다.
fn total_of(reading: PressureReading, sysinfo_total: impl FnOnce() -> Option<u64>) -> Option<u64> {
    match reading {
        PressureReading::Measured { total_mib, .. } => Some(total_mib),
        PressureReading::KernelLevel(_) => sysinfo_total(),
        PressureReading::Unmeasured => None,
    }
}

fn sysinfo_total_mib() -> Option<u64> {
    const MIB: u64 = 1024 * 1024;
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    Some(system.total_memory() / MIB).filter(|total| *total > 0)
}

/// `sysinfo` 의 바이트 값을 MiB 로 읽는다. Linux·macOS 밖의 OS 가 쓴다. 가용 값을 주지 않는 OS 는 0 을
/// 돌려주므로 가용 0 은 잴 수 없음으로 둔다. 0 을 그대로 쓰면 늘 보류가 된다.
// 이유: Linux 는 /proc/meminfo 를 kB 로 읽어 sysinfo 바이트 환산을 쓰지 않는다. macOS 는 커널 압박 수준을
// 먼저 읽고, 못 읽었을 때의 sysinfo 가용 0 을 잰 값으로 본다.
#[cfg_attr(any(target_os = "linux", target_os = "macos"), allow(dead_code))]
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
    fn a_macos_kernel_level_is_the_reading() {
        for level in [1, 2, 4] {
            assert_eq!(
                macos_reading(Some(level), || unreachable!("the level was read")),
                PressureReading::KernelLevel(level.unsigned_abs())
            );
        }
    }

    #[test]
    fn a_macos_without_the_level_reads_sysinfo_and_zero_is_measured() {
        let measured = |available_mib| PressureReading::Measured {
            available_mib,
            total_mib: 16384,
        };
        for level in [None, Some(0), Some(-1)] {
            let read = |available, total| macos_reading(level, || (available, total));
            assert_eq!(read(0, 16 << 30), measured(0), "{level:?}");
            assert_eq!(read(1 << 30, 16 << 30), measured(1024), "{level:?}");
            assert_eq!(read(0, 0), PressureReading::Unmeasured, "{level:?}");
            assert_eq!(read(1 << 30, 0), PressureReading::Unmeasured, "{level:?}");
        }
    }

    #[test]
    fn the_total_comes_from_the_reading_or_sysinfo() {
        let measured = PressureReading::Measured {
            available_mib: 1,
            total_mib: 16384,
        };
        let unused = || unreachable!("the reading decides");
        assert_eq!(total_of(measured, unused), Some(16384));
        assert_eq!(total_of(PressureReading::Unmeasured, unused), None);
        let level = PressureReading::KernelLevel(2);
        assert_eq!(total_of(level, || Some(8192)), Some(8192));
        assert_eq!(total_of(level, || None), None);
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
