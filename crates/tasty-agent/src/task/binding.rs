//! 실행의 입력 — 정의의 검사와 실행 직전의 해석.
//!
//! 값은 요청이 준다. 여기에 이 실행에 이어진 풀 요소의 문서를 더해 입력 타입으로 검증하고
//! [`InputSnapshot`] 에 고정한다. 실행 인자에는 [`InputMapping`] 이 지정한 자리에만 값으로 넣는다. 값
//! 안의 placeholder·셸 구문은 다시 해석하지 않는다.

mod mapping;
mod pool;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::contract::{FailureStage, TaskContract, TaskFailure};
use super::types::{TypeDefs, TypeError, TypeSchema, TypedValue};
use super::{Task, TaskCommand, TaskId};

#[cfg(all(test, unix))]
use mapping::check_readable_file;
pub use mapping::{ArgSource, FileArg, InputMapping, ResolvedExecution};
use mapping::{check_mapping, resolve_execution};
pub use pool::{check_element_inputs, element_fields, is_element};
use tasty_contract::pointer::value_at;
pub use tasty_contract::pointer::{pointer_tokens, schema_at};

// ── 입력 snapshot ────────────────────────────────────────────────────────────

/// 한 회차 직전에 해석한 입력. 요청받은 값과 따로 저장한다.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InputSnapshot {
    pub resolved_at: u64,
    /// 검증을 마친 입력(default 적용). 해석에 실패하면 null 이다.
    pub value: TypedValue,
    /// 실행에 넘긴 값. 원본 command 는 바꾸지 않는다.
    #[serde(default, skip_serializing_if = "ResolvedExecution::is_empty")]
    pub execution: ResolvedExecution,
    /// 해석 실패. 있으면 실행하지 않았다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TaskFailure>,
}

/// 직렬화된 [`InputSnapshot`]. 값은 계약의 입력 스키마로 typed 값이 된다.
#[derive(Deserialize)]
pub(crate) struct InputSnapshotWire {
    resolved_at: u64,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    execution: ResolvedExecution,
    #[serde(default)]
    failure: Option<TaskFailure>,
}

impl InputSnapshot {
    pub(crate) fn from_wire(
        wire: InputSnapshotWire,
        defs: &TypeDefs,
        schema: &TypeSchema,
    ) -> Result<Self, TypeError> {
        let value = if wire.failure.is_some() {
            TypedValue::Null
        } else {
            defs.typed_value(schema, &wire.value)?
        };
        Ok(Self {
            resolved_at: wire.resolved_at,
            value,
            execution: wire.execution,
            failure: wire.failure,
        })
    }
}

/// 실행 기록의 정의에서 입력·출력 타입과 mapping 을 검사한다. 값은 요청이 주므로 필드를 채우는 자리는
/// 보지 않는다.
pub(crate) fn check_run_inputs(
    task_id: &str,
    contract: &TaskContract,
    command: &TaskCommand,
) -> Result<(), TaskFailure> {
    let (defs, input) = (contract.defs(), contract.input_schema());
    check_element_inputs(&defs, &input)
        .map_err(|why| input_failure(why, "/input_schema".into()))?;
    if let Some(why) = contract
        .output_schema
        .as_ref()
        .and_then(|output| pool::misplaced_element(&defs, output, false))
    {
        return Err(input_failure(why, "/output_schema".into()));
    }
    // reduce 의 입력은 합칠 레코드이고 러너가 바로 읽는다.
    if matches!(command, TaskCommand::Reduce { .. }) {
        return match &contract.input_mapping {
            Some(mapping) if !mapping.is_empty() => Err(input_failure(
                "a reduce task has no input mapping",
                "/input_mapping".into(),
            )),
            _ => Ok(()),
        };
    }
    check_mapping(&task_id.to_string(), &defs, &input, contract, command, "")
}

/// 실행 기록의 입력을 해석한다. 요청이 준 값에 이 실행에 이어진 풀 요소의 문서를 더해 검증한다.
/// 실행할 수 없는 정의면 그 까닭으로 실패한다.
pub fn resolve_run_input(
    task: &Task,
    now_ms: u64,
    elements: &impl Fn(&str) -> Option<Value>,
) -> InputSnapshot {
    let base_params = match &task.command {
        TaskCommand::Custom { params, .. } => Some(params),
        _ => None,
    };
    let resolved = run_value(task, elements).and_then(|value| {
        let execution = resolve_execution(task, &task.contract, &value, base_params)?;
        Ok((value, execution))
    });
    let (value, execution, failure) = match resolved {
        Ok((value, execution)) => (value, execution, None),
        Err(failure) => (
            TypedValue::Null,
            ResolvedExecution::default(),
            Some(failure),
        ),
    };
    InputSnapshot {
        resolved_at: now_ms,
        value,
        execution,
        failure,
    }
}

fn run_value(
    task: &Task,
    elements: &impl Fn(&str) -> Option<Value>,
) -> Result<TypedValue, TaskFailure> {
    let (origin, contract) = (&task.run, &task.contract);
    if let Some(why) = &origin.refused {
        return Err(why.clone());
    }
    let mut value = origin.input.clone();
    for field in origin.elements.keys() {
        let at = format!("/input/{}", escape(field));
        let document = pool::read(&task.id, elements, field, &at)?;
        if value.is_null() {
            value = Value::Object(Map::new());
        }
        let Value::Object(fields) = &mut value else {
            return Err(input_failure(
                format!("task {}: the input is not an object", task.id),
                "/input".into(),
            ));
        };
        fields.insert(field.clone(), document);
    }
    contract
        .defs()
        .validate_typed(&contract.input_schema(), &value)
        .map_err(|mut e| {
            e.path = format!("/input{}", e.path);
            let at = e.path.clone();
            typed_failure(Some(&task.id), e, at, None)
        })
}

fn input_failure(message: impl Into<String>, location: String) -> TaskFailure {
    TaskFailure {
        location: Some(location),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

fn typed_failure(
    task_id: Option<&TaskId>,
    e: TypeError,
    location: String,
    message: Option<String>,
) -> TaskFailure {
    let mut f = TaskFailure::typed(FailureStage::Input, task_id.cloned(), e);
    if let Some(m) = message {
        f.message = m;
    }
    f.location = Some(location);
    f
}

fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
#[path = "tests/binding_tests.rs"]
mod tests;
