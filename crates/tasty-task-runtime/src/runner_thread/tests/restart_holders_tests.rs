//! 재시작 뒤 Run 의 점유: 프로세스가 살아 있으면 유지하고, 끝난 것을 확인한 뒤 반환한다.
//! 감시할 Run 이 없는 점유는 이전처럼 부팅 정리가 반환하고 실패로 끝낸다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::runner::{DispatchHandle, TaskExecutor};
use tasty_agent::semaphore::SEMAPHORE_KEY_PREFIX;
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{
    LeaseMode, LeaseStore, OnFailure, SemaphoreStore, TaskCommand, TaskState, TaskStore,
};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};

use super::super::purge_and_reload_on_restart;
use crate::runner_host::{HostExecutor, RunnerContext, handle_key, run_result_key};

const DEAD_PID: u32 = 0xFFFF_FFFE;

fn ctx() -> (tempfile::TempDir, RunnerContext) {
    let td = tempfile::tempdir().unwrap();
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    let ctx = RunnerContext {
        scope_stopping: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(mem))),
        agent_seq: Arc::new(AtomicU64::new(0)),
        host_ipc: Arc::new(OnceLock::new()),
        task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
        hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
        agent_turns: Default::default(),
        completion: Arc::new(crate::completion::fixture::Resolver::default()),
        report_limits: Default::default(),
        budget: Default::default(),
        host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
    };
    (td, ctx)
}

/// Running run task 하나. `metadata` 로 점유를 정하고 그 점유를 실제로 얻어 둔다.
fn running_holder(ctx: &RunnerContext, metadata: serde_json::Value) -> String {
    let command = TaskCommand::Run {
        command: vec!["sleep".into(), "40".into()],
        workspace_id: 1,
        cwd: None,
    };
    running_holder_of(ctx, metadata, command)
}

fn running_holder_of(
    ctx: &RunnerContext,
    metadata: serde_json::Value,
    command: TaskCommand,
) -> String {
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref());
        let t = store
            .create(TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: "semhold".into(),
                command,
                depends_on: vec![],
                on_failure: OnFailure::Abort,
                metadata,
                now_ms: 1000,
            })
            .unwrap();
        store.set_state(1, &t.id, TaskState::Running, 1100).unwrap();
        t.id
    })
}

fn put(ctx: &RunnerContext, key: &str, v: serde_json::Value) {
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Workspace(1),
            key,
            &MemoryValue::Json(v),
            &PutOpts::default(),
        )
        .unwrap();
    });
}

fn put_run_handle(ctx: &RunnerContext, task_id: &str, pid: u32) {
    put(
        ctx,
        &handle_key(task_id),
        serde_json::json!({"kind": "shell_process", "data": {"pid": pid}}),
    );
}

fn state_of(ctx: &RunnerContext, id: &str) -> TaskState {
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .get(1, &id.to_string())
            .unwrap()
            .unwrap()
            .state
    })
}

fn gpu_with_one_permit(ctx: &RunnerContext, holder: &str) {
    ctx.with_store(|mem| {
        let mut sem = SemaphoreStore::new(mem, HOST_OWNER);
        sem.create(1, "gpu", 1, 1000).unwrap();
        assert!(sem.acquire(1, "gpu", holder, None, 1000).unwrap().acquired);
    });
}

fn gpu_holders(ctx: &RunnerContext) -> Vec<String> {
    ctx.with_store(|mem| {
        SemaphoreStore::new(mem, HOST_OWNER)
            .get(1, "gpu")
            .unwrap()
            .unwrap()
            .holders
            .into_iter()
            .map(|h| h.id)
            .collect()
    })
}

fn another_task_gets_gpu(ctx: &RunnerContext) -> bool {
    ctx.with_store(|mem| {
        SemaphoreStore::new(mem, HOST_OWNER)
            .acquire(1, "gpu", "sem2", None, 2000)
            .unwrap()
            .acquired
    })
}

