//! 머신 네트워크에 배치를 맡기는 실행.
//!
//! 실행을 요청하는 쪽이 이 머신에서 돌릴지를 정한다. 이 머신에서 돌린다고 하면 runner 가 바로 돌린다.
//! 아니면 `run` 과 `agent` 는 머신 가운데 하나를 골라 그 머신에 맡기고 출력만 돌려받으며, `reduce` 는 이
//! 머신이 직접 돌린다. 정의의 `labels` 는 고를 머신이 모두 가져야 하는 라벨이다.
//!
//! 여기서는 요청받은 실행 하나의 내용을 고쳐 쓴다. 배치를 맡기는 실행은 custom([`RUN_METHOD`])으로
//! 바뀌고, 원래 내용은 그 params 안에 "그 task 하나만 돌리는 제출"로 들어간다. 입력과 출력의 타입은
//! 이 머신의 실행에 남으므로 검증은 다른 실행과 같다. 자원 요청(`metadata.resources`)은 맡은 머신이
//! 판정하도록 내용과 함께 넘어간다. 풀에서 새로 받는 요소는 맡은 머신의 풀에서 받고, 앞 실행이나
//! 터미널이 넘긴 요소는 이 머신의 실행이 쥔 채 그 문서만 값으로 넘긴다.
//!
//! 같은 머신에서 돌아야 하는 task 여럿은 정의 하나로 묶어 맡긴다([`bundle`]). 그 정의와 입력은 부르는 쪽이
//! 만들고, 여기서는 task 의 내용을 채운다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::contract::{FailureCode, FailureStage, TaskFailure};
use super::task_run::{ElementOrigin, RunOrigin};
use super::{Task, TaskCommand};

/// 배치를 맡기는 실행이 부르는 IPC 메서드 이름. runner 가 이 이름을 보고 IPC 를 부르는 대신 머신을
/// 골라 맡긴다.
pub const RUN_METHOD: &str = "machines.run";
/// 맡은 머신에 내는 제출에서 그 task 의 이름.
pub const REMOTE_TASK: &str = "task";
/// 그 제출의 결과에서 task 출력이 실리는 이름.
pub const REMOTE_TASK_OUTPUT: &str = "output";
/// 바로 받을 수 있을 때만 받으라는 metadata 표지와 그 값.
pub const ADMISSION_KEY: &str = "workflow_admission";
pub const ADMISSION_TRY: &str = "try";
const KEY_PREFIX: &str = "placed:";

/// 회차 `attempt` 를 맡기는 제출의 멱등 키. `nonce` 는 다른 Tasty 의 같은 회차 id 와 구분하는 값이다. 다시 고를
/// 때는 부르는 쪽이 뒤에 `:` 과 시각을 붙인다.
pub fn submission_key(attempt: &str, nonce: u128) -> String {
    format!("{KEY_PREFIX}{attempt}:{nonce:032x}")
}

/// [`submission_key`] 로 낸 제출이면 그것을 맡긴 task 실행의 id.
pub fn placed_task_run(request_key: &str) -> Option<&str> {
    let (attempt, _) = request_key.strip_prefix(KEY_PREFIX)?.split_once(':')?;
    let (task_run, _) = attempt.rsplit_once('#')?;
    Some(task_run)
}

