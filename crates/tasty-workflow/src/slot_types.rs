//! 한 job 의 자리와 그 입력·출력 타입.

use std::collections::BTreeMap;
use std::rc::Rc;

use tasty_contract::types::{FieldSchema, TypeDefs, TypeError, TypeKind, TypeSchema};

use crate::plan::Slot;
use crate::ports::TaskContract;

/// 자리와 그 타입.
#[derive(Clone)]
pub(crate) struct TypedSlot<'a> {
    pub def: &'a Slot,
    pub contract: Rc<TaskContract>,
}

/// id 로 찾는 자리 모음.
pub(crate) struct SlotTypes<'a> {
    slots: Vec<TypedSlot<'a>>,
    by_id: BTreeMap<&'a str, usize>,
}

impl<'a> SlotTypes<'a> {
    pub fn new(slots: Vec<TypedSlot<'a>>) -> Self {
        let by_id = slots
            .iter()
            .enumerate()
            .map(|(i, s)| (s.def.id.as_str(), i))
            .collect();
        Self { slots, by_id }
    }

    pub fn get(&self, id: &str) -> Option<&TypedSlot<'a>> {
        self.by_id.get(id).map(|&i| &self.slots[i])
    }

    /// 선언 순서의 자리.
    pub fn slots(&self) -> impl Iterator<Item = &TypedSlot<'a>> {
        self.slots.iter()
    }
}

pub(crate) fn required(schema: TypeSchema) -> FieldSchema {
    FieldSchema {
        schema,
        optional: false,
        default: None,
    }
}

pub(crate) fn optional(schema: TypeSchema) -> FieldSchema {
    FieldSchema {
        schema,
        optional: true,
        default: None,
    }
}

pub(crate) fn object(fields: BTreeMap<String, FieldSchema>) -> TypeSchema {
    TypeSchema::new(TypeKind::Object { fields })
}

pub(crate) fn list(items: TypeSchema) -> TypeSchema {
    TypeSchema::new(TypeKind::List {
        items: Box::new(items),
        max_len: None,
    })
}

pub(crate) fn enumerated(values: &[&str]) -> TypeSchema {
    TypeSchema::new(TypeKind::Enum {
        values: values.iter().map(|v| v.to_string()).collect(),
    })
}

/// object 타입의 필드. object 가 아니면 없다.
pub(crate) fn fields_of<'t>(
    defs: &'t TypeDefs,
    schema: &'t TypeSchema,
) -> Option<&'t BTreeMap<String, FieldSchema>> {
    match defs.resolve(schema).map(|r| r.kind) {
        Ok(TypeKind::Object { fields }) => Some(fields),
        _ => None,
    }
}

pub(crate) fn may_be_absent(field: &FieldSchema) -> bool {
    field.optional || field.default.is_some()
}

/// 이름 있는 타입을 모두 풀어 쓴 타입. task 와 정의는 저마다 타입 이름 공간을 가지므로, 결과 문서처럼
/// 이름 공간을 넘는 타입은 풀어서 넘긴다.
pub(crate) fn inlined(defs: &TypeDefs, schema: &TypeSchema) -> Result<TypeSchema, TypeError> {
    let resolved = defs.resolve(schema)?;
    let kind = match resolved.kind {
        TypeKind::Object { fields } => TypeKind::Object {
            fields: fields
                .iter()
                .map(|(name, f)| {
                    let field = FieldSchema {
                        schema: inlined(defs, &f.schema)?,
                        optional: f.optional,
                        default: f.default.clone(),
                    };
                    Ok((name.clone(), field))
                })
                .collect::<Result<_, TypeError>>()?,
        },
        TypeKind::List { items, max_len } => TypeKind::List {
            items: Box::new(inlined(defs, items)?),
            max_len: *max_len,
        },
        other => other.clone(),
    };
    let nullable = resolved.nullable && takes_nullable(&kind);
    Ok(TypeSchema { kind, nullable })
}

/// 값이 없을 수 있는 자리의 타입.
pub(crate) fn nullable(mut schema: TypeSchema) -> TypeSchema {
    schema.nullable = takes_nullable(&schema.kind);
    schema
}

/// json 과 unit 은 이미 null 을 받고, 선언 형식이 겹치는 표시를 거절한다.
fn takes_nullable(kind: &TypeKind) -> bool {
    !matches!(kind, TypeKind::Json | TypeKind::Unit)
}

/// `records_of` 레코드의 `state` 값.
const RECORD_STATES: [&str; 4] = ["succeeded", "failed", "cancelled", "skipped"];

/// `records_of` 가 자리 하나에 대해 넣는 레코드의 타입.
pub(crate) fn record_schema(output: &TypeSchema) -> TypeSchema {
    object(BTreeMap::from([
        ("task_id".to_string(), required(TypeSchema::string())),
        ("state".to_string(), required(enumerated(&RECORD_STATES))),
        (
            "has_output".to_string(),
            required(TypeSchema::new(TypeKind::Boolean)),
        ),
        ("output".to_string(), optional(output.clone())),
        ("attempt_id".to_string(), optional(TypeSchema::string())),
    ]))
}

impl TaskContract {
    /// 출력이 자리 레코드의 목록인가.
    pub(crate) fn gives_records(&self) -> bool {
        let Ok(TypeKind::List { items, .. }) = self.types.resolve(&self.output).map(|r| r.kind)
        else {
            return false;
        };
        fields_of(&self.types, items).is_some_and(|fields| {
            ["task_id", "state", "has_output", "output"]
                .iter()
                .all(|name| fields.contains_key(*name))
        })
    }
}
