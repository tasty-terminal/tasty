//! 호출 자리의 진행 — 하위 실행을 열고, 끝나면 결과를 모으고, 취소하면 하위 실행도 닫는다.

use serde_json::{Value, json};

use super::ask::Ask;
use super::batch::{Batch, Step};
use crate::call::{Collect, child_item, child_result, item_count, item_input};
use crate::condition;
use crate::error::{Error, Failure, Result, STAGE_CALL};
use crate::plan::{Call, Work};
use crate::record::{Child, Parent, RunState, RunView, SlotState, oversize};
use crate::resolve::{normalized, run_inputs};

/// 하위 실행들의 지금 모습에서 정한 다음 일.
enum Progress {
    Wait,
    /// 이 입력들로 하위 실행을 더 연다.
    Start(Vec<Value>),
    Done(Value),
    Failed(String),
}

impl Batch<'_> {
    pub fn advance(&mut self, run_id: &str, slot_id: &str) -> Result<()> {
        let rec = self.slot_mut(run_id, slot_id)?;
        if rec.state != SlotState::Requested {
            return Ok(());
        }
        let (round, input) = (rec.round, rec.input.clone());
        let Work::Call(call) = self.slot_def(run_id, slot_id)?.work.clone() else {
            return Ok(());
        };
        let input = input
            .ok_or_else(|| Error::Unreadable(format!("task {slot_id} has no stored input")))?
            .value;
        let children = self.children(run_id, slot_id, round)?;
        let progress = if call.foreach.is_some() {
            self.each(&call, &input, &children)?
        } else {
            self.single(&call, input, &children, (run_id, slot_id))?
        };
        let failure = match progress {
            Progress::Wait => return Ok(()),
            Progress::Start(inputs) => match self.start(&call, inputs, (run_id, slot_id, round))? {
                None => return Ok(()),
                Some(why) => why,
            },
            Progress::Failed(why) => why,
            Progress::Done(output) => {
                let output = {
                    let contract = self.contract(&Work::Call(call))?;
                    normalized(&contract.types, &contract.output, &output)
                };
                match output {
                    Ok(output) => {
                        self.succeed(run_id, slot_id, Some(output))?;
                        self.steps.push(Step::Judge(run_id.to_string()));
                        return Ok(());
                    }
                    Err(e) => format!("result: {e}"),
                }
            }
        };
        self.fail(run_id, slot_id, Failure::new(STAGE_CALL, failure))?;
        self.cancel_children(run_id, slot_id)?;
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    fn children(&mut self, run_id: &str, slot_id: &str, round: u32) -> Result<Vec<String>> {
        Ok(self
            .view(run_id)?
            .run
            .children
            .iter()
            .filter(|c| c.slot_id == slot_id && c.round == round)
            .map(|c| c.run_id.clone())
            .collect())
    }

    fn child(&mut self, run_id: &str) -> Result<&RunView> {
        self.view(run_id).map_err(|e| match e {
            Error::RunNotFound(id) => {
                Error::Unreadable(format!("called workflow run {id} is gone"))
            }
            other => other,
        })
    }

    fn each(&mut self, call: &Call, input: &Value, children: &[String]) -> Result<Progress> {
        let Some(each) = &call.foreach else {
            return Ok(Progress::Wait);
        };
        let total = item_count(call, input);
        let mut open = 0;
        for child in children {
            open += usize::from(self.child(child)?.run.state == RunState::Open);
        }
        let free = each
            .concurrency
            .map_or(total, |n| n.get().saturating_sub(open));
        let next: Vec<Value> = (children.len()..total)
            .take(free)
            .map(|i| item_input(call, input, i))
            .collect();
        if !next.is_empty() {
            return Ok(Progress::Start(next));
        }
        if open > 0 {
            return Ok(Progress::Wait);
        }
        let (mut results, mut failed) = (Vec::new(), Vec::new());
        for (i, child) in children.iter().enumerate() {
            let view = self.child(child)?;
            if each.collect != Collect::Strict {
                results.push(child_item(view, &call.job, i, each.collect));
                continue;
            }
            match child_result(view, &call.job) {
                Ok(value) => results.push(value),
                Err(why) => failed.push(format!("{i} ({child}): {why}")),
            }
        }
        Ok(if failed.is_empty() {
            Progress::Done(Value::Array(results))
        } else {
            Progress::Failed(format!("failed child items: {}", failed.join(", ")))
        })
    }

    fn single(
        &mut self,
        call: &Call,
        mut input: Value,
        children: &[String],
        (run_id, slot_id): (&str, &str),
    ) -> Result<Progress> {
        let Some(last) = children.last() else {
            return Ok(Progress::Start(vec![input]));
        };
        let view = self.child(last)?;
        if view.run.state == RunState::Open {
            return Ok(Progress::Wait);
        }
        let mut output = match child_result(view, &call.job) {
            Ok(output) => output,
            Err(why) => {
                let i = children.len() - 1;
                return Ok(Progress::Failed(format!("child {i} ({last}): {why}")));
            }
        };
        let Some(repeat) = &call.repeat else {
            return Ok(Progress::Done(output));
        };
        output["exhausted"] = json!(false);
        let holds = self.with_types(run_id, slot_id, |slot, types| {
            condition::eval(slot, &output, &repeat.until, types)
                .map_err(|why| Failure::new(STAGE_CALL, why))
        })?;
        let holds = match holds {
            Ok(holds) => holds,
            Err(failure) => return Ok(Progress::Failed(failure.message)),
        };
        if holds || children.len() >= repeat.max_iterations.get() {
            output["exhausted"] = json!(!holds);
            return Ok(Progress::Done(output));
        }
        if let Some(previous) = &repeat.previous {
            input[previous] = output;
        }
        Ok(Progress::Start(vec![input]))
    }

    /// 하위 실행을 연다. 입력 하나라도 맞지 않거나 저장할 수 없는 크기면 아무것도 열지 않고 까닭을 준다.
    fn start(
        &mut self,
        call: &Call,
        inputs: Vec<Value>,
        (run_id, slot_id, round): (&str, &str, u32),
    ) -> Result<Option<String>> {
        let checked: std::result::Result<Vec<_>, _> = inputs
            .iter()
            .map(|input| run_inputs(&call.template, input))
            .collect();
        let checked = match checked {
            Ok(checked) => checked,
            Err(e) => return Ok(Some(format!("child input: {e}"))),
        };
        let limit = self.store.entry_max_bytes();
        let too_big = |what: &str, size: usize| {
            format!(
                "{what} takes {size} bytes to record; one record holds at most {limit}, so no \
                 child was opened"
            )
        };
        let first = self.children(run_id, slot_id, round)?.len();
        let local = self.view(run_id)?.run.local;
        let mut opened = Vec::with_capacity(checked.len());
        for (i, inputs) in checked.into_iter().enumerate() {
            let local = local || call.template.local;
            let mut child = self.new_run(call.template.clone(), inputs, local)?;
            let parent = &self.view(run_id)?.run;
            child.answering = parent.answering.clone();
            if child.answerer.is_none() {
                child.answerer.clone_from(&parent.answerer);
            }
            child.parent = Some(Parent {
                run_id: run_id.to_string(),
                slot_id: slot_id.to_string(),
                round,
                index: first + i,
            });
            if let Some(size) = oversize(&child, limit) {
                return Ok(Some(too_big("the child workflow run", size)));
            }
            opened.push(child);
        }
        let parent = &mut self.view_mut(run_id)?.run;
        let before = parent.children.len();
        parent.children.extend(opened.iter().map(|child| Child {
            slot_id: slot_id.to_string(),
            round,
            run_id: child.run_id.clone(),
        }));
        if let Some(size) = oversize(parent, limit) {
            parent.children.truncate(before);
            return Ok(Some(too_big("the workflow run with these children", size)));
        }
        for child in opened {
            self.add_run(child);
        }
        Ok(None)
    }

    /// 호출 자리의 끝나지 않은 하위 실행을 모두 닫는다. 도는 task 실행은 묶음을 쓴 뒤에 취소한다.
    pub fn cancel_children(&mut self, run_id: &str, slot_id: &str) -> Result<()> {
        let round = self.slot_mut(run_id, slot_id)?.round;
        for child in self.children(run_id, slot_id, round)? {
            if !self.has_run(&child)? {
                continue;
            }
            if self.view(&child)?.run.state == RunState::Finished {
                continue;
            }
            self.close_run(&child)?;
        }
        Ok(())
    }

    /// 끝나지 않은 실행을 취소한 것으로 적고 닫는다.
    pub(super) fn close_run(&mut self, run_id: &str) -> Result<()> {
        self.view_mut(run_id)?.run.cancelled = true;
        self.close_slots(run_id)?;
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }

    /// 취소하는 실행에서 이미 연 자리를 닫는다. 기다리는 자리는 판정이 닫는다.
    fn close_slots(&mut self, run_id: &str) -> Result<()> {
        let now = self.now;
        let view = self.view(run_id)?;
        let open: Vec<(String, bool)> = view
            .run
            .jobs
            .iter()
            .flat_map(|j| &j.slots)
            .filter(|s| {
                view.slots
                    .get(&s.id)
                    .is_some_and(|r| !r.state.is_terminal() && r.state != SlotState::Pending)
            })
            .map(|s| (s.id.clone(), matches!(s.work, Work::Call(_))))
            .collect();
        // 안의 자리가 모두 기다리는 중이어도 맡긴 실행은 열려 있다.
        let out = view.bundles.values().filter(|rec| rec.is_out());
        let out: Vec<String> = out.map(|rec| rec.bundle_id.clone()).collect();
        for (slot, calls) in open {
            if calls {
                self.slot_mut(run_id, &slot)?
                    .finish(SlotState::Cancelled, now);
                self.cancel_children(run_id, &slot)?;
            } else if self.view(run_id)?.bundle(&slot).is_none() {
                self.ask(Ask::Stop, run_id, &slot);
            }
        }
        for bundle in out {
            self.ask(Ask::Stop, run_id, &bundle);
        }
        Ok(())
    }

    /// 저장된 실행을 다시 판정할 것에 넣는다.
    pub fn recheck(&mut self, view: &RunView) -> Result<()> {
        let run_id = &view.run.run_id;
        self.steps.push(Step::Judge(run_id.clone()));
        for slot in view.run.jobs.iter().flat_map(|j| &j.slots) {
            let waits = view
                .slots
                .get(&slot.id)
                .is_some_and(|r| r.state == SlotState::Requested);
            if waits && matches!(slot.work, Work::Call(_)) {
                self.steps
                    .push(Step::Advance(run_id.clone(), slot.id.clone()));
            }
        }
        Ok(())
    }
}
