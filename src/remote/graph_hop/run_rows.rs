//! 실행 하나를 목록의 행 하나로 센다. mirror 에 보낼 행은 holder 가 세며, holder 는 화면이 없는 빌드일 수 있다.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use tasty_agent::task::placed::placed_task_run;
use tasty_agent::task::timing::{Activity, Timing};
use tasty_task_runtime::run_card::{PlacedOn, TaskRunCard};
use tasty_workflow::{JobState, RunState, SkipReason, SlotState};
use tasty_workflow_runtime::view::{EdgeFrom, EdgeKind, SlotView, SlotWork, WorkflowRun};

use super::host_workflows::HostWorkflows;

pub(crate) type Cards = BTreeMap<String, TaskRunCard>;

/// 이 자리의 task 실행. 아직 요청하지 않았거나 기록이 지워졌으면 없다.
pub(crate) fn card_of<'a>(slot: &SlotView, cards: &'a Cards) -> Option<&'a TaskRunCard> {
    cards.get(slot.task_run.as_deref()?)
}

/// 자리가 어디까지 왔는가. 자리의 상태로 정하고, 요청한 자리만 task 실행이 시작했는지로 가른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotStage {
    Waiting,
    Ready,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
    Unknown,
}

pub(crate) fn slot_stage(slot: &SlotView, cards: &Cards) -> SlotStage {
    match slot.state {
        SlotState::Pending => SlotStage::Waiting,
        // 실행 조건이 됐고 task 실행이 아직 시작하지 않았다.
        SlotState::Requesting => SlotStage::Ready,
        SlotState::Requested => match (&slot.work, card_of(slot, cards)) {
            (SlotWork::Task(_), Some(card)) if card.state == tasty_agent::TaskState::Ready => {
                SlotStage::Ready
            }
            _ => SlotStage::Running,
        },
        SlotState::Unknown => SlotStage::Unknown,
        SlotState::Succeeded => SlotStage::Succeeded,
        SlotState::Failed => SlotStage::Failed,
        SlotState::Cancelled => SlotStage::Cancelled,
        SlotState::Skipped => SlotStage::Skipped,
    }
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// 자리의 상태별 개수.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SlotCounts {
    #[serde(skip_serializing_if = "is_zero")]
    pub waiting: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub ready: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub running: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub succeeded: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub failed: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub cancelled: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub unknown: usize,
    /// `skipped` 중 경로가 선택되지 않은 자리. 실패가 아니다.
    #[serde(skip_serializing_if = "is_zero")]
    pub not_selected: usize,
    /// `failed` 중 대신할 자리가 성공한 자리. 대표 상태에서 실패로 세지 않는다.
    #[serde(skip_serializing_if = "is_zero")]
    pub recovered: usize,
    /// `waiting` 중 저절로는 열리지 않는 자리. 대표 상태는 이 수를 진행 가능한 대기에서 뺀다.
    #[serde(skip_serializing_if = "is_zero")]
    pub blocked: usize,
    /// 뒤에 이어지는 자리가 없는 자리 가운데 성공했거나 대신할 자리가 성공한 수. 대신하는 자리 자신은
    /// 끝으로 세지 않는다.
    #[serde(skip_serializing_if = "is_zero")]
    pub succeeded_ends: usize,
    /// 취소로 끝난 job 의 수. 엔진이 기록한 job 상태이며 자리의 상태에서 계산하지 않는다.
    #[serde(skip_serializing_if = "is_zero")]
    pub cancelled_jobs: usize,
}

impl SlotCounts {
    fn add(&mut self, slot: &SlotView, stage: SlotStage) {
        let count = match stage {
            SlotStage::Waiting => &mut self.waiting,
            SlotStage::Ready => &mut self.ready,
            SlotStage::Running => &mut self.running,
            SlotStage::Succeeded => &mut self.succeeded,
            SlotStage::Failed => &mut self.failed,
            SlotStage::Cancelled => &mut self.cancelled,
            SlotStage::Skipped => &mut self.skipped,
            SlotStage::Unknown => &mut self.unknown,
        };
        *count += 1;
        self.not_selected += usize::from(is_not_selected(slot));
        self.recovered += usize::from(slot.recovered);
        self.blocked += usize::from(slot.blocked);
    }

    /// 자리의 수. 자리마다 상태 하나로 센다.
    #[cfg(feature = "gui")]
    pub(crate) fn total(&self) -> usize {
        [
            self.waiting,
            self.ready,
            self.running,
            self.succeeded,
            self.failed,
            self.cancelled,
            self.skipped,
            self.unknown,
        ]
        .into_iter()
        .sum()
    }
}

/// 실행의 job 개수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct JobCounts {
    pub done: usize,
    pub total: usize,
    pub not_started: usize,
    /// 실행의 상태 값. job 수에서 계산하지 않는다.
    pub open: bool,
}

