//! 머신 네트워크에 배치를 맡기는 task.
//!
//! job 그래프의 task 는 `placement` 로 어디서 돌지를 정한다. 적지 않거나 `"local"` 이면 이 머신의
//! runner 가 바로 실행한다. `"network"` 면 등록된 머신 가운데 하나를 골라 그 머신에 실행을 맡기고
//! 출력만 돌려받는다. `labels` 는 고를 머신이 모두 가져야 하는 라벨이다.
//!
//! 여기서는 JSON 을 고쳐 쓸 뿐이다. 배치를 맡기는 task 는 custom task(`machines.run`)로 바뀌고, 원래
//! 정의는 그 params 안에 "task 하나만 단독 실행하는 정의"로 들어간다. 입력의 형식과 값의 출처, 그래프
//! 안의 자리, 출력의 형식은 그대로 이 머신의 task 에 남으므로 그 뒤의 읽기·검증·연결은 다른 task 와
//! 같다. 실행에 쓰는 자원 요청(`metadata.resources`)은 맡은 머신의 예산에서 판정하도록 정의와 함께
//! 넘어가고 이 머신의 예산에서는 빠진다.

use serde_json::{Map, Value, json};

use super::declared::{Located, STANDALONE_JOB};

/// 배치를 맡기는 task 가 바뀐 custom task 의 IPC 메서드 이름. runner 가 이 이름을 보고 IPC 를 부르는
/// 대신 머신을 골라 맡긴다.
pub const RUN_METHOD: &str = "machines.run";
/// 맡은 머신에서 단독 실행하는 task 선언의 이름.
pub const REMOTE_TASK: &str = STANDALONE_JOB;
/// 그 단독 실행의 결과 문서에서 task 출력이 실리는 이름.
pub const REMOTE_TASK_OUTPUT: &str = super::declared::STANDALONE_OUTPUT;
/// 그래프 안의 자리와 값의 출처. 이 머신의 task 에 남는다.
const LOCAL_KEYS: [&str; 6] = [
    "id",
    "name",
    "depends_on",
    "bindings",
    "on_failure",
    "transitions",
];
/// 이 머신에서 판정하는 점유. 맡은 머신으로 넘기지 않는다.
const LOCAL_GATES: [&str; 2] = ["semaphore", "resource"];

/// 맡은 머신이 조회·취소에 낸 인자 오류(`-32602`)의 메시지가, 그 실행이나 workspace 가 없다는 답인가.
/// 다른 인자 오류는 실행이 없다는 뜻이 아니다. 0.17.3 까지의 머신은 해석하지 못한 기록에도 같은 코드로
/// 답한다.
pub fn says_absent(message: &str) -> bool {
    message.starts_with("unknown workflow id:")
        || tasty_utils::target::says_no_live(message, "workspace")
}

fn labels_of(task: &Map<String, Value>, at: &str) -> Result<Vec<Value>, Located> {
    let bad = || {
        (
            "'labels' must be a list of label strings".to_string(),
            format!("{at}/labels"),
        )
    };
    match task.get("labels") {
        None => Ok(Vec::new()),
        Some(Value::Array(labels)) if labels.iter().all(Value::is_string) => Ok(labels.clone()),
        Some(_) => Err(bad()),
    }
}

/// 맡은 머신이 낼 출력의 타입. 적은 것이 있으면 그것이고, 없으면 그 머신에서와 같은 기본값이다.
fn output_schema(task: &Map<String, Value>) -> Value {
    if let Some(schema) = task.get("output_schema") {
        return schema.clone();
    }
    match task.get("postprocess") {
        Some(post) if post.pointer("/stdout/format") == Some(&json!("text")) => {
            json!({"type": "string"})
        }
        Some(_) => json!({"type": "json"}),
        // 후처리가 없으면 run 은 종료 코드, agent 는 마지막 답변이다.
        None if task.pointer_kind() == Some("agent") => json!({"type": "string"}),
        None => json!({"type": "int64"}),
    }
}

/// 배치를 맡기는 agent task 의 세션을 검사한다. 맡은 머신에는 이 머신의 surface 도 다른 task 의
/// 세션도 없으므로, 부모 surface 를 적지 않은 새 세션만 받는다.
fn check_agent_session(task: &Map<String, Value>, at: &str) -> Result<(), Located> {
    let session = task.get("command").and_then(|c| c.get("session"));
    let new = session.and_then(|s| s.get("kind")) == Some(&json!("new"));
    if !new {
        return Err((
            "an agent task placed on the network opens a new session (session kind \"new\")".into(),
            format!("{at}/command/session"),
        ));
    }
    if session.is_some_and(|s| s.get("parent_surface").is_some()) {
        return Err((
            "an agent task placed on the network cannot name a parent_surface of this machine"
                .into(),
            format!("{at}/command/session/parent_surface"),
        ));
    }
    Ok(())
}

