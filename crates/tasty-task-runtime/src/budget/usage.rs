//! 떠 있는 세션이 실제로 쓰는 양을 잰다. 설정 창이 종류별 사용량 값 옆에 보이는 참고 값이고, 장부에는
//! 쓰지 않는다.
//!
//! 세션 하나의 사용량은 그 세션 프로세스와 자손 전부의 합이다. 메모리는 지금의 상주 크기, CPU 는
//! 프로세스들이 지금까지 쓴 CPU 시간을 세션 프로세스가 떠 있던 시간으로 나눈 값이다(잠깐의 순간 값이
//! 아니라 세션이 뜬 뒤의 평균이다). 이미 끝난 자손이 쓴 시간은 들어가지 않는다.

use std::collections::{BTreeMap, HashMap};

/// 한 종류의 떠 있는 세션들에서 잰 평균. 잴 수 없던 축은 없다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionUsage {
    pub cpu_millis: Option<u32>,
    pub memory_mib: Option<u32>,
}

/// 프로세스 하나에서 읽은 값.
#[derive(Debug, Clone, Copy, Default)]
struct Proc {
    parent: Option<u32>,
    memory_bytes: u64,
    cpu_ms: u64,
    run_secs: u64,
}

/// `(세션 종류, 세션 프로세스 pid)` 목록을 종류별 평균으로 잰다. 프로세스를 읽지 못한 세션은 평균에
/// 넣지 않는다. 잰 세션이 하나도 없는 종류는 결과에 없다.
pub fn session_averages(sessions: &[(String, u32)]) -> BTreeMap<String, SessionUsage> {
    if sessions.is_empty() {
        return BTreeMap::new();
    }
    averages(sessions, &read_processes())
}

fn read_processes() -> HashMap<u32, Proc> {
    let mut system = sysinfo::System::new();
    system.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing()
            .with_memory()
            .with_cpu(),
    );
    system
        .processes()
        .iter()
        .map(|(pid, p)| {
            let proc = Proc {
                parent: p.parent().map(sysinfo::Pid::as_u32),
                memory_bytes: p.memory(),
                cpu_ms: p.accumulated_cpu_time(),
                run_secs: p.run_time(),
            };
            (pid.as_u32(), proc)
        })
        .collect()
}

/// 한 축에서 잰 세션들의 합과 개수.
#[derive(Default)]
struct Sum {
    total: u64,
    count: u64,
}

impl Sum {
    fn add(&mut self, value: u64) {
        self.total = self.total.saturating_add(value);
        self.count += 1;
    }

    fn mean(&self) -> Option<u32> {
        (self.count > 0).then(|| u32::try_from(self.total.div_ceil(self.count)).unwrap_or(u32::MAX))
    }
}

fn averages(
    sessions: &[(String, u32)],
    table: &HashMap<u32, Proc>,
) -> BTreeMap<String, SessionUsage> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, proc) in table {
        if let Some(parent) = proc.parent {
            children.entry(parent).or_default().push(*pid);
        }
    }
    let mut sums: BTreeMap<&str, (Sum, Sum)> = BTreeMap::new();
    for (kind, root) in sessions {
        let Some((memory_mib, cpu_millis)) = tree(table, &children, *root) else {
            continue;
        };
        let (memory, cpu) = sums.entry(kind).or_default();
        memory.add(memory_mib);
        if let Some(cpu_millis) = cpu_millis {
            cpu.add(cpu_millis);
        }
    }
    sums.into_iter()
        .map(|(kind, (memory, cpu))| {
            let usage = SessionUsage {
                cpu_millis: cpu.mean(),
                memory_mib: memory.mean(),
            };
            (kind.to_string(), usage)
        })
        .collect()
}

