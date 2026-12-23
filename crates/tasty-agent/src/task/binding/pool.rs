//! 풀 요소가 입력으로 들어오는 자리. 요소 타입(`pool_element`) 입력 필드의 값은 요청이 아니라 풀
//! 배정에서 온다. 실행 직전에 이 실행에 이어진 요소의 문서를 읽는다.

use serde_json::Value;

use super::super::TaskId;
use super::super::contract::TaskFailure;
use super::super::types::{TypeDefs, TypeKind, TypeSchema};
use super::input_failure;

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

/// 입력 선언에서 요소 타입인 입력의 이름과 그 타입이 적은 풀.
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

/// 입력 선언에 요소 타입이 입력 자리 밖(중첩된 자리)에 있거나 빠져도 되는 입력이면 이유를 준다.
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
