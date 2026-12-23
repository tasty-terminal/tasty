//! 출력에 대한 조건식. 값 비교·목록 소속·논리 조합뿐이고 셸·네트워크·시각에 기대지 않는다.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_contract::pointer::{schema_at, value_at};
use tasty_contract::types::{TypeDefs, TypeKind, TypeSchema, TypedValue};

use crate::error::DefinitionError;
use crate::slot_types::{SlotTypes, TypedSlot};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
    Compare(Comparison),
    In(Membership),
}

/// 출력의 한 위치와 상수의 비교.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    /// 출력 안의 JSON Pointer. 비면 출력 전체다.
    #[serde(default)]
    pub path: String,
    pub op: CompareOp,
    pub value: Value,
    /// 출력이 `records_of` 레코드 목록일 때만 쓴다. 이 자리의 레코드에 든 출력을 그 자리의 출력
    /// 타입으로 읽는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

/// 출력의 한 위치가 상수 목록 중 하나인가.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Membership {
    #[serde(default)]
    pub path: String,
    pub values: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CompareOp {
    fn is_order(self) -> bool {
        !matches!(self, CompareOp::Eq | CompareOp::Ne)
    }

    fn holds(self, ord: Ordering) -> bool {
        match self {
            CompareOp::Eq => ord == Ordering::Equal,
            CompareOp::Ne => ord != Ordering::Equal,
            CompareOp::Lt => ord == Ordering::Less,
            CompareOp::Le => ord != Ordering::Greater,
            CompareOp::Gt => ord == Ordering::Greater,
            CompareOp::Ge => ord != Ordering::Less,
        }
    }
}

/// 조건이 읽는 값의 타입.
struct Operand {
    defs: TypeDefs,
    base: TypeSchema,
    schema: TypeSchema,
}

fn operand(
    slot: &TypedSlot<'_>,
    path: &str,
    input: Option<&String>,
    types: &SlotTypes<'_>,
) -> Result<Operand, String> {
    let source = match input {
        None => slot,
        Some(id) => {
            if !slot.contract.gives_records() {
                return Err("'input' applies to an output that is a list of task records".into());
            }
            if !slot.def.record_slots().any(|s| s == id) {
                return Err(format!("'input' {id} is not an input of this task"));
            }
            types
                .get(id)
                .ok_or_else(|| format!("input task not found: {id}"))?
        }
    };
    let (defs, base) = (&source.contract.types, &source.contract.output);
    let (schema, _) = schema_at(defs, base, path).map_err(|e| e.to_string())?;
    let kind = defs
        .resolve(&schema)
        .map_err(|e| e.to_string())?
        .kind
        .clone();
    Ok(Operand {
        defs: defs.clone(),
        base: base.clone(),
        schema: TypeSchema::new(kind),
    })
}

/// 조건식이 출력 타입에 맞는지 검사한다. `at` 은 조건의 위치다.
pub(crate) fn check(
    slot: &TypedSlot<'_>,
    cond: &Condition,
    at: &str,
    types: &SlotTypes<'_>,
) -> Result<(), DefinitionError> {
    match cond {
        Condition::All(items) => check_items(slot, items, "all", at, types),
        Condition::Any(items) => check_items(slot, items, "any", at, types),
        Condition::Not(inner) => check(slot, inner, &format!("{at}/not"), types),
        Condition::Compare(c) => check_compare(slot, c, types)
            .map_err(|(m, loc)| located(slot, m, format!("{at}/compare/{loc}"))),
        Condition::In(m) => check_in(slot, m, types)
            .map_err(|(msg, loc)| located(slot, msg, format!("{at}/in/{loc}"))),
    }
}

fn located(slot: &TypedSlot<'_>, message: String, location: String) -> DefinitionError {
    DefinitionError::new(format!("task {}: {message}", slot.def.id), location)
}

fn check_items(
    slot: &TypedSlot<'_>,
    items: &[Condition],
    key: &str,
    at: &str,
    types: &SlotTypes<'_>,
) -> Result<(), DefinitionError> {
    if items.is_empty() {
        let message = format!("'{key}' needs at least one condition");
        return Err(located(slot, message, at.to_string()));
    }
    items
        .iter()
        .enumerate()
        .try_for_each(|(i, c)| check(slot, c, &format!("{at}/{key}/{i}"), types))
}

type At<T> = Result<T, (String, String)>;

fn check_compare(slot: &TypedSlot<'_>, c: &Comparison, types: &SlotTypes<'_>) -> At<()> {
    let o = operand(slot, &c.path, c.input.as_ref(), types).map_err(|m| (m, "path".into()))?;
    let op = |m: String| Err((m, "op".to_string()));
    match &o.schema.kind {
        TypeKind::Int64 => {}
        TypeKind::Float64 { .. } if c.op.is_order() => {}
        TypeKind::Float64 { .. } => {
            return op("float64 values are compared with lt/le/gt/ge ranges, not eq/ne".into());
        }
        TypeKind::Boolean | TypeKind::String { .. } | TypeKind::Enum { .. } => {
            if c.op.is_order() {
                let what = o.schema.describe();
                return op(format!("{what} values are compared with eq/ne only"));
            }
        }
        _ => {
            let message = format!(
                "a condition compares boolean, int64, float64, string or enum values; '{}' is {}",
                c.path,
                o.schema.describe()
            );
            return Err((message, "path".into()));
        }
    }
    o.defs
        .validate(&o.schema, &c.value)
        .map(|_| ())
        .map_err(|e| (e.to_string(), "value".into()))
}