/// 리뷰 재현: permit 1 자원을 쥔 run 이 재시작 뒤에도 살아 있으면 다른 task 가 그 permit 을
/// 얻으면 안 된다. 프로세스가 끝나 결과를 회수할 수 없으면 결과 불명이 되고 그때 반환한다.
#[test]
fn a_live_run_keeps_its_permit_until_it_ends_after_a_restart() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, serde_json::json!({"semaphore": {"name": "gpu"}}));
    gpu_with_one_permit(&ctx, &id);
    put_run_handle(&ctx, &id, std::process::id());

    // 부팅 정리와 러너 시작 정리 둘 다 같은 판정을 한다.
    for _ in 0..2 {
        let restored = purge_and_reload_on_restart(&ctx, 1);
        assert_eq!(restored.len(), 1, "살아 있는 Run 을 복원한다");
        assert_eq!(state_of(&ctx, &id), TaskState::Running);
        assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    }
    assert!(
        !another_task_gets_gpu(&ctx),
        "살아 있는 Run 의 permit 을 넘겼다"
    );

    // 러너가 감시하기 전에 프로세스가 끝났고 저장된 종료 결과가 없다.
    put_run_handle(&ctx, &id, DEAD_PID);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert!(
        gpu_holders(&ctx).is_empty(),
        "끝난 Run 의 permit 을 반환한다"
    );
    assert!(another_task_gets_gpu(&ctx));
}

#[test]
fn an_ended_run_with_a_saved_result_finishes_and_returns_its_permit() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, serde_json::json!({"semaphore": {"name": "gpu"}}));
    gpu_with_one_permit(&ctx, &id);
    put_run_handle(&ctx, &id, DEAD_PID);
    put(
        &ctx,
        &run_result_key(&id),
        serde_json::json!({"kind": "done", "exit_code": 0, "pid": DEAD_PID}),
    );

    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(state_of(&ctx, &id), TaskState::Succeeded);
    assert!(gpu_holders(&ctx).is_empty());
}

/// 감시할 Run handle 이 없으면(다른 dispatch 종류, handle 없음) 이전처럼 반환하고 실패로 끝낸다.
#[test]
fn a_holder_without_a_run_to_watch_is_still_failed_and_released() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, serde_json::json!({"semaphore": {"name": "gpu"}}));
    gpu_with_one_permit(&ctx, &id);

    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"));
    assert!(gpu_holders(&ctx).is_empty());
}

/// lease 도 같다. 살아 있는 동안 TTL 이 지나 다른 holder 가 그 자원을 얻었다면, 끝난 Run 의
/// 반환은 그 holder 의 lease 를 건드리지 않는다.
#[test]
fn a_restored_run_returns_only_a_lease_it_still_holds() {
    let (_td, ctx) = ctx();
    let id = running_holder(
        &ctx,
        serde_json::json!({"lease": {"resource": "db", "ttl_ms": 1}}),
    );
    let lease_holder = |ctx: &RunnerContext| {
        ctx.with_store(|mem| {
            LeaseStore::new(mem, HOST_OWNER)
                .get(1, "db")
                .unwrap()
                .map(|l| l.holder)
        })
    };
    ctx.with_store(|mem| {
        let acquired = LeaseStore::new(mem, HOST_OWNER)
            .acquire(1, "db", &id, None, LeaseMode::Fail, 1000)
            .unwrap()
            .acquired;
        assert!(acquired);
    });
    put_run_handle(&ctx, &id, std::process::id());
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(state_of(&ctx, &id), TaskState::Running);
    assert_eq!(lease_holder(&ctx), Some(id.clone()));

    // TTL 이 지나 다른 holder 가 얻은 경우(자원의 TTL 은 재시작과 무관하게 적용된다).
    ctx.with_store(|mem| {
        let mut leases = LeaseStore::new(mem, HOST_OWNER);
        leases.release(1, "db", &id).unwrap();
        let acquired = leases
            .acquire(1, "db", "other", None, LeaseMode::Fail, 2000)
            .unwrap()
            .acquired;
        assert!(acquired);
    });
    put_run_handle(&ctx, &id, DEAD_PID);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert_eq!(lease_holder(&ctx), Some("other".to_string()));
}

/// 러너가 복원한 Run 을 감시하다 끝나면 executor 가 넘겨받은 permit 을 반환한다.
#[test]
fn the_runner_returns_the_permit_of_a_run_it_adopted() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, serde_json::json!({"semaphore": {"name": "gpu"}}));
    gpu_with_one_permit(&ctx, &id);
    let task = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .get(1, &id)
            .unwrap()
            .unwrap()
    });
    let mut exec = HostExecutor::new(ctx.clone());
    exec.adopt_restored_run(1, &task);
    exec.release_permit(&id);
    assert!(gpu_holders(&ctx).is_empty());
}

