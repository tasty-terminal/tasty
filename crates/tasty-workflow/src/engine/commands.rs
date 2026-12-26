//! 자리 하나에 대한 명령 — 취소와 재시도.

use super::ask::{Todo, gone};
use super::batch::{Batch, Step};
use super::bundle;
use super::{Engine, Report};
use crate::definition::OnFailure;
use crate::error::{Error, Refusal, Result, STAGE_ROUTE};
use crate::graph::{JobGraph, Judge, Readiness};
use crate::plan::{Slot, Work};
use crate::record::{BundleState, JobState, RunState, RunView, SkipReason, SlotRecord, SlotState};

fn refuse<T>(reason: Refusal, detail: String) -> Result<T> {
    Err(Error::Refused { reason, detail })
}

fn refuse_gone<T>(slot_id: &str, task_run: &str) -> Result<T> {
    refuse(
        Refusal::TaskRunGone,
        format!(
            "task {slot_id} cannot be retried: the record of its task run {task_run} is deleted; \
             submit the workflow again"
        ),
    )
}

/// 명령할 자리와 그 기록. 아직 열지 않은 job 의 자리는 거절한다.
pub(super) fn target<'v>(
    view: &'v RunView,
    slot_id: &str,
) -> Result<(&'v Slot, &'v SlotRecord, JobState)> {
    let found = view.locate(slot_id).and_then(|(j, s)| {
        let job = &view.run.jobs[j];
        Some((job, &job.slots[s], view.slots.get(slot_id)?))
    });
    let Some((job, slot, rec)) = found else {
        return Err(Error::SlotNotFound {
            run_id: view.run.run_id.clone(),
            slot_id: slot_id.to_string(),
        });
    };
    let state = view
        .jobs
        .get(&job.id)
        .map_or(JobState::Pending, |r| r.state);
    if state == JobState::Pending {
        return refuse(
            Refusal::JobNotOpen,
            format!(
                "job {} has not opened yet; task {slot_id} waits for the jobs it needs",
                job.id
            ),
        );
    }
    if slot.is_given() {
        return refuse(
            Refusal::SlotState,
            format!("task {slot_id} does not run here; this run only receives its outcome"),
        );
    }
    Ok((slot, rec, state))
}

/// 자리의 취소를 받은 결과.
#[derive(Debug)]
pub enum Cancel {
    Done(Report),
    /// 이 task 실행이 다른 머신에 맡긴 자리다. [`crate::TaskRuns::cancel_slot`] 으로 그 머신에서 취소한 뒤
    /// [`Engine::run_finished`] 로 옮긴다.
    There(String),
}

impl Engine<'_> {
    /// 자리를 취소한다. 도는 task 실행에는 취소를 전하고, 호출 자리면 하위 실행을 모두 닫는다. task 쪽이
    /// 답하지 못하면 오류이고 자리는 그대로다. 다른 머신에 함께 맡긴 자리면 아무것도 바꾸지 않고
    /// [`Cancel::There`] 를 돌려준다.
    pub fn cancel_slot(&mut self, run_id: &str, slot_id: &str) -> Result<Cancel> {
        let view = self.existing(run_id)?;
        let (slot, rec, _) = target(&view, slot_id)?;
        if rec.state.is_terminal() {
            return refuse(
                Refusal::SlotState,
                format!("task {slot_id} has already ended as {}", rec.state.name()),
            );
        }
        let (mut report, mut todo) = (Report::default(), Todo::default());
        let entrusted = view.bundle(slot_id).filter(|(_, bundle)| bundle.is_out());
        if let Some(bundle) = entrusted {
            let there = self.cancel_in_bundle(&view, bundle, slot_id, &mut report, &mut todo)?;
            if let Some(task_run) = there {
                return Ok(Cancel::There(task_run));
            }
        } else if rec.state == SlotState::Pending || matches!(slot.work, Work::Call(_)) {
            self.write(&mut report, &mut todo, |batch| {
                batch.cancelled(run_id, slot_id)?;
                batch.cancel_children(run_id, slot_id)
            })?;
        } else {
            self.stop_slot(&view, slot_id, &mut report, &mut todo)?;
        }
        self.follow(todo, &mut report);
        Ok(Cancel::Done(report))
    }

    /// 자리가 부른 하위 실행 가운데 끝나지 않은 것. 취소한 호출은 하위 실행보다 먼저 끝나므로 그 아래까지
    /// 본다.
    fn open_child(&self, view: &RunView, slot_id: &str) -> Result<Option<String>> {
        let own = view.run.children.iter().filter(|c| c.slot_id == slot_id);
        let mut left: Vec<String> = own.map(|c| c.run_id.clone()).collect();
        while let Some(id) = left.pop() {
            let Some(child) = self.load(&id)? else {
                continue;
            };
            if child.run.state == RunState::Open {
                return Ok(Some(id));
            }
            left.extend(child.run.children.into_iter().map(|c| c.run_id));
        }
        Ok(None)
    }

    /// 성공하지 못하고 끝났거나 결과를 알 수 없는 자리를 다시 돌린다. 이미 끝난 뒤 자리는 되돌리지
    /// 않는다. 같은 머신에 함께 맡긴 자리면 그 자리들이 모두 끝난 뒤에 모두 다시 돌린다.
    ///
    /// 자리를 되돌린 뒤 task 실행의 기록이 지워진 것을 알면 자리를 실패로 끝내고 거절한다.
    ///
    /// 거절해도 그 앞에 바뀐 것이 있을 수 있으므로, 바뀐 것은 오류일 때도 `report` 에 더한다.
    pub fn retry_slot(&mut self, run_id: &str, slot_id: &str, report: &mut Report) -> Result<()> {
        let view = self.existing(run_id)?;
        let (slot, rec, job) = target(&view, slot_id)?;
        let bundle = view.bundle(slot_id);
        check_retry(&view, slot, rec, job)?;
        if let Some(bundle) = bundle.filter(|(_, b)| b.state != BundleState::Waiting) {
            return self.retry_bundle(&view, bundle, slot_id, report);
        }
        bundle::check_unread(&view, slot_id, &[slot_id.to_string()])?;
        if let Some(child) = self.open_child(&view, slot_id)? {
            return refuse(
                Refusal::ChildRunOpen,
                format!(
                    "task {slot_id} cannot be retried yet: workflow run {child} of its last round \
                     has not finished"
                ),
            );
        }
        let again = rec.task_run.clone();
        if let Some(task_run) = &again
            && !self.runners.for_slots(&[slot]).exists(task_run)?
        {
            return refuse_gone(slot_id, task_run);
        }
        let state = if again.is_some() {
            SlotState::Requested
        } else {
            SlotState::Pending
        };
        let calls = matches!(slot.work, Work::Call(_));
        let mut todo = Todo::default();
        // 자리를 먼저 되돌린다. 새 회차를 열기 전에 꺼지면 다시 맞춰 볼 때 앞 회차의 결과로 돌아간다.
        self.write(report, &mut todo, |batch| {
            let rec = batch.slot_mut(run_id, slot_id)?;
            rec.reopen(state);
            if !calls {
                rec.round += 1;
            }
            if state == SlotState::Pending {
                batch.steps.push(Step::Judge(run_id.to_string()));
            }
            Ok(())
        })?;
        if let Some(task_run) = again {
            let tasks = self.runners.for_slots(&[slot]);
            if let Err(error) = tasks.retry(&task_run) {
                // 위에서 확인한 뒤에 정리가 기록을 지웠을 수 있다.
                if !matches!(tasks.exists(&task_run), Ok(false)) {
                    return Err(error.into());
                }
                self.write(report, &mut todo, |batch| {
                    batch.observe(run_id, slot_id, gone(slot_id, &task_run))
                })?;
                self.follow(todo, report);
                return refuse_gone(slot_id, &task_run);
            }
        }
        self.follow(todo, report);
        Ok(())
    }
}

