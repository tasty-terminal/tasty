//! 풀 요소 입력의 그래프 검증 — 출처, 요소 하나를 받는 task 의 수, 없어진 `pass` 표기.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tempfile::TempDir;

use super::*;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn tree() -> Value {
    json!({"type": "object", "fields": {"tree": {"type": "pool_element", "pool": "trees"}}})
}

fn task(id: &str, extra: Value) -> Value {
    let mut t = json!({"id": id,
        "command": {"kind": "custom", "ipc_method": "system.ping", "params": {}}});
    for (k, v) in extra.as_object().expect("object") {
        t[k] = v.clone();
    }
    t
}

/// 요소를 풀에서 받는 task. 뒤 task 로 넘긴다는 표기는 없다.
fn taker(id: &str) -> Value {
    task(
        id,
        json!({"input_schema": tree(), "bindings": {"tree": {"take": "trees"}}}),
    )
}

fn receiver(id: &str, from: &str) -> Value {
    task(
        id,
        json!({"input_schema": tree(),
            "bindings": {"tree": {"from_task": from, "read": "element", "pointer": "/tree"}}}),
    )
}

fn submit(tasks: Vec<Value>) -> Result<usize, String> {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let spec: TaskGraphSpec =
        serde_json::from_value(json!({"contract_version": 2, "tasks": tasks}))
            .map_err(|e| e.to_string())?;
    store
        .submit_graph(1, spec, 0)
        .map_err(|e| e.to_string())
        .map(|_| store.list(1).expect("list").len())
}

#[test]
fn an_element_is_taken_and_received_by_one_later_task() {
    assert_eq!(
        submit(vec![taker("assign"), receiver("build", "assign")]),
        Ok(2)
    );
    // 받은 task 의 요소를 다시 다음 task 가 받는 사슬도 받는다.
    assert_eq!(
        submit(vec![
            taker("assign"),
            receiver("build", "assign"),
            receiver("clean", "build")
        ]),
        Ok(3)
    );
}

#[test]
fn an_element_that_two_tasks_receive_is_rejected() {
    let err = submit(vec![
        taker("assign"),
        receiver("build", "assign"),
        receiver("lint", "assign"),
    ])
    .unwrap_err();
    assert!(
        err.contains("a pool element is connected to one task at a time"),
        "{err}"
    );
    assert!(err.contains("build") && err.contains("lint"), "{err}");
}

#[test]
fn an_element_is_received_only_from_a_task_that_has_that_element_input() {
    let plain = task(
        "plain",
        json!({"input_schema": {"type": "object", "fields": {"n": {"type": "int64"}}},
            "bindings": {"n": {"literal": 1}}}),
    );
    let err = submit(vec![plain, receiver("build", "plain")]).unwrap_err();
    assert!(
        err.contains("task plain has no pool element input to hand on"),
        "{err}"
    );
    // 앞 task 에 없는 필드 이름은 받지 못한다.
    let mut other = receiver("build", "assign");
    other["bindings"]["tree"]["pointer"] = json!("/other");
    assert!(submit(vec![taker("assign"), other]).is_err());
}

#[test]
fn the_pass_key_is_not_part_of_a_task() {
    let mut assign = taker("assign");
    assign["pass"] = json!(["tree"]);
    let err = submit(vec![assign, receiver("build", "assign")]).unwrap_err();
    assert!(err.contains("unknown field `pass`"), "{err}");
}

#[test]
fn an_element_input_needs_an_element_source() {
    for (binding, expected) in [
        (
            json!({"literal": "/x"}),
            "a pool element input is filled by",
        ),
        (
            json!({"take": "gpus"}),
            "the input takes an element of pool 'trees' but 'take' names pool 'gpus'",
        ),
        (
            json!({"from_task": "assign", "pointer": "/tree"}),
            "a pool element comes from another task as",
        ),
    ] {
        let t = task(
            "build",
            json!({"input_schema": tree(), "bindings": {"tree": binding}}),
        );
        let err = submit(vec![taker("assign"), t]).unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
    // 요소가 아닌 필드는 take 로 채우지 못한다.
    let plain = task(
        "plain",
        json!({"input_schema": {"type": "object", "fields": {"n": {"type": "string"}}},
            "bindings": {"n": {"take": "trees"}}}),
    );
    let err = submit(vec![plain]).unwrap_err();
    assert!(
        err.contains("'take' fills an input field of type pool_element"),
        "{err}"
    );
}

#[test]
fn the_element_type_is_only_a_field_of_the_input() {
    let nested = task(
        "nested",
        json!({"input_schema": {"type": "object", "fields": {"all": {"type": "list",
            "items": {"type": "pool_element", "pool": "trees"}}}},
            "bindings": {"all": {"literal": []}}}),
    );
    let err = submit(vec![nested]).unwrap_err();
    assert!(err.contains("the pool_element type is used"), "{err}");

    let output = task(
        "out",
        json!({"output_schema": {"type": "pool_element", "pool": "trees"}}),
    );
    let err = submit(vec![output]).unwrap_err();
    assert!(err.contains("a later task receives an element"), "{err}");

    let optional = task(
        "opt",
        json!({"input_schema": {"type": "object", "fields": {
            "tree": {"type": "pool_element", "pool": "trees", "optional": true}}},
            "bindings": {"tree": {"take": "trees"}}}),
    );
    let err = submit(vec![optional]).unwrap_err();
    assert!(err.contains("cannot be optional"), "{err}");
}