fn refused(message: impl Into<String>, location: impl Into<String>) -> TaskFailure {
    TaskFailure {
        location: Some(location.into()),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

/// 바로 받을 수 있을 때만 받기로 한 정의인가.
pub fn wants_immediate_admission(metadata: &Value) -> bool {
    metadata.get(ADMISSION_KEY).and_then(Value::as_str) == Some(ADMISSION_TRY)
}

fn command_kind(content: &Value) -> Option<&str> {
    content.pointer("/command/kind")?.as_str()
}

fn labels_of(content: &Value) -> Result<Vec<Value>, TaskFailure> {
    match content.get("labels") {
        None => Ok(Vec::new()),
        Some(Value::Array(labels)) if labels.iter().all(Value::is_string) => Ok(labels.clone()),
        Some(_) => Err(refused(
            "'labels' must be a list of label strings",
            "/labels",
        )),
    }
}

/// 맡은 머신이 낼 출력의 타입. 적은 것이 있으면 그것이고, 없으면 그 머신에서와 같은 기본값이다.
fn output_schema(content: &Value) -> Value {
    if let Some(schema) = content.get("output_schema") {
        return schema.clone();
    }
    match content.get("postprocess") {
        Some(post) if post.pointer("/stdout/format") == Some(&json!("text")) => {
            json!({"type": "string"})
        }
        Some(_) => json!({"type": "json"}),
        // 후처리가 없으면 run 은 종료 코드, agent 는 마지막 답변이다.
        None if command_kind(content) == Some("agent") => json!({"type": "string"}),
        None => json!({"type": "int64"}),
    }
}

/// 실행을 만든 머신에 매이지 않은 workflow 에서 task 가 도는 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// 실행을 만든 머신이 직접 돌린다.
    Here,
    /// 머신을 골라 맡긴다. `session` 은 이어받을 세션이 있는 입력의 위치다. 그 세션을 연 task 와 함께 맡겨야
    /// 한다([`bundle`]).
    Away { session: Option<String> },
}

/// 배치를 맡기는 agent 의 세션을 검사하고, 이어받을 세션이 있는 입력의 위치를 돌려준다. 맡은 머신에는 이 머신의
/// surface 가 없으므로, 부모 surface 를 적지 않은 새 세션과 입력으로 받은 세션만 받는다.
fn check_agent_session(content: &Value) -> Result<Option<String>, TaskFailure> {
    let session = content.pointer("/command/session");
    let kind = session.and_then(|s| s.get("kind")).and_then(Value::as_str);
    if kind == Some("from_input") {
        let pointer = session
            .and_then(|s| s.get("pointer"))
            .and_then(Value::as_str);
        return Ok(Some(pointer.unwrap_or_default().to_string()));
    }
    if kind != Some("new") {
        return Err(refused(
            "an agent task placed on the network opens a new session (session kind \"new\") or \
             continues the session of an earlier task (session kind \"from_input\")",
            "/command/session",
        ));
    }
    if session.is_some_and(|s| s.get("parent_surface").is_some()) {
        return Err(refused(
            "an agent task placed on the network cannot name a parent_surface of this machine",
            "/command/session/parent_surface",
        ));
    }
    Ok(None)
}

/// 입력 필드의 타입. 입력이 없으면 비어 있다.
fn input_fields(content: &Value) -> Result<Map<String, Value>, TaskFailure> {
    let Some(schema) = content.get("input_schema") else {
        return Ok(Map::new());
    };
    match schema.get("fields").and_then(Value::as_object) {
        Some(fields) if schema.get("type") == Some(&json!("object")) => Ok(fields.clone()),
        _ => Err(refused(
            "a task placed on the network takes an object input_schema or none",
            "/input_schema",
        )),
    }
}

/// 이 머신에 매이지 않은 workflow 에서 그 내용이 도는 곳. `run` 과 `agent` 는 고른 머신에 맡기고 `reduce` 는
/// 실행을 만든 머신이 직접 돌린다. 둘 수 없는 내용이면 까닭이다.
pub fn placeable(content: &Value) -> Result<Placement, TaskFailure> {
    if content.get("local") == Some(&json!(true)) {
        return Err(refused(
            "a local task needs a workflow with \"local\": true",
            "/local",
        ));
    }
    labels_of(content)?;
    let session = match command_kind(content) {
        Some("reduce") => return Ok(Placement::Here),
        Some("run") => None,
        Some("agent") => check_agent_session(content)?,
        _ => {
            return Err(refused(
                "only run, agent and reduce tasks can leave this machine; any other kind needs a \
                 workflow with \"local\": true",
                "/command/kind",
            ));
        }
    };
    input_fields(content)?;
    Ok(Placement::Away { session })
}

/// 맡은 머신에서 새 세션을 여는 내용이면 그 종류(provider).
fn opened_session(content: &Value) -> Option<&str> {
    if command_kind(content) != Some("agent") || check_agent_session(content) != Ok(None) {
        return None;
    }
    content.pointer("/command/provider")?.as_str()
}

/// 맡은 머신이 갖춰야 하는 것. `pools` 는 요소를 새로 받을 풀이고, `now` 는 맡기자마자 도는가다. 새로 열 세션은
/// 종류만 싣는다. 세션 하나의 몫은 머신마다 달라 그 머신이 더한다.
pub fn needs(content: &Value, pools: &BTreeSet<String>, now: bool) -> Result<Value, TaskFailure> {
    let mut needs = json!({ "labels": labels_of(content)?, "now": now });
    if let Some(resources) = content.pointer("/metadata/resources") {
        needs["resources"] = resources.clone();
    }
    if let Some(kind) = opened_session(content) {
        needs["session"] = json!(kind);
    }
    // 고르는 쪽이 후보를 거르는 데 쓴다: 그 머신에 있어야 하는 풀.
    if !pools.is_empty() {
        needs["pools"] = json!(pools);
    }
    Ok(needs)
}

/// 맡은 머신이 돌릴 내용. `values` 는 요소 대신 그 내용을 값으로 받는 입력 필드다. `at_once` 면 맡은 머신은 받을
/// 수 있을 때만 받는다. 못 받으면 고르는 쪽이 다른 머신을 보거나 기다린다.
fn carried(
    content: &Value,
    values: &BTreeSet<String>,
    at_once: bool,
) -> Result<Value, TaskFailure> {
    let mut remote = content.clone();
    let Some(map) = remote.as_object_mut() else {
        return Err(refused("a task must be an object", ""));
    };
    map.remove("local");
    map.remove("labels");
    let mut metadata = match map.remove("metadata") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(metadata)) => metadata,
        Some(_) => return Err(refused("'metadata' must be an object", "/metadata")),
    };
    metadata.remove(ADMISSION_KEY);
    if at_once {
        metadata.insert(ADMISSION_KEY.into(), json!(ADMISSION_TRY));
    }
    if !metadata.is_empty() {
        map.insert("metadata".into(), Value::Object(metadata));
    }
    for name in values {
        if let Some(field) = remote
            .pointer_mut("/input_schema/fields")
            .and_then(|fields| fields.get_mut(name))
        {
            *field = json!({"type": "json"});
        }
    }
    Ok(remote)
}

