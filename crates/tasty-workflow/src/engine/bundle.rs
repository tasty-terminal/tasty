//! 한 머신에 함께 맡긴 자리들. 안의 자리는 맡은 쪽이 판정하고, 여기의 자리 기록은 그 보고의 사본이다.
//!
//! 자리와 같은 순서로 다룬다. 요청 키를 먼저 저장하고 그 키로 요청하며, 밖의 자리의 끝난 모양은 저장된 기록에서
//! 계산해 확인받을 때까지 다시 보낸다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::ask::Ask;
use super::batch::{Batch, Step};
use super::commands::{check_retry, has_run, target};
use super::rewind::Rewind;
use super::{Engine, Report};
use crate::definition::OnFailure;
use crate::entrust::{self, BundlePlan};
use crate::error::{Error, Failure, Refusal, Result};
use crate::given::Outcome;
use crate::ports::{TaskRunReport, TaskRunState, TaskRuns};
use crate::record::{
    BundleRecord, BundleState, CancelCause, RunView, SlotRecord, SlotReport, SlotState,
};

/// 묶음에 대한 task 쪽의 답.
pub(super) enum BundleAnswer {
    /// 요청이 닿았다. 끝난 모양을 함께 보낸 밖의 자리를 싣는다.
    Entrusted(String, BTreeSet<String>),
    /// 실행과 그 지금 상태.
    Seen(String, Box<TaskRunReport>),
    Filled(BTreeSet<String>),
    /// 요청이 닿은 적이 없다.
    NeverStarted,
}

fn names(outcomes: &serde_json::Map<String, Value>) -> BTreeSet<String> {
    outcomes.keys().cloned().collect()
}

/// 묶음에 대해 묻는다. 그 사이 물을 것이 없어졌으면 답도 없다.
pub(super) fn ask(
    ask: Ask,
    view: &RunView,
    (plan, rec): (&BundlePlan, &BundleRecord),
    tasks: &dyn TaskRuns,
) -> Result<Option<BundleAnswer>> {
    let seen = |id: &str| -> Result<Option<BundleAnswer>> {
        let report = tasks.status(id)?;
        Ok(Some(BundleAnswer::Seen(id.to_string(), Box::new(report))))
    };
    let requesting = rec
        .request_key
        .as_ref()
        .filter(|_| rec.state == BundleState::Requesting);
    let requested = rec
        .task_run
        .as_ref()
        .filter(|_| rec.state == BundleState::Requested);
    match ask {
        Ask::Stop => {
            let id = match (requested, requesting) {
                (Some(id), _) => Some(id.clone()),
                (None, Some(key)) => tasks.find(key)?,
                (None, None) => return Ok(None),
            };
            let Some(id) = id else {
                return Ok(Some(BundleAnswer::NeverStarted));
            };
            tasks.cancel(&id)?;
            seen(&id)
        }
        Ask::Sync => requested.map_or(Ok(None), |id| seen(id)),
        Ask::Find | Ask::Request => {
            let Some(key) = requesting.filter(|_| !view.run.cancelled) else {
                return Ok(None);
            };
            if ask == Ask::Find
                && let Some(id) = tasks.find(key)?
            {
                return seen(&id);
            }
            let sent = names(&entrust::outcomes(view, plan, rec, &BTreeSet::new())?);
            let id = tasks.entrust(&entrust::request(view, plan, rec, key, tasks)?)?;
            Ok(Some(BundleAnswer::Entrusted(id, sent)))
        }
        Ask::Fill => {
            // 취소한 실행의 묶음은 멈출 것이다. 알리면 맡은 머신이 다음 자리를 연다.
            let Some(id) = requested.filter(|_| !view.run.cancelled) else {
                return Ok(None);
            };
            let left = entrust::outcomes(view, plan, rec, &rec.filled)?;
            if left.is_empty() {
                return Ok(None);
            }
            let sent = names(&left);
            tasks.fill(id, &Value::Object(left))?;
            Ok(Some(BundleAnswer::Filled(sent)))
        }
    }
}

