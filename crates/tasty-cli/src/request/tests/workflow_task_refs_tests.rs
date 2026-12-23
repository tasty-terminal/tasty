//! `workflow-run`·`workflow-submit` 이 task 참조를 내용으로 풀어 보내는 일.

use clap::Parser;
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

use crate::Cli;
use crate::request::command_to_request;

/// 이 스레드의 데이터 홈을 임시 폴더로 둔다.
struct Home(tempfile::TempDir);
impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        tasty_utils::path::push_home_override(dir.path().to_path_buf());
        Self(dir)
    }
    fn path(&self, parts: &[&str]) -> std::path::PathBuf {
        parts
            .iter()
            .fold(self.0.path().to_path_buf(), |at, part| at.join_local(part))
    }
    fn write(&self, parts: &[&str], value: &Value) {
        let path = self.path(parts);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
    }
    /// `workflow-def-save` 와 같은 일을 한다.
    fn save(&self, definition: &Value) {
        crate::local::workflow_defs::save(
            &self.path(&["workflows"]),
            &self.path(&["tasks"]),
            definition,
            None,
            None,
        )
        .unwrap();
    }
    fn read(&self, parts: &[&str]) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path(parts)).unwrap()).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        tasty_utils::path::pop_home_override();
    }
}

fn req(args: &[&str]) -> tasty_ipc::protocol::JsonRpcRequest {
    let cli = Cli::try_parse_from(args).unwrap();
    command_to_request(&cli.command.unwrap())
}

fn run(command: &str) -> Value {
    json!({"kind": "run", "command": [command]})
}

fn written_form() -> Value {
    json!({"contract_version": 2, "name": "review", "version": "1",
        "tasks": {"check": {"command": run("true")}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "check"},
            {"id": "b", "depends_on": ["a"], "command": run("false")}]}}]})
}

/// 저장한 정의를 `workflow-run` 하면 엔진에는 task 내용이 자리에 적힌 정의가 가고, 저장된 파일은 바뀌지
/// 않는다. task 를 같은 id 로 다시 저장하면 같은 정의의 다음 실행은
/// 새 내용을 쓴다.
#[test]
fn workflow_run_sends_the_current_task_content_and_changes_no_file() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    home.save(&written_form());
    let path = home.path(&["workflows", "review", "1.json"]);
    let text = std::fs::read_to_string(&path).unwrap();

    let checked = req(&["tasty", "agent", "workflow-run", "review", "--dry-run"]);
    assert_eq!(checked.method, "agent.workflow_validate");
    let first = req(&["tasty", "agent", "workflow-run", "review"]);
    assert_eq!(first.method, "agent.workflow_submit");
    assert_eq!(first.params["workflow"], checked.params["workflow"]);
    let sent = &first.params["workflow"];
    assert!(sent.get("tasks").is_none());
    assert_eq!(
        sent["jobs"][0]["graph"]["tasks"],
        json!([
            {"id": "a", "name": "check", "command": run("true")},
            {"id": "b", "depends_on": ["a"], "command": run("false")}])
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    let stored = home.read(&["workflows", "review", "1.json"]);

    // 사용자가 id 를 준 task 를 가리키게 정의를 고치고, 그 task 를 다시 저장한다.
    let tasks = home.path(&["tasks"]);
    let save = |content: &Value| {
        tasty_agent::task_def::files::save(&tasks, Some("check"), content).unwrap()
    };
    save(&json!({"name": "check", "command": run("one")}));
    let mut named = stored.clone();
    named["jobs"][0]["graph"]["tasks"][0]["task"] = json!("check");
    home.write(&["workflows", "review", "1.json"], &named);
    let one = req(&["tasty", "agent", "workflow-run", "review"]);
    assert_eq!(
        one.params["workflow"]["jobs"][0]["graph"]["tasks"][0]["command"],
        run("one")
    );
    tasty_utils::time::sleep(std::time::Duration::from_millis(20));
    save(&json!({"name": "check", "command": run("two")}));
    let two = req(&["tasty", "agent", "workflow-run", "review"]);
    assert_eq!(
        two.params["workflow"]["jobs"][0]["graph"]["tasks"][0],
        json!({"id": "a", "name": "check", "command": run("two")})
    );
    assert_eq!(home.read(&["workflows", "review", "1.json"]), named);

    // `--task` 는 자리가 가리키는 task 를 이름으로 골라 하나만 보낸다.
    let alone = req(&[
        "tasty",
        "agent",
        "workflow-run",
        "review",
        "--task",
        "check",
    ]);
    assert_eq!(alone.params["task"], "check");
    assert_eq!(
        alone.params["workflow"]["tasks"],
        json!({"check": {"name": "check", "command": run("two")}})
    );
    assert!(alone.params["workflow"].get("jobs").is_none());
}