/// 끝나면 세션을 닫게 한다. 맡은 머신에 연 세션은 이 머신에서 이어 쓸 수 없다.
fn close_session(remote: &mut Value) {
    if let Some(session) = remote
        .pointer_mut("/command/session")
        .and_then(Value::as_object_mut)
    {
        session.insert("close_when_done".into(), json!(true));
    }
}

/// 배치를 맡기는 실행이면 이 머신에서 돌릴 내용으로 바꾼다. 새로 받을 요소는 `origin` 에서 빠져 맡은 머신에
/// 내는 제출로 옮겨 간다. `here` 면 이 머신에서 도는 실행이라 `local` 과 `labels` 를 보지 않는다. 이 머신에서
/// 도는 실행이면 `None` 이다.
pub fn rewrite(
    content: &Value,
    origin: &mut RunOrigin,
    here: bool,
) -> Result<Option<Value>, TaskFailure> {
    if here {
        return Ok(None);
    }
    match placeable(content)? {
        Placement::Here => Ok(None),
        Placement::Away { session: None } => place(content, origin).map(Some),
        // 세션은 그것을 연 머신에만 있다.
        Placement::Away { session: Some(_) } => Err(refused(
            "an agent task that continues a session is placed together with the task that opened it",
            "/command/session",
        )),
    }
}

