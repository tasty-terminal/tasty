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

use serde_json::{Map, Value, json};

use super::contract::{FailureStage, TaskFailure};
use super::task_run::{ElementOrigin, RunOrigin};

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

/// 배치를 맡기는 agent 의 세션을 검사한다. 맡은 머신에는 이 머신의 surface 가 없으므로, 부모 surface 를
/// 적지 않은 새 세션만 받는다.
fn check_agent_session(content: &Value) -> Result<(), TaskFailure> {
    let session = content.pointer("/command/session");
    let new = session.and_then(|s| s.get("kind")) == Some(&json!("new"));
    if !new {
        return Err(refused(
            "an agent task placed on the network opens a new session (session kind \"new\")",
            "/command/session",
        ));
    }
    if session.is_some_and(|s| s.get("parent_surface").is_some()) {
        return Err(refused(
            "an agent task placed on the network cannot name a parent_surface of this machine",
            "/command/session/parent_surface",
        ));
    }
    Ok(())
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

/// 이 머신에 매이지 않은 workflow 에 둘 수 있는 내용인가. `run` 과 `agent` 는 고른 머신에 맡기고 `reduce` 는
/// 실행을 만든 머신이 직접 돌린다.
pub fn placeable(content: &Value) -> Result<(), TaskFailure> {
    if content.get("local") == Some(&json!(true)) {
        return Err(refused(
            "a local task needs a workflow with \"local\": true",
            "/local",
        ));
    }
    labels_of(content)?;
    match command_kind(content) {
        Some("reduce") => return Ok(()),
        Some("run") => {}
        Some("agent") => check_agent_session(content)?,
        _ => {
            return Err(refused(
                "only run, agent and reduce tasks can leave this machine; any other kind needs a \
                 workflow with \"local\": true",
                "/command/kind",
            ));
        }
    }
    input_fields(content).map(drop)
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
    placeable(content)?;
    if command_kind(content) == Some("reduce") {
        return Ok(None);
    }
    place(content, origin).map(Some)
}

/// [`placeable`] 을 지난 `run`·`agent` 의 내용을 바꾼다.
fn place(content: &Value, origin: &mut RunOrigin) -> Result<Value, TaskFailure> {
    let labels = labels_of(content)?;
    let mut fields = input_fields(content)?;
    let mut remote = content.clone();
    if let Some(map) = remote.as_object_mut() {
        map.remove("local");
        map.remove("labels");
    }
    // 맡은 머신에 연 세션은 이 머신에서 이어 쓸 수 없다. 끝나면 그 머신이 닫게 한다.
    if command_kind(content) == Some("agent")
        && let Some(session) = remote
            .pointer_mut("/command/session")
            .and_then(Value::as_object_mut)
    {
        session.insert("close_when_done".into(), json!(true));
    }

    let elements = std::mem::take(&mut origin.elements);
    let (mut taken, mut bindings) = (Vec::new(), Map::new());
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
                taken.push(json!(request.take));
                bindings.insert(name, json!(request));
            }
            held => {
                origin.elements.insert(name, held);
            }
        }
    }
    // 이 머신이 쥔 요소는 맡은 머신에서 일반 값이다.
    let carried: Vec<Value> = origin.elements.keys().map(|name| json!(name)).collect();
    for name in origin.elements.keys() {
        if let Some(field) = remote
            .pointer_mut("/input_schema/fields")
            .and_then(|fields| fields.get_mut(name))
        {
            *field = json!({"type": "json"});
        }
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

    let mut metadata = match content.get("metadata") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(metadata)) => metadata.clone(),
        Some(_) => return Err(refused("'metadata' must be an object", "/metadata")),
    };
    let resources = metadata.get("resources").cloned();
    // 맡은 머신은 받을 수 있을 때만 받는다. 못 받으면 고르는 쪽이 다른 머신을 보거나 기다린다.
    metadata.insert(ADMISSION_KEY.into(), json!(ADMISSION_TRY));
    remote["metadata"] = Value::Object(metadata);

    let mut params = Map::new();
    params.insert("labels".into(), Value::Array(labels));
    if let Some(resources) = resources {
        params.insert("resources".into(), resources);
    }
    // 고르는 쪽이 후보를 거르는 데 쓴다: 그 머신에 있어야 하는 풀과, 같은 머신에 묶일 수 있는 요소 입력.
    if !taken.is_empty() {
        params.insert("pools".into(), Value::Array(taken));
    }
    if !carried.is_empty() {
        params.insert("elements".into(), Value::Array(carried));
    }
    params.insert(
        "definition".into(),
        json!({
            "contract_version": 2,
            "inputs": inputs,
            "jobs": [{
                "id": REMOTE_TASK,
                "graph": {"tasks": [
                    {"id": REMOTE_TASK, "task": remote, "bindings": bindings},
                ]},
                "result": {REMOTE_TASK_OUTPUT: {"from_task": REMOTE_TASK}},
            }],
        }),
    );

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

/// 맡은 머신에 낼 제출 요청(`agent.workflow_submit` 의 params). `params` 는 [`RUN_METHOD`] 실행의
/// 해석된 params 다. 맡은 머신은 자기 workflow workspace 에서 돌린다.
pub fn submission(params: &Value) -> Result<Value, String> {
    let definition = params
        .get("definition")
        .filter(|d| d.is_object())
        .cloned()
        .ok_or("the placed task has no definition")?;
    if !definition
        .pointer("/jobs/0/graph/tasks/0/task/command")
        .is_some_and(Value::is_object)
    {
        return Err("the placed task definition has no command".into());
    }
    let mut request = json!({ "workflow": definition });
    if let Some(input) = params.get("input") {
        request["inputs"] = input.clone();
    }
    Ok(request)
}

#[cfg(test)]
#[path = "tests/placed_tests.rs"]
mod tests;
