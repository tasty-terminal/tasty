//! task 정의 — task 하나가 하는 일과 그 입출력 규칙.
//!
//! 정의는 `name`, `command`, 입력·출력 규칙(`input_schema`·`output_schema`·`input_mapping`·
//! `allowed_exit_codes`·`merge_conflict`·`preprocess`·`postprocess`), `metadata`, 그리고 어디서 돌지
//! (`placement`·`labels`)만 갖는다. 다른 task, workflow, workspace 를 가리키는 값은 없고,
//! 타입을 이름으로 쓰지도 않는다([`named_types`] 가 이름을 풀어 적는다). 값이 어디서
//! 오는지와 무엇 다음에 도는지는 task 를 쓰는 workflow 정의가 적는다.
//!
//! 내용에서 판 id 를 만든다([`version_id`]). 같은 내용은 같은 판이고, 판은 고쳐 쓰지 않는다. 파일로
//! 두는 자리는 [`files`] 다.

pub mod files;
pub mod named_types;

use std::fmt;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::task::types::{TypeDefs, TypeErrorKind};
use crate::task::{GraphTaskSpec, command_unread_key};

/// task 정의가 갖는 키. workflow 정의의 자리에 직접 적은 task 에서 이 키들이 정의의 내용이다.
pub const CONTENT_KEYS: [&str; 12] = [
    "name",
    "command",
    "input_schema",
    "output_schema",
    "input_mapping",
    "allowed_exit_codes",
    "merge_conflict",
    "preprocess",
    "postprocess",
    "metadata",
    "placement",
    "labels",
];
/// 어디서 돌지를 정하는 키. 제출 때 배치 규칙이 읽고 검사하므로 여기서는 모양을 보지 않는다.
const PLACEMENT_KEYS: [&str; 2] = ["placement", "labels"];
/// 내용에서 만든 task id 의 앞머리. 뒤에 판 id 가 붙는다.
pub const CONTENT_ID_PREFIX: &str = "t-";
/// task id 의 길이 상한. id 는 폴더 이름이 된다.
pub const MAX_TASK_ID_LEN: usize = 64;
/// 판 id 의 길이(16진수 글자 수). SHA-256 의 앞 16바이트다.
pub const VERSION_ID_LEN: usize = 32;
/// 엔진이 task 에 적는 metadata 키. 정의에는 쓸 수 없다.
const ENGINE_METADATA_KEYS: [&str; 4] = ["workflow_run", "workflow_job", "workflow", "fallback_of"];

/// 내용이 task 정의가 아닌 까닭. 화면에 보일 문구는 부르는 쪽이 정하고, [`fmt::Display`] 는 로그와
/// 시험에 쓰는 영어다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// JSON object 가 아니다.
    NotObject,
    /// 하위 workflow 호출은 다른 workflow 를 가리킨다.
    NamesWorkflow,
    /// `reduce` 가 읽을 task 를 적었다(`inputs`).
    NamesTasks,
    /// `reduce` 의 입력 타입은 정해져 있다.
    ReduceInputType,
    /// 다른 task 의 세션을 쓰는 agent task 다.
    NamesTaskSession,
    /// 정의에 없는 키다.
    UnknownKey(String),
    /// `metadata` 가 object 가 아니다.
    MetadataNotObject,
    /// 엔진이 적는 metadata 키다.
    EngineMetadata(String),
    /// 타입을 이름으로만 적었다.
    TypeNameOnly(String),
    /// `ref` 옆에 적을 수 없는 키다.
    BesideRef(String),
    /// `types` 에 없는 타입 이름이다.
    UndeclaredType(String),
    /// 자기 자신을 품는 타입이다.
    RecursiveType(String),
    /// 형식을 읽는 쪽(JSON 형식, 타입 검사)이 낸 상세.
    Detail(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotObject => write!(f, "must be a JSON object"),
            Self::NamesWorkflow => write!(f, "a workflow call names another workflow"),
            Self::NamesTasks => write!(f, "a reduce task names the tasks it reads"),
            Self::ReduceInputType => {
                write!(f, "a reduce task takes {{records}}; drop input_schema")
            }
            Self::NamesTaskSession => {
                write!(f, "a session taken from another task names that task")
            }
            Self::UnknownKey(key) => write!(f, "unknown field `{key}`"),
            Self::MetadataNotObject => write!(f, "metadata must be an object"),
            Self::EngineMetadata(key) => write!(f, "metadata.{key} is set by the engine"),
            Self::TypeNameOnly(name) => write!(f, "type '{name}' is only a name"),
            Self::BesideRef(key) => write!(f, "'{key}' cannot be set beside 'ref'"),
            Self::UndeclaredType(name) => write!(f, "type '{name}' is not declared in 'types'"),
            Self::RecursiveType(name) => write!(f, "type '{name}' contains itself"),
            Self::Detail(detail) => write!(f, "{detail}"),
        }
    }
}

