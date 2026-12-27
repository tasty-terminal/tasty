//! 실행 입력의 검증과, 자리 하나를 열 때 넣을 입력 값의 계산.
//!
//! 입력은 자리를 열 때 저장된 기록으로 한 번 계산해 자리 기록에 적는다. 앞 자리는 재시도로 바뀔 수
//! 있으므로 다시 계산하지 않는다.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tasty_contract::convert::convert_value;
use tasty_contract::pointer::value_at;
use tasty_contract::types::{FieldSchema, TypeDefs, TypeError, TypeSchema};

use crate::binding::{BindingSource, InputBinding, SourceRead, escape};
use crate::element;
use crate::error::{DefinitionError, Failure};
use crate::plan::{Slot, Template, run_input_schema};
use crate::ports::{ElementFrom, TaskContract};
use crate::record::{RunView, SlotRecord, SlotState};
use crate::slot_types::{fields_of, may_be_absent, object};

/// 검증하고 기본값을 채운 실행 입력.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RunInputs {
    /// 입력 선언이 없으면 null 이다. 요소 입력에는 요소의 출처를 준 그대로 둔다.
    pub values: Value,
    /// 값을 받지 못한 필수 입력.
    pub unfilled: BTreeSet<String>,
}

pub(crate) fn run_inputs(template: &Template, given: &Value) -> Result<RunInputs, DefinitionError> {
    let empty = json!({});
    let given = if given.is_null() { &empty } else { given };
    let Some(values) = given.as_object() else {
        return Err(DefinitionError::new(
            "input values must be an object",
            "/inputs",
        ));
    };
    if template.inputs.is_empty() {
        return if values.is_empty() {
            Ok(RunInputs {
                values: Value::Null,
                unfilled: BTreeSet::new(),
            })
        } else {
            Err(DefinitionError::new(
                "the workflow declares no inputs but input values were given",
                "/inputs",
            ))
        };
    }
    let defs = TypeDefs::new(template.types.clone());
    let schema = run_input_schema(&defs, &template.inputs)?;
    let mut fields = fields_of(&defs, &schema).cloned().unwrap_or_default();
    let unfilled: BTreeSet<String> = fields
        .iter()
        .filter(|(name, f)| !may_be_absent(f) && !values.contains_key(*name))
        .map(|(name, _)| name.clone())
        .collect();
    fields.retain(|name, _| !unfilled.contains(name));
    let mut plain = values.clone();
    let mut sources = Map::new();
    for (name, pool) in element::run_elements(&defs, &schema) {
        fields.remove(&name);
        let Some(value) = plain.remove(&name) else {
            continue;
        };
        check_source(&value, pool.as_deref()).map_err(|why| {
            DefinitionError::new(
                format!("input values: '{name}': {why}"),
                format!("/inputs/{}", escape(&name)),
            )
        })?;
        sources.insert(name, value);
    }
    let mut out = normalized(&defs, &object(fields), &Value::Object(plain)).map_err(|e| {
        DefinitionError::new(format!("input values: {e}"), format!("/inputs{}", e.path))
    })?;
    if let Some(m) = out.as_object_mut() {
        m.extend(sources);
    }
    Ok(RunInputs {
        values: out,
        unfilled,
    })
}

fn check_source(value: &Value, declared: Option<&str>) -> Result<(), String> {
    let source = element::source_from_value(value)?;
    match (declared, element::pool_of(&source)) {
        (Some(want), Some(pool)) if want != pool => {
            Err(format!("takes an element of pool '{want}', not '{pool}'"))
        }
        _ => Ok(()),
    }
}

/// 타입을 검사하고 기본값을 채운 값. int64 는 JSON 숫자다.
pub(crate) fn normalized(
    defs: &TypeDefs,
    schema: &TypeSchema,
    value: &Value,
) -> Result<Value, TypeError> {
    Ok(defs.validate_typed(schema, value)?.to_internal())
}

