//! 훅 대기는 건 회차에만 보고한다 — 늦게 온 옛 회차의 훅이 다음 회차를 끝내지 않는다.
//! 재시작 뒤 옛 회차의 보고도 지금 회차를 끝내지 않는다.

use std::sync::{Arc, Mutex, OnceLock};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::task::Completion;
use tasty_agent::{TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};

use super::{expire_overdue_hook_waits, purge_and_reload_on_restart};
use crate::hook_wait::HookWaitOwner;
use crate::runner_host::{HANDLE_ATTEMPT_FIELD, RunnerContext, handle_key, run_result_key};
use crate::test_runs::{custom, read_in, run_of, started_in};

fn ctx() -> (tempfile::TempDir, RunnerContext) {
    let td = tempfile::tempdir().unwrap();
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    let ctx = RunnerContext {
        scope_stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(mem))),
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
        run_root: crate::test_runs::run_root(),
    };
    (td, ctx)
}

fn with_store<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    ctx.with_store(|mem| f(&mut TaskStore::new(mem, HOST_OWNER)))
}

fn state(ctx: &RunnerContext) -> TaskState {
    read_in(ctx, "tr-p").state
}

fn register(ctx: &RunnerContext, hook_id: u64, attempt: &str) {
    ctx.hook_task_waits.register_owned(
        hook_id,
        1,
        "tr-p".into(),
        2000,
        HookWaitOwner {
            completion: ctx.task_waker_hub.clone(),
        },
        Some(attempt.into()),
    );
}

#[test]
fn an_expired_wait_from_an_earlier_attempt_leaves_the_current_run_alone() {
    let (_td, ctx) = ctx();
    retried_to_second_attempt(&ctx);
    register(&ctx, 1, "tr-p#1");
    expire_overdue_hook_waits(&ctx, 5000);
    assert_eq!(
        state(&ctx),
        TaskState::Running,
        "tr-p#1 의 만료가 p#2 를 끝냈다"
    );
    assert!(ctx.hook_task_waits.is_empty());

    register(&ctx, 2, "tr-p#2");
    expire_overdue_hook_waits(&ctx, 5000);
    assert!(matches!(state(&ctx), TaskState::Failed { .. }));
}

/// 실패한 `p#1` 을 재시도해 `p#2` 가 Running 인 상태를 만든다.
fn retried_to_second_attempt(ctx: &RunnerContext) {
    started_in(ctx, run_of("tr-p", custom("system.ping")));
    with_store(ctx, |s| {
        let p = "tr-p".to_string();
        s.complete(1, &p, Completion::failed(None, "boom".into()), 2)
            .unwrap();
        s.retry(1, &p, 3).unwrap();
        s.set_state(1, &p, TaskState::Running, 4).unwrap();
    });
}

/// 죽은 pid 의 shell handle 을 `attempt` 회차로 저장한다. 보통 존재하지 않는 큰 PID 를 쓴다.
fn put_dead_handle(ctx: &RunnerContext, attempt: &str) {
    let mut v = crate::test_runs::supervised_handle(0xFFFF_FFFE);
    v[HANDLE_ATTEMPT_FIELD] = attempt.into();
    put(ctx, &handle_key("tr-p"), v);
}

fn put(ctx: &RunnerContext, key: &str, mut v: serde_json::Value) {
    // handle 은 그 task 가 지정한 workspace 를 값에 싣는다.
    if key.starts_with(crate::runner_host::HANDLE_KEY_PREFIX)
        && let Some(handle) = v.as_object_mut()
    {
        handle.insert("workspace_id".into(), 1.into());
    }
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            key,
            &MemoryValue::Json(v),
            &PutOpts::default(),
        )
        .unwrap();
    });
}

fn handle_left(ctx: &RunnerContext) -> bool {
    ctx.with_store(|mem| mem.get(&Scope::Global, &handle_key("tr-p")).unwrap())
        .is_some()
}

#[test]
fn a_late_restart_report_from_an_earlier_attempt_leaves_the_retried_run_alone() {
    let (_td, ctx) = ctx();
    retried_to_second_attempt(&ctx);

    // 죽은 pid: 옛 회차의 handle 은 지우되 p#2 를 끝내지 않는다.
    put_dead_handle(&ctx, "tr-p#1");
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(
        state(&ctx),
        TaskState::Running,
        "tr-p#1 의 복구 보고가 p#2 를 끝냈다"
    );
    assert!(!handle_left(&ctx));

    // 저장된 실행 결과: 같은 규칙.
    put_dead_handle(&ctx, "tr-p#1");
    put(
        &ctx,
        &run_result_key("tr-p"),
        serde_json::json!({"kind": "failed", "nonce": crate::test_runs::RUN_NONCE, "error": "old run"}),
    );
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(
        state(&ctx),
        TaskState::Running,
        "tr-p#1 의 저장 결과가 p#2 를 끝냈다"
    );
    assert!(!handle_left(&ctx));

    // 지금 회차의 handle 은 그대로 보고한다.
    put_dead_handle(&ctx, "tr-p#2");
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state(&ctx), TaskState::Unknown { .. }));
    let attempt = read_in(&ctx, "tr-p").attempt;
    assert_eq!(attempt.expect("attempt").id, "tr-p#2");
}
