//! 실행 하나의 판정 — job 을 열거나 끝내고, 자리를 열거나 건너뛰고, 자리의 결과를 적는다.

use std::collections::BTreeSet;
use std::rc::Rc;

use serde_json::Value;

use super::ask::Ask;
use super::batch::{Batch, Step};
use crate::binding::InputBinding;
use crate::classify::job_state;
use crate::definition::{OnFailure, StartWhen};
use crate::element;
use crate::error::{Failure, Result, STAGE_ROUTE};
use crate::graph::{JobGraph, Judge, Readiness};
use crate::plan::{Job, Slot, Work};
use crate::ports::{ElementFrom, TaskContract, TaskRunReport};
use crate::record::{
    Blocking, BundleRecord, BundleState, JobState, NotStarted, Produced, RunState, RunView,
    SkipReason, SlotState, oversize,
};
use crate::resolve::{SlotInput, slot_input};
use crate::result;
use crate::slot_types::{SlotTypes, TypedSlot};
use crate::transition::{self, RouteDecision};

/// 끝난 앞 job 들로 정한 시작 여부.
enum Start {
    Wait,
    Open,
    Never(Vec<Blocking>),
}

fn start_of(view: &RunView, job: &Job) -> Start {
    let mut blocking = Vec::new();
    for need in &job.needs {
        let state = view.jobs.get(need).map_or(JobState::Pending, |r| r.state);
        if !state.is_terminal() {
            return Start::Wait;
        }
        if state != JobState::Succeeded {
            blocking.push(Blocking {
                job: need.clone(),
                state,
            });
        }
    }
    if blocking.is_empty() || job.start_when == StartWhen::AllFinished {
        Start::Open
    } else {
        Start::Never(blocking)
    }
}

/// 기다리는 자리에 할 일.
enum Next {
    Open,
    Skip(SkipReason),
    Cancel,
    /// 함께 맡긴 실행이 이 자리를 끝내지 못했다.
    Fail(Failure),
}

/// 아직 값을 받지 못한 실행 입력을 읽는가.
fn waits_for_input(view: &RunView, slot: &Slot) -> bool {
    slot.bindings.values().any(|b| match b {
        InputBinding::FromInput { source, .. } => view.run.unfilled.contains(&source.from_input),
        _ => false,
    })
}

/// 건너뛰기로 정해졌어도 결과만 받는 자리가 끝나기를 기다려야 하는가. 결과를 줄 밖의 작업이 아직 도는 중일 수
/// 있으므로, 먼저 건너뛰어 다음 가운데 하나라도 일어날 수 있으면 기다린다.
///
/// - 그 뒤의 자리가 열린다. 앞 자리가 성공하지 못해도 여는 자리와, 앞 자리의 성공이 없어도 되는 연결이 있는 자리다.
///   그런 연결이 있어도 성공해야 하는 앞 자리가 함께 건너뛰거나 이미 성공하지 못했으면 열리지 않는다.
/// - 요소가 풀로 돌아간다. 그 자리나 뒤의 자리가 넘겨받을 요소를 앞 자리가 쥐고 있거나 쥐게 될 수 있을 때다.
///
/// 이미 끝난 뒤의 자리는 보지 않는다. 다시 열리지 않고, 받지 않게 된 요소는 [`unclaimed`]가 건너뛰는 것과 상관없이
/// 돌려보낸다.
fn skip_must_wait(job: &Job, judge: &Judge<'_>, slot_id: &str) -> bool {
    let first = BTreeSet::from([slot_id.to_string()]);
    let after = judge.graph.following(&first);
    let skipped = |id: &str| id == slot_id || after.contains(id);
    let ended = |id: &str| judge.slots.get(id).is_some_and(|r| r.state.is_terminal());
    let never_opens = judge.skipped_with(slot_id);
    let may_open = |slot: &Slot| {
        let loose = |b: &InputBinding| {
            matches!(
                b,
                InputBinding::OneOf { .. } | InputBinding::RecordsOf { .. }
            )
        };
        !never_opens.contains(&slot.id)
            && (slot.on_failure == OnFailure::ContinueDownstream
                || slot.bindings.values().any(loose))
    };
    let may_hold = |from: &str, field: &String| {
        judge.slots.get(from).is_some_and(|r| {
            !r.state.is_terminal()
                || (r.state == SlotState::Succeeded && r.elements.contains(field))
        })
    };
    let mut open = job.slots.iter().filter(|s| skipped(&s.id) && !ended(&s.id));
    open.any(|slot| {
        let mut received = slot.bindings.values().filter_map(element::handover);
        may_open(slot) || received.any(|(from, field)| !skipped(from) && may_hold(from, &field))
    })
}

