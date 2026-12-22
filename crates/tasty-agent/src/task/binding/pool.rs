//! 풀 요소가 입력으로 들어오는 길과 binding 이 task 밖에서 읽는 값의 묶음.
//!
//! 요소 타입(`pool_element`) 입력 필드는 값이 스크립트 출력이 아니라 풀 배정에서 온다. 채우는 방법은
//! 셋이다: 풀에서 새로 받는 `take`, 앞 task 가 넘긴 요소(`from_task` 의 `read: "element"`), 요소 타입
//! workflow 입력(`from_input`). 어느 쪽이든 실행 직전에 그 task 에 이어진 요소의 문서를 읽는다.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::contract::{TaskContract, TaskFailure};
use super::super::types::{FieldSchema, TypeDefs, TypeKind, TypeSchema};
use super::super::{Task, TaskId};
use super::{InputBinding, SourceRead, input_failure, pointer_tokens};

/// binding 이 task 밖에서 읽는 값. `jobs` 는 job id 로 같은 실행의 결과 문서를, `inputs` 는 그 실행의
/// 입력 값 전체(object)를, `elements` 는 입력 필드 이름으로 이 task 에 이어진 풀 요소의 문서
/// (`{pool, id, value}`)를 준다.
pub struct RunValues<'a, J, I, E> {
    pub jobs: &'a J,
    pub inputs: &'a I,
    pub elements: &'a E,
}

impl<J, I, E> Clone for RunValues<'_, J, I, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<J, I, E> Copy for RunValues<'_, J, I, E> {}

/// 그 스키마가 풀 요소 타입인가. 이름 있는 타입은 따라간다.
pub fn is_element(defs: &TypeDefs, schema: &TypeSchema) -> bool {
    matches!(
        defs.resolve(schema).map(|r| r.kind),
        Ok(TypeKind::PoolElement { .. })
    )
}

/// 요소 타입이 선언한 풀. 요소 타입이 아니면 바깥 `None`, 풀을 적지 않았으면 안쪽 `None` 이다.
fn declared_pool(defs: &TypeDefs, schema: &TypeSchema) -> Option<Option<String>> {
    match defs.resolve(schema).map(|r| r.kind) {
        Ok(TypeKind::PoolElement { pool, .. }) => Some(pool.clone()),
        _ => None,
    }
}

/// 계약의 요소 타입 입력 필드와 그 필드를 채우는 binding.
pub fn element_inputs(contract: &TaskContract) -> Vec<(&String, &InputBinding)> {
    let defs = contract.defs();
    let input = contract.input_schema();
    let fields = match defs.resolve(&input).map(|r| r.kind.clone()) {
        Ok(TypeKind::Object { fields }) => fields,
        _ => return Vec::new(),
    };
    contract
        .bindings
        .iter()
        .filter(|(name, _)| {
            fields
                .get(*name)
                .is_some_and(|field| is_element(&defs, &field.schema))
        })
        .collect()
}

/// 뒤 task 가 이 task 에서 넘겨받을 수 있는 요소의 문서 타입. 필드 이름은 이 task 의 요소 타입 입력
/// 필드다. 어느 요소를 누가 받는지는 받는 task 의 binding 이 정한다.
pub fn element_schema(task: &Task) -> Result<(TypeDefs, TypeSchema), String> {
    let none = || format!("task {} has no pool element input to hand on", task.id);
    let contract = task.contract.as_ref().ok_or_else(none)?;
    let names: Vec<&String> = element_inputs(contract)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    if names.is_empty() {
        return Err(none());
    }
    let defs = contract.defs();
    let input = contract.input_schema();
    let fields = match defs.resolve(&input).map(|r| r.kind.clone()) {
        Ok(TypeKind::Object { fields }) => fields,
        _ => BTreeMap::new(),
    };
    let held: BTreeMap<String, FieldSchema> = names
        .into_iter()
        .filter_map(|name| fields.get(name).map(|field| (name.clone(), field.clone())))
        .collect();
    Ok((defs, TypeSchema::new(TypeKind::Object { fields: held })))
}

/// 요소 타입은 입력 object 의 필드 자리에만 쓴다. 그 밖의 자리(출력, 중첩된 자리)에 있으면 이유를 돌려준다.
pub(super) fn misplaced_element(
    defs: &TypeDefs,
    schema: &TypeSchema,
    top_level_fields: bool,
) -> Option<String> {
    fn inside(defs: &TypeDefs, schema: &TypeSchema, depth: usize) -> bool {
        if depth > super::super::types::MAX_SCHEMA_DEPTH {
            return false;
        }
        match defs.resolve(schema).map(|r| r.kind) {
            Ok(TypeKind::PoolElement { .. }) => true,
            Ok(TypeKind::Object { fields }) => fields
                .values()
                .any(|field| inside(defs, &field.schema, depth + 1)),
            Ok(TypeKind::List { items, .. }) => inside(defs, items, depth + 1),
            _ => false,
        }
    }
    let nested = match defs.resolve(schema).map(|r| r.kind) {
        Ok(TypeKind::Object { fields }) if top_level_fields => {
            fields.iter().find_map(|(name, f)| {
                (!is_element(defs, &f.schema) && inside(defs, &f.schema, 1)).then(|| name.clone())
            })
        }
        _ => inside(defs, schema, 0).then(String::new),
    };
    nested.map(|at| {
        let place = if at.is_empty() {
            "here".to_string()
        } else {
            format!("inside field '{at}'")
        };
        format!(
            "the pool_element type is used {place}; it is only allowed as a field of an object input_schema"
        )
    })
}

