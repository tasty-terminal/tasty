//! 자리 하나부터 다시 돌릴 때 되돌릴 범위와, 사용자가 손으로 넣은 앞 자리의 출력.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::batch::{Batch, Step};
use super::bundle::check_unread;
use crate::binding::escape;
use crate::entrust::{self, BundlePlan};
use crate::error::{DefinitionError, Error, Refusal, Result};
use crate::graph::JobGraph;
use crate::plan::{Slot, Work};
use crate::ports::RunStore;
use crate::record::{
    BundleRecord, BundleState, Produced, RunState, RunView, SlotRecord, SlotState, oversize,
};
use crate::resolve::normalized;
use crate::runners::Runners;

fn refuse<T>(reason: Refusal, detail: String) -> Result<T> {
    Err(Error::Refused { reason, detail })
}

/// 다시 돌릴 자리들.
pub(super) struct Rewind {
    /// 되돌릴 자리. 통째로 다시 맡길 묶음의 자리도 든다.
    slots: BTreeSet<String>,
    /// 시작 자리와 그 뒤의 자리 전부. 결과만 받는 자리로서 아직 받지 않아 그대로 둘 자리도 든다.
    reach: BTreeSet<String>,
    /// 처음부터 다시 맡길 묶음의 첫 자리.
    bundles: BTreeSet<String>,
    /// 시작 자리가 든 묶음. 시작 자리를 혼자 돌리면 없다.
    own: Option<String>,
    /// 시작 자리의 앞 자리도 함께 다시 돈다. 시작 자리는 그 자리를 기다렸다가 새 입력으로 돈다.
    pub start_waits: bool,
}

impl Rewind {
    /// 자리 하나와 그 뒤의 자리.
    pub fn from_slot(view: &RunView, slot_id: &str) -> Self {
        Self::of(view, BTreeSet::from([slot_id.to_string()]), None)
    }

    /// 묶음 하나와 그 뒤의 자리.
    pub fn from_bundle(view: &RunView, plan: &BundlePlan) -> Self {
        Self::of(view, plan.slots.iter().cloned().collect(), Some(plan))
    }

    /// 맡겼던 묶음은 한 자리만 다시 돌릴 수 없으므로, 뒤 자리가 든 묶음의 다른 자리와 그 뒤의 자리도 더한다.
    fn of(view: &RunView, starts: BTreeSet<String>, own: Option<&BundlePlan>) -> Self {
        let own = own.map(|plan| plan.id().to_string());
        let mut bundles: BTreeSet<String> = own.iter().cloned().collect();
        let job = starts.first().and_then(|id| view.locate(id));
        let slots = job.map_or(&[][..], |(j, _)| &view.run.jobs[j].slots);
        let graph = JobGraph::new(slots.iter());
        let mut reach = starts.clone();
        let start_waits = loop {
            let after = graph.following(&reach);
            let waits = starts.iter().any(|id| after.contains(id));
            reach.extend(after);
            let before = reach.len();
            for plan in &view.run.bundles {
                let over = view.bundles.get(plan.id()).map(|b| b.state) == Some(BundleState::Over);
                if over && plan.slots.iter().any(|id| reach.contains(id)) {
                    bundles.insert(plan.id().to_string());
                    reach.extend(plan.slots.iter().cloned());
                }
            }
            if reach.len() == before {
                break waits;
            }
        };
        // 아직 결과를 받지 않은 자리는 되돌릴 것이 없다.
        let stays = |id: &String| {
            view.slot(id).is_some_and(Slot::is_given)
                && view.slots.get(id).map(|r| r.state) == Some(SlotState::Pending)
        };
        let slots = reach.iter().filter(|id| !stays(id)).cloned().collect();
        Self {
            slots,
            reach,
            bundles,
            own,
            start_waits,
        }
    }

    /// 묶음째 되돌릴 자리인가.
    fn in_bundle(&self, view: &RunView, slot_id: &str) -> bool {
        view.bundle(slot_id)
            .is_some_and(|(plan, _)| self.bundles.contains(plan.id()))
    }