/// task 정의를 다루다 난 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskDefError {
    /// 내용이 task 정의가 아니다. `location` 은 내용 안의 위치(JSON Pointer)다.
    Invalid { reason: Refusal, location: String },
    /// task id 로 쓸 수 없는 글이다.
    BadId(String),
    /// 내용에서 만든 id 의 모양인데 그 내용의 id 가 아니다.
    IdNotOfContent { given: String, expected: String },
    /// 그 id 의 정의(또는 그 판)가 없다.
    NotFound(String),
    /// 저장된 파일의 내용이 파일 이름의 판 id 와 맞지 않는다. 값은 파일 위치다.
    Altered(String),
    /// 파일을 읽거나 쓰지 못했다.
    Io(String),
}

impl fmt::Display for TaskDefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TaskDefError::Invalid { reason, location } if location.is_empty() => {
                write!(f, "invalid task definition: {reason}")
            }
            TaskDefError::Invalid { reason, location } => {
                write!(f, "invalid task definition at '{location}': {reason}")
            }
            TaskDefError::BadId(id) => write!(
                f,
                "invalid task id '{id}' (expected 1..={MAX_TASK_ID_LEN} of [a-z0-9_-])"
            ),
            TaskDefError::IdNotOfContent { given, expected } => write!(
                f,
                "task id '{given}' has the form of an id made from content, but this content \
                 makes '{expected}'"
            ),
            TaskDefError::NotFound(id) => write!(f, "no stored task definition matches '{id}'"),
            TaskDefError::Altered(path) => {
                write!(f, "{path}: the content does not match its version id")
            }
            TaskDefError::Io(message) => write!(f, "task definition file: {message}"),
        }
    }
}

impl std::error::Error for TaskDefError {}

fn invalid(reason: Refusal, location: impl Into<String>) -> TaskDefError {
    TaskDefError::Invalid {
        reason,
        location: location.into(),
    }
}

/// 내용이 다른 task 나 workflow 를 가리켜 task 정의가 될 수 없으면 그 까닭과 위치.
///
/// 하위 workflow 호출(`kind: workflow`), 읽을 task 를 적은 `reduce`(`inputs`), 다른 task 의 세션을 쓰는
/// agent task 가 그렇다. 이런 것은 workflow 정의의 자리에 남는다.
pub fn refers_elsewhere(content: &Value) -> Option<(Refusal, &'static str)> {
    let command = content.get("command")?;
    match command.get("kind").and_then(Value::as_str)? {
        "workflow" => Some((Refusal::NamesWorkflow, "/command")),
        "reduce" => command
            .get("inputs")
            .map(|_| (Refusal::NamesTasks, "/command")),
        "agent" => {
            let from_task =
                command.pointer("/session/kind").and_then(Value::as_str) == Some("from_task");
            from_task.then_some((Refusal::NamesTaskSession, "/command/session"))
        }
        _ => None,
    }
}

/// 내용이 task 정의인지 본다.
pub fn check(content: &Value) -> Result<(), TaskDefError> {
    read_content(content).map(drop)
}

