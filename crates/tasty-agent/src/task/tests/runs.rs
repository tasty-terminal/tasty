//! 시험이 함께 쓰는 실행 기록.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tasty_utils::local_path::LocalPathExt as _;
use tempfile::TempDir;

use crate::task::record_limit::MAX_RECORD_BEFORE_RESULT_BYTES;
use crate::task::task_run::{RunDefinition, RunOrigin, new_run};
use crate::task::{Task, TaskStore};

pub(crate) fn fresh_store() -> (TempDir, MemoryStore) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem)
}

pub(crate) fn origin(id: &str, input: Value) -> RunOrigin {
    RunOrigin {
        key: id.into(),
        task_id: "test".into(),
        version: "0".repeat(32),
        input,
        elements: BTreeMap::new(),
        keep: Vec::new(),
        refused: None,
        retried: false,
        reopened: 0,
    }
}

/// 명령과 규칙(입출력 타입 등)으로 만든 정의의 실행. 읽기 쉽게 id 를 정해 준다.
pub(crate) fn run_of(id: &str, command: Value, rules: Value) -> Task {
    run_with(id, command, rules, Value::Null)
}

pub(crate) fn run_with(id: &str, command: Value, rules: Value, input: Value) -> Task {
    let mut content = json!({ "command": command });
    if let (Some(all), Value::Object(rules)) = (content.as_object_mut(), rules) {
        all.extend(rules);
    }
    let mut run = new_run(
        1,
        origin(id, input),
        RunDefinition::read(&content),
        0,
        MAX_RECORD_BEFORE_RESULT_BYTES,
    );
    run.id = id.into();
    run
}

/// [`run_of`] 의 실행을 저장한다. 실행할 수 없는 정의면 시험이 잘못된 것이다.
pub(crate) fn create(store: &mut TaskStore, id: &str, command: Value, rules: Value) -> Task {
    let run = run_of(id, command, rules);
    assert_eq!(run.run.refused, None, "{id}");
    assert_eq!(store.create_run(&run).expect("create").0, id);
    run
}

pub(crate) fn echo() -> Value {
    json!({"kind": "run", "command": ["true"]})
}

pub(crate) fn ping() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}