/// 파일로 내는 제출도 자리의 task id 를 저장된 내용으로 푼다. 파일에 직접 적은 task 는 그대로 가고
/// task 폴더에 저장되지 않는다.
#[test]
fn workflow_submit_resolves_task_ids_and_stores_nothing() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    let tasks = home.path(&["tasks"]);
    let content = json!({"command": run("true"), "output_schema": {"type": "int64"},
        "placement": "network", "labels": ["linux"]});
    tasty_agent::task_def::files::save(&tasks, Some("probe"), &content).unwrap();
    let fallback = json!({"name": "again", "command": run("again")});
    tasty_agent::task_def::files::save(&tasks, Some("again"), &fallback).unwrap();
    let before = tasty_agent::task_def::files::list(&tasks).len();
    let definition = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "task": "probe"},
        {"id": "b", "depends_on": ["a"], "command": run("false"),
         "on_failure": {"kind": "fallback", "inline": {"task": "again"}}}]}}]});
    home.write(&["submitted"], &definition);
    let file = home.path(&["submitted"]);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    let slots = &r.params["workflow"]["jobs"][0]["graph"]["tasks"];
    let mut expected = content.clone();
    expected["id"] = json!("a");
    assert_eq!(slots[0], expected);
    assert_eq!(slots[1]["command"], run("false"));
    assert_eq!(slots[1]["on_failure"]["inline"], fallback);
    assert_eq!(tasty_agent::task_def::files::list(&tasks).len(), before);
}

/// 이름으로 가리킨 하위 정의도 저장본을 같은 절차로 읽어, 그 안의 참조까지 내용으로 풀어 싣는다.
#[test]
fn a_nested_definition_named_by_reference_is_resolved_too() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    home.save(&written_form());
    let outer = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "call", "command": {"kind": "workflow", "definition": "review@1", "job": "main"}}]}}]});
    home.write(&["submitted"], &outer);
    let file = home.path(&["submitted"]);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    let nested = &r.params["workflow"]["jobs"][0]["graph"]["tasks"][0]["command"]["definition"];
    assert_eq!(
        nested["jobs"][0]["graph"]["tasks"][0],
        json!({"id": "a", "name": "check", "command": run("true")})
    );
}

/// `types` 의 이름 있는 타입을 쓰는 정의.
fn typed_form() -> Value {
    json!({"contract_version": 2, "name": "typed", "version": "1",
        "types": {
            "Sha": {"type": "string", "max_len": 40},
            "Verdict": {"type": "object", "fields": {
                "sha": {"ref": "Sha"}, "ok": {"type": "boolean"}}}},
        "inputs": {"sha": {"ref": "Sha"}},
        "tasks": {"judge": {
            "input_schema": {"type": "object", "fields": {"sha": {"ref": "Sha"}}},
            "output_schema": {"ref": "Verdict"},
            "command": {"kind": "custom", "ipc_method": "system.info"}}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "judge", "bindings": {"sha": {"from_input": "sha"}}},
            {"id": "b", "command": {"kind": "custom", "ipc_method": "system.info"},
             "input_schema": {"type": "object", "fields": {
                "verdict": {"ref": "Verdict"}, "again": {"ref": "Sha", "optional": true}}},
             "bindings": {"verdict": {"from_task": "a"}}}]}}]})
}

fn parsed(workflow: &Value) -> tasty_agent::task::workflow::run::WorkflowSpec {
    let expanded = tasty_agent::task::workflow::declared::expand(workflow).unwrap();
    serde_json::from_value(expanded).unwrap()
}

