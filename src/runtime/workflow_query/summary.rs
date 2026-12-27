//! 실행 하나를 화면이 보이는 상태와 개수로 센다. workflow 목록, 그래프, child graph 가 함께 쓴다.

use std::collections::{BTreeMap, BTreeSet};

use tasty_agent::task::timing::{Activity, Timing};
use tasty_task_runtime::run_card::TaskRunCard;
use tasty_ui_widgets::WorkflowStatus;
use tasty_workflow::{JobState, RunState, SkipReason, SlotState};
use tasty_workflow_runtime::view::{EdgeFrom, EdgeKind, SlotView, SlotWork, WorkflowRun};

use super::HostWorkflows;

pub(crate) type Cards = BTreeMap<String, TaskRunCard>;

/// 이 자리의 task 실행. 아직 요청하지 않았거나 기록이 지워졌으면 없다.
pub(crate) fn card_of<'a>(slot: &SlotView, cards: &'a Cards) -> Option<&'a TaskRunCard> {
    cards.get(slot.task_run.as_deref()?)
}

/// 노드가 보이는 상태. 자리의 상태로 정하고, 요청한 자리만 task 실행이 시작했는지로 가른다.
pub(crate) fn slot_status(slot: &SlotView, cards: &Cards) -> WorkflowStatus {
    match slot.state {
        SlotState::Pending => WorkflowStatus::Waiting,
        // 실행 조건이 됐고 task 실행이 아직 시작하지 않았다.
        SlotState::Requesting => WorkflowStatus::Ready,
        SlotState::Requested => match (&slot.work, card_of(slot, cards)) {
            (SlotWork::Task(_), Some(card)) if card.state == tasty_agent::TaskState::Ready => {
                WorkflowStatus::Ready
            }
            _ => WorkflowStatus::Running,
        },
        SlotState::Unknown => WorkflowStatus::Unknown,
        SlotState::Succeeded => WorkflowStatus::Succeeded,
        SlotState::Failed => WorkflowStatus::Failed,
        SlotState::Cancelled => WorkflowStatus::Cancelled,
        SlotState::Skipped => WorkflowStatus::Skipped,
    }
}

/// 자리의 상태별 개수.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SlotCounts {
    pub waiting: usize,
    pub ready: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub skipped: usize,
    pub unknown: usize,
    /// `skipped` 중 경로가 선택되지 않은 자리. 실패가 아니다.
    pub not_selected: usize,
    /// `failed` 중 대신할 자리가 성공한 자리. 대표 상태에서 실패로 세지 않는다.
    pub recovered: usize,
    /// `waiting` 중 저절로는 열리지 않는 자리. 대표 상태는 이 수를 진행 가능한 대기에서 뺀다.
    pub blocked: usize,
    /// 뒤에 이어지는 자리가 없는 자리 가운데 성공했거나 대신할 자리가 성공한 수. 대신하는 자리 자신은
    /// 끝으로 세지 않는다.
    pub succeeded_ends: usize,
    /// 취소로 끝난 job 의 수. 엔진이 기록한 job 상태이며 자리의 상태에서 계산하지 않는다.
    pub cancelled_jobs: usize,
}

impl SlotCounts {
    fn add(&mut self, slot: &SlotView, status: WorkflowStatus) {
        let count = match status {
            WorkflowStatus::Waiting => &mut self.waiting,
            WorkflowStatus::Ready => &mut self.ready,
            WorkflowStatus::Running => &mut self.running,
            WorkflowStatus::Succeeded => &mut self.succeeded,
            WorkflowStatus::Failed | WorkflowStatus::PartiallyFailed => &mut self.failed,
            WorkflowStatus::Cancelled => &mut self.cancelled,
            WorkflowStatus::Skipped => &mut self.skipped,
            WorkflowStatus::Unknown => &mut self.unknown,
        };
        *count += 1;
        self.not_selected += usize::from(is_not_selected(slot));
        self.recovered += usize::from(slot.recovered);
        self.blocked += usize::from(slot.blocked);
    }

    /// 실행의 대표 상태. 판정 순서는 화면의 상태 표시와 직결되므로 고정이다.
    ///
    /// 저절로 진행할 수 있는 자리가 있으면 실패가 섞여 있어도 진행 상태다: 실행 중 → 준비 → 막히지 않은
    /// 대기. 더 진행할 수 없으면 취소로 끝난 job 이 있을 때 취소다. 그다음 대신하지 못한 실패가 있으면 부분
    /// 실패(끝까지 성공한 갈래가 있음) 또는 실패다. 취소도 실패도 없이 막힌 대기나 결과를 모르는 자리가
    /// 남으면 대기다(끝난 것으로 보이면 개입이 필요한 자리가 가려진다). 나머지는 모두 끝났으며, 성공과
    /// 선택되지 않은 경로뿐이면 성공이고 아니면 건너뜀이다.
    pub(crate) fn rollup(&self) -> WorkflowStatus {
        if self.running > 0 {
            WorkflowStatus::Running
        } else if self.ready > 0 {
            WorkflowStatus::Ready
        } else if self.waiting > self.blocked {
            WorkflowStatus::Waiting
        } else if self.cancelled_jobs > 0 {
            WorkflowStatus::Cancelled
        } else if self.failed > self.recovered {
            if self.succeeded_ends > 0 {
                WorkflowStatus::PartiallyFailed
            } else {
                WorkflowStatus::Failed
            }
        } else if self.blocked > 0 || self.unknown > 0 {
            WorkflowStatus::Waiting
        } else if self.cancelled == 0 && self.skipped <= self.not_selected {
            WorkflowStatus::Succeeded
        } else {
            WorkflowStatus::Skipped
        }
    }
}

