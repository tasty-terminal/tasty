//! 여기서 돌지 않는 자리. 다른 곳에서 돈 자리가 어떻게 끝났는지를 실행 입력으로 받아 적는다. 입력의 이름은 자리
//! id 다.
//!
//! 받지 못한 동안 자리는 `pending` 이고, 그 뒤의 자리는 앞 자리가 끝나지 않은 여느 자리와 같다. 다만 다른 앞 자리가
//! 성공하지 못해 결과와 상관없이 건너뛸 자리는 기다리지 않고 건너뛴다. 결과를 줄 쪽이 사라져도 실행이 열린 채로 남지
//! 않는다. 그 때문에 요소가 풀로 돌아가거나 뒤의 자리가 실제로 열릴 수 있으면, 밖의 작업보다 앞서지 않게
//! 기다린다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tasty_contract::types::{TypeDefs, TypeSchema};

use crate::binding::escape;
use crate::error::{DefinitionError, Failure};
use crate::plan::{Job, Work};
use crate::record::{Produced, SkipReason, SlotRecord, SlotState};
use crate::resolve::normalized;
use crate::transition::RouteDecision;

/// 여기서 돌지 않는 자리의 선언.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Given {
    /// 출력의 타입. 이름 있는 타입은 풀어서 적는다.
    pub output: TypeSchema,
    /// 이 자리가 전이로 고를 수 있는 이 job 의 자리.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selects: Vec<String>,
}

/// 자리 하나가 끝난 모양.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub state: SlotState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// 성공했어도 너무 커서 싣지 못했으면 없다. 이 값을 읽는 자리는 입력을 만들지 못해 실패한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Produced>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<SkipReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

impl Outcome {
    /// 자리가 끝난 모양. 끝나지 않았으면 없다. 세션과 풀 요소는 그 머신을 떠나지 않으므로 싣지 않는다.
    pub fn of(rec: &SlotRecord) -> Option<Self> {
        rec.state.is_terminal().then(|| Self {
            state: rec.state,
            attempt_id: rec.attempt_id.clone(),
            output: rec.output.clone(),
            route: rec.route.clone(),
            skip: rec.skip.clone(),
            error: rec.error.clone(),
        })
    }

    pub(crate) fn write_to(self, rec: &mut SlotRecord, now: u64) {
        rec.attempt_id = self.attempt_id;
        rec.output = self.output;
        rec.route = self.route;
        rec.skip = self.skip;
        rec.error = self.error;
        rec.finish(self.state, now);
    }

    /// 상태와 함께 있어야 할 값이 맞는지 보고, 출력을 선언한 타입의 값으로 바꾼다.
    fn checked(mut self, given: &Given) -> Result<Self, (String, &'static str)> {
        let state = self.state.name();
        if !self.state.is_terminal() {
            return Err((format!("{state} is not an end"), "/state"));
        }
        if self.skip.is_some() != (self.state == SlotState::Skipped) {
            let message = "'skip' goes with the state skipped, and only with it";
            return Err((message.into(), "/skip"));
        }
        let succeeded = self.state == SlotState::Succeeded;
        if !succeeded && self.output.is_some() {
            return Err((format!("a {state} task has no output"), "/output"));
        }
        // 고른 경로를 모르는데 진행하면 고른 자리도 고르지 않은 것이 된다.
        if self.route.is_some() != (succeeded && !given.selects.is_empty()) {
            let message =
                "'route' goes with a succeeded task that selects others, and only with it";
            return Err((message.into(), "/route"));
        }
        if let Some(output) = &mut self.output {
            output.value = normalized(&TypeDefs::default(), &given.output, &output.value)
                .map_err(|e| (format!("output: {e}"), "/output"))?;
        }
        Ok(self)
    }
}

fn given_slots(jobs: &[Job]) -> impl Iterator<Item = (&str, &Given)> {
    jobs.iter()
        .flat_map(|job| &job.slots)
        .filter_map(|slot| match &slot.work {
            Work::Given(given) => Some((slot.id.as_str(), given)),
            _ => None,
        })
}

/// 여기서 돌 자리지만 맡기기 전에 이미 끝난 것의 끝난 모양을 읽는다. 돌지 않고 끝났으므로 출력이 없다.
fn ended(value: &Value) -> Result<Outcome, (String, &'static str)> {
    let outcome =
        serde_json::from_value::<Outcome>(value.clone()).map_err(|e| (e.to_string(), ""))?;
    if outcome.state == SlotState::Succeeded {
        return Err((
            "a task that runs here cannot come with an output".into(),
            "/state",
        ));
    }
    outcome.checked(&Given {
        output: TypeSchema::json(),
        selects: Vec::new(),
    })
}

/// 실행 입력에서 받는 자리와 이미 끝난 자리의 끝난 모양을 떼어 낸다. 남은 것은 보통 입력이다. `declared` 는 정의가 선언한 입력이다.
pub(crate) fn split(
    jobs: &[Job],
    declared: &Map<String, Value>,
    inputs: &Value,
) -> Result<(BTreeMap<String, Outcome>, Value), DefinitionError> {
    let mut rest = inputs.clone();
    let mut taken = Map::new();
    for (id, _) in given_slots(jobs) {
        if declared.contains_key(id) {
            return Err(DefinitionError::new(
                format!("input '{id}' has the name of a given task"),
                format!("/inputs/{}", escape(id)),
            ));
        }
        if let Some(value) = rest.as_object_mut().and_then(|m| m.remove(id)) {
            taken.insert(id.to_string(), value);
        }
    }
    let mut outcomes = read(jobs, &taken)?;
    for slot in jobs.iter().flat_map(|job| &job.slots) {
        if slot.is_given() || declared.contains_key(&slot.id) {
            continue;
        }
        if let Some(value) = rest.as_object_mut().and_then(|m| m.remove(&slot.id)) {
            let outcome = ended(&value).map_err(|(why, loc)| {
                let at = format!("/inputs/{}{loc}", escape(&slot.id));
                DefinitionError::new(format!("input '{}': {why}", slot.id), at)
            })?;
            outcomes.insert(slot.id.clone(), outcome);
        }
    }
    Ok((outcomes, rest))
}

/// 자리 id 마다의 끝난 모양을 읽는다. 받는 자리가 아닌 이름은 거절한다.
pub(crate) fn read(
    jobs: &[Job],
    values: &Map<String, Value>,
) -> Result<BTreeMap<String, Outcome>, DefinitionError> {
    let slots: BTreeMap<&str, &Given> = given_slots(jobs).collect();
    values
        .iter()
        .map(|(id, value)| {
            let fail = |why: String, loc: &str| {
                let at = format!("/inputs/{}{loc}", escape(id));
                DefinitionError::new(format!("input '{id}': {why}"), at)
            };
            let given = slots
                .get(id.as_str())
                .ok_or_else(|| fail("no given task has this id".into(), ""))?;
            let outcome = serde_json::from_value::<Outcome>(value.clone())
                .map_err(|e| fail(e.to_string(), ""))?
                .checked(given)
                .map_err(|(why, loc)| fail(why, loc))?;
            Ok((id.clone(), outcome))
        })
        .collect()
}
