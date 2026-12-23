//! 정의에 직접 적은 task 꺼내기와 단독 실행.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn declared() -> Value {
    json!({"contract_version": 2,
        "types": {"Sha": {"type": "string"}, "Pair": object(json!({"a": {"ref": "Sha"}})),
                  "Unused": {"type": "int64"}},
        "inputs": {"commit": {"type": "string"}},
        "tasks": {"check": {"input_schema": object(json!({"sha": {"ref": "Sha"}})),
                            "output_schema": {"ref": "Pair"}}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "first", "use": "check", "bindings": {"sha": {"from_input": "commit"}}},
            {"id": "second", "use": "check", "depends_on": ["first"],
             "bindings": {"sha": {"literal": "fixed"}}},
            slot("third", json!({"name": "own"}), json!({}))]}}]})
}

fn extracted(tasks: &Tasks, definition: &Value) -> Value {
    extract(definition, tasks).expect("extract")
}

/// 선언과 자리에 적은 내용이 저장되고 자리에는 id 만 남는다. 내용이 쓰는 타입만 함께 간다.
#[test]
fn written_tasks_are_stored_once_and_slots_keep_only_their_ids() {
    let tasks = Tasks::default();
    let out = extracted(&tasks, &declared());
    assert!(out.get("tasks").is_none());
    let slots = out.pointer("/jobs/0/graph/tasks").expect("slots");
    assert_eq!(
        slots[0],
        json!({"id": "first", "task": "task-0", "bindings": {"sha": {"from_input": "commit"}}})
    );
    assert_eq!(slots[1]["task"], "task-0");
    assert_eq!(slots[2], json!({"id": "third", "task": "task-1"}));

    let contents = tasks.contents.borrow();
    assert_eq!(contents.len(), 2);
    let check = &contents["task-0"];
    assert_eq!(check["name"], "check");
    let types: Vec<&String> = check["types"].as_object().expect("types").keys().collect();
    assert_eq!(types, ["Pair", "Sha"]);
    assert_eq!(contents["task-1"], json!({"name": "own"}));
    // 꺼낸 정의를 다시 꺼내도 그대로다.
    drop(contents);
    assert_eq!(extracted(&tasks, &out), out);
}

#[test]
fn a_task_inside_a_called_definition_is_stored_too() {
    let tasks = Tasks::default();
    let out = extracted(
        &tasks,
        &one_job(vec![json!({"id": "call", "call": {
            "definition": one_job(vec![plain("inner")]), "job": "main"}})]),
    );
    assert_eq!(
        out.pointer("/jobs/0/graph/tasks/0/call/definition/jobs/0/graph/tasks/0/task"),
        Some(&json!("task-0"))
    );
}

/// 틀린 내용의 위치는 정의 안의 위치다.
#[test]
fn errors_in_written_tasks_point_into_the_definition() {
    let refused = |edit: fn(&mut Value)| {
        let mut v = declared();
        edit(&mut v);
        World::new()
            .refused_with(v, json!({"commit": "abc"}))
            .location
    };
    let slot = |i: usize| format!("/jobs/0/graph/tasks/{i}");
    assert_eq!(
        refused(|v| v["tasks"]["check"]["bindings"] = json!({})),
        "/tasks/check/bindings"
    );
    assert_eq!(
        refused(|v| v["tasks"]["Bad Name"] = json!({})),
        "/tasks/Bad Name"
    );
    assert_eq!(
        refused(|v| v["tasks"]["check"]["output_schema"] = json!({"type": "nope"})),
        "/tasks/check/output_schema/type"
    );
    assert_eq!(
        refused(|v| v["jobs"][0]["graph"]["tasks"][0]["use"] = json!("missing")),
        format!("{}/use", slot(0))
    );
    assert_eq!(
        refused(|v| v["jobs"][0]["graph"]["tasks"][0]["command"] = json!({})),
        format!("{}/command", slot(0))
    );
    assert_eq!(
        refused(|v| v["jobs"][0]["graph"]["tasks"][2]["task"]["depends_on"] = json!([])),
        format!("{}/task/depends_on", slot(2))
    );
}

#[test]
fn a_declared_task_runs_inside_a_job_and_alone() {
    let mut w = World::new();
    let run = w.submit_with(declared(), json!({"commit": "abc"}));
    assert_eq!(w.input(&run, "first"), json!({"sha": "abc"}));

    let alone = standalone(&declared(), "check").expect("alone");
    let run = w.submit_with(alone.clone(), json!({"sha": "xyz"}));
    let view = w.view(&run);
    assert_eq!(view.jobs.keys().collect::<Vec<_>>(), ["task"]);
    assert_eq!(w.input(&run, "check"), json!({"sha": "xyz"}));
    w.done(&run, "check", json!({"a": "out"}));
    assert_eq!(
        w.doc(&run, "task")["outputs"]["output"],
        json!({"a": "out"})
    );

    // 단독 실행의 입력은 그 task 의 입력이다. 원래 정의의 입력 이름은 받지 않는다.
    w.refused_with(alone, json!({"commit": "abc"}));
    let e = standalone(&declared(), "nope").expect_err("no such task");
    assert_eq!(e.location, "/tasks");
}