/// [`placeable`] 을 지난 `run`·`agent` 의 내용을 바꾼다.
fn place(content: &Value, origin: &mut RunOrigin) -> Result<Value, TaskFailure> {
    let mut fields = input_fields(content)?;
    let elements = std::mem::take(&mut origin.elements);
    let (mut taken, mut bindings) = (BTreeSet::new(), Map::new());
    for (name, source) in elements {
        match source {
            ElementOrigin::Take(request) => {
                if origin.keep.contains(&name) {
                    return Err(refused(
                        format!(
                            "input '{name}' is taken on the machine that runs the task and goes \
                             back to that machine's pool; it cannot be handed on"
                        ),
                        format!("/input/{name}"),
                    ));
                }
                fields.remove(&name);
                taken.insert(request.take.clone());
                bindings.insert(name, json!(request));
            }
            held => {
                origin.elements.insert(name, held);
            }
        }
    }
    // 이 머신이 쥔 요소는 맡은 머신에서 일반 값이다.
    let held: BTreeSet<String> = origin.elements.keys().cloned().collect();
    let mut remote = carried(content, &held, true)?;
    if command_kind(content) == Some("agent") {
        close_session(&mut remote);
    }
    let mut inputs = Map::new();
    for name in fields.keys() {
        if let Some(field) = remote
            .pointer("/input_schema/fields")
            .and_then(|fields| fields.get(name))
        {
            inputs.insert(name.clone(), field.clone());
            bindings.insert(name.clone(), json!({"from_input": name}));
        }
    }

    let mut params = json!({
        "tasks": [needs(content, &taken, true)?],
        "definition": {
            "contract_version": 2,
            "inputs": inputs,
            "jobs": [{
                "id": REMOTE_TASK,
                "graph": {"tasks": [
                    {"id": REMOTE_TASK, "task": remote, "bindings": bindings},
                ]},
                "result": {REMOTE_TASK_OUTPUT: {"from_task": REMOTE_TASK}},
            }],
        },
    });
    // 고르는 쪽이 본다: 이 머신의 요소를 받은 입력. 하나라도 있으면 이 머신에서만 돈다.
    if !held.is_empty() {
        params["elements"] = json!(held);
    }

    let mut local = Map::new();
    if let Some(name) = content.get("name") {
        local.insert("name".into(), name.clone());
    }
    local.insert("output_schema".into(), output_schema(content));
    if fields.is_empty() {
        // 입력 타입을 적지 않은 실행의 입력은 unit 이다. 요청은 요소를 뺀 객체를 주므로 빈 객체가 남는다.
        if origin.input.as_object().is_some_and(Map::is_empty) {
            origin.input = Value::Null;
        }
    } else {
        local.insert(
            "input_schema".into(),
            json!({"type": "object", "fields": fields}),
        );
        // 해석한 입력 전체를 params 의 `input` 에 넣어 맡은 머신에 그대로 넘긴다.
        local.insert("input_mapping".into(), json!({"params": {"/input": ""}}));
    }
    local.insert(
        "command".into(),
        json!({"kind": "custom", "ipc_method": RUN_METHOD, "params": params}),
    );
    Ok(Value::Object(local))
}

/// 함께 맡길 task 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleTask {
    pub content: Value,
    /// 요소가 아니라 그 내용을 값으로 받는 입력 필드.
    pub values: BTreeSet<String>,
    /// 새로 요소를 받을 풀.
    pub pools: BTreeSet<String>,
    /// 세션을 이어받을 수 있는 앞 task.
    pub sessions: BTreeSet<String>,
    /// 맡기자마자 돈다.
    pub opens: bool,
    /// 이미 끝나 돌지 않는다.
    pub ended: bool,
}

/// `id` 가 쓴 세션을 더 이어받는 task 가 없고, 그 세션을 이어받은 길에 갈래도 없는가. 갈래가 있으면 다른
/// task 가 아직 그 세션을 쓰고 있을 수 있다.
fn last_in_session(tasks: &BTreeMap<String, BundleTask>, id: &str) -> bool {
    let readers = |of: &str| tasks.values().filter(|t| t.sessions.contains(of)).count();
    let mut left = vec![id];
    let mut allowed = 0;
    // 이어받는 연결에는 순환이 없다.
    while let Some(at) = left.pop() {
        if readers(at) > allowed {
            return false;
        }
        allowed = 1;
        left.extend(
            tasks
                .get(at)
                .into_iter()
                .flat_map(|t| &t.sessions)
                .map(String::as_str),
        );
    }
    true
}

