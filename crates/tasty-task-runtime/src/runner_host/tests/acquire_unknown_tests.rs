//! dispatch 의 풀 게이트 판정. 정의가 없는 풀은 실행하지 않고 실패로 끝낸다. 빈 요소가 없으면 task 의 대기
//! 정책대로 실패하거나, 실행하지 않고 미뤘다가 요소가 돌아온 뒤의 dispatch 가 받아 한 번만 실행한다.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore};

use super::{HostExecutor, RunnerContext};
use crate::pool::PoolManager;
use crate::pool::fixture::{define_slots, holders, outsider_takes, wants};

fn ctx_on(memory: Arc<Mutex<dyn MemoryStorage>>) -> RunnerContext {
    RunnerContext {
        scope_stopping: Arc::new(AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(memory),
        agent_seq: Arc::new(AtomicU64::new(0)),
        host_ipc: Arc::new(OnceLock::new()),
        network: Arc::default(),
        task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
        hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
        agent_turns: Default::default(),
        completion: Arc::new(crate::completion::fixture::Resolver::default()),
        report_limits: Default::default(),
        budget: Default::default(),
        pools: Default::default(),
        host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
        workflow_workspace: Default::default(),
    }
}

/// 풀 `gpu` 의 요소 하나를 입력 `slot` 으로 받는 task.
fn task(marker: &std::path::Path, metadata: serde_json::Value) -> Task {
    let mut task = plain_task(marker, metadata);
    wants(&mut task.contract, "slot", "gpu");
    task
}

fn plain_task(marker: &std::path::Path, metadata: serde_json::Value) -> Task {
    Task {
        id: "t-gpu".to_string(),
        workspace_id: 1,
        name: "gpu".into(),
        command: TaskCommand::Run {
            command: vec![
                "sh".into(),
                "-c".into(),
                format!("echo run >> {}", marker.display()),
            ],
            cwd: None,
        },
        state: TaskState::Running,
        depends_on: vec![],
        on_failure: OnFailure::Abort,
        metadata,
        reserved_for_fallback: false,
        created_by_surface: None,
        contract: None,
        typed_result: None,
        graph_id: None,
        input_snapshot: None,
        accepted: None,
        report_token: None,
        attempt: None,
        route: None,
        skip: None,
        result: None,
        created_at: 0,
        started_at: None,
        finished_at: None,
        run: None,
    }
}

/// `task` 를 저장소에 만든다. 계약이 있는 task 는 실행 전에 입력을 저장하므로 저장소에 있어야 실행된다.
fn stored(ctx: &RunnerContext, task: Task) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: task.workspace_id,
            name: task.name,
            command: task.command,
            depends_on: vec![],
            on_failure: task.on_failure,
            metadata: task.metadata,
            now_ms: 0,
        };
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .create_typed(opts, task.contract.expect("a contract"))
            .unwrap()
    })
}

fn runs(marker: &std::path::Path) -> usize {
    std::fs::read_to_string(marker)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

/// 저장소와, 임시 폴더 `dir` 의 풀 정의를 읽는 executor. `slots` 가 있으면 그 개수의 요소를 가진 풀
/// `gpu` 를 정의한다.
fn executor(dir: &std::path::Path, slots: Option<u32>) -> (HostExecutor, PoolManager) {
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(MemoryStore::open_in_memory().unwrap()));
    let ctx = ctx_on(memory);
    let pools = ctx.pools.clone();
    // 요구하지 않는 풀을 하나 정의해 정의 폴더를 임시 폴더로 정한다.
    define_slots(&pools, dir, "other", 1);
    if let Some(count) = slots {
        define_slots(&pools, dir, "gpu", count);
    }
    (HostExecutor::new(ctx), pools)
}

fn permanent_failure(outcome: DispatchOutcome) -> String {
    match outcome {
        DispatchOutcome::PermanentFail(reason) => reason,
        other => panic!("expected PermanentFail, got {other:?}"),
    }
}

#[test]
fn a_pool_without_a_definition_fails_the_task_without_running_it() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("runs");
    let (mut exec, pools) = executor(dir.path(), None);
    let task = task(&marker, serde_json::Value::Null);

    let reason = permanent_failure(exec.dispatch(&task));
    assert_eq!(reason, "pool: pool 'gpu' is not defined on this machine");
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(runs(&marker), 0, "a task without its pool ran");
    assert!(holders(&pools, "other").is_empty());
}

#[test]
fn a_task_that_does_not_wait_fails_at_once_when_no_element_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("runs");
    let (mut exec, pools) = executor(dir.path(), Some(1));
    outsider_takes(&pools, "gpu", 7).expect("the only element");
    let task = task(&marker, serde_json::json!({"on_unavailable": "fail"}));

    let reason = permanent_failure(exec.dispatch(&task));
    assert_eq!(
        reason,
        "a free element of pool 'gpu' is not available and the task does not wait"
    );
    assert_eq!(runs(&marker), 0);
    assert_eq!(holders(&pools, "gpu"), ["other"]);
}

#[test]
fn a_task_with_a_wait_limit_waits_until_the_limit_and_then_fails() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("runs");
    let (mut exec, pools) = executor(dir.path(), Some(1));
    outsider_takes(&pools, "gpu", 7).expect("the only element");
    let task = task(
        &marker,
        serde_json::json!({"on_unavailable": {"wait_ms": 150}}),
    );

    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    tasty_utils::time::sleep(Duration::from_millis(200));
    let reason = permanent_failure(exec.dispatch(&task));
    assert_eq!(
        reason,
        "a free element of pool 'gpu' is not available after waiting 150 ms"
    );
    assert_eq!(runs(&marker), 0);
}

#[test]
fn a_malformed_wait_policy_fails_the_task_without_running_it() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("runs");
    let (mut exec, pools) = executor(dir.path(), Some(1));
    outsider_takes(&pools, "gpu", 7).expect("the only element");
    let task = task(&marker, serde_json::json!({"on_unavailable": "later"}));

    let reason = permanent_failure(exec.dispatch(&task));
    assert!(reason.contains("on_unavailable"), "{reason}");
    assert_eq!(runs(&marker), 0);
    assert_eq!(holders(&pools, "gpu"), ["other"]);
}

#[test]
fn a_task_waits_while_no_element_is_free_and_the_next_dispatch_runs_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("runs");
    let (mut exec, pools) = executor(dir.path(), Some(1));
    let task = stored(&exec.ctx, task(&marker, serde_json::Value::Null));
    // 터미널이 하나뿐인 요소를 쥐고 있다.
    let held = outsider_takes(&pools, "gpu", 7).expect("the only element");

    for _ in 0..2 {
        assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    }
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(runs(&marker), 0, "nothing runs before an element is taken");
    assert_eq!(holders(&pools, "gpu"), ["other"]);

    pools
        .release_terminal("gpu", &held.id)
        .expect("the terminal's element");
    assert!(holders(&pools, "gpu").is_empty());
    let outcome = exec.dispatch(&task);
    assert!(
        matches!(outcome, DispatchOutcome::Started(_)),
        "{outcome:?}"
    );
    assert_eq!(holders(&pools, "gpu"), std::slice::from_ref(&task.id));
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(10), |_| runs(
            &marker
        ) > 0),
        "the attempt did not run"
    );
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(runs(&marker), 1, "one attempt runs once");
    assert_eq!(holders(&pools, "gpu"), std::slice::from_ref(&task.id));
}
