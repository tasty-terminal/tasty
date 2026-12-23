//! task 정의의 JSON 형식.

use serde::Deserialize;
use serde_json::Value;

use crate::task::TaskCommand;
use crate::task::binding::InputMapping;
use crate::task::contract::MergeConflict;
use crate::task::postprocess::PostprocessSpec;
use crate::task::preprocess::PreprocessSpec;
use crate::task::types::TypeSchema;

/// 어디서 돌 수 있는지(`local`·`labels`)를 뺀 정의의 내용.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskSpec {
    #[serde(default)]
    pub name: Option<String>,
    pub command: TaskCommand,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub input_schema: Option<TypeSchema>,
    #[serde(default)]
    pub output_schema: Option<TypeSchema>,
    #[serde(default)]
    pub input_mapping: Option<InputMapping>,
    #[serde(default)]
    pub allowed_exit_codes: Option<Vec<i32>>,
    #[serde(default)]
    pub merge_conflict: Option<MergeConflict>,
    #[serde(default)]
    pub preprocess: Option<PreprocessSpec>,
    #[serde(default)]
    pub postprocess: Option<PostprocessSpec>,
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// `command` 에서 읽는 쪽이 쓰지 않는 키의 위치(`command` 기준 JSON Pointer)와 거절 문구. 저장된
/// 기록도 같은 타입으로 읽으므로 serde 는 모르는 키를 무시한다.
///
/// 값을 아무 타입도 받지 않을 표지 object 로 바꿔도 읽힌 결과가 같으면 그 키는 읽히지 않은 것이다.
/// 쓰는 키는 오류가 나거나(타입이 다름) 결과가 달라진다(`params` 같은 JSON 값 필드).
pub(super) fn command_unread_key(command: &Value) -> Option<(String, String)> {
    let original: TaskCommand = serde_json::from_value(command.clone()).ok()?;
    let marker = serde_json::json!({ "\u{0}tasty-unread-key-probe": null });
    let mut objects = Vec::new();
    collect_objects(command, "", &mut objects);
    objects.into_iter().find_map(|at| {
        let keys: Vec<String> = command.pointer(&at)?.as_object()?.keys().cloned().collect();
        keys.into_iter().find_map(|key| {
            let mut probe = command.clone();
            *probe.pointer_mut(&at)?.get_mut(&key)? = marker.clone();
            let unread =
                serde_json::from_value::<TaskCommand>(probe).is_ok_and(|read| read == original);
            unread.then(|| (format!("{at}/{}", escape(&key)), unknown_field(&key)))
        })
    })
}

/// 모르는 키의 거절 문구. 명령의 `workspace_id` 는 없어진 키라 그 까닭을 함께 알린다.
fn unknown_field(key: &str) -> String {
    if key == "workspace_id" {
        return "unknown field `workspace_id`: a command names no workspace, every task runs in \
                the workflow workspace of the host"
            .into();
    }
    format!("unknown field `{key}`")
}

/// `value` 안의 모든 object 의 위치. 바깥 object 가 앞에 온다.
fn collect_objects(value: &Value, at: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            out.push(at.to_string());
            for (key, child) in map {
                collect_objects(child, &format!("{at}/{}", escape(key)), out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                collect_objects(child, &format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}