fn place(task: &Map<String, Value>, workflow: &Value, at: &str) -> Result<Value, Located> {
    let labels = labels_of(task, at)?;
    match task.pointer_kind() {
        Some("run") => {}
        Some("agent") => check_agent_session(task, at)?,
        _ => {
            return Err((
                "a task placed on the network must be a run or agent task".into(),
                format!("{at}/command/kind"),
            ));
        }
    }
    let input = task.get("input_schema");
    let object_input = input.is_none_or(|schema| {
        schema.get("type") == Some(&json!("object")) && schema.get("fields").is_some()
    });
    if !object_input {
        return Err((
            "a task placed on the network takes an object input_schema or none".into(),
            format!("{at}/input_schema"),
        ));
    }

    let mut remote = Map::new();
    let mut local = Map::new();
    for (key, value) in task {
        match key.as_str() {
            "placement" | "labels" => {}
            key if LOCAL_KEYS.contains(&key) => {
                local.insert(key.to_string(), value.clone());
            }
            _ => {
                remote.insert(key.clone(), value.clone());
            }
        }
    }
    // 맡은 머신에 연 세션은 이 머신에서 이어 쓸 수 없다. task 가 끝나면 그 머신이 닫게 한다.
    if task.pointer_kind() == Some("agent")
        && let Some(session) = remote
            .get_mut("command")
            .and_then(|c| c.get_mut("session"))
            .and_then(Value::as_object_mut)
    {
        session.insert("close_when_done".into(), json!(true));
    }
    // 점유(semaphore·lease)는 이 머신에서 판정하고, 자원 요청은 맡은 머신에서 판정한다.
    let mut remote_meta = match remote.remove("metadata") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(meta)) => meta,
        Some(_) => {
            return Err((
                "'metadata' must be an object".into(),
                format!("{at}/metadata"),
            ));
        }
    };
    let mut local_meta = Map::new();
    for gate in LOCAL_GATES {
        if let Some(value) = remote_meta.remove(gate) {
            local_meta.insert(gate.to_string(), value);
        }
    }
    let resources = remote_meta.get("resources").cloned();
    // 맡은 머신은 받을 수 있을 때만 받는다. 못 받으면 고르는 쪽이 다른 머신을 보거나 기다린다.
    remote_meta.insert("workflow_admission".into(), json!("try"));
    remote.insert("metadata".into(), Value::Object(remote_meta));

    let mut definition = Map::new();
    for key in ["contract_version", "types"] {
        if let Some(value) = workflow.get(key) {
            definition.insert(key.to_string(), value.clone());
        }
    }
    definition.insert("tasks".into(), json!({ REMOTE_TASK: remote }));

    let mut params = Map::new();
    params.insert("labels".into(), Value::Array(labels));
    if let Some(resources) = resources {
        params.insert("resources".into(), resources);
    }
    params.insert("definition".into(), Value::Object(definition));

    local.insert("output_schema".into(), output_schema(task));
    if let Some(schema) = input {
        local.insert("input_schema".into(), schema.clone());
        // 해석한 입력 전체를 params 의 `input` 에 넣어 맡은 머신에 그대로 넘긴다.
        local.insert("input_mapping".into(), json!({"params": {"/input": ""}}));
    }
    if !local_meta.is_empty() {
        local.insert("metadata".into(), Value::Object(local_meta));
    }
    local.insert(
        "command".into(),
        json!({"kind": "custom", "ipc_method": RUN_METHOD, "params": params}),
    );
    Ok(Value::Object(local))
}

trait CommandKind {
    fn pointer_kind(&self) -> Option<&str>;
}
impl CommandKind for Map<String, Value> {
    fn pointer_kind(&self) -> Option<&str> {
        self.get("command")?.get("kind")?.as_str()
    }
}

