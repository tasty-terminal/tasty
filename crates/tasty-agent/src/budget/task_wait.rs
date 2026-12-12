//! runner task 의 예산 대기를 화면이 읽는 모양으로 줄인다.
//!
//! 장부 조회([`super::view`])는 대기 항목마다 사유 여럿을 싣는다. workflow 화면은 task 하나에 사유 하나와,
//! 몫이 잡혀 있는 상대 요청을 보인다.

use super::{EntryOrigin, EntryState, LedgerView, WaitReason};

/// task 하나가 예산 게이트에서 기다리는 이유. 화면 문구 키(`workflow.budget.why.<key>`)와 1:1 이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskWaitWhy {
    InsufficientCpu,
    InsufficientMemory,
    InsufficientBoth,
    ProtectedFor,
    NoCandidate,
    MemoryPressure,
    BlockedByDirect,
}

impl TaskWaitWhy {
    pub fn key(self) -> &'static str {
        match self {
            TaskWaitWhy::InsufficientCpu => "insufficient_cpu",
            TaskWaitWhy::InsufficientMemory => "insufficient_memory",
            TaskWaitWhy::InsufficientBoth => "insufficient_both",
            TaskWaitWhy::ProtectedFor => "protected_for",
            TaskWaitWhy::NoCandidate => "no_candidate",
            TaskWaitWhy::MemoryPressure => "memory_pressure",
            TaskWaitWhy::BlockedByDirect => "blocked_by_direct",
        }
    }
}

/// 몫이 잡혀 있는 상대 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldFor {
    /// 같은 workspace 의 runner task. 값은 task id.
    Task(String),
    /// 그 밖의 요청(다른 workspace 의 task, 외부 예약). 값은 장부 항목 id.
    Request(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskWait {
    pub task_id: String,
    pub why: TaskWaitWhy,
    pub held_for: Option<HeldFor>,
}

/// 사유 여럿을 하나로 줄인다. 먼저 붙은 사유가 이기고, CPU 와 메모리가 함께 모자라면 한 사유로 합친다.
fn reduce(reasons: &[WaitReason]) -> Option<(TaskWaitWhy, Option<&str>)> {
    let cpu = reasons.contains(&WaitReason::InsufficientCpu);
    let memory = reasons.contains(&WaitReason::InsufficientMemory);
    Some(match reasons.first()? {
        WaitReason::NoCandidate => (TaskWaitWhy::NoCandidate, None),
        WaitReason::MemoryPressure => (TaskWaitWhy::MemoryPressure, None),
        WaitReason::BlockedByDirect => (TaskWaitWhy::BlockedByDirect, None),
        WaitReason::ProtectedFor { request } => (TaskWaitWhy::ProtectedFor, Some(request.as_str())),
        WaitReason::InsufficientCpu | WaitReason::InsufficientMemory if cpu && memory => {
            (TaskWaitWhy::InsufficientBoth, None)
        }
        WaitReason::InsufficientCpu => (TaskWaitWhy::InsufficientCpu, None),
        WaitReason::InsufficientMemory => (TaskWaitWhy::InsufficientMemory, None),
    })
}

/// 이 workspace 의 runner task 가운데 예산 게이트가 사유를 붙여 미룬 것들.
///
/// 사유 없이 기다리는 항목(자기 dispatch 시도를 기다리는 중)과 승인된 항목은 싣지 않는다.
pub fn task_waits(view: &LedgerView, workspace_id: u32) -> Vec<TaskWait> {
    let held_for = |request: &str| {
        let task = view.entries.iter().find_map(|e| match &e.entry.origin {
            EntryOrigin::Runner {
                workspace_id: w,
                task_id,
                ..
            } if e.entry.id == request && *w == workspace_id => Some(task_id.clone()),
            _ => None,
        });
        task.map_or_else(|| HeldFor::Request(request.to_string()), HeldFor::Task)
    };
    view.entries
        .iter()
        .filter(|e| e.entry.state == EntryState::Waiting)
        .filter_map(|e| {
            let EntryOrigin::Runner {
                workspace_id: w,
                task_id,
                ..
            } = &e.entry.origin
            else {
                return None;
            };
            if *w != workspace_id {
                return None;
            }
            let (why, request) = reduce(&e.reasons)?;
            Some(TaskWait {
                task_id: task_id.clone(),
                why,
                held_for: request.map(held_for),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::{Amount, Budget, Entry, EntryView};

    fn runner(id: &str, workspace_id: u32, task: &str, reasons: Vec<WaitReason>) -> EntryView {
        EntryView {
            entry: Entry {
                id: id.into(),
                amount: Amount {
                    cpu_millis: 1000,
                    memory_mib: 1024,
                },
                state: EntryState::Waiting,
                first_waiting_at: 1,
                granted_at: None,
                origin: EntryOrigin::Runner {
                    workspace_id,
                    task_id: task.into(),
                    front_gate_failures: 0,
                    runner_stopped: false,
                    session_share: Amount::default(),
                },
            },
            cpu: "1".into(),
            memory: "1Gi".into(),
            reasons,
            protected: false,
        }
    }

    fn view(entries: Vec<EntryView>) -> LedgerView {
        LedgerView {
            budget: Budget::default(),
            used: Amount::default(),
            direct: Amount::default(),
            pressure: None,
            entries,
        }
    }

    #[test]
    fn both_axes_short_reads_as_one_reason() {
        let v = view(vec![
            runner(
                "r1",
                1,
                "a",
                vec![WaitReason::InsufficientCpu, WaitReason::InsufficientMemory],
            ),
            runner("r2", 1, "b", vec![WaitReason::InsufficientMemory]),
            runner("r3", 1, "c", vec![]),
            runner("r4", 2, "d", vec![WaitReason::NoCandidate]),
        ]);
        let waits = task_waits(&v, 1);
        assert_eq!(
            waits
                .iter()
                .map(|w| (w.task_id.as_str(), w.why))
                .collect::<Vec<_>>(),
            vec![
                ("a", TaskWaitWhy::InsufficientBoth),
                ("b", TaskWaitWhy::InsufficientMemory)
            ],
            "a wait without a reason and another workspace's task are left out"
        );
    }

    #[test]
    fn a_held_share_names_the_task_here_or_the_request_elsewhere() {
        let held = |request: &str| {
            vec![WaitReason::ProtectedFor {
                request: request.into(),
            }]
        };
        let v = view(vec![
            runner("r1", 1, "old", vec![WaitReason::InsufficientCpu]),
            runner("r2", 1, "here", held("r1")),
            runner("r3", 1, "elsewhere", held("r9")),
            runner("r9", 2, "other", vec![WaitReason::InsufficientCpu]),
            runner("r5", 1, "gone", held("x7")),
        ]);
        let waits = task_waits(&v, 1);
        let of = |task: &str| {
            waits
                .iter()
                .find(|w| w.task_id == task)
                .and_then(|w| w.held_for.clone())
        };
        assert_eq!(of("here"), Some(HeldFor::Task("old".into())));
        assert_eq!(of("elsewhere"), Some(HeldFor::Request("r9".into())));
        assert_eq!(of("gone"), Some(HeldFor::Request("x7".into())));
        assert_eq!(of("old"), None);
    }

    #[test]
    fn the_first_reason_wins_over_a_shortage() {
        let v = view(vec![runner(
            "r1",
            1,
            "a",
            vec![WaitReason::MemoryPressure, WaitReason::InsufficientCpu],
        )]);
        assert_eq!(task_waits(&v, 1)[0].why, TaskWaitWhy::MemoryPressure);
    }
}
