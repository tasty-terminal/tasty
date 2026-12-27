//! task 실행 기록. 저장된 task 정의의 판 하나를 입력 값과 함께 요청받아 돈 것이다.
//!
//! 다른 실행을 기다리거나 가리키지 않고, 받은 입력이 그대로 값이며, 상태는 `ready` 에서 시작한다. 누가
//! 요청했는지는 적지 않는다.
//!
//! 저장 키는 `tasty.task_run.<실행 id>` 이고, 요청 키 색인 `tasty.task_run.key.<요청 키>` 가 실행 id 를
//! 가리킨다. 둘은 한 묶음으로 쓰고 한 묶음으로 지운다. 실행 id 는 `tr-` 로 시작하므로 두 이름은 겹치지
//! 않는다.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_memory::{MemoryStorage, MemoryValue, Scope};

use super::contract::{FailureStage, TASK_CONTRACT_V2, TaskContract, TaskFailure};
use super::types::{FieldSchema, TypeKind, TypeSchema};
use super::{Task, TaskCommand, TaskId, TaskState};
use crate::pool::{HeldRef, TakeRequest};
use crate::{AgentError, Result};

/// 실행 id 의 앞머리.
pub const RUN_ID_PREFIX: &str = "tr-";
const RUN_KEY_PREFIX: &str = "tasty.task_run.";
pub(super) const RUN_LIST_PREFIX: &str = "tasty.task_run.tr-";
const REQUEST_KEY_PREFIX: &str = "tasty.task_run.key.";
pub(super) const SUMMARY_KEY_PREFIX: &str = "tasty.task_run.summary.";
/// 실행 기록 envelope 의 형식 표지.
const RUN_RECORD_FORMAT: &str = "tasty.task_run/v1";
/// reduce 정의의 입력 필드. 합칠 레코드의 목록이다.
pub const REDUCE_RECORDS: &str = "records";

/// 요소 타입 입력 필드에 이을 풀 요소의 출처.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementOrigin {
    /// 풀에서 새로 받는다.
    Take(TakeRequest),
    /// 터미널이 받아 둔 요소.
    Held(HeldRef),
    /// 끝난 실행이 `field` 로 쥐고 있는 요소를 넘겨받는다.
    Handover { task_run: TaskId, field: String },
}

/// 실행이 무엇을 어떤 값으로 도는가. `retried` 와 `reopened` 말고는 요청이 정하고 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunOrigin {
    pub key: String,
    pub task_id: String,
    pub version: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub elements: BTreeMap<String, ElementOrigin>,
    /// 성공해도 풀에 돌려주지 않을 요소 필드.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// 실행할 수 없는 까닭. 있으면 회차를 시작하지 않고 이 실패로 끝낸다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<TaskFailure>,
    /// 끝났거나 결과를 알 수 없던 실행을 다시 연 적이 있다. 터미널이 준 요소는 그 전에 풀로 돌아갔으므로 다시
    /// 받지 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retried: bool,
    /// 이 실행을 `retry` 로 다시 연 횟수. 회차를 시작하지 않고 끝난 실행을 다시 열면 다음 회차의 id 가 그대로이므로,
    /// 다시 열리기 전에 읽은 task 를 이 값으로 가린다.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reopened: u32,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// 새 실행의 id.
pub fn new_run_id() -> TaskId {
    format!("{RUN_ID_PREFIX}{}", uuid::Uuid::new_v4().simple())
}

pub(super) fn run_key(id: &TaskId) -> Result<String> {
    crate::component_key(RUN_KEY_PREFIX, "task run id", id)
}

pub(super) fn summary_key(id: &TaskId) -> Result<String> {
    crate::component_key(SUMMARY_KEY_PREFIX, "task run id", id)
}

pub(super) fn request_key(key: &str) -> Result<String> {
    crate::component_key(REQUEST_KEY_PREFIX, "request key", key)
}

/// 저장된 정의에서 실행에 쓰는 것.
#[derive(Debug, Clone, PartialEq)]
pub struct RunDefinition {
    pub name: Option<String>,
    pub command: TaskCommand,
    pub metadata: Value,
    pub contract: TaskContract,
}