impl Batch<'_> {
    /// 자리를 취소로 끝낸다.
    pub(super) fn cancelled(&mut self, run_id: &str, slot_id: &str) -> Result<()> {
        let now = self.now;
        self.slot_mut(run_id, slot_id)?
            .finish(SlotState::Cancelled, now);
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }
}

pub(super) fn check_retry(
    view: &RunView,
    slot: &Slot,
    rec: &SlotRecord,
    job: JobState,
) -> Result<()> {
    let id = &slot.id;
    if job.is_terminal() {
        return refuse(
            Refusal::JobResultFrozen,
            format!("the job of task {id} has finished and its result is frozen"),
        );
    }
    let retryable = matches!(
        rec.state,
        SlotState::Failed | SlotState::Cancelled | SlotState::Skipped | SlotState::Unknown
    );
    if !retryable || view.run.cancelled {
        return refuse(
            Refusal::SlotState,
            format!("task {id} is {} and cannot be retried", rec.state.name()),
        );
    }
    // 함께 맡긴 자리는 처음부터 다시 돌아 다른 출력을 낼 수 있다. 혼자 돈 자리의 task 실행은 성공했으므로 새 회차를 열 수 없고, 같은 출력으로 다시 골라도 같은 실패다.
    let again = view.bundle(id).is_none();
    if again && rec.error.as_ref().is_some_and(|e| e.stage == STAGE_ROUTE) && rec.task_run.is_some()
    {
        return refuse(
            Refusal::SlotState,
            format!("task {id} succeeded but its output selects no valid route"),
        );
    }
    if let OnFailure::Fallback { task } = &slot.on_failure {
        let fallback = view.slots.get(task).map_or(SlotState::Pending, |r| r.state);
        if has_run(fallback) {
            return refuse(
                Refusal::FallbackRan,
                format!(
                    "task {id} cannot be retried: its fallback {task} is {} and stays the \
                     outcome of this run",
                    fallback.name()
                ),
            );
        }
    }
    if rec.skip == Some(SkipReason::BranchNotSelected) && still_unselected(view, id) {
        return refuse(
            Refusal::NotSelected,
            format!("task {id} cannot be retried: its branch is still not selected"),
        );
    }
    Ok(())
}

/// 대신할 자리가 돌았거나 돌고 있는가.
pub(super) fn has_run(state: SlotState) -> bool {
    matches!(
        state,
        SlotState::Requesting | SlotState::Requested | SlotState::Unknown | SlotState::Succeeded
    )
}

fn still_unselected(view: &RunView, slot_id: &str) -> bool {
    let Some((j, _)) = view.locate(slot_id) else {
        return false;
    };
    let graph = JobGraph::new(view.run.jobs[j].slots.iter());
    let judge = Judge {
        graph: &graph,
        slots: &view.slots,
    };
    judge.readiness(slot_id) == Some(Readiness::Skip(SkipReason::BranchNotSelected))
}
