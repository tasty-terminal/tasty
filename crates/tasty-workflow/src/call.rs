//! 하위 workflow 호출 — 형식, 하위 정의에서 정해지는 입력·출력 타입, 결과 모으기.

use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tasty_contract::types::{TypeDefs, TypeKind, TypeSchema, check_assignable};

use crate::condition::Condition;
use crate::definition::read;
use crate::element;
use crate::error::DefinitionError;
use crate::plan::{Call, Template, run_input_schema};
use crate::record::{JobState, RunState, RunView, SlotState};
use crate::slot_types::{fields_of, inlined, list, object, required};

/// 정의에 적은 호출. 입력은 하위 정의의 `inputs` 이고, 결과는 `job` 의 결과 문서다.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallDef {
    pub definition: Value,
    pub job: String,
    #[serde(default)]
    pub repeat: Option<Repeat>,
    #[serde(default)]
    pub foreach: Option<Each>,
}

/// 조건이 참일 때까지 되풀이한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repeat {
    pub until: Condition,
    pub max_iterations: NonZeroUsize,
    /// 두 번째부터 직전 결과를 받을 하위 입력.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
}

/// 목록의 원소마다 하위 실행 하나를 연다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Each {
    /// 목록을 받을 호출 자리의 입력.
    pub field: String,
    /// 원소 하나를 받을 하위 입력.
    pub item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<NonZeroUsize>,
    #[serde(default)]
    pub collect: Collect,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Collect {
    /// 하나라도 실패하면 호출이 실패한다.
    #[default]
    Strict,
    /// 실패도 데이터로 담는다.
    Settled,
    /// `settled` 에서 출력 본문을 뺀다.
    References,
}

impl CallDef {
    pub(crate) fn from_json(value: &Value, at: &str) -> Result<Self, DefinitionError> {
        let call: Self = read(value, at)?;
        if call.repeat.is_some() && call.foreach.is_some() {
            return Err(DefinitionError::new(
                "use a nested workflow to combine repeat and foreach",
                at,
            ));
        }
        Ok(call)
    }
}

/// 호출 자리의 입력 타입. 하위 실행 입력에서 `foreach` 의 원소 입력을 목록 입력으로 바꾼 것이다.
pub(crate) fn input_type(
    def: &CallDef,
    child: &Template,
    at: &str,
) -> Result<TypeSchema, DefinitionError> {
    let defs = TypeDefs::new(child.types.clone());
    let inputs = run_input_schema(&defs, &child.inputs)?;
    if let Some((name, _)) = element::run_elements(&defs, &inputs).first() {
        return Err(DefinitionError::new(
            format!("a called workflow cannot take a pool element: input '{name}'"),
            format!("{at}/definition/inputs"),
        ));
    }
    let inputs = inlined(&defs, &inputs).map_err(|e| DefinitionError::new(e.to_string(), at))?;
    let mut fields = fields_of(&defs, &inputs).cloned().unwrap_or_default();
    if let Some(each) = &def.foreach {
        let Some(item) = fields.remove(&each.item) else {
            return Err(DefinitionError::new(
                format!("the called workflow declares no input '{}'", each.item),
                format!("{at}/foreach/item"),
            ));
        };
        let taken = fields.insert(each.field.clone(), required(list(item.schema)));
        if taken.is_some() {
            return Err(DefinitionError::new(
                format!(
                    "'{}' is already an input of the called workflow",
                    each.field
                ),
                format!("{at}/foreach/field"),
            ));
        }
    }
    Ok(object(fields))
}

/// `repeat.previous` 가 가리키는 하위 입력이 직전 결과(`output`)를 받을 수 있는지 본다.
pub(crate) fn check_previous(
    def: &CallDef,
    input: &TypeSchema,
    output: &TypeSchema,
    at: &str,
) -> Result<(), DefinitionError> {
    let Some(previous) = def.repeat.as_ref().and_then(|r| r.previous.as_ref()) else {
        return Ok(());
    };
    let at = format!("{at}/repeat/previous");
    // 두 타입 모두 이름 있는 타입을 풀어 쓴 것이다.
    let defs = TypeDefs::default();
    let Some(field) = fields_of(&defs, input).and_then(|f| f.get(previous)) else {
        let message = format!("unknown previous result input {previous}");
        return Err(DefinitionError::new(message, at));
    };
    check_assignable(&defs, output, &defs, &field.schema).map_err(|e| {
        let message = format!("input '{previous}' cannot take the previous result: {e}");
        DefinitionError::new(message, at)
    })
}

