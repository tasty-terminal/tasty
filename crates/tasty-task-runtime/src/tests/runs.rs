//! 시험이 창구를 거치지 않고 저장소에 바로 만드는 실행 기록.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};
use tasty_agent::task::record_limit::MAX_RECORD_BEFORE_RESULT_BYTES;
use tasty_agent::task::task_run::{ElementOrigin, RunDefinition, RunOrigin, new_run};
use tasty_agent::{Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};
use tasty_utils::local_path::LocalPathExt as _;

use crate::runner_host::RunnerContext;

/// 시험이 `run` 의 실행 폴더를 두는 곳. 폴더 이름은 실행마다 달라 시험끼리 겹치지 않는다. 실행이 끝까지 정리되면
/// 비므로 하나만 둔다. 다른 시험 폴더와 같이 임시 폴더에 두어, 빌드로 바쁜 디스크를 기다리지 않는다.
pub(crate) fn run_root() -> Arc<PathBuf> {
    static ROOT: OnceLock<Arc<PathBuf>> = OnceLock::new();
    let root =
        ROOT.get_or_init(|| Arc::new(std::env::temp_dir().join_local("tasty-test-task-runs")));
    root.clone()
}

/// [`supervised_handle`] 의 nonce. 실행 폴더는 없다.
pub(crate) const RUN_NONCE: &str = "0123456789abcdef0123456789abcdef";

/// `pid` 를 감독으로 적은 handle 레코드. 지금 도는 프로세스면 그 시작 시각을 적는다.
pub(crate) fn supervised_handle(pid: u32) -> Value {
    let started_at = tasty_agent::platform::process_start::start_time(pid);
    supervised_since(pid, started_at.unwrap_or(1))
}

pub(crate) fn supervised_since(pid: u32, started_at: u64) -> Value {
    json!({"kind": "shell_process", "data": {"pid": pid}, "started_at": started_at,
        "supervised": {"nonce": RUN_NONCE, "boot_id": null}})
}

/// workspace 1 에서 `content` 를 도는 실행. 저장소의 목록은 `tr-` 로 시작하는 id 만 보여 준다.
pub(crate) fn run_of(id: &str, content: Value) -> Task {
    run_with(id, content, Value::Null)
}

pub(crate) fn run_with(id: &str, content: Value, input: Value) -> Task {
    run_in(1, id, content, input)
}

pub(crate) fn run_in(workspace_id: u32, id: &str, content: Value, input: Value) -> Task {
    let origin = RunOrigin {
        key: id.into(),
        task_id: "test".into(),
        version: "0".repeat(32),
        input,
        elements: Default::default(),
        keep: Vec::new(),
        refused: None,
        retried: false,
        reopened: 0,
    };
    let definition = RunDefinition::read_runnable(&content);
    let limit = MAX_RECORD_BEFORE_RESULT_BYTES;
    let mut run = new_run(workspace_id, origin, definition, 1000, limit);
    run.id = id.into();
    run
}

pub(crate) fn command_run(id: &str, command: TaskCommand) -> Task {
    run_of(id, json!({"command": command}))
}

/// 셸 명령 하나를 도는 정의.
pub(crate) fn sh(script: &str) -> Value {
    json!({"command": {"kind": "run", "command": ["sh", "-c", script]}})
}

/// 응답을 바로 받는 IPC 호출 하나를 하는 정의.
pub(crate) fn custom(method: &str) -> Value {
    json!({"command": {"kind": "custom", "ipc_method": method, "params": {}}})
}

/// 입력 필드 `field` 에 요소 하나를 `from` 에서 받게 한다.
pub(crate) fn receiving(mut run: Task, field: &str, from: ElementOrigin) -> Task {
    let mut schema = match &run.contract.input_schema {
        Some(schema) => serde_json::to_value(schema).expect("an input type"),
        None => json!({"type": "object", "fields": {}}),
    };
    schema["fields"][field] = json!({"type": "pool_element"});
    run.contract.input_schema = Some(serde_json::from_value(schema).expect("an input type"));
    if run.run.input.is_null() {
        run.run.input = json!({});
    }
    run.run.elements.insert(field.into(), from);
    run
}

/// 실행을 저장한다. 실행할 수 없는 정의면 시험이 잘못된 것이다.
pub(crate) fn stored(mem: &mut dyn MemoryStorage, run: Task) -> Task {
    assert_eq!(run.run.refused, None, "{}", run.id);
    let mut store = TaskStore::new(mem, HOST_OWNER);
    assert_eq!(
        store.create_run(&run).expect("a stored run"),
        (run.id.clone(), true)
    );
    run
}

/// 실행을 저장하고 첫 회차를 시작한 상태로 둔다. 러너가 실행을 넘겨받는 모양이다.
pub(crate) fn started(mem: &mut dyn MemoryStorage, run: Task) -> Task {
    let run = stored(mem, run);
    TaskStore::new(mem, HOST_OWNER)
        .set_state(run.workspace_id, &run.id, TaskState::Running, 1100)
        .expect("a started run")
}

pub(crate) fn read(mem: &mut dyn MemoryStorage, id: &str) -> Task {
    TaskStore::locate(&*mem, &id.to_string())
        .expect("a readable run")
        .expect("a run")
        .0
}

pub(crate) fn stored_in(ctx: &RunnerContext, run: Task) -> Task {
    ctx.with_store(|mem| stored(mem, run))
}

pub(crate) fn started_in(ctx: &RunnerContext, run: Task) -> Task {
    ctx.with_store(|mem| started(mem, run))
}

pub(crate) fn read_in(ctx: &RunnerContext, id: &str) -> Task {
    ctx.with_store(|mem| read(mem, id))
}