fn next_of(view: &RunView, job: &Job) -> Vec<(String, Next)> {
    let graph = JobGraph::new(job.slots.iter());
    let judge = Judge {
        graph: &graph,
        slots: &view.slots,
    };
    let pending = |id: &String| {
        view.slots
            .get(id)
            .is_some_and(|r| r.state == SlotState::Pending)
    };
    let mut next: Vec<(String, Next)> = job
        .slots
        .iter()
        // 결과만 받는 자리는 채울 때 끝난다.
        .filter(|s| !s.is_given() && pending(&s.id))
        .filter_map(|s| {
            let bundle = view.bundle(&s.id).map(|(_, rec)| rec);
            // 맡긴 자리는 맡은 쪽이 판정한다.
            if bundle.is_some_and(BundleRecord::is_out) {
                return None;
            }
            let over = bundle.filter(|b| b.state == BundleState::Over);
            let next = if view.run.cancelled {
                Next::Cancel
            } else {
                // 결과만 받는 자리는 채워 줄 쪽이 사라지면 끝나지 않는다. 결과와 상관없이 건너뛸 자리는 기다리지 않는다.
                let ready = judge.readiness(&s.id).or_else(|| {
                    let reason = judge.settled_skip(&s.id)?;
                    let wait = skip_must_wait(job, &judge, &s.id);
                    (!wait).then_some(Readiness::Skip(reason))
                });
                match ready? {
                    Readiness::Skip(reason) => Next::Skip(reason),
                    Readiness::Open => match over {
                        Some(over) => over.error.clone().map_or(Next::Cancel, Next::Fail),
                        None if waits_for_input(view, s) => return None,
                        None => Next::Open,
                    },
                }
            };
            Some((s.id.clone(), next))
        })
        .collect();
    // 묶음을 맡길 때 이미 끝난 자리를 함께 적으므로 여는 일을 뒤에 한다.
    next.sort_by_key(|(_, next)| matches!(next, Next::Open));
    next
}

/// 뒤 자리가 넘겨받지 않게 된 요소(쥔 자리, 필드).
fn unclaimed(view: &RunView) -> Vec<(String, String)> {
    let holds = |id: &str, field: &String| {
        view.slots
            .get(id)
            .is_some_and(|r| r.state == SlotState::Succeeded && r.elements.contains(field))
    };
    let mut out = Vec::new();
    for slot in view.run.jobs.iter().flat_map(|j| &j.slots) {
        let gave_up = view
            .slots
            .get(&slot.id)
            .is_some_and(|r| r.state.is_terminal() && r.task_run.is_none());
        if !gave_up {
            continue;
        }
        out.extend(
            slot.bindings
                .values()
                .filter_map(element::handover)
                .filter(|(from, field)| holds(from, field))
                .map(|(from, field)| (from.to_string(), field)),
        );
    }
    out
}

