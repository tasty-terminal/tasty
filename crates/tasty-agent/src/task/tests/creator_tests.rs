//! task 와 workflow 를 만든 surface 의 기록. 저장한 레코드(v1·v2 namespace), 그래프 제출, 실패 뒤 만든
//! inline fallback, workflow 요약의 생성자 집합과 그 집합으로 고른 workflow 목록을 본다.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::{MemoryStore, Scope};
use tempfile::TempDir;

use super::*;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn run_cmd() -> TaskCommand {
    TaskCommand::Run {
        command: vec!["true".into()],
        workspace_id: 1,
        cwd: None,
    }
}

fn opts(name: &str, creator: Option<u32>, workflow: &str) -> TaskCreateOpts {
    TaskCreateOpts {
        workspace_id: 1,
        name: name.to_string(),
        command: run_cmd(),
        depends_on: vec![],
        on_failure: OnFailure::Abort,
        metadata: json!({ "workflow": workflow }),
        now_ms: 1000,
        created_by_surface: creator,
    }
}

fn v2_contract() -> TaskContract {
    serde_json::from_value(json!({"contract_version": 2})).expect("contract")
}

/// 저장된 레코드 그대로. v2 는 envelope 안의 task 다.
fn raw_task(mem: &MemoryStore, task: &Task) -> Value {
    let (key, typed) = if task.is_typed() {
        (typed_task_key(&task.id).unwrap(), true)
    } else {
        (task_key(&task.id).unwrap(), false)
    };
    let entry = mem
        .get(&Scope::Workspace(1), &key)
        .expect("get")
        .expect("stored record");
    let tasty_memory::MemoryValue::Json(v) = entry.value else {
        panic!("json record");
    };
    if typed { v["task"].clone() } else { v }
}

// 만든 surface 가 있으면 v1·v2 레코드 모두 그 값을 저장하고 다시 읽는다. 없으면 레코드에 키가 없고
// (필드가 생기기 전의 레코드와 같은 모양) None 으로 읽는다.
#[test]
fn both_namespaces_store_the_creator_and_read_a_record_without_it_as_none() {
    let (_td, mut mem, seq) = fresh();
    let (v1, v2, v1_none, v2_none) = {
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        (
            store.create(opts("v1", Some(7), "a")).unwrap(),
            store
                .create_typed(opts("v2", Some(7), "a"), v2_contract())
                .unwrap(),
            store.create(opts("v1-none", None, "a")).unwrap(),
            store
                .create_typed(opts("v2-none", None, "a"), v2_contract())
                .unwrap(),
        )
    };
    for t in [&v1, &v2] {
        assert_eq!(
            raw_task(&mem, t)["created_by_surface"],
            json!(7),
            "{}",
            t.name
        );
    }
    for t in [&v1_none, &v2_none] {
        assert!(
            raw_task(&mem, t).get("created_by_surface").is_none(),
            "{}",
            t.name
        );
    }
    let store = TaskStore::new(&mut mem, "_host", &seq);
    for (t, want) in [
        (&v1, Some(7)),
        (&v2, Some(7)),
        (&v1_none, None),
        (&v2_none, None),
    ] {
        let read = store.get(1, &t.id).unwrap().expect("task");
        assert_eq!(read.created_by_surface, want, "{}", t.name);
    }
}

// 실패한 task 대신 만든 inline fallback 은 실패한 task 를 만든 surface 가 만든 것으로 남는다.
#[test]
fn an_inline_fallback_keeps_the_creator_of_the_failed_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let mut main = opts("main", Some(5), "a");
    main.on_failure = OnFailure::Fallback {
        task: None,
        inline: Some(Box::new(InlineFallbackSpec {
            name: "fb".into(),
            command: run_cmd(),
            depends_on_override: None,
            on_failure: OnFailure::Abort,
            metadata: Value::Null,
        })),
    };
    let main = store.create(main).unwrap();
    store
        .set_state(1, &main.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(
            1,
            &main.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let fb = store
        .list(1)
        .unwrap()
        .into_iter()
        .find(|t| t.metadata.get("fallback_of") == Some(&json!(main.id)))
        .expect("inline fallback");
    assert_eq!(fb.created_by_surface, Some(5));
}

fn graph() -> Value {
    json!({"contract_version": 2, "tasks": [
        {"id": "g.a", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]}},
        {"id": "g.b", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]},
         "depends_on": ["g.a"]}]})
}

// 그래프로 제출한 task 는 모두 제출한 surface 를 남긴다. 그 값은 그래프 JSON 으로 받지 않는다.
#[test]
fn a_graph_submission_records_the_submitter_on_every_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let mut spec = TaskGraphSpec::from_json(&graph()).unwrap();
    spec.created_by_surface = Some(9);
    let (_, tasks) = store.submit_graph(1, spec, 0).unwrap();
    assert_eq!(tasks.len(), 2);
    for t in store.list(1).unwrap() {
        assert_eq!(t.created_by_surface, Some(9), "{}", t.id);
    }

    let mut injected = graph();
    injected["created_by_surface"] = json!(9);
    assert!(TaskGraphSpec::from_json(&injected).is_err());
}

// workflow 의 생성자는 소속 task 의 값을 한 번씩 오름차순으로 모은다. 기록이 없는 task 만 있으면 비어 있다.
#[test]
fn a_workflow_lists_every_creator_once_in_order() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store.create(opts("a1", Some(7), "a")).unwrap();
    store.create(opts("a2", Some(3), "a")).unwrap();
    store.create(opts("a3", Some(7), "a")).unwrap();
    store.create(opts("a4", None, "a")).unwrap();
    store.create(opts("old", None, "b")).unwrap();
    store.create(opts("c1", Some(3), "c")).unwrap();
    let workflows = group_tasks_into_workflows(&store.list(1).unwrap());
    let creators: Vec<(&str, Vec<u32>)> = workflows
        .iter()
        .map(|d| (d.id.as_str(), d.created_by_surfaces.clone()))
        .collect();
    assert_eq!(
        creators,
        vec![("m:a", vec![3, 7]), ("m:b", vec![]), ("m:c", vec![3])]
    );

    let ids =
        |workflows: Vec<WorkflowSummary>| workflows.into_iter().map(|d| d.id).collect::<Vec<_>>();
    assert_eq!(
        ids(workflows_created_by(workflows.clone(), 3)),
        vec!["m:a", "m:c"]
    );
    assert_eq!(ids(workflows_created_by(workflows.clone(), 7)), vec!["m:a"]);
    assert!(workflows_created_by(workflows, 4).is_empty());
}