/// 실행 하나의 행. 대표 상태는 싣지 않는다. 받는 쪽이 `slots` 로 정한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RunRow {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_surface: Option<u32>,
    pub slots: SlotCounts,
    pub jobs: JobCounts,
    /// 사람이 봐야 하는 자리: 입력 대기, 결과를 모르는 자리, 대신하지 못한 실패, 막힌 대기.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attention: usize,
    /// 사람의 입력을 기다리는 자리.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub awaiting: usize,
    /// 하위 실행까지 합친 시간. 끝나지 않은 실행은 센 때까지다.
    pub timing: Timing,
    /// 머신에 맡긴 첫 자리의 머신.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_on: Option<PlacedOn>,
}

impl RunRow {
    pub(crate) fn of(run: &WorkflowRun, host: &HostWorkflows, now_ms: u64) -> Self {
        let cards = &host.task_runs;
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
        Self {
            run_id: run.run_id.clone(),
            name: run.name.clone(),
            updated_at: updated_at(run, cards),
            created_by_surface: run.created_by_surface,
            slots: slot_counts(run, cards),
            jobs: JobCounts {
                done: run.jobs.iter().filter(|j| j.state.is_terminal()).count(),
                total: run.jobs.len(),
                not_started: jobs(JobState::NotStarted),
                open: run.state == RunState::Open,
            },
            attention: awaiting + stuck,
            awaiting,
            timing: run_timing(run, host, now_ms),
            placed_on: slots().find_map(|slot| card_of(slot, cards)?.placed_on.clone()),
        }
    }

    /// 실행의 이름. 정의에 이름이 없으면 실행 id 다.
    #[cfg(feature = "gui")]
    pub(crate) fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.run_id)
    }

    /// 다 싣지 못할 때 남기는 차례. 큰 것부터 남긴다: 열린 실행, 그다음 최근에 바뀐 실행.
    pub(super) fn keep_order(&self) -> (bool, u64, &str) {
        (self.jobs.open, self.updated_at, &self.run_id)
    }
}

/// 호스트의 실행마다 한 행. 실행을 읽은 차례(만든 차례)다. 이 호스트가 자기에게 맡겨 생긴 단독 실행은 맡긴 실행의
/// 행에 이미 보이므로 뺀다. 입력 대기 이외에 사람이 볼 것이 있으면 남긴다.
pub(crate) fn rows_of(host: &HostWorkflows, now_ms: u64) -> Vec<RunRow> {
    let asked: HashSet<&str> = host
        .runs
        .iter()
        .flat_map(|run| &run.jobs)
        .flat_map(|job| &job.slots)
        .filter_map(|slot| slot.task_run.as_deref())
        .collect();
    let shown_by_its_asker = |run: &WorkflowRun| {
        let placed_by = run.request_key.as_deref().and_then(placed_task_run);
        run.parent.is_none() && placed_by.is_some_and(|task_run| asked.contains(task_run))
    };
    host.runs
        .iter()
        .map(|run| (run, RunRow::of(run, host, now_ms)))
        .filter(|(run, row)| row.attention > row.awaiting || !shown_by_its_asker(run))
        .map(|(_, row)| row)
        .collect()
}

/// 볼 실행을 정하지 않았을 때 고르는 행: 도는 자리가 있는 것, 그다음 최근에 바뀐 것.
pub(crate) fn pick_target(rows: &[RunRow]) -> Option<&RunRow> {
    rows.iter()
        .max_by_key(|row| (row.slots.running > 0, row.updated_at))
}

fn is_not_selected(slot: &SlotView) -> bool {
    matches!(slot.skip, Some(SkipReason::BranchNotSelected))
}

/// 실행의 이름. 정의에 이름이 없으면 실행 id 다.
#[cfg(feature = "gui")]
pub(crate) fn run_name(run: &WorkflowRun) -> &str {
    run.name.as_deref().unwrap_or(&run.run_id)
}

/// 실행에서 마지막으로 무엇이 바뀐 시각.
fn updated_at(run: &WorkflowRun, cards: &Cards) -> u64 {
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

fn slot_counts(run: &WorkflowRun, cards: &Cards) -> SlotCounts {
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
        counts.add(slot, slot_stage(slot, cards));
        let end = !stand_ins.contains(slot.id.as_str()) && !continued.contains(slot.id.as_str());
        counts.succeeded_ends +=
            usize::from(end && (slot.state == SlotState::Succeeded || slot.recovered));
    }
    counts
}

/// 사람의 입력을 기다리는 task 실행인가.
fn awaits_input(slot: &SlotView, cards: &Cards) -> bool {
    slot.state == SlotState::Requested
        && card_of(slot, cards).is_some_and(|card| match card.together.get(&slot.id) {
            Some(one) => one.input_wait.is_some() || one.awaiting_input_since.is_some(),
            None => card.activity.phase == "awaiting_input",
        })
}

/// 실행을 만든 때부터 끝난 때(아직이면 `now_ms`)까지의 시간. 하위 workflow 의 실행까지 합치고, 병렬로 겹친
/// 구간은 한 번만 센다.
fn run_timing(run: &WorkflowRun, host: &HostWorkflows, now_ms: u64) -> Timing {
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

#[cfg(all(test, feature = "gui"))]
#[path = "tests/run_rows_tests.rs"]
mod tests;
