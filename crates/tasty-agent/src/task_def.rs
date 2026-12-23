//! task 정의 — task 하나가 하는 일과 그 입출력 규칙.
//!
//! 정의는 `name`, `command`, 입력·출력 규칙(`input_schema`·`output_schema`·`input_mapping`·
//! `allowed_exit_codes`·`merge_conflict`·`preprocess`·`postprocess`), `metadata`, 그리고 어디서 돌 수
//! 있는지(`local`·`labels`)만 갖는다. 다른 task 를 가리키는 값은 없고 타입을 이름으로 쓰지도 않는다. 값이
//! 어디서 오는지와 무엇 다음에 도는지는 실행을 요청하는 쪽이 정한다.
//!
//! 내용에서 판 id 를 만든다([`version_id`]). 같은 내용은 같은 판이고, 판은 고쳐 쓰지 않는다. 파일로
//! 두는 자리는 [`files`] 다.

pub mod files;
mod spec;

use std::fmt;

use serde_json::Value;
use sha2::{Digest, Sha256};
pub(crate) use spec::TaskSpec;

use crate::task::TaskCommand;
use crate::task::placed::RUN_METHOD;
use crate::task::types::{TypeDefs, TypeErrorKind};
use spec::command_unread_key;

/// task 정의가 갖는 키.
const CONTENT_KEYS: [&str; 12] = [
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
    "local",
    "labels",
];
/// 어디서 돌 수 있는지를 적는 키. 하는 일과 입출력 규칙에는 들지 않는다.
const PLACEMENT_KEYS: [&str; 2] = ["local", "labels"];
/// 내용에서 만든 task id 의 앞머리. 뒤에 판 id 가 붙는다.
pub const CONTENT_ID_PREFIX: &str = "t-";
/// task id 의 길이 상한. id 는 폴더 이름이 된다.
pub const MAX_TASK_ID_LEN: usize = 64;
/// 판 id 의 길이(16진수 글자 수). SHA-256 의 앞 16바이트다.
pub const VERSION_ID_LEN: usize = 32;
/// 내용이 task 정의가 아닌 까닭. 화면에 보일 문구는 부르는 쪽이 정하고, [`fmt::Display`] 는 로그와
/// 시험에 쓰는 영어다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// JSON object 가 아니다.
    NotObject,
    /// `reduce` 의 입력 타입은 정해져 있다.
    ReduceInputType,
    /// 정의에 없는 키다.
    UnknownKey(String),
    /// `metadata` 가 object 가 아니다.
    MetadataNotObject,
    /// 타입을 이름으로만 적었다.
    TypeNameOnly(String),
    /// 형식을 읽는 쪽(JSON 형식, 타입 검사)이 낸 상세.
    Detail(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotObject => write!(f, "must be a JSON object"),
            Self::ReduceInputType => {
                write!(f, "a reduce task takes {{records}}; drop input_schema")
            }
            Self::UnknownKey(key) => write!(f, "unknown field `{key}`"),
            Self::MetadataNotObject => write!(f, "metadata must be an object"),
            Self::TypeNameOnly(name) => write!(f, "type '{name}' is only a name"),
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

/// 내용이 사용자가 적을 수 있는 task 정의인지 본다.
pub fn check(content: &Value) -> Result<(), TaskDefError> {
    read_written(content).map(drop)
}

/// 사용자가 적은 내용을 검사하고 읽는다. 다른 머신에 맡기는 메서드는 실행을 요청받은 쪽만 만든다. 정의에 적은 것을
/// 받으면 `local` 인 workflow 의 task 도 다른 머신에서 돈다.
pub(crate) fn read_written(content: &Value) -> Result<TaskSpec, TaskDefError> {
    let spec = read_content(content)?;
    match &spec.command {
        TaskCommand::Custom { ipc_method, .. } if ipc_method == RUN_METHOD => {
            let reason = format!("'{RUN_METHOD}' cannot be called by a task definition");
            Err(invalid(Refusal::Detail(reason), "/command/ipc_method"))
        }
        _ => Ok(spec),
    }
}

/// 내용을 검사하고 읽는다. 배치를 맡기는 실행으로 바꾼 내용도 받는다.
pub(crate) fn read_content(content: &Value) -> Result<TaskSpec, TaskDefError> {
    if !content.is_object() {
        return Err(invalid(Refusal::NotObject, ""));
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
    let reduces = content.pointer("/command/kind").and_then(Value::as_str) == Some("reduce");
    if reduces && content.get("input_schema").is_some() {
        return Err(invalid(Refusal::ReduceInputType, "/input_schema"));
    }
    check_place(content)?;
    let mut read = content.clone();
    if let Some(fields) = read.as_object_mut() {
        fields.retain(|key, _| !PLACEMENT_KEYS.contains(&key.as_str()));
    }
    let spec = serde_json::from_value::<TaskSpec>(read)
        .map_err(|e| invalid(Refusal::Detail(e.to_string()), ""))?;
    // 이름 있는 타입은 이 정의 밖에 선언되므로 여기서 풀 수 없다.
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
    if let Some((location, message)) = content.get("command").and_then(command_unread_key) {
        return Err(invalid(
            Refusal::Detail(message),
            format!("/command{location}"),
        ));
    }
    let metadata = content.get("metadata").unwrap_or(&Value::Null);
    if !(metadata.is_null() || metadata.is_object()) {
        return Err(invalid(Refusal::MetadataNotObject, "/metadata"));
    }
    Ok(spec)
}

/// `local` 은 이 task 를 제출받은 머신에서만 돌린다는 선언이고 `labels` 는 다른 머신을 고르는 조건이라 함께
/// 쓰지 않는다. `labels` 의 모양은 머신을 고르는 규칙이 본다.
fn check_place(content: &Value) -> Result<(), TaskDefError> {
    let local = match content.get("local") {
        None => false,
        Some(Value::Bool(local)) => *local,
        Some(_) => {
            let reason = Refusal::Detail("'local' must be true or false".into());
            return Err(invalid(reason, "/local"));
        }
    };
    if local && content.get("labels").is_some() {
        let reason = "'labels' choose a machine and do not apply to a local task";
        return Err(invalid(Refusal::Detail(reason.into()), "/labels"));
    }
    Ok(())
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
