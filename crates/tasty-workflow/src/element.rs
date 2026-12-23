//! 풀 요소가 자리의 입력으로 들어오는 길. 요소 타입(`pool_element`) 입력은 풀에서 새로 받거나(`take`),
//! 앞 자리의 요소를 넘겨받거나(`read: "element"`), 실행 입력(`from_input`)으로만 채운다.

use std::collections::BTreeMap;

use serde_json::Value;
use tasty_contract::pointer::pointer_tokens;
use tasty_contract::pool_name::{MAX_POOL_NAME_LEN, valid_pool_name};
use tasty_contract::types::{FieldSchema, MAX_SCHEMA_DEPTH, TypeDefs, TypeKind, TypeSchema};

use crate::binding::{InputBinding, SourceRead, escape};
use crate::error::DefinitionError;
use crate::ports::{ElementFrom, TaskContract};
use crate::slot_types::{SlotTypes, fields_of, may_be_absent, object};

pub(crate) fn is_element(defs: &TypeDefs, schema: &TypeSchema) -> bool {
    declared_pool(defs, schema).is_some()
}

/// 요소 타입이 적은 풀. 요소 타입이 아니면 바깥이 없고, 풀을 적지 않았으면 안쪽이 없다.
fn declared_pool(defs: &TypeDefs, schema: &TypeSchema) -> Option<Option<String>> {
    match defs.resolve(schema).map(|r| r.kind) {
        Ok(TypeKind::PoolElement { pool, .. }) => Some(pool.clone()),
        _ => None,
    }
}

/// 입력에서 요소 타입 필드만 남긴 타입. 뒤 자리가 넘겨받을 수 있는 요소다.
pub(crate) fn element_schema(contract: &TaskContract) -> Option<TypeSchema> {
    let held: BTreeMap<String, FieldSchema> = fields_of(&contract.types, &contract.input)?
        .iter()
        .filter(|(_, f)| is_element(&contract.types, &f.schema))
        .map(|(name, f)| (name.clone(), f.clone()))
        .collect();
    (!held.is_empty()).then(|| object(held))
}

fn contains_element(defs: &TypeDefs, schema: &TypeSchema, depth: usize) -> bool {
    if depth > MAX_SCHEMA_DEPTH {
        return false;
    }
    match defs.resolve(schema).map(|r| r.kind) {
        Ok(TypeKind::PoolElement { .. }) => true,
        Ok(TypeKind::Object { fields }) => fields
            .values()
            .any(|f| contains_element(defs, &f.schema, depth + 1)),
        Ok(TypeKind::List { items, .. }) => contains_element(defs, items, depth + 1),
        _ => false,
    }
}

/// 실행 입력 선언의 요소 타입을 검사한다. 입력 하나를 통째로만 차지하고 빠질 수 없다.
pub(crate) fn check_run_inputs(defs: &TypeDefs, inputs: &TypeSchema) -> Result<(), String> {
    for (name, field) in fields_of(defs, inputs).into_iter().flatten() {
        let element = is_element(defs, &field.schema);
        if !element && contains_element(defs, &field.schema, 1) {
            return Err(format!(
                "the pool_element type is used inside field '{name}'; it is only allowed as a \
                 whole input"
            ));
        }
        if element && may_be_absent(field) {
            return Err(format!(
                "pool element input '{name}' cannot be optional or have a default"
            ));
        }
    }
    Ok(())
}

/// 요소 타입인 실행 입력의 이름과 그 타입이 적은 풀.
pub(crate) fn run_elements(defs: &TypeDefs, inputs: &TypeSchema) -> Vec<(String, Option<String>)> {
    fields_of(defs, inputs)
        .into_iter()
        .flatten()
        .filter_map(|(name, f)| declared_pool(defs, &f.schema).map(|pool| (name.clone(), pool)))
        .collect()
}

/// 요소 타입 실행 입력에 준 값을 읽는다. `{"take": "<풀>", "input"?: …}` 이거나
/// `{"held": {"pool", "id"}}` 다.
pub(crate) fn source_from_value(value: &Value) -> Result<ElementFrom, String> {
    let shape = || {
        "a pool element input takes {\"take\": \"<pool>\", \"input\"?: ...} or {\"held\": \
         {\"pool\": \"<pool>\", \"id\": \"<element id>\"}}"
            .to_string()
    };
    let fields = value.as_object().ok_or_else(shape)?;
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let source = if let Some(held) = fields.get("held").and_then(Value::as_object) {
        if fields.len() != 1 || held.len() != 2 {
            return Err(shape());
        }
        ElementFrom::Held {
            pool: text(held.get("pool")).ok_or_else(shape)?,
            id: text(held.get("id")).ok_or_else(shape)?,
        }
    } else {
        if fields.keys().any(|k| k != "take" && k != "input") {
            return Err(shape());
        }
        ElementFrom::Take {
            pool: text(fields.get("take")).ok_or_else(shape)?,
            input: fields.get("input").cloned(),
        }
    };
    check_pool_name(pool_of(&source).unwrap_or_default())?;
    Ok(source)
}

/// 출처가 이름을 적은 풀.
pub(crate) fn pool_of(source: &ElementFrom) -> Option<&str> {
    match source {
        ElementFrom::Take { pool, .. } | ElementFrom::Held { pool, .. } => Some(pool),
        ElementFrom::Handover { .. } => None,
    }
}

