//! job 결과 문서. job 이 끝날 때 굳히고 뒤 job 의 `from_job` 이 읽는다.
//!
//! 문서는 `{state, outputs, output_missing}` 이다. 값이 없는 이름은 `outputs` 에 null 로 두고
//! `output_missing` 에 이유를 적는다. 실제 null 출력은 `output_missing` 에 넣지 않는다. 문서가 상한을
//! 넘으면 큰 출력부터(같은 크기면 이름순) 비우고 `too_large` 를 적는다.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value, json};
use tasty_contract::pointer::value_at;
use tasty_contract::types::{MAX_VALUE_BYTES, TypeSchema};

use crate::binding::SourceRead;
use crate::definition::ResultSource;
use crate::record::{JobState, SlotRecord, SlotState};
use crate::slot_types::{enumerated, list, nullable, object, optional, required};

const MISSING_REASONS: [&str; 5] = [
    "not_succeeded",
    "no_session",
    "absent",
    "job_not_started",
    "too_large",
];
const DOC_STATES: [&str; 4] = ["succeeded", "failed", "cancelled", "not_started"];

/// 결과 문서의 타입. 출력은 비어 있을 수 있으므로 모두 nullable 이다.
pub(crate) fn doc_type(outputs: BTreeMap<String, TypeSchema>) -> TypeSchema {
    let outputs = outputs
        .into_iter()
        .map(|(name, schema)| (name, required(nullable(schema))))
        .collect();
    let missing = object(BTreeMap::from([
        ("name".to_string(), required(TypeSchema::string())),
        ("reason".to_string(), required(enumerated(&MISSING_REASONS))),
        ("bytes".to_string(), optional(TypeSchema::int64())),
    ]));
    object(BTreeMap::from([
        ("state".to_string(), required(enumerated(&DOC_STATES))),
        ("outputs".to_string(), required(object(outputs))),
        ("output_missing".to_string(), required(list(missing))),
    ]))
}

pub(crate) fn bytes_of(v: &impl Serialize) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

/// 모든 출력이 비었을 때의 문서 크기. 비워도 상한에 드는지 제출 때 본다.
pub(crate) fn skeleton_bytes<'n>(names: impl Iterator<Item = &'n String>) -> usize {
    let longest = MISSING_REASONS.iter().max_by_key(|r| r.len());
    let (mut outputs, mut missing) = (Map::new(), Vec::new());
    for name in names {
        outputs.insert(name.clone(), Value::Null);
        missing.push(json!({"name": name, "reason": longest, "bytes": u64::MAX}));
    }
    bytes_of(&json!({"state": "not_started", "outputs": outputs, "output_missing": missing}))
}

fn read(
    state: JobState,
    source: &ResultSource,
    slots: &BTreeMap<String, SlotRecord>,
) -> Result<Value, &'static str> {
    if state == JobState::NotStarted {
        return Err("job_not_started");
    }
    let slot = slots.get(&source.from_task);
    let value = match source.read {
        // 세션은 자리가 실패했어도 싣는다. 받은 쪽이 이어 쓰거나 닫는다.
        SourceRead::Session => slot.and_then(|s| s.session.as_ref()).ok_or("no_session")?,
        SourceRead::Output | SourceRead::Element => {
            let succeeded = slot.filter(|s| s.state == SlotState::Succeeded);
            let succeeded = succeeded.ok_or("not_succeeded")?;
            // 다른 머신에서 돈 자리의 출력이 너무 커서 싣지 못했다.
            &succeeded.output.as_ref().ok_or("too_large")?.value
        }
    };
    value_at(value, &source.pointer).cloned().ok_or("absent")
}

/// 결과 문서를 만든다. `limit` 은 문서의 크기 상한이다.
pub(crate) fn build(
    state: JobState,
    sources: &BTreeMap<String, ResultSource>,
    slots: &BTreeMap<String, SlotRecord>,
    limit: usize,
) -> Value {
    let (mut outputs, mut missing) = (Map::new(), Vec::new());
    for (name, source) in sources {
        let value = read(state, source, slots).unwrap_or_else(|reason| {
            missing.push(json!({"name": name, "reason": reason}));
            Value::Null
        });
        outputs.insert(name.clone(), value);
    }
    loop {
        let doc = json!({"state": state.name(), "outputs": outputs, "output_missing": missing});
        if bytes_of(&doc) <= limit {
            return doc;
        }
        let biggest = outputs
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(name, v)| (bytes_of(v), name.clone()))
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let Some((bytes, name)) = biggest else {
            return doc;
        };
        missing.push(json!({"name": name, "reason": "too_large", "bytes": bytes}));
        outputs.insert(name, Value::Null);
    }
}

/// 결과 문서의 크기 상한. `envelope` 는 문서를 뺀 job 기록의 크기다.
pub(crate) fn doc_limit(entry_max: usize, envelope: usize) -> usize {
    // `,"result":` 의 몫.
    entry_max.saturating_sub(envelope + 16).min(MAX_VALUE_BYTES)
}
