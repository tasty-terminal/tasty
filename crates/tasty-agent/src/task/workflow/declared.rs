//! 이름 붙여 선언한 task 와 그 참조.
//!
//! workflow 정의는 최상위 `tasks: {이름: 선언}` 에 task 를 선언하고, job 그래프의 task 가
//! `use: "<이름>"` 으로 참조한다. 선언은 task 가 받는 입력의 형식과 하는 일(명령)만 담고, 값이 어디서
//! 오는지(`bindings`)와 그래프 안의 자리(`id`·`depends_on`·`on_failure`·`transitions`)는 참조하는
//! 쪽이 적는다. 그래서 같은 선언을 다른 값에 이어 여러 번 쓸 수 있고, 선언 하나만 골라 입력을 직접
//! 채워 실행할 수도 있다([`standalone`]).
//!
//! 여기서는 JSON 을 고쳐 쓸 뿐이다. 참조를 선언으로 풀어 `tasks` 없는 정의를 만들면 그 뒤의 읽기와
//! 검증은 참조가 없는 정의와 같다.

use serde_json::{Map, Value, json};

/// 참조하는 쪽이 적는 키. 선언에는 쓸 수 없다.
const USE_SITE_KEYS: [&str; 5] = ["id", "depends_on", "bindings", "on_failure", "transitions"];
/// 선언한 task 이름의 길이 상한.
pub const MAX_TASK_NAME_LEN: usize = 64;
/// 단독 실행이 만드는 job 의 id 와 결과 이름.
pub const STANDALONE_JOB: &str = "task";
pub const STANDALONE_OUTPUT: &str = "output";

/// 오류 문구와 정의 안의 위치(JSON Pointer).
pub type Located = (String, String);

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= MAX_TASK_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "task name '{name}' must be 1-{MAX_TASK_NAME_LEN} characters of [a-z0-9_-]"
        ))
    }
}

/// 최상위 `tasks` 를 읽는다. 없으면 빈 표다.
fn declarations(workflow: &Value) -> Result<Map<String, Value>, Located> {
    let decls = match workflow.get("tasks") {
        None => return Ok(Map::new()),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => {
            return Err((
                "'tasks' must be an object of task declarations by name".into(),
                "/tasks".into(),
            ));
        }
    };
    for (name, decl) in &decls {
        let at = format!("/tasks/{}", escape(name));
        check_name(name).map_err(|m| (m, at.clone()))?;
        let Some(fields) = decl.as_object() else {
            return Err((format!("task declaration {name} must be an object"), at));
        };
        if let Some(key) = USE_SITE_KEYS.iter().find(|k| fields.contains_key(**k)) {
            return Err((
                format!(
                    "task declaration {name}: '{key}' belongs to the job task that uses the declaration"
                ),
                format!("{at}/{key}"),
            ));
        }
        if fields.contains_key("use") {
            return Err((
                format!("task declaration {name} cannot use another declaration"),
                format!("{at}/use"),
            ));
        }
    }
    Ok(decls)
}