/// 한 머신에 함께 맡길 task 들을, 배치를 맡기는 실행 하나의 내용으로 바꾼다. `definition` 은 맡은 머신에 낼 정의로,
/// 자리의 task 는 여기서 내용으로 채운다. `inputs` 는 그 제출의 입력이고, `elements` 는 이 머신의 실행이 쥐고 그
/// 문서만 입력에 더할 요소의 이름이다.
///
/// 맡긴 실행이 끝나면 이 실행은 성공이고 출력은 없다. task 마다의 결과는 맡은 머신의 보고에 있다.
pub fn bundle(
    mut definition: Value,
    tasks: &BTreeMap<String, BundleTask>,
    inputs: Value,
    elements: &BTreeSet<String>,
) -> Result<Value, TaskFailure> {
    let within = |id: &str, why: TaskFailure| TaskFailure {
        message: format!("task {id}: {}", why.message),
        ..why
    };
    let mut opening = tasks.values().filter(|task| task.opens);
    let one_opens = opening.next().is_some() && opening.next().is_none();
    let mut wanted = Vec::new();
    let slots = definition
        .pointer_mut("/jobs/0/graph/tasks")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| refused("the placed definition has no tasks", ""))?;
    for slot in slots {
        let Some(id) = slot["id"].as_str().map(str::to_string) else {
            continue;
        };
        let Some(task) = tasks.get(&id) else {
            continue;
        };
        placeable(&task.content).map_err(|why| within(&id, why))?;
        // 다른 task 의 명령이 돈 뒤에는 거절할 수 없으므로, 혼자 시작하는 task 만 받을 수 있을 때 받는다.
        let mut remote = carried(&task.content, &task.values, one_opens && task.opens)
            .map_err(|why| within(&id, why))?;
        if command_kind(&task.content) == Some("agent") && last_in_session(tasks, &id) {
            close_session(&mut remote);
        }
        slot["task"] = remote;
        if !task.ended {
            let needs = needs(&task.content, &task.pools, task.opens);
            wanted.push(needs.map_err(|why| within(&id, why))?);
        }
    }
    let ids: Vec<&str> = tasks.keys().map(String::as_str).collect();
    let mut params = json!({"tasks": wanted, "definition": definition, "inputs": inputs});
    let mut local = json!({"name": ids.join(", "), "output_schema": {"type": "unit"}});
    if !elements.is_empty() {
        params["elements"] = json!(elements);
        let fields = elements
            .iter()
            .map(|name| (name.clone(), json!({"type": "pool_element"})));
        let fields: Map<String, Value> = fields.collect();
        local["input_schema"] = json!({"type": "object", "fields": fields});
        local["input_mapping"] = json!({"params": {"/input": ""}});
    }
    local["command"] = json!({"kind": "custom", "ipc_method": RUN_METHOD, "params": params});
    Ok(local)
}

/// 여러 task 를 함께 맡긴 실행인가. `params` 는 [`RUN_METHOD`] 실행의 params 다. [`bundle`] 만 `inputs` 를 적는다.
pub fn is_bundle(params: &Value) -> bool {
    params.get("inputs").is_some()
}

/// 함께 맡긴 task 가운데 이 머신이 출력을 읽는 것.
pub fn read_outside(params: &Value) -> BTreeSet<String> {
    let slots = params.pointer("/definition/jobs/0/graph/tasks");
    let slots = slots.and_then(Value::as_array).into_iter().flatten();
    slots
        .filter(|slot| slot["read_outside"] == true)
        .filter_map(|slot| slot["id"].as_str().map(str::to_string))
        .collect()
}

/// 맡긴 실행이 맡은 머신에서 돌리는 task 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteTask {
    /// 맡은 머신에 낸 정의에서 그 자리의 id.
    pub id: String,
    pub command: TaskCommand,
    /// 출력이 종료 코드다.
    pub returns_exit_code: bool,
}

/// 배치를 맡기는 실행의 params. 다른 명령이면 없다.
pub fn params_of(command: &TaskCommand) -> Option<&Value> {
    match command {
        TaskCommand::Custom {
            ipc_method, params, ..
        } if ipc_method == RUN_METHOD => Some(params),
        _ => None,
    }
}