/// 세션 프로세스 트리의 (메모리 MiB, CPU millicore). 세션 프로세스가 표에 없으면 없다. 뜬 지 1초가
/// 안 된 세션은 CPU 를 재지 않는다.
fn tree(
    table: &HashMap<u32, Proc>,
    children: &HashMap<u32, Vec<u32>>,
    root: u32,
) -> Option<(u64, Option<u64>)> {
    const MIB: u64 = 1024 * 1024;
    let run_secs = table.get(&root)?.run_secs;
    let (mut memory, mut cpu_ms) = (0u64, 0u64);
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        // pid 가 다시 쓰여 부모 고리가 생겨도 한 번만 센다.
        if !seen.insert(pid) {
            continue;
        }
        let Some(proc) = table.get(&pid) else {
            continue;
        };
        memory = memory.saturating_add(proc.memory_bytes);
        cpu_ms = cpu_ms.saturating_add(proc.cpu_ms);
        stack.extend(children.get(&pid).into_iter().flatten());
    }
    // CPU ms / 초 = millicore.
    let cpu = (run_secs > 0).then(|| cpu_ms.div_ceil(run_secs));
    Some((memory.div_ceil(MIB), cpu))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn proc(parent: Option<u32>, memory_mib: u64, cpu_ms: u64, run_secs: u64) -> Proc {
        Proc {
            parent,
            memory_bytes: memory_mib * MIB,
            cpu_ms,
            run_secs,
        }
    }

    fn kinds(list: &[(&str, u32)]) -> Vec<(String, u32)> {
        list.iter().map(|(k, p)| (k.to_string(), *p)).collect()
    }

    #[test]
    fn a_session_counts_its_whole_process_tree() {
        let table = HashMap::from([
            (10, proc(Some(1), 100, 20_000, 100)),
            (11, proc(Some(10), 50, 30_000, 90)),
            (12, proc(Some(11), 25, 0, 5)),
            // 다른 프로세스의 자식은 세지 않는다.
            (20, proc(Some(1), 900, 900_000, 100)),
        ]);
        let got = averages(&kinds(&[("claude", 10)]), &table);
        assert_eq!(
            got.get("claude"),
            Some(&SessionUsage {
                // (20000 + 30000) ms / 100 s
                cpu_millis: Some(500),
                memory_mib: Some(175),
            })
        );
    }

    #[test]
    fn a_kind_is_the_mean_of_its_measured_sessions() {
        let table = HashMap::from([
            (10, proc(None, 100, 10_000, 100)),
            (20, proc(None, 300, 30_000, 100)),
            (30, proc(None, 40, 0, 10)),
        ]);
        // pid 99 는 읽지 못한 세션이라 평균에서 빠진다.
        let got = averages(
            &kinds(&[
                ("claude", 10),
                ("claude", 20),
                ("claude", 99),
                ("codex", 30),
            ]),
            &table,
        );
        assert_eq!(
            got.get("claude"),
            Some(&SessionUsage {
                cpu_millis: Some(200),
                memory_mib: Some(200),
            })
        );
        assert_eq!(
            got.get("codex"),
            Some(&SessionUsage {
                cpu_millis: Some(0),
                memory_mib: Some(40),
            })
        );
    }

    #[test]
    fn a_kind_with_no_readable_session_is_absent() {
        let got = averages(&kinds(&[("codex", 99)]), &HashMap::new());
        assert!(got.is_empty());
    }

    #[test]
    fn a_session_younger_than_a_second_has_memory_but_no_cpu() {
        let table = HashMap::from([(10, proc(None, 64, 400, 0))]);
        let got = averages(&kinds(&[("claude", 10)]), &table);
        assert_eq!(
            got.get("claude"),
            Some(&SessionUsage {
                cpu_millis: None,
                memory_mib: Some(64),
            })
        );
    }

    #[test]
    fn a_parent_cycle_is_counted_once() {
        let table = HashMap::from([
            (10, proc(Some(11), 10, 1_000, 10)),
            (11, proc(Some(10), 20, 1_000, 10)),
        ]);
        let got = averages(&kinds(&[("claude", 10)]), &table);
        assert_eq!(got["claude"].memory_mib, Some(30));
    }

    #[test]
    fn this_process_is_measured_on_this_machine() {
        let got = session_averages(&kinds(&[("self", std::process::id())]));
        let usage = got.get("self").expect("own process is readable");
        assert!(usage.memory_mib.is_some_and(|mib| mib > 0));
    }
}