/// 맡긴 실행이 끝났는데 끝나지 않은 자리가 남은 까닭. 취소됐으면 없다.
fn left_over(seen: &TaskRunReport) -> Option<Failure> {
    let said = || seen.error.clone();
    match seen.state {
        TaskRunState::Cancelled => None,
        TaskRunState::Failed => {
            Some(said().unwrap_or_else(|| Failure::new("execution", "the entrusted run failed")))
        }
        _ => Some(Failure::new(
            "execution",
            "the entrusted run ended without reporting how this task ended",
        )),
    }
}

/// 보고를 자리에 옮긴다. 끝난 자리는 바뀌지 않고, 이미 연 자리는 열기 전으로 돌아가지 않는다.
fn copy(rec: &mut SlotRecord, seen: &SlotReport, task_run: &str, now: u64) {
    let state = match seen.state {
        SlotState::Pending => return,
        SlotState::Requesting => SlotState::Requested,
        state => state,
    };
    if state != SlotState::Skipped {
        rec.task_run = Some(task_run.to_string());
    }
    if !state.is_terminal() {
        rec.state = state;
        return;
    }
    rec.attempt_id = seen.attempt_id.clone();
    rec.exit_code = seen.exit_code;
    rec.output = seen.output.clone();
    rec.session = seen.session.clone();
    rec.route = seen.route.clone();
    rec.skip = seen.skip.clone();
    rec.error = seen.error.clone();
    rec.cancel_cause = seen.cancel_cause;
    rec.finish(state, now);
}