fn refusal(message: impl Into<String>, location: impl Into<String>) -> TaskFailure {
    TaskFailure {
        location: Some(location.into()),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

/// reduce 정의의 입력 타입.
fn reduce_input_schema() -> TypeSchema {
    TypeSchema::new(TypeKind::Object {
        fields: BTreeMap::from([(
            REDUCE_RECORDS.to_string(),
            FieldSchema {
                schema: super::contract::reduce_all_record_list_schema(),
                optional: false,
                default: None,
            },
        )]),
    })
}

impl RunDefinition {
    /// 사용자가 적은 정의의 내용을 읽는다.
    pub fn read(content: &Value) -> std::result::Result<Self, TaskFailure> {
        Self::of(crate::task_def::read_written(content))
    }

    /// 배치를 맡기는 실행으로 바꾼 내용([`super::placed::rewrite`])까지 읽는다.
    pub fn read_runnable(content: &Value) -> std::result::Result<Self, TaskFailure> {
        Self::of(crate::task_def::read_content(content))
    }

    fn of(
        read: std::result::Result<crate::task_def::TaskSpec, crate::task_def::TaskDefError>,
    ) -> std::result::Result<Self, TaskFailure> {
        let failed = |e: crate::task_def::TaskDefError| match e {
            crate::task_def::TaskDefError::Invalid { reason, location } => {
                refusal(reason.to_string(), location)
            }
            other => refusal(other.to_string(), ""),
        };
        let spec = read.map_err(failed)?;
        let input_schema = match &spec.command {
            TaskCommand::Reduce { .. } => Some(reduce_input_schema()),
            _ => spec.input_schema,
        };
        Ok(Self {
            name: spec.name,
            command: spec.command,
            metadata: spec.metadata,
            contract: TaskContract {
                contract_version: TASK_CONTRACT_V2,
                types: BTreeMap::new(),
                input_schema,
                output_schema: spec.output_schema,
                allowed_exit_codes: spec.allowed_exit_codes,
                merge_conflict: spec.merge_conflict,
                input_mapping: spec.input_mapping,
                preprocess: spec.preprocess,
                postprocess: spec.postprocess,
            },
        })
    }

    /// 이 정의에 필요한 것이 이 머신에 있는지 본다. 이 머신에서 돌릴 정의에만 묻는다.
    pub fn check_installed(&self) -> std::result::Result<(), TaskFailure> {
        match &self.command {
            TaskCommand::Agent { provider, .. } => super::agent::check_provider(provider)
                .map_err(|why| refusal(why, "/command/provider")),
            _ => Ok(()),
        }
    }

    /// 어느 머신에서도 실행할 수 없는 정의면 거절한다.
    fn check(&self, task_id: &str) -> std::result::Result<(), TaskFailure> {
        super::contract::check_contract(&self.contract, &self.command)?;
        super::binding::check_run_inputs(task_id, &self.contract, &self.command)
    }

    /// 끝난 실행에서 읽을 수 있는 세션 값의 타입. 세션을 쓰지 않거나 끝나면 닫는 정의는 없다.
    pub fn session(&self) -> Option<TypeSchema> {
        (matches!(self.command, TaskCommand::Agent { .. })
            && !super::agent::command_closes_session(&self.command))
        .then(super::agent::session_schema)
    }
}

/// 어느 머신에서 어떤 입력으로 요청해도 실행할 수 없는 정의면 거절한다. 설치 상태는 보지 않는다.
pub fn check_definition(
    task_id: &str,
    definition: &RunDefinition,
    record_limit: usize,
) -> std::result::Result<(), TaskFailure> {
    definition.check(task_id)?;
    let run = run_task(0, empty_origin(task_id), definition.clone(), 0);
    super::record_limit::check(&run, "the request", record_limit).map_err(|why| refusal(why, ""))
}

/// 배치를 맡기면 원래 내용이 그대로 있어도 기록이 커진다. 어떤 입력으로 요청해도 맡기는 실행의 기록이 상한을
/// 넘으면 거절한다. 이 머신이 직접 돌리는 내용은 [`check_definition`] 이 본 그대로다.
pub fn check_placed(
    task_id: &str,
    content: &Value,
    record_limit: usize,
) -> std::result::Result<(), TaskFailure> {
    let mut origin = empty_origin(task_id);
    match super::placed::rewrite(content, &mut origin, false)? {
        Some(placed) => {
            let placed = RunDefinition::read_runnable(&placed)?;
            check_definition(task_id, &placed, record_limit)
        }
        None => Ok(()),
    }
}

/// 여러 task 를 한 머신에 맡기는 실행 하나의 기록이 상한을 넘으면 거절한다. `definition` 과 `tasks` 는
/// [`super::placed::bundle`] 과 같다. 입력의 값은 세지 않는다.
pub fn check_bundle(
    definition: &Value,
    tasks: &BTreeMap<String, super::placed::BundleTask>,
    record_limit: usize,
) -> std::result::Result<(), TaskFailure> {
    let (inputs, elements) = (serde_json::json!({}), BTreeSet::new());
    let content = super::placed::bundle(definition.clone(), tasks, inputs, &elements)?;
    check_definition("", &RunDefinition::read_runnable(&content)?, record_limit)
}

fn empty_origin(task_id: &str) -> RunOrigin {
    RunOrigin {
        key: String::new(),
        task_id: task_id.to_string(),
        version: String::new(),
        input: Value::Null,
        elements: BTreeMap::new(),
        keep: Vec::new(),
        refused: None,
        retried: false,
        reopened: 0,
    }
}

/// 요청을 실행 기록으로 만든다. 저장하지는 않는다. 실행할 수 없는 정의면 그 까닭을 기록에 남기고
/// (`refused`), 러너가 그것으로 실패시킨다.
pub fn new_run(
    workspace_id: u32,
    mut origin: RunOrigin,
    definition: std::result::Result<RunDefinition, TaskFailure>,
    now_ms: u64,
    record_limit: usize,
) -> Task {
    let checked = definition.and_then(|found| {
        found.check(&origin.task_id)?;
        found.check_installed()?;
        Ok(found)
    });
    let mut task = match checked {
        Ok(found) => run_task(workspace_id, origin.clone(), found, now_ms),
        Err(why) => {
            origin.refused = Some(why);
            return run_task(workspace_id, origin, no_definition(), now_ms);
        }
    };
    if let Err(why) = super::record_limit::check(&task, "the request", record_limit) {
        origin.refused = Some(refusal(why, ""));
        origin.input = Value::Null;
        origin.elements.clear();
        origin.keep.clear();
        let id = task.id;
        task = run_task(workspace_id, origin, no_definition(), now_ms);
        task.id = id;
    }
    task
}

/// 정의를 쓸 수 없는 실행의 자리를 채우는 정의. 실행되지 않는다.
fn no_definition() -> RunDefinition {
    RunDefinition {
        name: None,
        command: TaskCommand::Run {
            command: Vec::new(),
            cwd: None,
        },
        metadata: Value::Null,
        contract: TaskContract {
            contract_version: TASK_CONTRACT_V2,
            types: BTreeMap::new(),
            input_schema: None,
            output_schema: None,
            allowed_exit_codes: None,
            merge_conflict: None,
            input_mapping: None,
            preprocess: None,
            postprocess: None,
        },
    }
}

fn run_task(workspace_id: u32, origin: RunOrigin, found: RunDefinition, now_ms: u64) -> Task {
    Task {
        id: new_run_id(),
        workspace_id,
        name: found.name.unwrap_or_else(|| origin.task_id.clone()),
        command: found.command,
        state: TaskState::Ready,
        created_at: now_ms,
        started_at: None,
        finished_at: None,
        result: None,
        metadata: found.metadata,
        contract: found.contract,
        typed_result: None,
        input_snapshot: None,
        accepted: None,
        report_token: None,
        attempt: None,
        unconfirmed: Vec::new(),
        run: Box::new(origin),
    }
}

/// 저장할 envelope.
pub(super) fn encode(task: &Task) -> Result<Value> {
    Ok(serde_json::json!({
        "record_format": RUN_RECORD_FORMAT,
        "task": serde_json::to_value(task)?,
    }))
}

pub(super) fn decode(value: MemoryValue, label: &str) -> Result<Task> {
    let unreadable =
        |why: String| AgentError::UnreadableRecord(format!("task run entry {label} {why}"));
    let MemoryValue::Json(mut value) = value else {
        return Err(unreadable("is not json".into()));
    };
    let format = value.get("record_format").and_then(Value::as_str);
    if format != Some(RUN_RECORD_FORMAT) {
        return Err(unreadable(format!(
            "has unsupported record_format {format:?} (supported: {RUN_RECORD_FORMAT})"
        )));
    }
    Ok(serde_json::from_value(value["task"].take())?)
}

/// 저장소에서 실행 기록 하나를 읽는다.
pub(super) fn read(mem: &dyn MemoryStorage, id: &TaskId) -> Result<Option<(Task, u64)>> {
    match mem.get(&Scope::Global, &run_key(id)?)? {
        Some(entry) => decode(entry.value, id).map(|task| Some((task, entry.version))),
        None => Ok(None),
    }
}

#[cfg(test)]
#[path = "tests/task_run_tests.rs"]
mod tests;