/// 맡긴 실행의 결과가 명령이 남긴 출력이 아니라 출력 값인가. 실패한 것만 출력을 돌려받는다.
pub fn returns_a_value(task: &Task) -> bool {
    let failed = task
        .typed_result
        .as_ref()
        .is_some_and(|r| r.error.is_some());
    params_of(&task.command).is_some() && !failed
}

/// 맡긴 task 의 실패 보고에서 어느 단계의 실패인지 싣는 칸. 값은 `{stage, code?, location?}` 이고, 나머지 칸은 명령이
/// 남긴 출력이다.
pub const FAILURE: &str = "failure";

/// 맡긴 task 의 실패 보고(`output`)를 `why` 의 실패와 명령이 남긴 출력으로 나눈다. 단계를 읽을 수 없으면 실행 단계다.
pub(super) fn failed_there(output: Option<&Value>, why: &str) -> (TaskFailure, Option<Value>) {
    let mut streams = output.and_then(Value::as_object).cloned();
    let said = streams.as_mut().and_then(|all| all.remove(FAILURE));
    let said = said.unwrap_or_default();
    let read = |key: &str| said.get(key).cloned().unwrap_or_default();
    let stage = serde_json::from_value(read("stage")).unwrap_or(FailureStage::Execution);
    let code: Option<FailureCode> = serde_json::from_value(read("code")).unwrap_or_default();
    let failure = TaskFailure {
        // 이 머신에서 그 코드는 아직 시작하지 않았다는 뜻이다.
        code: code.filter(|code| *code != FailureCode::AdmissionBusy),
        location: said["location"].as_str().map(str::to_string),
        ..TaskFailure::new(stage, why)
    };
    let streams = streams.filter(|streams| !streams.is_empty());
    (failure, streams.map(Value::Object))
}

/// 맡은 머신에서 도는 task. 정의에 적힌 순서다. `params` 는 [`RUN_METHOD`] 실행의 params 다.
pub fn remote_tasks(params: &Value) -> Vec<RemoteTask> {
    let slots = params.pointer("/definition/jobs/0/graph/tasks");
    let slots = slots.and_then(Value::as_array).into_iter().flatten();
    slots
        .filter_map(|slot| {
            let content = slot.get("task")?;
            let command = serde_json::from_value(content.get("command")?.clone()).ok()?;
            Some(RemoteTask {
                id: slot["id"].as_str()?.to_string(),
                returns_exit_code: matches!(command, TaskCommand::Run { .. })
                    && content.get("postprocess").is_none(),
                command,
            })
        })
        .collect()
}

/// 혼자 맡긴 task. 이 머신에서 도는 명령이거나 여럿을 함께 맡긴 실행이면 없다.
pub fn sole_task(command: &TaskCommand) -> Option<RemoteTask> {
    let params = params_of(command).filter(|params| !is_bundle(params))?;
    remote_tasks(params).pop()
}

/// 맡은 머신에 낼 제출 요청(`agent.workflow_submit` 의 params). `params` 는 [`RUN_METHOD`] 실행의
/// 해석된 params 다. 입력은 적어 둔 `inputs` 에 해석한 `input` 을 더한 것이다. 맡은 머신은 자기 workflow
/// workspace 에서 돌린다.
pub fn submission(params: &Value) -> Result<Value, String> {
    let definition = params
        .get("definition")
        .filter(|d| d.is_object())
        .cloned()
        .ok_or("the placed task has no definition")?;
    let slots = definition.pointer("/jobs/0/graph/tasks");
    let mut slots = slots.and_then(Value::as_array).into_iter().flatten();
    if !slots.any(|slot| slot.pointer("/task/command").is_some_and(Value::is_object)) {
        return Err("the placed task definition has no command".into());
    }
    let mut request = json!({ "workflow": definition });
    match (params.get("inputs"), params.get("input")) {
        (Some(written), input) => {
            let mut inputs = written.clone();
            if let (Some(inputs), Some(Value::Object(input))) = (inputs.as_object_mut(), input) {
                inputs.extend(input.clone());
            }
            request["inputs"] = inputs;
        }
        (None, Some(input)) => request["inputs"] = input.clone(),
        (None, None) => {}
    }
    Ok(request)
}

#[cfg(test)]
#[path = "tests/placed_tests.rs"]
mod tests;