/// 맡긴 실행을 넘겨받은 러너가 한 번도 조회하기 전에 그 task 가 취소돼도, 맡은 머신의 실행이 끝난
/// 것을 확인할 때까지 permit 과 handle 을 남긴다.
#[test]
fn a_placed_run_cancelled_before_its_first_poll_keeps_the_permit() {
    let (_td, ctx) = ctx();
    let method = tasty_agent::task::workflow::placed::RUN_METHOD;
    let command = serde_json::from_value(serde_json::json!({
        "kind": "custom", "ipc_method": method, "params": {}}))
    .unwrap();
    let semaphore = serde_json::json!({"semaphore": {"name": "gpu"}});
    let id = running_holder_of(&ctx, semaphore, command);
    gpu_with_one_permit(&ctx, &id);
    // 어느 머신 목록에도 없는 이름이라 회수가 닿을 곳이 없다.
    let mut handle = serde_json::to_value(DispatchHandle::PolledDispatch {
        workspace_id: 1,
        poll_method: method.into(),
        poll_params: serde_json::json!({"key": "k", "params": {}}),
        state_field: "state".into(),
        terminal_states: vec![],
        failure_states: vec![],
        interval_ms: 250,
        deadline_ms: None,
    })
    .unwrap();
    handle["placed"] = serde_json::json!({"state": "running", "workspace_id": 4,
        "machine": "no-such-machine-in-tests", "workflow": "w:abc", "run_id": "abc"});
    put(&ctx, &handle_key(&id), handle);

    let restored = purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(restored.len(), 1);
    let mut exec = HostExecutor::new(ctx.clone());
    super::adopt_reloaded(&ctx, 1, &mut exec, &id).unwrap();
    cancel(&ctx, &id);
    exec.release_permit(&id);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert!(handle_left(&ctx, &id));
}

fn cancel(ctx: &RunnerContext, id: &str) {
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .set_state(1, &id.to_string(), TaskState::Cancelled, 3000)
            .unwrap();
    });
}

/// 점유(semaphore·lease)를 쥔 Running run 하나. 프로세스는 살아 있다.
fn running_run_with_holdings(ctx: &RunnerContext) -> String {
    let id = running_holder(
        ctx,
        serde_json::json!({"semaphore": {"name": "gpu"}, "lease": {"resource": "db"}}),
    );
    gpu_with_one_permit(ctx, &id);
    ctx.with_store(|mem| {
        let acquired = LeaseStore::new(mem, HOST_OWNER)
            .acquire(1, "db", &id, None, LeaseMode::Fail, 1000)
            .unwrap()
            .acquired;
        assert!(acquired);
    });
    put_run_handle(ctx, &id, std::process::id());
    id
}

fn lease_holder(ctx: &RunnerContext) -> Option<String> {
    ctx.with_store(|mem| {
        LeaseStore::new(mem, HOST_OWNER)
            .get(1, "db")
            .unwrap()
            .map(|l| l.holder)
    })
}

fn handle_left(ctx: &RunnerContext, id: &str) -> bool {
    ctx.with_store(|mem| {
        mem.get(&Scope::Workspace(1), &handle_key(id))
            .unwrap()
            .is_some()
    })
}

/// 재시작 뒤 러너를 켜기 전에 취소한 run: 다음 부팅 정리가 남은 점유를 반환한다.
#[test]
fn a_run_cancelled_while_no_runner_watched_it_returns_its_holdings_on_restart() {
    let (_td, ctx) = ctx();
    let id = running_run_with_holdings(&ctx);
    // 재시작: 살아 있는 Run 이라 점유를 유지한다.
    super::super::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);

    cancel(&ctx, &id);
    super::super::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "취소한 run 의 permit 이 남았다"
    );
    assert_eq!(lease_holder(&ctx), None, "취소한 run 의 lease 가 남았다");
    assert!(!handle_left(&ctx, &id));
    assert!(another_task_gets_gpu(&ctx));
}

/// 러너를 멈춘 동안 취소한 run: 러너를 다시 켤 때 정리가 남은 점유를 반환한다.
#[test]
fn a_run_cancelled_while_the_runner_was_stopped_returns_its_holdings_on_start() {
    let (_td, ctx) = ctx();
    let id = running_run_with_holdings(&ctx);
    cancel(&ctx, &id);

    let registry = crate::runner_thread::RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !gpu_holders(&ctx).is_empty() && std::time::Instant::now() < deadline {
        tasty_utils::time::sleep(std::time::Duration::from_millis(20));
    }
    registry.stop(1);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "취소한 run 의 permit 이 남았다"
    );
    assert_eq!(lease_holder(&ctx), None, "취소한 run 의 lease 가 남았다");
    assert!(!handle_left(&ctx, &id));
}