/// 내용을 검사하고 읽는다. `reduce` 는 합칠 레코드를 입력으로 받으므로 `inputs` 가 빈 채로 읽힌다.
pub(crate) fn read_content(content: &Value) -> Result<GraphTaskSpec, TaskDefError> {
    if !content.is_object() {
        return Err(invalid(Refusal::NotObject, ""));
    }
    if let Some((why, location)) = refers_elsewhere(content) {
        return Err(invalid(why, location));
    }
    let fields = content.as_object().into_iter().flatten();
    for (key, _) in fields {
        if !CONTENT_KEYS.contains(&key.as_str()) {
            return Err(invalid(
                Refusal::UnknownKey(key.clone()),
                format!("/{}", key.replace('~', "~0").replace('/', "~1")),
            ));
        }
    }
    // 자리의 형식으로 읽어 본다. 자리에만 있는 키는 위에서 걸렀으므로 여기서 걸리는 것은 내용이다.
    let mut slot = content.clone();
    slot["id"] = Value::String("task".into());
    let reduces = content.pointer("/command/kind").and_then(Value::as_str) == Some("reduce");
    if reduces {
        if content.get("input_schema").is_some() {
            return Err(invalid(Refusal::ReduceInputType, "/input_schema"));
        }
        slot["command"]["inputs"] = Value::Array(Vec::new());
    }
    let command = slot.get("command").cloned();
    if let Some(fields) = slot.as_object_mut() {
        fields.retain(|key, _| !PLACEMENT_KEYS.contains(&key.as_str()));
    }
    let spec = serde_json::from_value::<GraphTaskSpec>(slot)
        .map_err(|e| invalid(Refusal::Detail(e.to_string()), ""))?;
    // 이름 있는 타입은 workflow 정의의 `types` 에 있으므로 task 정의 혼자서는 풀 수 없다.
    let schemas = [
        ("/input_schema", &spec.input_schema),
        ("/output_schema", &spec.output_schema),
    ];
    for (at, schema) in schemas {
        let Some(schema) = schema else { continue };
        if let Err(e) = TypeDefs::default().check_schema_at(schema, at) {
            let reason = match e.kind {
                TypeErrorKind::UnknownTypeRef => {
                    Refusal::TypeNameOnly(e.actual.trim_matches('"').to_string())
                }
                _ => Refusal::Detail(format!("expected {}, got {}", e.expected, e.actual)),
            };
            return Err(invalid(reason, e.path));
        }
    }
    if let Some((location, message)) = command.as_ref().and_then(command_unread_key) {
        return Err(invalid(
            Refusal::Detail(message),
            format!("/command{location}"),
        ));
    }
    let metadata = content.get("metadata").unwrap_or(&Value::Null);
    if !(metadata.is_null() || metadata.is_object()) {
        return Err(invalid(Refusal::MetadataNotObject, "/metadata"));
    }
    if let Some(key) = ENGINE_METADATA_KEYS
        .iter()
        .find(|key| metadata.get(**key).is_some())
    {
        return Err(invalid(
            Refusal::EngineMetadata((*key).to_string()),
            format!("/metadata/{key}"),
        ));
    }
    Ok(spec)
}

/// 키를 정렬한 JSON 글. 같은 내용은 키를 적은 순서와 관계없이 같은 글이 된다.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// 내용의 판 id. 키를 정렬한 JSON 글의 SHA-256 앞 16바이트를 16진수로 적은 것이다.
pub fn version_id(content: &Value) -> String {
    let mut text = String::new();
    canonical(content, &mut text);
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .take(VERSION_ID_LEN / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// id 를 받지 않고 저장하는 내용의 task id. 내용이 같으면 같은 id 다.
pub fn content_id(content: &Value) -> String {
    format!("{CONTENT_ID_PREFIX}{}", version_id(content))
}

/// task id 로 쓸 수 있는가.
pub fn valid_task_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_TASK_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 판 id 의 모양인가.
pub fn valid_version_id(version: &str) -> bool {
    version.len() == VERSION_ID_LEN
        && version
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 내용에서 만든 id 의 모양인가.
fn has_content_id_form(id: &str) -> bool {
    id.strip_prefix(CONTENT_ID_PREFIX)
        .is_some_and(valid_version_id)
}

/// 저장할 task id 를 정한다. 주지 않으면 내용에서 만든다. 내용에서 만든 id 의 모양을 한 id 는 그
/// 내용의 id 일 때만 받는다. 그래야 그 모양의 id 가 늘 한 내용을 가리킨다.
pub fn id_for(given: Option<&str>, content: &Value) -> Result<String, TaskDefError> {
    let expected = content_id(content);
    let Some(given) = given else {
        return Ok(expected);
    };
    if !valid_task_id(given) {
        return Err(TaskDefError::BadId(given.to_string()));
    }
    if has_content_id_form(given) && given != expected {
        return Err(TaskDefError::IdNotOfContent {
            given: given.to_string(),
            expected,
        });
    }
    Ok(given.to_string())
}

#[cfg(test)]
#[path = "tests/task_def_tests.rs"]
mod tests;