/// `use` 참조를 선언으로 풀고 최상위 `tasks` 를 뺀 정의를 돌려준다. 참조가 없는 정의는 `tasks` 만
/// 빠진다.
pub fn expand(workflow: &Value) -> Result<Value, Located> {
    let decls = declarations(workflow)?;
    let mut out = workflow.clone();
    if let Some(m) = out.as_object_mut() {
        m.remove("tasks");
    }
    let jobs = out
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
            let Some(used) = fields.remove("use") else {
                continue;
            };
            let Some(name) = used.as_str() else {
                return Err((
                    "'use' must be a declared task name".into(),
                    format!("{at}/use"),
                ));
            };
            let Some(Value::Object(decl)) = decls.get(name) else {
                return Err((
                    format!("'use' names no declared task: {name}"),
                    format!("{at}/use"),
                ));
            };
            if let Some(key) = fields.keys().find(|k| !USE_SITE_KEYS.contains(&k.as_str())) {
                return Err((
                    format!(
                        "a task that uses declaration {name} sets only {}; '{key}' comes from the declaration",
                        USE_SITE_KEYS.join(", ")
                    ),
                    format!("{at}/{}", escape(key)),
                ));
            }
            for (key, value) in decl {
                fields.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(out)
}

/// 선언한 task 하나만 실행하는 정의를 만든다. 그 task 의 입력 필드가 그대로 workflow 입력이 되고,
/// job 하나가 task 하나를 돌려 그 출력을 결과 `output` 으로 낸다. 돌려주는 정의는 [`expand`] 를
/// 거쳐야 한다.
pub fn standalone(workflow: &Value, name: &str) -> Result<Value, Located> {
    let decls = declarations(workflow)?;
    let Some(decl) = decls.get(name) else {
        return Err((
            format!("the workflow declares no task named {name}"),
            "/tasks".into(),
        ));
    };
    let at = format!("/tasks/{}/input_schema", escape(name));
    let fields = match decl.get("input_schema") {
        None => Map::new(),
        Some(schema) => {
            let is_object = schema.get("type").and_then(Value::as_str) == Some("object");
            match schema.get("fields").and_then(Value::as_object) {
                Some(fields) if is_object => fields.clone(),
                _ => {
                    return Err((
                        format!(
                            "task {name} can run alone only with an object input_schema or none"
                        ),
                        at,
                    ));
                }
            }
        }
    };
    let bindings: Map<String, Value> = fields
        .keys()
        .map(|field| (field.clone(), json!({ "from_input": field })))
        .collect();
    let mut out = Map::new();
    for key in ["contract_version", "types", "durability"] {
        if let Some(v) = workflow.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    out.insert("name".into(), json!(name));
    out.insert("tasks".into(), json!({ name: decl }));
    out.insert("inputs".into(), Value::Object(fields));
    out.insert(
        "jobs".into(),
        json!([{
            "id": STANDALONE_JOB,
            "graph": {"tasks": [{"id": name, "use": name, "bindings": bindings}]},
            "result": {STANDALONE_OUTPUT: {"from_task": name}},
        }]),
    );
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition() -> Value {
        json!({"contract_version": 2,
            "inputs": {"sha": {"type": "string"}},
            "tasks": {
                "check": {
                    "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
                    "command": {"kind": "run", "command": ["true"]},
                    "input_mapping": {"stdin": true}},
                "plain": {"command": {"kind": "run", "command": ["true"]}}},
            "jobs": [{"id": "main", "graph": {"tasks": [
                {"id": "a", "use": "check", "bindings": {"sha": {"from_input": "sha"}}},
                {"id": "b", "use": "check", "depends_on": ["a"],
                 "bindings": {"sha": {"literal": "fixed"}}},
                {"id": "c", "command": {"kind": "run", "command": ["true"]}}]}}]})
    }

    /// 참조는 선언의 내용과 참조하는 쪽의 연결을 합친 task 가 된다. 같은 선언을 다른 값으로 두 번
    /// 쓸 수 있고, 참조가 없는 task 는 그대로다.
    #[test]
    fn a_use_becomes_the_declaration_plus_the_wiring_of_the_job_task() {
        let out = expand(&definition()).unwrap();
        assert!(out.get("tasks").is_none());
        let tasks = out.pointer("/jobs/0/graph/tasks").unwrap();
        assert!(tasks[0].get("use").is_none());
        assert_eq!(tasks[0]["command"]["command"], json!(["true"]));
        assert_eq!(tasks[0]["input_mapping"], json!({"stdin": true}));
        assert_eq!(tasks[0]["bindings"]["sha"], json!({"from_input": "sha"}));
        assert_eq!(tasks[1]["bindings"]["sha"], json!({"literal": "fixed"}));
        assert_eq!(tasks[1]["depends_on"], json!(["a"]));
        assert_eq!(
            tasks[2],
            definition()["jobs"][0]["graph"]["tasks"][2],
            "참조가 없는 task"
        );
    }

    #[test]
    fn wiring_in_a_declaration_and_content_at_a_use_are_refused_where_they_are() {
        let mut d = definition();
        d["tasks"]["check"]["bindings"] = json!({});
        assert_eq!(expand(&d).unwrap_err().1, "/tasks/check/bindings");

        let mut d = definition();
        d["jobs"][0]["graph"]["tasks"][0]["command"] = json!({});
        assert_eq!(expand(&d).unwrap_err().1, "/jobs/0/graph/tasks/0/command");

        let mut d = definition();
        d["jobs"][0]["graph"]["tasks"][1]["use"] = json!("missing");
        assert_eq!(expand(&d).unwrap_err().1, "/jobs/0/graph/tasks/1/use");

        let mut d = definition();
        d["tasks"]["Bad Name"] = json!({});
        assert_eq!(expand(&d).unwrap_err().1, "/tasks/Bad Name");
    }

    /// 단독 실행은 task 의 입력 필드를 workflow 입력으로 삼고 그대로 잇는다. 원래 정의의 job 과
    /// 입력은 쓰지 않는다.
    #[test]
    fn a_declared_task_alone_takes_its_input_fields_as_the_run_inputs() {
        let alone = standalone(&definition(), "check").unwrap();
        assert_eq!(alone["inputs"], json!({"sha": {"type": "string"}}));
        assert_eq!(alone["jobs"].as_array().unwrap().len(), 1);
        let out = expand(&alone).unwrap();
        let task = out.pointer("/jobs/0/graph/tasks/0").unwrap();
        assert_eq!(task["id"], "check");
        assert_eq!(task["bindings"], json!({"sha": {"from_input": "sha"}}));
        assert_eq!(
            out.pointer("/jobs/0/result/output").unwrap(),
            &json!({"from_task": "check"})
        );

        let plain = standalone(&definition(), "plain").unwrap();
        assert_eq!(plain["inputs"], json!({}));
        assert_eq!(standalone(&definition(), "nope").unwrap_err().1, "/tasks");
    }
}