/// 저장된 실행 결과가 다른 프로세스의 것이면 이 회차의 결과로 쓰지 않는다. 러너가 꺼진 동안 취소된 앞 회차의
/// 결과는 handle 을 정리한 뒤에도 남을 수 있다.
#[test]
fn a_saved_result_of_another_process_does_not_finish_the_run() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, serde_json::json!({}));
    put_run_handle(&ctx, &id, DEAD_PID);
    put(
        &ctx,
        &run_result_key(&id),
        serde_json::json!({"kind": "done", "exit_code": 0, "pid": 7, "output": {"pid": 7}}),
    );
    purge_and_reload_on_restart(&ctx, 1);
    let state = state_of(&ctx, &id);
    assert!(
        matches!(state, TaskState::Unknown { .. }),
        "다른 프로세스의 결과로 끝났다: {state:?}"
    );
}

/// PID 가 같아도 시작 시각이 다르면 다른 프로세스의 결과다(PID 는 다시 쓰인다).
#[test]
fn a_saved_result_of_an_earlier_process_with_the_same_pid_does_not_finish_the_run() {
    for (saved, finishes) in [(1, false), (2, true)] {
        let (_td, ctx) = ctx();
        let id = running_holder(&ctx, serde_json::json!({}));
        put(
            &ctx,
            &handle_key(&id),
            serde_json::json!({"kind": "shell_process", "data": {"pid": DEAD_PID}, "started_at": 2}),
        );
        put(
            &ctx,
            &run_result_key(&id),
            serde_json::json!({"kind": "done", "exit_code": 0, "pid": DEAD_PID, "started_at": saved}),
        );
        purge_and_reload_on_restart(&ctx, 1);
        let state = state_of(&ctx, &id);
        assert_eq!(
            state == TaskState::Succeeded,
            finishes,
            "started_at={saved}: {state:?}"
        );
    }
}

fn faulty_ctx(faults: &Arc<Faults>) -> RunnerContext {
    let (_td, mut ctx) = ctx();
    ctx.memory = tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(
        FaultyStore::new(faults.clone()),
    )));
    ctx
}

fn db_leased_to(ctx: &RunnerContext, holder: &str) {
    ctx.with_store(|mem| {
        LeaseStore::new(mem, HOST_OWNER)
            .acquire(1, "db", holder, None, LeaseMode::Fail, 1000)
            .unwrap()
    });
}

/// 감시할 실행이 없는 회차가 두 점유를 모두 쥐었으면 둘 다 돌려준다.
#[test]
fn a_holder_of_both_kinds_without_a_run_returns_both() {
    let (_td, ctx) = ctx();
    let id = running_holder(
        &ctx,
        serde_json::json!({"semaphore": {"name": "gpu"}, "lease": {"resource": "db"}}),
    );
    gpu_with_one_permit(&ctx, &id);
    db_leased_to(&ctx, &id);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"));
    assert!(gpu_holders(&ctx).is_empty());
    assert_eq!(lease_holder(&ctx), None);
}

/// 정리가 점유를 돌려주지 못해도 task 는 실패로 끝난다. 남은 handle 로 다음 정리가 다시 돌려준다.
fn failed_holder_with_a_handle_left(faults: &Arc<Faults>) -> (RunnerContext, String) {
    let ctx = faulty_ctx(faults);
    let id = running_holder(
        &ctx,
        serde_json::json!({"semaphore": {"name": "gpu"}, "lease": {"resource": "db"}}),
    );
    gpu_with_one_permit(&ctx, &id);
    db_leased_to(&ctx, &id);
    put(
        &ctx,
        &handle_key(&id),
        serde_json::to_value(DispatchHandle::AwaitExternal {
            wait_key: "1".into(),
            deadline_ms: u64::MAX,
        })
        .unwrap(),
    );
    Faults::arm(&faults.key_writes, u32::MAX);
    purge_and_reload_on_restart(&ctx, 1);
    Faults::arm(&faults.key_writes, 0);
    assert!(
        matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"),
        "돌려주지 못한 점유가 task 를 붙잡았다"
    );
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert_eq!(lease_holder(&ctx), None, "쓸 수 있는 lease 는 돌려준다");
    assert!(handle_left(&ctx, &id));
    (ctx, id)
}

#[test]
fn the_next_start_returns_what_the_cleanup_could_not() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let (ctx, id) = failed_holder_with_a_handle_left(&faults);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(gpu_holders(&ctx).is_empty());
    assert!(!handle_left(&ctx, &id));
}

#[test]
fn a_running_runner_returns_what_the_cleanup_could_not() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let (ctx, id) = failed_holder_with_a_handle_left(&faults);
    super::super::settle::settle_unwatched_handles(&ctx, 1, &mut Default::default(), |_| false);
    assert!(gpu_holders(&ctx).is_empty());
    assert!(!handle_left(&ctx, &id));
}