fn check_pool_name(name: &str) -> Result<(), String> {
    if valid_pool_name(name) {
        Ok(())
    } else {
        Err(format!(
            "pool name '{name}' must be 1-{MAX_POOL_NAME_LEN} characters of [a-z0-9_-]"
        ))
    }
}

/// 요소 타입 필드와 그 연결의 짝을 검사한다. 보통 타입 검사는 호출자가 이어서 한다.
pub(crate) fn check_binding(
    slot_id: &str,
    defs: &TypeDefs,
    field: &FieldSchema,
    binding: &InputBinding,
    at: &str,
) -> Result<(), DefinitionError> {
    let checked = match declared_pool(defs, &field.schema) {
        None => check_plain_field(binding),
        Some(_) if may_be_absent(field) => Err((
            "a pool element input cannot be optional or have a default".into(),
            "",
        )),
        Some(pool) => check_element_field(pool, binding),
    };
    checked.map_err(|(message, loc)| {
        DefinitionError::new(format!("task {slot_id}: {message}"), format!("{at}{loc}"))
    })
}

type Checked = Result<(), (String, &'static str)>;

fn check_plain_field(binding: &InputBinding) -> Checked {
    if matches!(binding, InputBinding::Take { .. }) {
        return Err((
            "'take' fills an input field of type pool_element".into(),
            "/take",
        ));
    }
    if binding
        .sources()
        .iter()
        .any(|s| s.read == SourceRead::Element)
    {
        return Err((
            "a pool element is received by an input field of type pool_element".into(),
            "/read",
        ));
    }
    Ok(())
}

fn check_element_field(declared: Option<String>, binding: &InputBinding) -> Checked {
    match binding {
        InputBinding::Take { pool, .. } => {
            check_pool_name(pool).map_err(|m| (m, "/take"))?;
            match declared {
                Some(declared) if declared != *pool => Err((
                    format!(
                        "the input takes an element of pool '{declared}' but 'take' names pool \
                         '{pool}'"
                    ),
                    "/take",
                )),
                _ => Ok(()),
            }
        }
        InputBinding::FromTask { source, convert } => {
            let one_field = pointer_tokens(&source.pointer).is_ok_and(|t| t.len() == 1);
            if source.read == SourceRead::Element && one_field && convert.is_none() {
                return Ok(());
            }
            Err((
                "a pool element comes from another task as {\"from_task\": \"<id>\", \"read\": \
                 \"element\", \"pointer\": \"/<its element input>\"}"
                    .into(),
                "",
            ))
        }
        InputBinding::FromInput { source, convert } => {
            if source.pointer.is_empty() && convert.is_none() {
                return Ok(());
            }
            Err((
                "a pool element input reads a whole workflow input, without 'pointer' or 'convert'"
                    .into(),
                "",
            ))
        }
        _ => Err((
            "a pool element input is filled by 'take', by an element of an earlier task \
             (from_task with read \"element\"), or by a workflow input (from_input)"
                .into(),
            "",
        )),
    }
}

/// 요소를 넘겨받는 연결이 가리키는 (앞 자리, 그 자리의 입력 필드).
pub(crate) fn handover(binding: &InputBinding) -> Option<(&str, String)> {
    let InputBinding::FromTask { source, .. } = binding else {
        return None;
    };
    if source.read != SourceRead::Element {
        return None;
    }
    let field = pointer_tokens(&source.pointer).ok()?.pop()?;
    Some((source.from_task.as_str(), field))
}

/// 요소 하나를 둘 이상이 받는 연결을 찾는 표. 요소는 한 번에 자리 하나에만 이어진다.
#[derive(Default)]
pub(crate) struct Receivers {
    first: BTreeMap<(bool, String, String), String>,
}

impl Receivers {
    /// job 하나의 자리를 더한다. `at` 은 그 job 자리 목록의 위치다.
    pub fn add(&mut self, types: &SlotTypes<'_>, at: &str) -> Result<(), DefinitionError> {
        for (i, slot) in types.slots().enumerate() {
            let id = &slot.def.id;
            let elements = element_schema(&slot.contract);
            let is_element = |field: &String| {
                elements
                    .as_ref()
                    .and_then(|e| fields_of(&slot.contract.types, e))
                    .is_some_and(|fields| fields.contains_key(field))
            };
            for (field, binding) in slot.def.bindings.iter().filter(|(f, _)| is_element(f)) {
                let (key, what) = match binding {
                    InputBinding::FromInput { source, .. } => (
                        (true, source.from_input.clone(), String::new()),
                        format!("the element of workflow input '{}'", source.from_input),
                    ),
                    other => match handover(other) {
                        Some((from, name)) => (
                            (false, from.to_string(), name.clone()),
                            format!("the element of task {from} at '/{}'", escape(&name)),
                        ),
                        None => continue,
                    },
                };
                if let Some(first) = self.first.insert(key, id.clone()) {
                    return Err(DefinitionError::new(
                        format!(
                            "{what} is received by task {first} and by task {id}; a pool element \
                             is connected to one task at a time"
                        ),
                        format!("{at}/{i}/bindings/{}", escape(field)),
                    ));
                }
            }
        }
        Ok(())
    }
}