/// 이름 있는 타입을 쓰는 task 를 꺼내면 타입이 내용에 풀려 적힌다. 원래 정의가 보내는 요청은 전과 같은
/// 뜻이고, 그 타입이 없는 다른 정의도 그 task 를 가리켜 실행할 수 있다.
#[test]
fn a_task_taken_from_a_definition_carries_the_types_it_names() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    // 저장하기 전의 정의를 그대로 보낸 요청. 꺼낸 뒤의 요청과 견준다.
    home.write(&["submitted"], &typed_form());
    let file = home.path(&["submitted"]);
    let direct = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    home.save(&typed_form());
    let stored = req(&["tasty", "agent", "workflow-run", "typed"]);
    let (before, after) = (
        parsed(&direct.params["workflow"]),
        parsed(&stored.params["workflow"]),
    );
    let defs = tasty_agent::task::types::TypeDefs::new(before.types.clone());
    assert_eq!(before.types, after.types);
    let slots =
        |run: &tasty_agent::task::workflow::run::WorkflowSpec| run.jobs[0].graph.tasks.clone();
    let (before, after) = (slots(&before), slots(&after));
    assert_eq!(before.len(), after.len());
    for (old, new) in before.iter().zip(&after) {
        assert_eq!((&old.id, &old.bindings), (&new.id, &new.bindings));
        for (old, new) in [
            (&old.input_schema, &new.input_schema),
            (&old.output_schema, &new.output_schema),
        ] {
            let (Some(old), Some(new)) = (old, new) else {
                assert_eq!(old, new);
                continue;
            };
            // 두 쪽이 서로 대입되면 같은 값의 집합이다. 새 쪽은 이름 있는 타입 없이 읽는다.
            let alone = tasty_agent::task::types::TypeDefs::default();
            tasty_agent::task::types::check_assignable(&defs, old, &alone, new).unwrap();
            tasty_agent::task::types::check_assignable(&alone, new, &defs, old).unwrap();
        }
    }

    // `types` 가 없는 다른 정의가 그 task 를 가리킨다.
    let judge =
        home.read(&["workflows", "typed", "1.json"])["jobs"][0]["graph"]["tasks"][0]["task"]
            .clone();
    let other = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "only", "task": judge, "bindings": {"sha": {"literal": "abc"}}}]}}]});
    home.write(&["submitted"], &other);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    let only = &r.params["workflow"]["jobs"][0]["graph"]["tasks"][0];
    let sha = json!({"type": "string", "max_len": 40});
    assert_eq!(only["input_schema"]["fields"]["sha"], sha);
    assert_eq!(only["output_schema"]["fields"]["sha"], sha);
    assert!(!r.params["workflow"].to_string().contains("\"ref\""));
}

/// 저장한 정의에서 `--task` 는 바깥 job 자리가 가리키는 task 를 자리 id, task id, `name` 으로 고른다.
/// 하위 호출이 품은 정의에 같은 이름의 다른 task 가 있어도 바깥 것이다.
#[test]
fn a_stored_task_is_picked_by_its_job_task_id_its_task_id_or_its_name() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    let inner = json!({"contract_version": 2,
        "tasks": {"check": {"command": run("inner")}},
        "jobs": [{"id": "main", "graph": {"tasks": [{"id": "in", "use": "check"}]}}]});
    let definition = json!({"contract_version": 2, "name": "review", "version": "1",
        "tasks": {
            "check": {"command": run("outer")},
            "build": {"name": "Review build", "command": run("build")}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "check"},
            {"id": "again", "use": "check"},
            {"id": "b", "use": "build"},
            {"id": "child", "command": {"kind": "workflow", "job": "main", "definition": inner}}]}}]});
    home.save(&definition);
    let pick = |wanted: &str| {
        let r = req(&["tasty", "agent", "workflow-run", "review", "--task", wanted]);
        let key = r.params["task"].as_str().unwrap().to_string();
        assert!(r.params["workflow"].get("jobs").is_none());
        // 엔진이 받는 모양인지 엔진의 단독 실행으로 본다.
        let alone =
            tasty_agent::task::workflow::declared::standalone(&r.params["workflow"], &key).unwrap();
        tasty_agent::task::workflow::declared::expand(&alone).unwrap();
        (
            key.clone(),
            r.params["workflow"]["tasks"][&key]["command"].clone(),
        )
    };
    assert_eq!(pick("check"), ("check".to_string(), run("outer")));
    assert_eq!(pick("again"), ("again".to_string(), run("outer")));
    assert_eq!(pick("b"), ("b".to_string(), run("build")));
    let id = home.read(&["workflows", "review", "1.json"])["jobs"][0]["graph"]["tasks"][2]["task"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(pick(&id), (id.clone(), run("build")));
    assert_eq!(pick("Review build"), (id, run("build")));
}

/// 파일 제출은 자리의 `task` 에 직접 적은 내용도 받고, 아무것도 저장하지 않는다.
#[test]
fn workflow_submit_takes_task_content_written_under_task() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    let nested = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "in", "task": {"command": run("in")}}]}}]});
    let definition = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "task": {"name": "first", "command": run("true")}},
        {"id": "b", "depends_on": ["a"], "task":
            {"command": {"kind": "workflow", "job": "main", "definition": nested}}}]}}]});
    home.write(&["submitted"], &definition);
    let file = home.path(&["submitted"]);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    let slots = &r.params["workflow"]["jobs"][0]["graph"]["tasks"];
    assert_eq!(
        slots[0],
        json!({"id": "a", "name": "first", "command": run("true")})
    );
    assert_eq!(
        slots[1]["command"]["definition"]["jobs"][0]["graph"]["tasks"][0],
        json!({"id": "in", "command": run("in")})
    );
    assert!(!home.path(&["tasks"]).exists());
}