/// `placement` 를 읽어, 배치를 맡기는 task 를 그 일을 하는 custom task 로 바꾼다. `placement` 와
/// `labels` 는 모든 task 에서 빠진다. `use` 참조를 푼 뒤의 정의에 쓴다.
pub fn rewrite(workflow: &mut Value) -> Result<(), Located> {
    let shared = workflow.clone();
    let jobs = workflow
        .get_mut("jobs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten();
    for (i, job) in jobs.enumerate() {
        let tasks = job
            .pointer_mut("/graph/tasks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten();
        for (j, task) in tasks.enumerate() {
            let at = format!("/jobs/{i}/graph/tasks/{j}");
            let Some(fields) = task.as_object_mut() else {
                continue;
            };
            match fields.get("placement") {
                None => {}
                Some(Value::String(place)) if place == "local" => {}
                Some(Value::String(to)) if to == "network" => {
                    *task = place(fields, &shared, &at)?;
                    continue;
                }
                Some(_) => {
                    return Err((
                        "'placement' must be \"local\" or \"network\"".into(),
                        format!("{at}/placement"),
                    ));
                }
            }
            fields.remove("placement");
            if fields.remove("labels").is_some() {
                return Err((
                    "'labels' choose a machine and apply only with placement \"network\"".into(),
                    format!("{at}/labels"),
                ));
            }
        }
    }
    Ok(())
}

/// 맡은 머신에 낼 제출 요청(`agent.workflow_submit` 의 params). `params` 는 [`RUN_METHOD`] task 의
/// 해석된 params 이고, 명령의 workspace 는 그 머신의 것으로 바꾼다.
pub fn submission(params: &Value, workspace_id: u32) -> Result<Value, String> {
    let mut definition = params
        .get("definition")
        .filter(|d| d.is_object())
        .cloned()
        .ok_or("the placed task has no definition")?;
    let command = definition
        .pointer_mut(&format!("/tasks/{REMOTE_TASK}/command"))
        .and_then(Value::as_object_mut)
        .ok_or("the placed task definition has no command")?;
    command.insert("workspace_id".into(), json!(workspace_id));
    let mut request = json!({
        "workspace_id": workspace_id,
        "workflow": definition,
        "task": REMOTE_TASK,
    });
    if let Some(input) = params.get("input") {
        request["inputs"] = input.clone();
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(task: Value) -> Value {
        json!({"contract_version": 2,
            "types": {"Sha": {"type": "string"}},
            "jobs": [{"id": "main", "graph": {"tasks": [task]}}]})
    }

    #[test]
    fn a_network_task_becomes_a_custom_task_that_carries_its_definition() {
        let mut workflow = definition(json!({
            "id": "build", "placement": "network", "labels": ["linux"],
            "depends_on": ["prepare"],
            "bindings": {"sha": {"from_task": "prepare"}},
            "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
            "input_mapping": {"stdin": true},
            "metadata": {"resources": {"cpu": "4"}, "semaphore": {"name": "one", "max": 1}},
            "postprocess": {"command": ["cat"], "timeout_ms": 1000},
            "command": {"kind": "run", "workspace_id": 3, "command": ["make"]}}));
        rewrite(&mut workflow).unwrap();
        let task = &workflow["jobs"][0]["graph"]["tasks"][0];
        assert_eq!(task["id"], "build");
        assert_eq!(task["depends_on"], json!(["prepare"]));
        assert_eq!(task["bindings"], json!({"sha": {"from_task": "prepare"}}));
        assert_eq!(task["output_schema"], json!({"type": "json"}));
        assert_eq!(task["input_mapping"], json!({"params": {"/input": ""}}));
        // 점유는 이 머신에 남고 자원 요청은 정의와 함께 넘어간다.
        assert_eq!(
            task["metadata"],
            json!({"semaphore": {"name": "one", "max": 1}})
        );
        assert!(task.get("placement").is_none() && task.get("postprocess").is_none());
        let command = &task["command"];
        assert_eq!(command["kind"], "custom");
        assert_eq!(command["ipc_method"], RUN_METHOD);
        assert_eq!(command["params"]["labels"], json!(["linux"]));
        assert_eq!(command["params"]["resources"], json!({"cpu": "4"}));
        let remote = &command["params"]["definition"]["tasks"][REMOTE_TASK];
        assert_eq!(remote["input_mapping"], json!({"stdin": true}));
        assert_eq!(
            remote["metadata"],
            json!({"resources": {"cpu": "4"}, "workflow_admission": "try"})
        );
        assert!(remote.get("id").is_none() && remote.get("bindings").is_none());
        assert_eq!(
            command["params"]["definition"]["types"],
            json!({"Sha": {"type": "string"}})
        );
    }

    #[test]
    fn a_local_task_only_loses_the_placement_key() {
        let plain =
            json!({"id": "a", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]}});
        let mut marked = plain.clone();
        marked["placement"] = json!("local");
        let mut workflow = definition(marked);
        rewrite(&mut workflow).unwrap();
        assert_eq!(workflow["jobs"][0]["graph"]["tasks"][0], plain);
    }

    #[test]
    fn rewrite_refuses_what_it_cannot_place() {
        let run = json!({"kind": "run", "workspace_id": 1, "command": ["true"]});
        let refused = |task: Value| rewrite(&mut definition(task)).unwrap_err().1;
        assert_eq!(
            refused(json!({"id": "a", "placement": "cloud", "command": run})),
            "/jobs/0/graph/tasks/0/placement"
        );
        assert_eq!(
            refused(json!({"id": "a", "labels": ["linux"], "command": run})),
            "/jobs/0/graph/tasks/0/labels"
        );
        assert_eq!(
            refused(json!({"id": "a", "placement": "network", "labels": "linux", "command": run})),
            "/jobs/0/graph/tasks/0/labels"
        );
        assert_eq!(
            refused(json!({"id": "a", "placement": "network",
                "command": {"kind": "wait_barrier", "name": "b"}})),
            "/jobs/0/graph/tasks/0/command/kind"
        );
        assert_eq!(
            refused(json!({"id": "a", "placement": "network", "command": run,
                "input_schema": {"type": "string"}})),
            "/jobs/0/graph/tasks/0/input_schema"
        );
    }

    /// agent task 는 부모 surface 없는 새 세션만 맡긴다. 넘기는 정의의 세션은 끝나면 닫도록 바뀌고,
    /// 출력은 마지막 답변(string)이다.
    #[test]
    fn an_agent_task_is_placed_only_with_a_new_session_and_closes_it() {
        let agent = |session: Value| {
            json!({"id": "work", "placement": "network",
                "input_schema": {"type": "object", "fields": {"brief": {"type": "string"}}},
                "input_mapping": {"input_block": true},
                "command": {"kind": "agent", "provider": "claude", "workspace_id": 3,
                    "session": session, "instruction": "do it"}})
        };
        let mut workflow = definition(agent(json!({"kind": "new", "cwd": "/work"})));
        rewrite(&mut workflow).unwrap();
        let task = &workflow["jobs"][0]["graph"]["tasks"][0];
        assert_eq!(task["output_schema"], json!({"type": "string"}));
        let remote = &task["command"]["params"]["definition"]["tasks"][REMOTE_TASK];
        assert_eq!(
            remote["command"]["session"],
            json!({"kind": "new", "cwd": "/work", "close_when_done": true})
        );
        assert_eq!(remote["input_mapping"], json!({"input_block": true}));

        let refused = |session: Value| rewrite(&mut definition(agent(session))).unwrap_err().1;
        assert_eq!(
            refused(json!({"kind": "existing", "surface_id": 4})),
            "/jobs/0/graph/tasks/0/command/session"
        );
        assert_eq!(
            refused(json!({"kind": "from_task", "task": "other"})),
            "/jobs/0/graph/tasks/0/command/session"
        );
        assert_eq!(
            refused(json!({"kind": "new", "parent_surface": 4})),
            "/jobs/0/graph/tasks/0/command/session/parent_surface"
        );
    }

    #[test]
    fn network_agent_submission_preserves_both_options_sources() {
        let options = json!({"model": "custom", "future": [42, null]});
        for mapped in [false, true] {
            let mut task = json!({
                "id": "work", "placement": "network",
                "command": {"kind": "agent", "provider": "claude", "workspace_id": 3,
                    "session": {"kind": "new"}, "instruction": "do it"}
            });
            if mapped {
                task["input_schema"] =
                    json!({"type": "object", "fields": {"opts": {"type": "json"}}});
                task["input_mapping"] = json!({"session_options": "/opts"});
            } else {
                task["command"]["session"]["options"] = options.clone();
            }
            let mut workflow = definition(task);
            rewrite(&mut workflow).unwrap();
            let mut params = workflow["jobs"][0]["graph"]["tasks"][0]["command"]["params"].clone();
            if mapped {
                params["input"] = json!({"opts": options});
            }
            let request = submission(&params, 8).unwrap();
            let remote = &request["workflow"]["tasks"][REMOTE_TASK];
            assert_eq!(remote["command"]["workspace_id"], 8);
            assert_eq!(remote["command"]["session"]["close_when_done"], true);
            if mapped {
                assert_eq!(remote["input_mapping"], json!({"session_options": "/opts"}));
                assert_eq!(request["inputs"]["opts"], options);
            } else {
                assert_eq!(remote["command"]["session"]["options"], options);
            }
            super::super::run::WorkflowSpec::from_json_for(&request["workflow"], Some(REMOTE_TASK))
                .unwrap();
        }
    }

    #[test]
    fn the_submission_runs_the_one_task_alone_in_the_other_workspace() {
        let params = json!({"labels": [], "input": {"sha": "abc"},
            "definition": {"contract_version": 2, "tasks": {REMOTE_TASK: {
                "command": {"kind": "run", "workspace_id": 3, "command": ["make"]}}}}});
        let request = submission(&params, 9).unwrap();
        assert_eq!(request["workspace_id"], 9);
        assert_eq!(request["task"], REMOTE_TASK);
        assert_eq!(request["inputs"], json!({"sha": "abc"}));
        assert_eq!(
            request["workflow"]["tasks"][REMOTE_TASK]["command"]["workspace_id"],
            9
        );
        assert!(submission(&json!({}), 9).is_err());
    }
}