/// 자리 하나에 넣을 입력.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotInput {
    /// 요소 타입 필드를 뺀 입력.
    pub value: Value,
    /// 요소 타입 필드와 그 출처.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub elements: BTreeMap<String, ElementFrom>,
}

pub(crate) fn slot_input(
    view: &RunView,
    slot: &Slot,
    contract: &TaskContract,
) -> Result<SlotInput, Failure> {
    let defs = &contract.types;
    let reader = Reader { view, slot };
    let check = |schema: &TypeSchema, value: &Value| {
        normalized(defs, schema, value)
            .map_err(|e| reader.fail(format!("input: {e}"), format!("/bindings{}", e.path)))
    };
    let mut elements = BTreeMap::new();
    let Some(fields) = fields_of(defs, &contract.input) else {
        let value = check(&contract.input, &Value::Null)?;
        return Ok(SlotInput { value, elements });
    };
    let mut plain = BTreeMap::new();
    let mut values = Map::new();
    for (name, field) in fields {
        let binding = slot.bindings.get(name);
        if element::is_element(defs, &field.schema) {
            if let Some(binding) = binding {
                elements.insert(name.clone(), reader.element(name, binding)?);
            }
            continue;
        }
        plain.insert(name.clone(), field.clone());
        let Some(binding) = binding else { continue };
        let at = at_binding(name);
        if let Some(raw) = reader.value(field, binding, &at)? {
            let value = convert_value(binding.convert(), raw)
                .map_err(|e| reader.fail(format!("input field '{name}': {e}"), at))?;
            values.insert(name.clone(), value);
        }
    }
    let value = check(&object(plain), &Value::Object(values))?;
    Ok(SlotInput { value, elements })
}

fn at_binding(field: &str) -> String {
    format!("/bindings/{}", escape(field))
}

fn what(read: SourceRead) -> &'static str {
    match read {
        SourceRead::Output => "output",
        SourceRead::Session => "session",
        SourceRead::Element => "element",
    }
}

struct Reader<'r> {
    view: &'r RunView,
    slot: &'r Slot,
}