fn check_in(slot: &TypedSlot<'_>, m: &Membership, types: &SlotTypes<'_>) -> At<()> {
    let o = operand(slot, &m.path, m.input.as_ref(), types).map_err(|e| (e, "path".into()))?;
    if !matches!(
        o.schema.kind,
        TypeKind::Int64 | TypeKind::String { .. } | TypeKind::Enum { .. }
    ) {
        let message = format!(
            "'in' tests int64, string or enum values; '{}' is {}",
            m.path,
            o.schema.describe()
        );
        return Err((message, "path".into()));
    }
    if m.values.is_empty() {
        return Err(("'in' needs at least one value".into(), "values".into()));
    }
    for (i, v) in m.values.iter().enumerate() {
        o.defs
            .validate(&o.schema, v)
            .map_err(|e| (e.to_string(), format!("values/{i}")))?;
    }
    Ok(())
}

/// 값 집합으로 나타나는 조건(`eq`·`in`)의 읽는 곳과 그 집합.
type ValueSet = (Option<String>, String, Vec<TypedValue>);

fn value_set(slot: &TypedSlot<'_>, cond: &Condition, types: &SlotTypes<'_>) -> Option<ValueSet> {
    let (input, path, values) = match cond {
        Condition::Compare(c) if c.op == CompareOp::Eq => {
            (&c.input, &c.path, std::slice::from_ref(&c.value))
        }
        Condition::In(m) => (&m.input, &m.path, m.values.as_slice()),
        _ => return None,
    };
    let o = operand(slot, path, input.as_ref(), types).ok()?;
    let typed = values
        .iter()
        .map(|v| o.defs.typed_value(&o.schema, v).ok())
        .collect::<Option<Vec<_>>>()?;
    Some((input.clone(), path.clone(), typed))
}

/// 두 조건이 함께 참일 수 있음을 값을 보지 않고 알 수 있는가.
pub(crate) fn can_both_hold(
    slot: &TypedSlot<'_>,
    a: &Condition,
    b: &Condition,
    types: &SlotTypes<'_>,
) -> bool {
    if a == b {
        return true;
    }
    match (value_set(slot, a, types), value_set(slot, b, types)) {
        (Some((ia, pa, va)), Some((ib, pb, vb))) => {
            ia == ib && pa == pb && va.iter().any(|v| vb.contains(v))
        }
        _ => false,
    }
}

/// 확정된 출력으로 조건을 평가한다. 읽을 값이 없으면 거짓이 아니라 오류다.
pub(crate) fn eval(
    slot: &TypedSlot<'_>,
    output: &Value,
    cond: &Condition,
    types: &SlotTypes<'_>,
) -> Result<bool, String> {
    match cond {
        Condition::All(items) => {
            for c in items {
                if !eval(slot, output, c, types)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Condition::Any(items) => {
            for c in items {
                if eval(slot, output, c, types)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Condition::Not(inner) => Ok(!eval(slot, output, inner, types)?),
        Condition::Compare(c) => {
            let (actual, o) = actual(slot, output, &c.path, c.input.as_ref(), types)?;
            let literal = o
                .defs
                .typed_value(&o.schema, &c.value)
                .map_err(|e| e.to_string())?;
            compare(&actual, &literal)
                .map(|ord| c.op.holds(ord))
                .ok_or_else(|| format!("cannot compare the value at '{}'", c.path))
        }
        Condition::In(m) => {
            let (actual, o) = actual(slot, output, &m.path, m.input.as_ref(), types)?;
            for v in &m.values {
                let literal = o
                    .defs
                    .typed_value(&o.schema, v)
                    .map_err(|e| e.to_string())?;
                if compare(&actual, &literal) == Some(Ordering::Equal) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

/// 조건이 읽는 값을 그 자리의 타입으로 읽는다.
fn actual(
    slot: &TypedSlot<'_>,
    output: &Value,
    path: &str,
    input: Option<&String>,
    types: &SlotTypes<'_>,
) -> Result<(TypedValue, Operand), String> {
    let o = operand(slot, path, input, types)?;
    let base = match input {
        None => output,
        Some(id) => record_output(output, id)?,
    };
    // 전체를 그 타입으로 읽을 수 있어야 부분도 믿을 수 있다.
    o.defs
        .typed_value(&o.base, base)
        .map_err(|e| e.to_string())?;
    let found =
        value_at(base, path).ok_or_else(|| format!("the output has no value at '{path}'"))?;
    if found.is_null() {
        return Err(format!("the output is null at '{path}'"));
    }
    let typed = o
        .defs
        .typed_value(&o.schema, found)
        .map_err(|e| e.to_string())?;
    Ok((typed, o))
}

/// 레코드 목록 출력에서 `id` 자리의 출력.
fn record_output<'v>(output: &'v Value, id: &str) -> Result<&'v Value, String> {
    let record = output
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["task_id"] == id)
        .ok_or_else(|| format!("the output has no record for {id}"))?;
    if record["has_output"] != Value::Bool(true) {
        return Err(format!("input {id} produced no output"));
    }
    Ok(&record["output"])
}

fn compare(a: &TypedValue, b: &TypedValue) -> Option<Ordering> {
    match (a, b) {
        (TypedValue::Int64(x), TypedValue::Int64(y)) => Some(x.cmp(y)),
        (TypedValue::Float64(x), TypedValue::Float64(y)) => x.as_f64()?.partial_cmp(&y.as_f64()?),
        (TypedValue::String(x), TypedValue::String(y)) => Some(x.cmp(y)),
        (TypedValue::Bool(x), TypedValue::Bool(y)) => Some(x.cmp(y)),
        _ => None,
    }
}
