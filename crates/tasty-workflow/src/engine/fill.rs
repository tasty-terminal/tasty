//! 여기서 돌지 않는 자리에 끝난 모양을 채운다.

use serde_json::Value;

use super::ask::Todo;
use super::batch::{Batch, Step};
use super::{Engine, Report};
use crate::error::{DefinitionError, Result};
use crate::given::{self, Outcome};
use crate::record::{RunState, oversize};

impl Engine<'_> {
    /// 자리 id 마다 끝난 모양([`Outcome`])을 채운다. 모양이 틀린 것이 하나라도 있으면 아무것도 채우지 않는다. 이미
    /// 채운 자리는 처음 값 그대로 두고 나머지를 채운다. 끝난 실행에는 할 일이 없다.
    pub fn fill(&mut self, run_id: &str, inputs: &Value) -> Result<Report> {
        let view = self.existing(run_id)?;
        let mut report = Report::default();
        if view.run.state == RunState::Finished {
            return Ok(report);
        }
        let Some(values) = inputs.as_object() else {
            let message = "input values must be an object";
            return Err(DefinitionError::new(message, "/inputs").into());
        };
        let outcomes = given::read(&view.run.jobs, values)?;
        let mut todo = Todo::default();
        self.write(&mut report, &mut todo, |batch| {
            outcomes
                .into_iter()
                .try_for_each(|(slot, outcome)| batch.give(run_id, &slot, outcome))
        })?;
        self.follow(todo, &mut report);
        Ok(report)
    }
}

impl Batch<'_> {
    pub(super) fn give(&mut self, run_id: &str, slot_id: &str, outcome: Outcome) -> Result<()> {
        let (now, limit) = (self.now, self.store.entry_max_bytes());
        let rec = self.slot_mut(run_id, slot_id)?;
        // 뒤 자리가 처음 값을 이미 읽었을 수 있다.
        if rec.state.is_terminal() {
            return Ok(());
        }
        outcome.write_to(rec, now);
        if let Some(size) = oversize(rec, limit) {
            let message = format!(
                "the outcome of task {slot_id} takes {size} bytes to record; one record holds at \
                 most {limit}"
            );
            return Err(DefinitionError::new(message, format!("/inputs/{slot_id}")).into());
        }
        self.steps.push(Step::Judge(run_id.to_string()));
        Ok(())
    }
}