impl Reader<'_> {
    fn fail(&self, message: impl std::fmt::Display, at: String) -> Failure {
        Failure::input(format!("task {}: {message}", self.slot.id), at)
    }

    fn element(&self, field: &str, binding: &InputBinding) -> Result<ElementFrom, Failure> {
        let gone = |why: String| self.fail(format!("input '{field}': {why}"), at_binding(field));
        match binding {
            InputBinding::Take { pool, input } => Ok(ElementFrom::Take {
                pool: pool.clone(),
                input: input.clone(),
            }),
            InputBinding::FromInput { source, .. } => {
                let value = self.view.run.inputs.get(&source.from_input);
                element::source_from_value(value.unwrap_or(&Value::Null)).map_err(gone)
            }
            other => {
                let (from, held) = element::handover(other)
                    .ok_or_else(|| gone("no pool element is connected".into()))?;
                self.view
                    .slots
                    .get(from)
                    .filter(|r| r.state == SlotState::Succeeded && r.elements.contains(&held))
                    .and_then(|r| r.task_run.clone())
                    .map(|task_run| ElementFrom::Handover {
                        task_run,
                        field: held.clone(),
                    })
                    .ok_or_else(|| gone(format!("task {from} no longer holds '{held}'")))
            }
        }
    }

    fn value(
        &self,
        field: &FieldSchema,
        binding: &InputBinding,
        at: &str,
    ) -> Result<Option<Value>, Failure> {
        let optional = may_be_absent(field);
        let outside = |doc: Option<&Value>, pointer: &str, what: String| match doc
            .and_then(|d| value_at(d, pointer))
        {
            Some(value) => Ok(Some(value.clone())),
            None if optional => Ok(None),
            None => Err(self.fail(format!("{what} has nothing at '{pointer}'"), at.into())),
        };
        match binding {
            InputBinding::Literal(v) => Ok(Some(v.clone())),
            InputBinding::FromTask { source, .. } => match self.read(source, optional, at)? {
                None if !optional => Err(self.fail(
                    format!(
                        "source task {} has no {}",
                        source.from_task,
                        what(source.read)
                    ),
                    at.into(),
                )),
                found => Ok(found.flatten()),
            },
            InputBinding::OneOf { sources, .. } => self.one_of(sources, optional, at),
            InputBinding::RecordsOf { slots } => Ok(Some(
                slots
                    .iter()
                    .filter_map(|id| self.view.slots.get(id))
                    .map(record_of)
                    .collect(),
            )),
            InputBinding::FromJob { source, .. } => {
                let doc = self.view.jobs.get(&source.from_job);
                outside(
                    doc.and_then(|j| j.result.as_ref()),
                    &source.pointer,
                    format!("result document of job {}", source.from_job),
                )
            }
            InputBinding::FromInput { source, .. } => outside(
                Some(&self.view.run.inputs),
                &source.pointer_in_inputs(),
                "the workflow input".into(),
            ),
            InputBinding::Take { .. } => {
                Err(self.fail("'take' fills only a pool element field", at.into()))
            }
        }
    }

    /// 성공한 자리의 값. 사용자가 손으로 넣은 출력이 있으면 그것이다. 자리가 성공하지 않았거나 읽을 값을 내지
    /// 않았으면 바깥이 없다. 읽는 위치가 비어 있으면 안쪽이 없고, 비어도 되는 필드(`optional`)만 그렇게 받는다.
    fn read(
        &self,
        source: &BindingSource,
        optional: bool,
        at: &str,
    ) -> Result<Option<Option<Value>>, Failure> {
        let from = self
            .view
            .slots
            .get(&source.from_task)
            .filter(|r| r.state == SlotState::Succeeded);
        let own = self.view.slots.get(&self.slot.id);
        let by_hand = own.and_then(|r| r.supplied.get(&source.from_task));
        let value = match source.read {
            SourceRead::Output => by_hand
                .or_else(|| from.and_then(|r| r.output.as_ref()))
                .map(|o| &o.value),
            SourceRead::Session => from.and_then(|r| r.session.as_ref()),
            SourceRead::Element => None,
        };
        let Some(value) = value else {
            return Ok(None);
        };
        let found = value_at(value, &source.pointer).cloned();
        if found.is_none() && !optional {
            let message = format!(
                "{} of task {} has nothing at '{}'",
                what(source.read),
                source.from_task,
                source.pointer
            );
            return Err(self.fail(message, at.into()));
        }
        Ok(Some(found))
    }

    fn one_of(
        &self,
        sources: &[BindingSource],
        optional: bool,
        at: &str,
    ) -> Result<Option<Value>, Failure> {
        let mut found = Vec::new();
        for source in sources {
            if let Some(value) = self.read(source, optional, at)? {
                found.push((source.from_task.as_str(), value));
            }
        }
        if found.len() > 1 {
            let ids: Vec<&str> = found.iter().map(|(id, _)| *id).collect();
            let message = format!(
                "one_of expects exactly one succeeded source, got {}",
                ids.join(", ")
            );
            return Err(self.fail(message, at.into()));
        }
        match found.pop() {
            Some((_, value)) => Ok(value),
            None if optional => Ok(None),
            None => Err(self.fail("no one_of source succeeded", at.into())),
        }
    }
}

/// `records_of` 가 자리 하나에 대해 넣는 레코드.
fn record_of(rec: &SlotRecord) -> Value {
    let mut out = json!({
        "task_id": rec.slot_id,
        "state": rec.state,
        "has_output": rec.output.is_some(),
    });
    if let Some(output) = &rec.output {
        out["output"] = output.value.clone();
    }
    if let Some(attempt) = &rec.attempt_id {
        out["attempt_id"] = json!(attempt);
    }
    out
}