/// 호출 자리의 출력 타입. `doc` 은 하위 job 결과 문서의 타입이다.
pub(crate) fn output_type(def: &CallDef, mut doc: TypeSchema) -> TypeSchema {
    let TypeKind::Object { fields } = &mut doc.kind else {
        return doc;
    };
    if def.repeat.is_some() {
        fields.insert(
            "exhausted".into(),
            required(TypeSchema::new(TypeKind::Boolean)),
        );
    }
    let Some(each) = &def.foreach else {
        return doc;
    };
    if each.collect != Collect::Strict {
        fields.insert("index".into(), required(TypeSchema::int64()));
        for key in ["run_id", "job_id", "job_state"] {
            fields.insert(key.into(), required(TypeSchema::string()));
        }
        fields.insert("errors".into(), required(list(TypeSchema::json())));
    }
    if each.collect == Collect::References {
        fields.remove("outputs");
    }
    list(doc)
}

/// 열어야 할 하위 실행의 수. `repeat` 는 한 번에 하나씩 더 연다.
pub(crate) fn item_count(call: &Call, input: &Value) -> usize {
    call.foreach.as_ref().map_or(1, |each| {
        input
            .get(&each.field)
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    })
}

/// `index` 번째 하위 실행의 입력.
pub(crate) fn item_input(call: &Call, input: &Value, index: usize) -> Value {
    let (Some(each), Some(all)) = (&call.foreach, input.as_object()) else {
        return input.clone();
    };
    let mut one: Map<String, Value> = all
        .iter()
        .filter(|(name, _)| **name != each.field)
        .map(|(name, v)| (name.clone(), v.clone()))
        .collect();
    let item = input[&each.field].get(index).cloned().unwrap_or_default();
    one.insert(each.item.clone(), item);
    Value::Object(one)
}

/// 끝난 하위 실행의 결과 문서. 실패하거나 취소된 job 이 있거나 고른 job 이 성공하지 않았으면 까닭이다.
pub(crate) fn child_result(child: &RunView, job: &str) -> Result<Value, String> {
    let ended = |states: [JobState; 2]| {
        child
            .run
            .jobs
            .iter()
            .filter_map(|j| child.jobs.get(&j.id))
            .find(|r| states.contains(&r.state))
    };
    if let Some(bad) = ended([JobState::Failed, JobState::Cancelled]) {
        return Err(format!("job {} {}", bad.job_id, bad.state.name()));
    }
    child
        .jobs
        .get(job)
        .filter(|r| r.state == JobState::Succeeded)
        .and_then(|r| r.result.clone())
        .ok_or_else(|| format!("job {job} produced no result"))
}

/// `settled`·`references` 가 하위 실행 하나에 대해 담는 항목.
pub(crate) fn child_item(child: &RunView, job: &str, index: usize, collect: Collect) -> Value {
    let any = |state| child.jobs.values().any(|r| r.state == state);
    let (failed, cancelled) = (any(JobState::Failed), any(JobState::Cancelled));
    let selected = child.jobs.get(job);
    let job_state = selected.map_or(JobState::Pending, |r| r.state);
    let state = if child.run.state == RunState::Open {
        "running"
    } else if failed {
        "failed"
    } else if cancelled {
        "cancelled"
    } else {
        job_state.name()
    };
    let mut item = json!({
        "index": index, "run_id": child.run.run_id, "job_id": job,
        "state": state, "job_state": job_state, "errors": errors_of(child),
    });
    if let Some(doc) = selected.and_then(|r| r.result.as_ref()) {
        item["output_missing"] = doc["output_missing"].clone();
        if collect == Collect::Settled {
            item["outputs"] = doc["outputs"].clone();
        }
    }
    item
}

/// 하위 실행에서 실패하거나 취소된 자리.
fn errors_of(child: &RunView) -> Vec<Value> {
    let mut errors = Vec::new();
    for (j, job) in child.run.jobs.iter().enumerate() {
        for (i, slot) in job.slots.iter().enumerate() {
            let Some(rec) = child.slots.get(&slot.id) else {
                continue;
            };
            if !matches!(rec.state, SlotState::Failed | SlotState::Cancelled) {
                continue;
            }
            let failure = rec.error.as_ref();
            let location = failure
                .and_then(|f| f.location.clone())
                .unwrap_or_else(|| format!("/jobs/{j}/graph/tasks/{i}"));
            errors.push(json!({
                "job_id": job.id, "task_id": slot.id, "attempt_id": rec.attempt_id,
                "state": rec.state, "stage": failure.map(|f| &f.stage), "location": location,
                "code": failure.and_then(|f| f.code.as_ref()),
                "exit_code": failure.and_then(|f| f.exit_code),
            }));
        }
    }
    errors
}