    /// 범위를 되돌릴 수 있는가. `start` 와 그 묶음의 상태는 부르는 쪽이 본다.
    pub fn check(&self, view: &RunView, store: &dyn RunStore, start: &str) -> Result<()> {
        check_unread(view, start, self.slots.iter(), self.own.as_deref())?;
        for id in &self.slots {
            let (Some(slot), Some(rec)) = (view.slot(id), view.slots.get(id)) else {
                continue;
            };
            let bundle = view.bundle(id);
            let own = bundle.is_some_and(|(plan, _)| Some(plan.id()) == self.own.as_deref());
            if id != start && !own {
                check_follower(start, slot, rec, bundle)?;
            }
            if matches!(slot.work, Work::Call(_))
                && let Some(child) = open_child(view, store, id)?
            {
                return refuse(
                    Refusal::ChildRunOpen,
                    format!(
                        "task {start} cannot be retried yet: workflow run {child} of the last \
                         round of task {id} has not finished"
                    ),
                );
            }
        }
        let others = view.run.bundles.iter().filter(|plan| {
            self.bundles.contains(plan.id()) && Some(plan.id()) != self.own.as_deref()
        });
        for plan in others {
            if let Some((id, field)) = entrust::takes_held(view, plan) {
                return refuse(
                    Refusal::ElementReturned,
                    format!(
                        "task {start} cannot be retried: task {id} would run again after it, and \
                         the pool element given at '{field}' went back to its pool; submit the \
                         workflow again"
                    ),
                );
            }
        }
        Ok(())
    }

    /// 자리에서 떼어 낼 task 실행의 프로세스가 모두 끝났는가. 취소한 실행은 프로세스보다 먼저 끝난 것으로 적히고,
    /// 새로 요청한 실행은 그 프로세스를 기다리지 않는다. `kept` 자리는 같은 실행에 새 회차를 열므로 보지 않는다.
    /// 함께 다시 맡길 다른 묶음은 맡긴 실행 하나로 본다.
    pub fn check_ended(
        &self,
        view: &RunView,
        runners: &Runners<'_>,
        start: &str,
        kept: Option<&str>,
    ) -> Result<()> {
        for id in &self.slots {
            if kept == Some(id.as_str()) || self.in_bundle(view, id) {
                continue;
            }
            let (Some(slot), Some(rec)) = (view.slot(id), view.slots.get(id)) else {
                continue;
            };
            let Some(task_run) = &rec.task_run else {
                continue;
            };
            if runners.for_slots(&[slot]).processes_ended(task_run)? {
                continue;
            }
            let follows = if id == start {
                ""
            } else {
                "comes after it and "
            };
            return refuse(
                Refusal::SlotState,
                format!(
                    "task {start} cannot be retried yet: task {id} {follows}is {}, but its \
                     processes have not been confirmed ended; retry after they have ended",
                    rec.state.name()
                ),
            );
        }
        for bundle in &self.bundles {
            if self.own.as_ref() == Some(bundle) {
                continue;
            }
            let rec = view.bundles.get(bundle);
            let Some(task_run) = rec.and_then(|rec| rec.task_run.as_ref()) else {
                continue;
            };
            if !runners.for_slots(&[]).processes_ended(task_run)? {
                return refuse(
                    Refusal::SlotState,
                    format!(
                        "task {start} cannot be retried yet: the tasks placed on one machine with \
                         {bundle} have ended, but the processes of their run have not been \
                         confirmed ended; retry after they have ended"
                    ),
                );
            }
        }
        Ok(())
    }
}

/// 시작 자리를 따라 되돌릴 자리가 멈춰 있는가.
fn check_follower(
    start: &str,
    slot: &Slot,
    rec: &SlotRecord,
    bundle: Option<(&BundlePlan, &BundleRecord)>,
) -> Result<()> {
    let id = &slot.id;
    if slot.is_given() {
        return refuse(
            Refusal::SlotState,
            format!(
                "task {start} cannot be retried: task {id} comes after it, and this run only \
                 receives its outcome"
            ),
        );
    }
    if bundle.is_some_and(|(_, bundle)| bundle.is_out()) {
        return refuse(
            Refusal::BundleOpen,
            format!(
                "task {start} cannot be retried yet: task {id} comes after it, and the tasks \
                 placed on one machine with {id} have not all ended"
            ),
        );
    }
    if matches!(
        rec.state,
        SlotState::Requesting | SlotState::Requested | SlotState::Unknown
    ) {
        return refuse(
            Refusal::SlotState,
            format!(
                "task {start} cannot be retried yet: task {id} comes after it and is {}; cancel \
                 {id} and retry after it has ended",
                rec.state.name()
            ),
        );
    }
    Ok(())
}

/// 자리가 부른 하위 실행 가운데 끝나지 않은 것. 취소한 호출은 하위 실행보다 먼저 끝나므로 그 아래까지 본다.
fn open_child(view: &RunView, store: &dyn RunStore, slot_id: &str) -> Result<Option<String>> {
    let own = view.run.children.iter().filter(|c| c.slot_id == slot_id);
    let mut left: Vec<String> = own.map(|c| c.run_id.clone()).collect();
    while let Some(id) = left.pop() {
        let Some(child) = RunView::load(store, &id)? else {
            continue;
        };
        if child.run.state == RunState::Open {
            return Ok(Some(id));
        }
        left.extend(child.run.children.into_iter().map(|c| c.run_id));
    }
    Ok(None)
}

