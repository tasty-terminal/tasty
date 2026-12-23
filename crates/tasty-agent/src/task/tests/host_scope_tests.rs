//! Records live in one host-wide store. The designated workspace is an attribute of a task or run:
//! it partitions lists and lookups, and an id is unique across the whole host.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tempfile::TempDir;

use super::workflow::record;
use super::workflow::run::WorkflowSpec;
use super::*;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn graph(id: &str) -> TaskGraphSpec {
    serde_json::from_value(json!({"contract_version": 2, "tasks": [
        {"id": id, "command": {"kind": "custom", "ipc_method": "system.ping", "params": {}}}]}))
    .expect("graph spec")
}

fn workflow(task: &str) -> WorkflowSpec {
    let spec: Value = json!({"contract_version": 2, "name": "one", "jobs": [
        {"id": "only", "graph": {"tasks": [
            {"id": task, "command": {"kind": "custom", "ipc_method": "system.ping", "params": {}}}]}}
    ]});
    serde_json::from_value(spec).expect("workflow spec")
}

fn ids(tasks: &[Task]) -> Vec<&str> {
    let mut ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn a_task_id_taken_in_one_workspace_is_refused_in_another() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store.submit_graph(1, graph("build"), 0).unwrap();

    let refused = store.submit_graph(2, graph("build"), 1);

    let message = format!("{:?}", refused.expect_err("the id is already taken"));
    assert!(
        message.contains("task id build already exists"),
        "{message}"
    );
    // The same call with an unused id is accepted, so the refusal is about the id.
    store.submit_graph(2, graph("deploy"), 1).unwrap();
}

#[test]
fn lists_and_lookups_are_partitioned_by_the_designated_workspace() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store.submit_graph(1, graph("in-one"), 0).unwrap();
    store.submit_graph(2, graph("in-two"), 0).unwrap();

    assert_eq!(ids(&store.list(1).unwrap()), ["in-one"]);
    assert_eq!(ids(&store.list(2).unwrap()), ["in-two"]);
    assert_eq!(ids(&store.list_all().unwrap()), ["in-one", "in-two"]);
    let id = "in-two".to_string();
    assert!(store.get(1, &id).unwrap().is_none());
    assert_eq!(store.get(2, &id).unwrap().expect("task").workspace_id, 2);
}

#[test]
fn a_task_is_located_by_its_id_alone() {
    let (_td, mut mem, seq) = fresh();
    TaskStore::new(&mut mem, "_host", &seq)
        .submit_graph(7, graph("far"), 0)
        .unwrap();

    let (task, _) = TaskStore::locate(&mem, &"far".to_string())
        .unwrap()
        .expect("located");

    assert_eq!(task.workspace_id, 7);
    assert!(
        TaskStore::locate(&mem, &"missing".to_string())
            .unwrap()
            .is_none()
    );
}

#[test]
fn deleting_through_another_workspace_leaves_the_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store.submit_graph(1, graph("keep"), 0).unwrap();
    let id = "keep".to_string();

    store.delete(2, &id).unwrap();
    assert!(store.get(1, &id).unwrap().is_some());

    store.delete(1, &id).unwrap();
    assert!(store.get(1, &id).unwrap().is_none());
}

#[test]
fn a_run_head_carries_its_workspace_and_is_found_by_id_alone() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let first = store.plan_workflow(1, workflow("a"), 0).unwrap();
    store.submit_workflow(&first).unwrap();
    let second = store.plan_workflow(2, workflow("b"), 1).unwrap();
    store.submit_workflow(&second).unwrap();
    assert_ne!(first.run_id, second.run_id);

    let located = record::locate_head(&mem, &second.run_id)
        .unwrap()
        .expect("head");
    assert_eq!(located.workspace_id, 2);
    assert!(
        record::read_head(&mem, 1, &second.run_id)
            .unwrap()
            .is_none()
    );
    assert!(
        record::read_head(&mem, 2, &second.run_id)
            .unwrap()
            .is_some()
    );
    let of = |ws| -> Vec<String> {
        let list = record::list_heads(&mem, ws).unwrap();
        list.heads.into_iter().map(|h| h.run_id).collect()
    };
    assert_eq!(of(1), std::slice::from_ref(&first.run_id));
    assert_eq!(of(2), std::slice::from_ref(&second.run_id));
    assert_eq!(record::list_all_heads(&mem).unwrap().heads.len(), 2);
}