/// 요소 타입 필드와 그 binding 의 짝을 검사한다. 일반 타입 검사는 호출자가 이어서 한다.
pub(super) fn check_element_binding(
    task_id: &TaskId,
    defs: &TypeDefs,
    field: &FieldSchema,
    binding: &InputBinding,
    loc: &str,
) -> Result<(), TaskFailure> {
    let fail = |msg: String, at: String| Err(input_failure(format!("task {task_id}: {msg}"), at));
    let reads_element = |b: &InputBinding| {
        b.sources()
            .iter()
            .any(|source| source.read == SourceRead::Element)
    };
    let Some(pool) = declared_pool(defs, &field.schema) else {
        return match binding {
            InputBinding::Take { .. } => fail(
                "'take' fills an input field of type pool_element".into(),
                format!("{loc}/take"),
            ),
            b if reads_element(b) => fail(
                "a pool element is received by an input field of type pool_element".into(),
                format!("{loc}/read"),
            ),
            _ => Ok(()),
        };
    };
    if field.optional || field.default.is_some() {
        return fail(
            "a pool element input cannot be optional or have a default".into(),
            loc.to_string(),
        );
    }
    match binding {
        InputBinding::Take { request } => {
            if !crate::pool::valid_pool_name(&request.take) {
                return fail(
                    crate::pool::PoolDefError::BadName(request.take.clone()).to_string(),
                    format!("{loc}/take"),
                );
            }
            match pool {
                Some(declared) if declared != request.take => fail(
                    format!(
                        "the input takes an element of pool '{declared}' but 'take' names pool '{}'",
                        request.take
                    ),
                    format!("{loc}/take"),
                ),
                _ => Ok(()),
            }
        }
        InputBinding::FromTask { source, convert } => {
            let one_field = pointer_tokens(&source.pointer).is_ok_and(|tokens| tokens.len() == 1);
            if source.read != SourceRead::Element || !one_field || convert.is_some() {
                return fail(
                    "a pool element comes from another task as {\"from_task\": \"<id>\", \
                     \"read\": \"element\", \"pointer\": \"/<its element input>\"}"
                        .into(),
                    loc.to_string(),
                );
            }
            Ok(())
        }
        InputBinding::FromInput { source, convert } => {
            if !source.pointer.is_empty() || convert.is_some() {
                return fail(
                    "a pool element input reads a whole workflow input, without 'pointer' or 'convert'"
                        .into(),
                    loc.to_string(),
                );
            }
            Ok(())
        }
        _ => fail(
            "a pool element input is filled by 'take', by an element of an earlier task \
             (from_task with read \"element\"), or by a workflow input (from_input)"
                .into(),
            loc.to_string(),
        ),
    }
}

/// 이 task 에 이어진 요소의 문서를 읽는다.
pub(super) fn read(
    task_id: &TaskId,
    elements: &impl Fn(&str) -> Option<Value>,
    field: &str,
    loc: &str,
) -> Result<Value, TaskFailure> {
    elements(field).ok_or_else(|| {
        input_failure(
            format!("task {task_id}: no pool element is connected to input '{field}'"),
            loc.to_string(),
        )
    })
}

/// 요소 하나를 둘 이상의 task 가 받는 정의를 찾는다. 요소는 한 번에 task 하나에만 이어지므로 그런
/// 정의는 제출 때 거절한다. 반환: 두 번째로 받는 task, 그 입력 필드, 이유.
pub fn shared_element<'a>(
    tasks: impl Iterator<Item = &'a Task>,
) -> Option<(TaskId, String, String)> {
    let mut passed: BTreeMap<(String, String), TaskId> = BTreeMap::new();
    let mut inputs: BTreeMap<String, TaskId> = BTreeMap::new();
    for task in tasks {
        let Some(contract) = &task.contract else {
            continue;
        };
        for (field, binding) in element_inputs(contract) {
            let (first, what) = match binding {
                InputBinding::FromTask { source, .. } => (
                    passed.insert(
                        (source.from_task.to_string(), source.pointer.clone()),
                        task.id.clone(),
                    ),
                    format!(
                        "the element of task {} at '{}'",
                        source.from_task, source.pointer
                    ),
                ),
                InputBinding::FromInput { source, .. } => (
                    inputs.insert(source.from_input.clone(), task.id.clone()),
                    format!("the element of workflow input '{}'", source.from_input),
                ),
                _ => continue,
            };
            if let Some(first) = first {
                return Some((
                    task.id.clone(),
                    field.clone(),
                    format!(
                        "{what} is received by task {first} and by task {}; a pool element is \
                         connected to one task at a time",
                        task.id
                    ),
                ));
            }
        }
    }
    None
}

/// workflow 입력 선언에서 요소 타입인 입력의 이름과 그 타입이 적은 풀.
pub fn element_fields(defs: &TypeDefs, inputs: &TypeSchema) -> Vec<(String, Option<String>)> {
    match defs.resolve(inputs).map(|r| r.kind) {
        Ok(TypeKind::Object { fields }) => fields
            .iter()
            .filter_map(|(name, field)| {
                declared_pool(defs, &field.schema).map(|pool| (name.clone(), pool))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// workflow 입력 선언에 요소 타입이 입력 자리 밖(중첩된 자리)에 있거나 빠져도 되는 입력이면 이유를 준다.
pub fn check_element_inputs(defs: &TypeDefs, inputs: &TypeSchema) -> Result<(), String> {
    if let Some(why) = misplaced_element(defs, inputs, true) {
        return Err(why);
    }
    if let Ok(TypeKind::Object { fields }) = defs.resolve(inputs).map(|r| r.kind) {
        for (name, field) in fields {
            if is_element(defs, &field.schema) && (field.optional || field.default.is_some()) {
                return Err(format!(
                    "pool element input '{name}' cannot be optional or have a default"
                ));
            }
        }
    }
    Ok(())
}
