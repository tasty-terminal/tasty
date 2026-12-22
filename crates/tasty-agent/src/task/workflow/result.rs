//! job 결과 문서. job 이 종결될 때 job 레코드에 굳히고 뒤 job 의 `from_job` 이 읽는다.
//!
//! 문서는 `{state, outputs, output_missing}` 이다. `outputs` 는 선언한 이름마다 값 또는 `null` 이고,
//! 값이 없는 이름은 `output_missing` 에 이유와 함께 들어간다. 출력 하나는 task 의 출력이거나 agent
//! task 가 쓴 세션이다(`read: session`). 실제 `null` 출력은 `output_missing`
//! 에 넣지 않으므로 둘이 구별된다. 문서가 크기 상한을 넘으면 직렬화가 큰 출력부터(같은 크기면
//! 이름 순) `null` 로 바꾸고 이유 `too_large` 와 원래 크기를 남긴다. job 상태는 바꾸지 않는다.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::run::{JobState, ResultSource};
use crate::task::binding::SourceRead;
use crate::task::types::MAX_VALUE_BYTES;
use crate::task::{Task, TaskId, TaskState};

/// 출력 하나를 읽은 결과.
enum Read {
    Value(Value),
    Missing(&'static str),
}

fn produced(task: &Task) -> Option<Value> {
    if task.state != TaskState::Succeeded {
        return None;
    }
    match &task.typed_result {
        Some(t) => (t.has_output && t.error.is_none()).then(|| t.output.to_internal()),
        None => task.result.as_ref().and_then(|r| r.output.clone()),
    }
}

fn value_at(value: &Value, pointer: &str) -> Option<Value> {
    if pointer.is_empty() {
        return Some(value.clone());
    }
    value.pointer(pointer).cloned()
}

fn read(state: JobState, source: &ResultSource, lookup: &dyn Fn(&TaskId) -> Option<Task>) -> Read {
    if state == JobState::NotStarted {
        return Read::Missing("job_not_started");
    }
    let task = lookup(&source.from_task);
    let found = match source.read {
        SourceRead::Output => task.as_ref().and_then(produced),
        // 세션은 task 가 실패했어도 세션에 닿았으면 싣는다. 받은 쪽이 그 세션을 이어 쓰거나 닫는다.
        SourceRead::Session => task.as_ref().and_then(crate::task::agent::session_value),
        // 풀 요소는 job 결과에 싣지 않는다(제출 때 거절한다).
        SourceRead::Element => None,
    };
    let Some(output) = found else {
        return Read::Missing(match source.read {
            SourceRead::Output => "not_succeeded",
            SourceRead::Session => "no_session",
            SourceRead::Element => "not_a_value",
        });
    };
    match value_at(&output, &source.pointer) {
        Some(v) => Read::Value(v),
        None => Read::Missing("absent"),
    }
}

fn bytes_of(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX)
}

/// 결과 문서를 만든다. `limit` 은 문서 직렬화 크기 상한이다([`doc_limit`]).
pub fn build(
    state: JobState,
    sources: &BTreeMap<String, ResultSource>,
    lookup: &dyn Fn(&TaskId) -> Option<Task>,
    limit: usize,
) -> Value {
    let mut outputs = Map::new();
    let mut missing = Vec::new();
    for (name, source) in sources {
        match read(state, source, lookup) {
            Read::Value(v) => {
                outputs.insert(name.clone(), v);
            }
            Read::Missing(reason) => {
                outputs.insert(name.clone(), Value::Null);
                missing.push(json!({"name": name, "reason": reason}));
            }
        }
    }
    let mut doc = json!({
        "state": state.name(),
        "outputs": outputs,
        "output_missing": missing,
    });
    while bytes_of(&doc) > limit {
        let biggest = doc["outputs"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (bytes_of(v), k.clone()))
            // 큰 것부터, 같은 크기면 이름 순.
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let Some((bytes, name)) = biggest else {
            break;
        };
        doc["outputs"][&name] = Value::Null;
        if let Some(list) = doc["output_missing"].as_array_mut() {
            list.push(json!({"name": name, "reason": "too_large", "bytes": bytes}));
        }
    }
    doc
}

/// 결과 문서의 크기 상한. v2 값 상한과 "memory 항목 상한 − 문서를 뺀 job 레코드" 중 작은 값이다.
/// `envelope` 는 결과 문서 없이 직렬화한 job 레코드의 크기다.
pub fn doc_limit(entry_max_bytes: u64, envelope: usize) -> usize {
    // `,"result":` 의 몫.
    let room = (entry_max_bytes as usize).saturating_sub(envelope + 16);
    room.min(MAX_VALUE_BYTES)
}