/// 자리가 `source` 의 출력을 값으로 읽는가.
pub(super) fn reads_output(slot: &Slot, source: &str) -> bool {
    slot.bindings.values().any(|b| b.reads_output_of(source))
}

fn at_output(id: &str) -> String {
    format!("/outputs/{}", escape(id))
}

/// 맡은 머신은 앞 자리의 끝난 모양을 그대로 받으므로 손으로 넣은 값을 읽지 못한다.
pub(super) fn placed_together(source: &str, reader: &str) -> DefinitionError {
    DefinitionError::new(
        format!(
            "the output of task {source} cannot be supplied to task {reader}, which is placed on \
             one machine together with other tasks"
        ),
        at_output(source),
    )
}

/// 손으로 넣은 출력 하나를 받을 수 있는가.
fn check_output(view: &RunView, start: &str, range: &Rewind, id: &str) -> Result<()> {
    let wrong = |why: String| Err(DefinitionError::new(why, at_output(id)).into());
    let job = |slot: &str| view.locate(slot).map(|(j, _)| j);
    if job(id).is_none() || job(id) != job(start) {
        return wrong(format!("the job of task {start} has no task {id}"));
    }
    if range.reach.contains(id) {
        return wrong(format!(
            "task {id} is retried with task {start} and gives its own output"
        ));
    }
    let state = view.slots.get(id).map_or(SlotState::Pending, |r| r.state);
    if state != SlotState::Succeeded {
        return wrong(format!(
            "task {id} is {}; an output is supplied only for a task that succeeded",
            state.name()
        ));
    }
    let slots = range.reach.iter().filter_map(|slot| view.slot(slot));
    let mut readers = slots.filter(|slot| reads_output(slot, id)).peekable();
    if readers.peek().is_none() {
        return wrong(format!("no retried task reads the output of task {id}"));
    }
    match readers.find(|slot| view.bundle(&slot.id).is_some()) {
        Some(reader) => Err(placed_together(id, &reader.id).into()),
        None => Ok(()),
    }
}

impl Batch<'_> {
    /// 손으로 넣은 출력을 그 자리의 출력 타입으로 검사한 값.
    pub(super) fn supplied(
        &mut self,
        run_id: &str,
        start: &str,
        range: &Rewind,
        outputs: &Map<String, Value>,
    ) -> Result<BTreeMap<String, Produced>> {
        let mut out = BTreeMap::new();
        for (id, value) in outputs {
            check_output(self.view(run_id)?, start, range, id)?;
            let work = self.slot_def(run_id, id)?.work.clone();
            let contract = self.contract(&work)?;
            let value = normalized(&contract.types, &contract.output, value).map_err(|e| {
                DefinitionError::new(
                    format!("output of task {id}: {e}"),
                    format!("{}{}", at_output(id), e.path),
                )
            })?;
            out.insert(id.clone(), Produced { value });
        }
        Ok(out)
    }

    /// 범위의 자리를 열기 전으로 되돌리고, 읽을 자리에 손으로 넣은 출력을 적는다. 자리가 쥔 요소는 풀에 돌려준다.
    /// `kept` 자리는 부르는 쪽이 되돌린다.
    pub(super) fn rewind(
        &mut self,
        run_id: &str,
        range: &Rewind,
        kept: Option<&str>,
        supplied: &BTreeMap<String, Produced>,
    ) -> Result<()> {
        let limit = self.store.entry_max_bytes();
        for id in &range.slots {
            if kept == Some(id.as_str()) || range.in_bundle(self.view(run_id)?, id) {
                continue;
            }
            let slot = self.slot_def(run_id, id)?;
            let calls = matches!(slot.work, Work::Call(_));
            let read: BTreeMap<String, Produced> = supplied
                .iter()
                .filter(|(source, _)| reads_output(slot, source))
                .map(|(source, output)| (source.clone(), output.clone()))
                .collect();
            let first = read.keys().next().cloned();
            let rec = self.slot_mut(run_id, id)?;
            let (task_run, held) = (rec.task_run.take(), std::mem::take(&mut rec.elements));
            rec.rewind(calls);
            rec.supplied = read;
            if let (Some(source), Some(size)) = (first, oversize(rec, limit)) {
                let message = format!(
                    "task {id} takes {size} bytes to record with the supplied outputs; one record \
                     holds at most {limit}"
                );
                return Err(DefinitionError::new(message, at_output(&source)).into());
            }
            if let Some(task_run) = task_run {
                if !held.is_empty() {
                    self.release(&task_run, held.into_iter().collect())?;
                }
                self.forget_index(&task_run);
            }
        }
        for bundle in &range.bundles {
            self.reset_bundle(run_id, bundle)?;
        }
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }
}