impl Batch<'_> {
    fn bundle(&mut self, run_id: &str, id: &str) -> Result<(BundlePlan, BundleRecord)> {
        let found = self.view(run_id)?.bundle(id);
        let found = found.map(|(plan, rec)| (plan.clone(), rec.clone()));
        found.ok_or_else(|| {
            Error::Unreadable(format!("workflow run {run_id} places nothing with {id}"))
        })
    }

    fn put(&mut self, run_id: &str, rec: BundleRecord) -> Result<()> {
        let bundles = &mut self.view_mut(run_id)?.bundles;
        bundles.insert(rec.bundle_id.clone(), rec);
        Ok(())
    }

    /// 실행 조건이 된 자리가 든 묶음을 맡긴다. 이미 맡겼으면 그대로다.
    pub fn open_bundle(&mut self, run_id: &str, slot_id: &str) -> Result<()> {
        let (plan, mut rec) = self.bundle(run_id, slot_id)?;
        if rec.state != BundleState::Waiting {
            return Ok(());
        }
        let view = self.view(run_id)?;
        let ended = |id: &&String| view.slots.get(*id).is_some_and(|r| r.state.is_terminal());
        rec.ended = plan.slots.iter().filter(ended).cloned().collect();
        rec.state = BundleState::Requesting;
        rec.opener = Some(slot_id.to_string());
        rec.request_key = Some(self.host.new_key());
        self.put(run_id, rec)?;
        self.slot_mut(run_id, slot_id)?.state = SlotState::Requesting;
        self.ask(Ask::Request, run_id, plan.id());
        Ok(())
    }

    /// 맡긴 묶음 가운데 아직 모르는 밖의 끝을 알릴 것을 할 일에 더한다.
    pub fn fill_bundles(&mut self, run_id: &str) -> Result<()> {
        let view = self.view(run_id)?;
        let ends = |id: &String| view.slots.get(id).is_some_and(|r| r.state.is_terminal());
        let mut due = Vec::new();
        for plan in &view.run.bundles {
            let open = view
                .bundles
                .get(plan.id())
                .filter(|rec| rec.state == BundleState::Requested);
            if let Some(rec) = open
                && plan
                    .outside
                    .iter()
                    .any(|id| !rec.filled.contains(id) && (rec.kept.contains_key(id) || ends(id)))
            {
                due.push(plan.id().to_string());
            }
        }
        for id in due {
            self.ask(Ask::Fill, run_id, &id);
        }
        Ok(())
    }

    pub fn bundle_answered(&mut self, run_id: &str, id: &str, answer: BundleAnswer) -> Result<()> {
        match answer {
            BundleAnswer::Entrusted(task_run, sent) => self.entrusted(run_id, id, &task_run, sent),
            BundleAnswer::Seen(task_run, seen) => {
                self.entrusted(run_id, id, &task_run, BTreeSet::new())?;
                self.observe_bundle(run_id, id, *seen)
            }
            BundleAnswer::Filled(sent) => {
                let (_, mut rec) = self.bundle(run_id, id)?;
                rec.filled.extend(sent);
                self.put(run_id, rec)
            }
            BundleAnswer::NeverStarted => self.withdraw_bundle(run_id, id),
        }
    }

    /// 요청이 닿은 것을 적는다. 이미 적었으면 그대로다.
    fn entrusted(
        &mut self,
        run_id: &str,
        id: &str,
        task_run: &str,
        sent: BTreeSet<String>,
    ) -> Result<()> {
        let (plan, mut rec) = self.bundle(run_id, id)?;
        if rec.state != BundleState::Requesting {
            return Ok(());
        }
        rec.state = BundleState::Requested;
        rec.task_run = Some(task_run.to_string());
        rec.filled = sent;
        self.opened(run_id, &rec)?;
        self.put(run_id, rec)?;
        self.index(task_run, run_id, plan.id())?;
        // 요청하는 사이에 끝난 밖의 자리가 있을 수 있다.
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    /// 묶음을 맡기게 한 자리는 맡긴 실행이 도는 동안 열려 있다.
    fn opened(&mut self, run_id: &str, rec: &BundleRecord) -> Result<()> {
        if let Some(opener) = &rec.opener {
            let slot = self.slot_mut(run_id, opener)?;
            slot.state = SlotState::Requested;
            slot.task_run = rec.task_run.clone();
        }
        Ok(())
    }

    /// 요청이 닿지 않은 묶음을 맡기기 전으로 되돌린다.
    fn withdraw_bundle(&mut self, run_id: &str, id: &str) -> Result<()> {
        let (plan, rec) = self.bundle(run_id, id)?;
        if rec.state != BundleState::Requesting {
            return Ok(());
        }
        if let Some(opener) = &rec.opener {
            self.slot_mut(run_id, opener)?.state = SlotState::Pending;
        }
        self.put(run_id, BundleRecord::waiting(run_id, plan.id(), rec.round))?;
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    /// 자리의 기록을 처음으로 되돌린다. 취소한 실행의 자리는 다음 판정이 취소로 닫으므로 취소한 까닭을 남긴다.
    fn back_to_pending(&mut self, run_id: &str, slot: &str) -> Result<()> {
        let cancelled = self.view(run_id)?.run.cancelled;
        let rec = self.slot_mut(run_id, slot)?;
        let cause = rec.cancel_cause.filter(|_| cancelled);
        *rec = SlotRecord::pending(run_id, slot);
        rec.cancel_cause = cause;
        Ok(())
    }

    /// 어느 머신도 맡기 전에 거둔 묶음을 맡기기 전으로 되돌린다. 안의 자리는 돈 적이 없다. 남은 자리가 열릴 수 있으면
    /// 새 요청으로 맡긴다.
    fn withdrawn_bundle(&mut self, run_id: &str, id: &str) -> Result<()> {
        let (plan, rec) = self.bundle(run_id, id)?;
        for slot in plan.slots.iter().filter(|s| !rec.ended.contains(*s)) {
            self.back_to_pending(run_id, slot)?;
        }
        if let Some(task_run) = &rec.task_run {
            self.forget_index(task_run);
        }
        let next = BundleRecord::waiting(run_id, plan.id(), rec.round + 1);
        self.put(run_id, next)
    }

    /// 맡긴 실행의 지금 상태를 안의 자리에 옮긴다.
    fn observe_bundle(&mut self, run_id: &str, id: &str, seen: TaskRunReport) -> Result<()> {
        let now = self.now;
        let (plan, mut rec) = self.bundle(run_id, id)?;
        let Some(task_run) = rec
            .task_run
            .clone()
            .filter(|_| rec.state == BundleState::Requested)
        else {
            return Ok(());
        };
        if seen.attempt_id.is_some() && seen.attempt_id != rec.attempt_id {
            if rec.attempt_id.is_some() {
                self.start_over(run_id, &plan, &mut rec)?;
            }
            rec.attempt_id = seen.attempt_id.clone();
        }
        let inside: Vec<&String> = plan
            .slots
            .iter()
            .filter(|s| !rec.ended.contains(*s))
            .collect();
        for slot in &inside {
            let own = self.slot_mut(run_id, slot)?;
            if own.state.is_terminal() {
                continue;
            }
            // 확인하지 못하던 실행을 다시 확인했다.
            if own.state == SlotState::Unknown && seen.state != TaskRunState::Unknown {
                own.state = SlotState::Requested;
            }
            if let Some(report) = seen.slots.get(*slot) {
                copy(own, report, &task_run, now);
            }
        }
        if seen.state == TaskRunState::Unknown {
            self.unknown(run_id, &inside)?;
        }
        let mut left = Vec::new();
        for slot in inside {
            if !self.slot_mut(run_id, slot)?.state.is_terminal() {
                left.push(slot);
            }
        }
        if left.is_empty() {
            rec.state = BundleState::Over;
        } else if seen.state.is_terminal() {
            // 남은 자리는 여기서 판정한다.
            for slot in left {
                self.back_to_pending(run_id, slot)?;
            }
            rec.error = left_over(&seen);
            rec.state = BundleState::Over;
        }
        self.put(run_id, rec)?;
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    /// 다시 돌 자리의 끝난 모양을 읽는 다른 묶음에, 지금 모양을 남긴다. 이미 전했거나 전하는 중일 수 있고, 한 번
    /// 전한 것은 바꾸지 않는다.
    fn keep_sent(&mut self, run_id: &str, slots: &[&String]) -> Result<()> {
        let limit = self.store.entry_max_bytes();
        let view = self.view_mut(run_id)?;
        for plan in &view.run.bundles {
            let Some(rec) = view.bundles.get_mut(plan.id()).filter(|rec| rec.is_out()) else {
                continue;
            };
            for slot in slots.iter().filter(|slot| plan.outside.contains(**slot)) {
                if let Some(outcome) = view.slots.get(*slot).and_then(Outcome::of) {
                    rec.keep(slot, outcome, limit);
                }
            }
        }
        Ok(())
    }

    /// 맡은 쪽이 새 회차를 열었다. 맡기기 전에 끝난 자리 말고는 모두 처음부터다. 밖의 자리의 끝난 모양은 앞 회차에
    /// 전한 그대로 다시 알린다.
    fn start_over(
        &mut self,
        run_id: &str,
        plan: &BundlePlan,
        rec: &mut BundleRecord,
    ) -> Result<()> {
        let again = plan.slots.iter().filter(|s| !rec.ended.contains(*s));
        let again: Vec<&String> = again.collect();
        self.keep_sent(run_id, &again)?;
        for slot in again {
            self.back_to_pending(run_id, slot)?;
        }
        rec.round += 1;
        rec.filled.clear();
        self.opened(run_id, rec)
    }

    /// 맡긴 실행의 결과를 알 수 없다. 돌던 자리의 결과도 알 수 없고, 열지 않은 자리는 기다린다.
    fn unknown(&mut self, run_id: &str, inside: &[&String]) -> Result<()> {
        for slot in inside {
            let own = self.slot_mut(run_id, slot)?;
            if own.state == SlotState::Requested {
                own.state = SlotState::Unknown;
            }
        }
        Ok(())
    }

    /// 묶음의 모든 자리를 처음으로 되돌린다. 다음 판정이 새 요청으로 맡긴다.
    pub(super) fn reset_bundle(&mut self, run_id: &str, id: &str) -> Result<()> {
        let (plan, rec) = self.bundle(run_id, id)?;
        for slot in &plan.slots {
            *self.slot_mut(run_id, slot)? = SlotRecord::pending(run_id, slot);
        }
        if let Some(task_run) = &rec.task_run {
            self.forget_index(task_run);
        }
        let next = BundleRecord::waiting(run_id, plan.id(), rec.round + 1);
        self.put(run_id, next)?;
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }
}

fn refuse<T>(reason: Refusal, detail: String) -> Result<T> {
    Err(Error::Refused { reason, detail })
}

/// 다시 돌릴 자리(`again`) 가운데 하나라도 그 끝난 모양을, 아직 도는 다른 묶음이 받았거나 받는 중이면 다시 돌릴 수
/// 없다. 그 묶음은 앞의 모양으로 판정하므로 다시 돌린 결과와 어긋난다. 함께 처음부터 돌 묶음 `own` 은 보지 않는다.
pub(super) fn check_unread<'a>(
    view: &RunView,
    slot_id: &str,
    again: impl Iterator<Item = &'a String> + Clone,
    own: Option<&str>,
) -> Result<()> {
    let ended = |id: &String| view.slots.get(id).is_some_and(|r| r.state.is_terminal());
    let mut others = view.run.bundles.iter().filter(|p| Some(p.id()) != own);
    let reads = others.find_map(|plan| {
        let rec = view.bundles.get(plan.id()).filter(|rec| rec.is_out())?;
        let sent =
            |id: &&String| rec.filled.contains(*id) || rec.kept.contains_key(*id) || ended(id);
        let mut read = again.clone().filter(|id| plan.outside.contains(*id));
        read.find(sent).map(|id| (id, plan.id()))
    });
    match reads {
        Some((id, reader)) => refuse(
            Refusal::BundleOpen,
            format!(
                "task {slot_id} cannot be retried yet: the outcome of task {id} was sent to the \
                 machine of task {reader}, and the tasks placed there have not all ended"
            ),
        ),
        None => Ok(()),
    }
}

/// 묶음을 다시 맡길 수 있는가. 수 있으면 참은 앞 실행을 먼저 취소해야 한다는 뜻이다. `seen` 은 앞 실행의 지금
/// 상태이고 기록에 이미 옮겼다. 앞 실행의 기록이 없으면 없다. `succeeded` 는 명령할 때 이미 성공한 자리였다는 뜻이다.
fn may_retry(
    view: &RunView,
    plan: &BundlePlan,
    slot_id: &str,
    succeeded: bool,
    seen: Option<TaskRunState>,
) -> Result<bool> {
    let state = |id: &str| view.slots.get(id).map_or(SlotState::Pending, |r| r.state);
    let over = view
        .bundles
        .get(plan.id())
        .is_some_and(|rec| rec.state == BundleState::Over);
    let still = || {
        refuse(
            Refusal::BundleOpen,
            format!(
                "task {slot_id} cannot be retried yet: it runs on one machine with {}, and they \
                 are retried together after all of them ended",
                plan.slots.join(", ")
            ),
        )
    };
    // 맡긴 실행이 끝내지 못한 채 끝난 자리는 판정을 기다린다. 성공할 길은 없다.
    if !(over && state(slot_id) == SlotState::Pending) {
        let (slot, rec, job) = target(view, slot_id)?;
        check_retry(view, slot, rec, job, succeeded)?;
    }
    let unknown = plan.slots.iter().any(|id| state(id) == SlotState::Unknown);
    if !over && !unknown {
        return still();
    }
    for slot in plan.slots.iter().filter_map(|id| view.slot(id)) {
        if let OnFailure::Fallback { task } = &slot.on_failure
            && !plan.has(task)
            && has_run(state(task))
        {
            return refuse(
                Refusal::FallbackRan,
                format!(
                    "task {slot_id} cannot be retried: task {} would run again with it, and its \
                     fallback {task} is {}",
                    slot.id,
                    state(task).name()
                ),
            );
        }
    }
    check_unread(view, slot_id, plan.slots.iter(), None)?;
    if let Some((id, field)) = entrust::takes_held(view, plan) {
        return refuse(
            Refusal::ElementReturned,
            format!(
                "task {slot_id} cannot be retried: task {id} would run again with it, and the \
                 pool element given at '{field}' went back to its pool; submit the workflow again"
            ),
        );
    }
    match seen {
        Some(TaskRunState::Unknown) => Ok(true),
        Some(seen) if !seen.is_terminal() && !unknown => still(),
        Some(seen) => Ok(!seen.is_terminal()),
        None => Ok(false),
    }
}

impl Engine<'_> {
    /// 맡긴 묶음의 자리 하나를 취소한다. 머신이 맡았으면 자리는 그 보고로만 바뀌므로 그대로 두고 맡긴 task 실행을
    /// 돌려준다. 아직 어느 머신도 맡지 않았으면 여기서 취소한다.
    pub(super) fn cancel_in_bundle(
        &mut self,
        view: &RunView,
        (plan, rec): (&BundlePlan, &BundleRecord),
        slot_id: &str,
        cause: CancelCause,
        report: &mut Report,
        todo: &mut super::ask::Todo,
    ) -> Result<Option<String>> {
        let run_id = &view.run.run_id;
        let tasks = self.runners.for_slots(&[]);
        let known = match (&rec.task_run, &rec.request_key) {
            (Some(id), _) => Some(id.clone()),
            (None, Some(key)) => tasks.find(key)?,
            (None, None) => None,
        };
        // 요청이 닿은 적이 없으면 거둘 것도 없다.
        let withdrawn = known.is_some();
        if let Some(task_run) = known
            && !tasks.withdraw(&task_run)?
        {
            return Ok(Some(task_run));
        }
        self.write(report, todo, |batch| {
            if withdrawn {
                batch.withdrawn_bundle(run_id, plan.id())?;
            } else {
                batch.withdraw_bundle(run_id, plan.id())?;
            }
            batch.slot_mut(run_id, slot_id)?.cancel_cause = Some(cause);
            batch.cancelled(run_id, slot_id)
        })?;
        Ok(None)
    }

    /// 묶음을 통째로 다시 돌리고 그 뒤의 자리를 되돌린다. 성공한 자리도 다시 돈다. 저장된 상태는 늦을 수 있으므로
    /// 맡긴 실행의 지금 상태를 먼저 옮기고, 그것으로 다시 돌릴 까닭이 없어졌으면 옮긴 것만 남기고 거절한다.
    pub(super) fn retry_bundle(
        &mut self,
        view: &RunView,
        (plan, rec): (&BundlePlan, &BundleRecord),
        slot_id: &str,
        report: &mut Report,
    ) -> Result<()> {
        let run_id = &view.run.run_id;
        let tasks = self.runners.for_slots(&[]);
        let old = match &rec.task_run {
            Some(id) if tasks.exists(id)? => Some((id.clone(), tasks.status(id)?)),
            _ => None,
        };
        let state = view.slots.get(slot_id).map(|r| r.state);
        let succeeded = state == Some(SlotState::Succeeded);
        let mut todo = super::ask::Todo::default();
        let refused = self.write(report, &mut todo, |batch| {
            let mut now = None;
            if let Some((id, seen)) = old.clone() {
                now = Some(seen.state);
                let answer = BundleAnswer::Seen(id, Box::new(seen));
                batch.bundle_answered(run_id, plan.id(), answer)?;
            }
            // 아직 판정하지 않았으므로, 이 결과로 끝날 job 도 열려 있다.
            let (store, runners) = (batch.store, batch.runners);
            let view = batch.view(run_id)?;
            let range = Rewind::from_bundle(view, plan);
            let stop = may_retry(view, plan, slot_id, succeeded, now).and_then(|stop| {
                range.check(view, store, slot_id)?;
                range.check_ended(view, &runners, slot_id, None)?;
                Ok(stop)
            });
            match stop {
                Ok(stop) => {
                    if let Some((id, _)) = old.as_ref().filter(|_| stop) {
                        tasks.cancel(id)?;
                    }
                    batch.rewind(run_id, &range, None, &BTreeMap::new())?;
                    Ok(None)
                }
                Err(refused @ Error::Refused { .. }) => Ok(Some(refused)),
                Err(error) => Err(error),
            }
        })?;
        self.follow(todo, report);
        refused.map_or(Ok(()), Err)
    }
}