impl Batch<'_> {
    pub fn judge(&mut self, run_id: &str) -> Result<()> {
        if self.view(run_id)?.run.state == RunState::Finished {
            return Ok(());
        }
        // 자리와 job 은 앞으로만 나아가므로 바뀐 것이 없을 때까지 훑어도 끝난다.
        loop {
            let mut changed = false;
            for job in 0..self.view(run_id)?.run.jobs.len() {
                changed |= self.judge_job(run_id, job)?;
            }
            if !changed {
                break;
            }
        }
        for (slot, field) in unclaimed(self.view(run_id)?) {
            let rec = self.slot_mut(run_id, &slot)?;
            rec.elements.retain(|f| *f != field);
            if let Some(task_run) = rec.task_run.clone() {
                self.release(&task_run, BTreeSet::from([field]))?;
            }
        }
        self.fill_bundles(run_id)?;
        self.finish_run(run_id)
    }

    fn finish_run(&mut self, run_id: &str) -> Result<()> {
        let now = self.now;
        let view = self.view_mut(run_id)?;
        if !view.jobs.values().all(|j| j.state.is_terminal()) {
            return Ok(());
        }
        view.run.state = RunState::Finished;
        view.run.finished_at = Some(now);
        let parent = view.run.parent.clone();
        self.report.finished_runs.push(run_id.to_string());
        if let Some(parent) = parent
            && self.has_run(&parent.run_id)?
        {
            self.steps
                .push(Step::Advance(parent.run_id, parent.slot_id));
        }
        Ok(())
    }

    /// job 하나를 판정한다. 바꾼 것이 있으면 참.
    fn judge_job(&mut self, run_id: &str, index: usize) -> Result<bool> {
        let now = self.now;
        let view = self.view_mut(run_id)?;
        let job = &view.run.jobs[index];
        let id = job.id.clone();
        let state = view.jobs.get(&id).map_or(JobState::Pending, |r| r.state);
        match state {
            JobState::Pending => {
                let start = start_of(view, job);
                let slots: Vec<String> = job.slots.iter().map(|s| s.id.clone()).collect();
                let Some(rec) = view.jobs.get_mut(&id) else {
                    return Ok(false);
                };
                match start {
                    Start::Wait => return Ok(false),
                    Start::Open => {
                        rec.state = JobState::Active;
                        rec.opened_at = Some(now);
                        self.report.opened.push((run_id.to_string(), id));
                    }
                    Start::Never(blocking) => {
                        rec.not_started = Some(NotStarted { blocking });
                        for slot in slots {
                            self.skip(run_id, &slot, SkipReason::JobNotStarted)?;
                        }
                        self.finish_job(run_id, index, JobState::NotStarted)?;
                    }
                }
                Ok(true)
            }
            JobState::Active => {
                let next = next_of(view, job);
                let changed = !next.is_empty();
                for (slot, next) in next {
                    match next {
                        Next::Open if self.view(run_id)?.bundle(&slot).is_some() => {
                            self.open_bundle(run_id, &slot)?;
                        }
                        Next::Open => self.open_slot(run_id, &slot)?,
                        Next::Fail(failure) => self.fail(run_id, &slot, failure)?,
                        Next::Skip(reason) => self.skip(run_id, &slot, reason)?,
                        Next::Cancel => self
                            .slot_mut(run_id, &slot)?
                            .finish(SlotState::Cancelled, now),
                    }
                }
                let view = self.view(run_id)?;
                let job = &view.run.jobs[index];
                // 결과만 받는 자리는 세지 않는다. 그 결과가 필요한 자리는 아직 기다리고 있고, 필요 없게 된 자리는 이미
                // 건너뛰었다.
                let done = job
                    .slots
                    .iter()
                    .filter(|s| !s.is_given())
                    .all(|s| view.slots.get(&s.id).is_some_and(|r| r.state.is_terminal()));
                if done {
                    let state = job_state(&job.slots, &view.slots);
                    self.finish_job(run_id, index, state)?;
                }
                Ok(changed || done)
            }
            _ => Ok(false),
        }
    }

    fn skip(&mut self, run_id: &str, slot_id: &str, reason: SkipReason) -> Result<()> {
        let now = self.now;
        let rec = self.slot_mut(run_id, slot_id)?;
        rec.skip = Some(reason);
        rec.finish(SlotState::Skipped, now);
        Ok(())
    }

    /// job 을 끝내고 결과 문서를 굳힌다.
    fn finish_job(&mut self, run_id: &str, index: usize, state: JobState) -> Result<()> {
        let (now, entry_max) = (self.now, self.store.entry_max_bytes());
        let RunView {
            run, jobs, slots, ..
        } = self.view_mut(run_id)?;
        let job = &run.jobs[index];
        if let Some(rec) = jobs.get_mut(&job.id) {
            rec.state = state;
            rec.finished_at = Some(now);
            let limit = result::doc_limit(entry_max, result::bytes_of(rec));
            rec.result = Some(result::build(state, &job.result, slots, limit));
        }
        let id = job.id.clone();
        self.report.finished.push((run_id.to_string(), id, state));
        Ok(())
    }

    /// 자리의 입력을 계산한다. 안쪽 오류는 자리의 실패다.
    fn input_of(
        &mut self,
        run_id: &str,
        slot_id: &str,
    ) -> Result<std::result::Result<SlotInput, Failure>> {
        let contract = self.contract_at(run_id, slot_id)?;
        let view = self.view(run_id)?;
        let Some((j, s)) = view.locate(slot_id) else {
            return Ok(Err(Failure::input("no such task", "")));
        };
        Ok(slot_input(view, &view.run.jobs[j].slots[s], &contract))
    }

    fn contract_at(&mut self, run_id: &str, slot_id: &str) -> Result<Rc<TaskContract>> {
        let work = self.slot_def(run_id, slot_id)?.work.clone();
        self.contract(&work)
    }

    /// 실행 조건이 된 자리를 연다. 입력은 요청 키나 회차와 같은 묶음에 적는다. 입력을 만들거나 적을 수
    /// 없으면 요청하지 않고 실패로 끝낸다.
    fn open_slot(&mut self, run_id: &str, slot_id: &str) -> Result<()> {
        let input = match self.input_of(run_id, slot_id)? {
            Ok(input) => input,
            Err(failure) => return self.fail(run_id, slot_id, failure),
        };
        let limit = self.store.entry_max_bytes();
        let rec = self.slot_mut(run_id, slot_id)?;
        rec.input = Some(input);
        if let Some(size) = oversize(rec, limit) {
            let message = format!(
                "task {slot_id}: its input takes {size} bytes to record; one record holds at most \
                 {limit}"
            );
            return self.fail(run_id, slot_id, Failure::input(message, "/bindings"));
        }
        let calls = matches!(self.slot_def(run_id, slot_id)?.work, Work::Call(_));
        let key = self.host.new_key();
        let rec = self.slot_mut(run_id, slot_id)?;
        if calls {
            rec.round += 1;
            rec.state = SlotState::Requested;
            self.steps
                .push(Step::Advance(run_id.to_string(), slot_id.to_string()));
        } else {
            rec.request_key = Some(key);
            rec.state = SlotState::Requesting;
            self.ask(Ask::Request, run_id, slot_id);
        }
        Ok(())
    }

    pub fn fail(&mut self, run_id: &str, slot_id: &str, failure: Failure) -> Result<()> {
        let now = self.now;
        let rec = self.slot_mut(run_id, slot_id)?;
        rec.error = Some(failure);
        rec.finish(SlotState::Failed, now);
        Ok(())
    }

    /// 자리의 task 실행 id 를 적는다. 넘겨받은 요소는 이제 그 실행의 것이다.
    pub fn started(&mut self, run_id: &str, slot_id: &str, task_run: &str) -> Result<()> {
        let received: Vec<(String, String)> = self
            .slot_def(run_id, slot_id)?
            .bindings
            .values()
            .filter_map(element::handover)
            .map(|(from, field)| (from.to_string(), field))
            .collect();
        for (from, field) in received {
            self.slot_mut(run_id, &from)?
                .elements
                .retain(|f| *f != field);
        }
        let rec = self.slot_mut(run_id, slot_id)?;
        rec.task_run = Some(task_run.to_string());
        rec.state = SlotState::Requested;
        self.index(task_run, run_id, slot_id)
    }

    /// task 실행의 지금 상태를 자리에 옮긴다. 이미 끝난 자리는 그대로다.
    pub fn observe(&mut self, run_id: &str, slot_id: &str, seen: TaskRunReport) -> Result<()> {
        let now = self.now;
        let state = SlotState::of(seen.state);
        let rec = self.slot_mut(run_id, slot_id)?;
        if rec.state.is_terminal() {
            return Ok(());
        }
        if !state.is_terminal() {
            rec.state = state;
            return Ok(());
        }
        rec.attempt_id = seen.attempt_id;
        rec.exit_code = seen.exit_code;
        rec.session = seen.session;
        // 받을 요소를 넘겨받기 전에 끝난 실행일 수 있다. 앞 실행에 남은 것이 있으면 풀로 돌아가게 한다.
        let received = rec.input.take().map(|i| i.elements).unwrap_or_default();
        if state == SlotState::Succeeded {
            self.succeed(run_id, slot_id, seen.output)?;
        } else {
            let first = rec.round == 0;
            let busy = seen.error.as_ref().is_some_and(Failure::is_admission_busy);
            rec.error = seen.error;
            rec.finish(state, now);
            // 지금 받을 수 없어 시작하지 않은 실행이다. 다른 자리도 열지 않고 닫아야 남는 것이 없다. 다시 돌린
            // 자리면 다른 자리가 이미 돌았거나 돌고 있으므로 그 자리만 실패한다.
            if busy && first {
                self.view_mut(run_id)?.run.cancelled = true;
            }
        }
        for from in received.into_values() {
            if let ElementFrom::Handover { task_run, field } = from {
                self.release(&task_run, BTreeSet::from([field]))?;
            }
        }
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    /// 성공한 출력을 적고 뒤 자리를 고른다. 고르지 못하면 자리는 실패다.
    pub fn succeed(&mut self, run_id: &str, slot_id: &str, output: Option<Value>) -> Result<()> {
        let now = self.now;
        let route = match self.route(run_id, slot_id, output.as_ref())? {
            Ok(route) => route,
            Err(failure) => {
                let kept = self.slot_def(run_id, slot_id)?.keep.clone();
                let task_run = self.slot_mut(run_id, slot_id)?.task_run.clone();
                if let Some(task_run) = task_run.filter(|_| !kept.is_empty()) {
                    self.release(&task_run, kept)?;
                }
                return self.fail(run_id, slot_id, failure);
            }
        };
        let kept = self
            .slot_def(run_id, slot_id)?
            .keep
            .iter()
            .cloned()
            .collect();
        let rec = self.slot_mut(run_id, slot_id)?;
        rec.output = output.map(|value| Produced { value });
        rec.route = route;
        rec.elements = kept;
        rec.finish(SlotState::Succeeded, now);
        Ok(())
    }

    fn route(
        &mut self,
        run_id: &str,
        slot_id: &str,
        output: Option<&Value>,
    ) -> Result<std::result::Result<Option<RouteDecision>, Failure>> {
        if self.slot_def(run_id, slot_id)?.transitions.is_none() {
            return Ok(Ok(None));
        }
        let Some(output) = output else {
            let message = format!("task {slot_id}: no output to choose a route from");
            return Ok(Err(Failure::new(STAGE_ROUTE, message)));
        };
        self.with_types(run_id, slot_id, |slot, types| {
            let Some(transitions) = &slot.def.transitions else {
                return Ok(None);
            };
            transition::decide(transitions, slot, output, types).map(Some)
        })
    }

    /// 자리와, 그 자리가 레코드로 읽는 자리의 타입으로 계산한다.
    pub fn with_types<T>(
        &mut self,
        run_id: &str,
        slot_id: &str,
        compute: impl FnOnce(&TypedSlot<'_>, &SlotTypes<'_>) -> std::result::Result<T, Failure>,
    ) -> Result<std::result::Result<T, Failure>> {
        let mut ids: Vec<String> = vec![slot_id.to_string()];
        ids.extend(self.slot_def(run_id, slot_id)?.record_slots().cloned());
        let mut contracts = Vec::with_capacity(ids.len());
        for id in &ids {
            contracts.push(self.contract_at(run_id, id)?);
        }
        let view = self.view(run_id)?;
        let slots = ids
            .iter()
            .zip(contracts)
            .filter_map(|(id, contract)| {
                let (j, s) = view.locate(id)?;
                let def = &view.run.jobs[j].slots[s];
                Some(TypedSlot { def, contract })
            })
            .collect();
        let types = SlotTypes::new(slots);
        Ok(match types.get(slot_id) {
            Some(slot) => compute(slot, &types),
            None => Err(Failure::input("no such task", "")),
        })
    }
}