/// 실행의 job 개수.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JobCounts {
    pub done: usize,
    pub total: usize,
    pub not_started: usize,
    /// 실행의 상태 값. job 수에서 계산하지 않는다.
    pub open: bool,
}

/// 실행 하나의 요약.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunSummary {
    pub rollup: WorkflowStatus,
    pub jobs: JobCounts,
    /// 사람이 봐야 하는 자리: 입력 대기, 결과를 모르는 자리, 대신하지 못한 실패, 막힌 대기.
    pub attention: usize,
    /// 사람의 입력을 기다리는 자리.
    pub awaiting: usize,
    pub updated_at: u64,
}

fn is_not_selected(slot: &SlotView) -> bool {
    matches!(slot.skip, Some(SkipReason::BranchNotSelected))
}

/// 실행의 이름. 정의에 이름이 없으면 실행 id 다.
pub(crate) fn run_name(run: &WorkflowRun) -> &str {
    run.name.as_deref().unwrap_or(&run.run_id)
}

/// 실행에서 마지막으로 무엇이 바뀐 시각.
pub(crate) fn updated_at(run: &WorkflowRun, cards: &Cards) -> u64 {
    let slots = run.jobs.iter().flat_map(|job| &job.slots);
    let from_slots = slots.flat_map(|slot| {
        let card = card_of(slot, cards);
        [
            slot.finished_at,
            card.and_then(|c| c.started_at),
            card.and_then(|c| c.finished_at),
        ]
    });
    let from_jobs = run
        .jobs
        .iter()
        .flat_map(|job| [job.opened_at, job.finished_at]);
    from_slots
        .chain(from_jobs)
        .flatten()
        .chain(run.finished_at)
        .fold(run.created_at, u64::max)
}

pub(crate) fn slot_counts(run: &WorkflowRun, cards: &Cards) -> SlotCounts {
    let slots = || run.jobs.iter().flat_map(|job| &job.slots);
    let not_selected: BTreeSet<&str> = slots()
        .filter(|slot| is_not_selected(slot))
        .map(|slot| slot.id.as_str())
        .collect();
    let mut stand_ins = BTreeSet::new();
    let mut continued = BTreeSet::new();
    for edge in &run.edges {
        match (&edge.from, edge.kind) {
            (_, EdgeKind::Fallback) => {
                stand_ins.insert(edge.to.as_str());
            }
            // 선택되지 않은 자리로 가는 선은 이어지는 것으로 보지 않는다.
            (EdgeFrom::Slot(from), _) if !not_selected.contains(edge.to.as_str()) => {
                continued.insert(from.as_str());
            }
            _ => {}
        }
    }
    let mut counts = SlotCounts {
        cancelled_jobs: run
            .jobs
            .iter()
            .filter(|job| job.state == JobState::Cancelled)
            .count(),
        ..SlotCounts::default()
    };
    for slot in slots() {
        counts.add(slot, slot_status(slot, cards));
        let end = !stand_ins.contains(slot.id.as_str()) && !continued.contains(slot.id.as_str());
        counts.succeeded_ends +=
            usize::from(end && (slot.state == SlotState::Succeeded || slot.recovered));
    }
    counts
}

/// 사람의 입력을 기다리는 task 실행인가.
fn awaits_input(slot: &SlotView, cards: &Cards) -> bool {
    slot.state == SlotState::Requested
        && card_of(slot, cards).is_some_and(|card| card.activity.phase == "awaiting_input")
}

pub(crate) fn summarize(run: &WorkflowRun, cards: &Cards) -> RunSummary {
    let slots = || run.jobs.iter().flat_map(|job| &job.slots);
    let awaiting = slots().filter(|slot| awaits_input(slot, cards)).count();
    let stuck = slots()
        .filter(|slot| match slot.state {
            SlotState::Unknown => true,
            SlotState::Failed => !slot.recovered,
            SlotState::Pending => slot.blocked,
            _ => false,
        })
        .count();
    let jobs = |state: JobState| run.jobs.iter().filter(|job| job.state == state).count();
    RunSummary {
        rollup: slot_counts(run, cards).rollup(),
        jobs: JobCounts {
            done: run.jobs.iter().filter(|j| j.state.is_terminal()).count(),
            total: run.jobs.len(),
            not_started: jobs(JobState::NotStarted),
            open: run.state == RunState::Open,
        },
        attention: awaiting + stuck,
        awaiting,
        updated_at: updated_at(run, cards),
    }
}

/// 실행을 만든 때부터 끝난 때(아직이면 `now_ms`)까지의 시간. 하위 workflow 의 실행까지 합치고, 병렬로 겹친
/// 구간은 한 번만 센다.
pub(crate) fn run_timing(run: &WorkflowRun, host: &HostWorkflows, now_ms: u64) -> Timing {
    let mut group = vec![run];
    let mut at = 0;
    while at < group.len() {
        for child in &group[at].children {
            let child = host.runs.iter().find(|r| r.run_id == child.run_id);
            group.extend(child.filter(|c| group.iter().all(|seen| seen.run_id != c.run_id)));
        }
        at += 1;
    }
    let activities = group
        .iter()
        .flat_map(|run| &run.jobs)
        .flat_map(|job| &job.slots)
        .filter_map(|slot| card_of(slot, &host.task_runs))
        .map(|card| &card.activity);
    Activity::combined(
        activities,
        run.created_at,
        run.finished_at.unwrap_or(now_ms),
    )
}

#[cfg(test)]
#[path = "tests/summary_tests.rs"]
mod tests;
