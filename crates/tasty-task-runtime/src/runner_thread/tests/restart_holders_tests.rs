//! 재시작 뒤 Run 의 task 에 이어진 풀 요소: 프로세스가 살아 있으면 유지하고, 끝난 것을 확인한 뒤 반환한다.
//! 감시할 Run 이 없는 회차의 요소는 부팅 정리가 반환하고 실패로 끝낸다. 배정은 풀 관리자가 task id 로
//! 기억하므로 시험은 task 에 요소를 직접 이어 둔다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock};
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_agent::budget::{self, Amount, Budget, EntryState, LedgerStore, PressureReading};
use tasty_agent::runner::{DispatchHandle, TaskExecutor};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, TaskCommand, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};

use super::super::purge_and_reload_on_restart;
use crate::pool::Owner;
use crate::pool::fixture::{define_slots, holders, outsider_takes, task_takes, wants};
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
    };
    // 요소 하나짜리 풀 둘.
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    define_slots(&ctx.pools, td.path(), "db", 1);
    (td, ctx)
}

/// 풀 `gpu` 의 요소를 받는 task 의 풀 목록.
const GPU: &[&str] = &["gpu"];
/// 두 풀의 요소를 받는 task 의 풀 목록.
const GPU_AND_DB: &[&str] = &["gpu", "db"];

/// `pools` 의 풀마다 요소 하나를 받는 Running run task 하나. 입력 필드의 이름은 풀 이름과 같다. 요소는 받지
/// 않은 상태다.
fn running_holder(ctx: &RunnerContext, pools: &[&str]) -> String {
    running_holder_of(ctx, pools, Value::Null, sleeps())
}

fn sleeps() -> TaskCommand {
    TaskCommand::Run {
        command: vec!["sleep".into(), "40".into()],
        cwd: None,
    }
}

/// `pools` 가 비면 계약이 없는 task 다.
fn running_holder_of(
    ctx: &RunnerContext,
    pools: &[&str],
    metadata: Value,
    command: TaskCommand,
) -> String {
    let mut contract = None;
    for pool in pools {
        wants(&mut contract, pool, pool);
    }
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref());
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "semhold".into(),
            command,
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata,
            now_ms: 1000,
        };
        let t = match contract {
            Some(contract) => store.create_typed(opts, contract),
            None => store.create(opts),
        }
        .unwrap();
        store.set_state(1, &t.id, TaskState::Running, 1100).unwrap();
        t.id
    })
}

/// handle 에 그 task 의 지금 회차를 적는다. 회차가 다른 handle 은 이어 가지 않는다.
fn of_current_attempt(ctx: &RunnerContext, task_id: &str, mut handle: Value) -> Value {
    if let Some(attempt) = task_of(ctx, task_id).attempt {
        handle[crate::runner_host::HANDLE_ATTEMPT_FIELD] = attempt.id.into();
    }
    handle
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

/// 그 task 의 지금 회차의 handle 을 저장한다.
fn put_handle(ctx: &RunnerContext, task_id: &str, handle: Value) {
    let handle = of_current_attempt(ctx, task_id, handle);
    put(ctx, &handle_key(task_id), handle);
}

fn put_run_handle(ctx: &RunnerContext, task_id: &str, pid: u32) {
    put_handle(
        ctx,
        task_id,
        json!({"kind": "shell_process", "data": {"pid": pid}}),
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

/// task 에 `gpu` 의 요소가 이어진다. 러너가 실행 전에 받은 상태다.
fn holds_gpu(ctx: &RunnerContext, task_id: &str) {
    task_takes(&ctx.pools, "gpu", 1, task_id);
}

fn gpu_holders(ctx: &RunnerContext) -> Vec<String> {
    holders(&ctx.pools, "gpu")
}

fn db_holders(ctx: &RunnerContext) -> Vec<String> {
    holders(&ctx.pools, "db")
}

/// 다른 요청이 `gpu` 의 요소를 받아 본다.
fn another_request_gets_gpu(ctx: &RunnerContext) -> bool {
    outsider_takes(&ctx.pools, "gpu", 7).is_some()
}

/// 요소 하나짜리 풀의 요소를 쥔 run 이 러너를 다시 세운 뒤에도 살아 있으면 다른 요청이 그 요소를
/// 받으면 안 된다. 프로세스가 끝나 결과를 회수할 수 없으면 결과 불명이 되고 그때 반환한다.
#[test]
fn a_live_run_keeps_its_pool_member_until_it_ends_after_a_restart() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    holds_gpu(&ctx, &id);
    put_run_handle(&ctx, &id, std::process::id());

    // 부팅 정리와 러너 시작 정리 둘 다 같은 판정을 한다.
    for _ in 0..2 {
        let restored = purge_and_reload_on_restart(&ctx, 1);
        assert_eq!(restored.len(), 1, "살아 있는 Run 을 복원한다");
        assert_eq!(state_of(&ctx, &id), TaskState::Running);
        assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    }
    assert!(
        !another_request_gets_gpu(&ctx),
        "살아 있는 Run 의 요소를 넘겼다"
    );

    // 러너가 감시하기 전에 프로세스가 끝났고 저장된 종료 결과가 없다.
    put_run_handle(&ctx, &id, DEAD_PID);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert!(gpu_holders(&ctx).is_empty(), "끝난 Run 의 요소를 반환한다");
    assert!(another_request_gets_gpu(&ctx));
}

#[test]
fn an_ended_run_with_a_saved_result_finishes_and_returns_its_pool_member() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    holds_gpu(&ctx, &id);
    put_run_handle(&ctx, &id, DEAD_PID);
    put(
        &ctx,
        &run_result_key(&id),
        json!({"kind": "done", "exit_code": 0, "pid": DEAD_PID}),
    );

    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(state_of(&ctx, &id), TaskState::Succeeded);
    assert!(gpu_holders(&ctx).is_empty());
}

/// 감시할 Run handle 이 없으면(다른 dispatch 종류, handle 없음) 요소를 반환하고 실패로 끝낸다.
#[test]
fn a_holder_without_a_run_to_watch_is_still_failed_and_released() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    holds_gpu(&ctx, &id);

    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"));
    assert!(gpu_holders(&ctx).is_empty());
}

/// 살아 있는 동안 그 요소가 다른 요청으로 넘어갔다면, 끝난 Run 의 반환은 그 요청의 배정을 건드리지
/// 않는다.
#[test]
fn a_restored_run_returns_only_a_member_it_still_holds() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    let member = task_takes(&ctx.pools, "gpu", 1, &id);
    put_run_handle(&ctx, &id, std::process::id());
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(state_of(&ctx, &id), TaskState::Running);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);

    // 그 사이 요소가 반납되고 다른 요청이 받았다.
    ctx.pools
        .release("gpu", &member.id, &Owner::task(1, &id, "gpu"))
        .unwrap();
    assert!(another_request_gets_gpu(&ctx));
    put_run_handle(&ctx, &id, DEAD_PID);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Unknown { .. }));
    assert_eq!(gpu_holders(&ctx), vec!["other".to_string()]);
}

fn task_of(ctx: &RunnerContext, id: &str) -> tasty_agent::Task {
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .get(1, &id.to_string())
            .unwrap()
            .unwrap()
    })
}

/// 외부 완료를 기다리는 회차의 handle. 끝낼 프로세스가 없다.
fn put_gpu_wait_handle(ctx: &RunnerContext, id: &str) {
    let wait = DispatchHandle::AwaitExternal {
        wait_key: "1".into(),
        deadline_ms: u64::MAX,
    };
    put_handle(ctx, id, serde_json::to_value(wait).unwrap());
}

/// 러너가 복원한 회차의 요소는 그 task 에 이어진 채 남고, 회차가 끝나면 executor 가 반환한다.
#[test]
fn the_runner_returns_the_pool_element_of_a_run_it_adopted_once_the_run_ends() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU);
    holds_gpu(&ctx, &id);
    put_gpu_wait_handle(&ctx, &id);

    let mut exec = HostExecutor::new(ctx.clone());
    exec.adopt_restored_run(1, &task_of(&ctx, &id));
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert!(
        !another_request_gets_gpu(&ctx),
        "이어진 요소를 다른 요청에 넘겼다"
    );
    cancel(&ctx, &id);
    exec.release_permit(&id);
    assert!(gpu_holders(&ctx).is_empty());
    assert!(another_request_gets_gpu(&ctx));
}

/// 맡긴 실행을 넘겨받은 러너가 한 번도 조회하기 전에 그 task 가 취소돼도, 맡은 머신의 실행이 끝난
/// 것을 확인할 때까지 요소와 handle 을 남긴다.
#[test]
fn a_placed_run_cancelled_before_its_first_poll_keeps_the_pool_member() {
    let (_td, ctx) = ctx();
    let method = tasty_agent::task::workflow::placed::RUN_METHOD;
    let command = serde_json::from_value(json!({
        "kind": "custom", "ipc_method": method, "params": {}}))
    .unwrap();
    let id = running_holder_of(&ctx, GPU, Value::Null, command);
    // 어느 머신 목록에도 없는 이름이라 회수가 닿을 곳이 없다.
    let mut handle = serde_json::to_value(DispatchHandle::PolledDispatch {
        workspace_id: 1,
        poll_method: method.into(),
        poll_params: json!({"key": "k", "params": {}}),
        state_field: "state".into(),
        terminal_states: vec![],
        failure_states: vec![],
        interval_ms: 250,
        deadline_ms: None,
    })
    .unwrap();
    handle["placed"] = json!({"state": "running", "workspace_id": 4,
        "machine": "no-such-machine-in-tests", "workflow": "w:abc", "run_id": "abc"});
    put_handle(&ctx, &id, handle);
    holds_gpu(&ctx, &id);

    let restored = purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(restored.len(), 1);
    let mut exec = HostExecutor::new(ctx.clone());
    super::adopt_reloaded(&ctx, 1, &mut exec, &id).unwrap();
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    cancel(&ctx, &id);
    exec.release_permit(&id);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert!(handle_left(&ctx, &id));
}

/// 호스트가 꺼지기 전에 취소됐고 맡은 머신의 실행이 끝난 것을 아직 확인하지 못한 회차의 요소는, 다시 뜬
/// 호스트에서도 handle 을 정리할 때까지 다른 요청에 넘어가지 않는다.
#[test]
fn a_restart_keeps_the_member_of_a_cancelled_attempt_that_is_not_confirmed_ended() {
    let (_td, ctx) = ctx();
    let method = tasty_agent::task::workflow::placed::RUN_METHOD;
    let command = serde_json::from_value(json!({
        "kind": "custom", "ipc_method": method, "params": {}}))
    .unwrap();
    let id = running_holder_of(&ctx, GPU, Value::Null, command);
    let mut handle = serde_json::to_value(DispatchHandle::PolledDispatch {
        workspace_id: 1,
        poll_method: method.into(),
        poll_params: json!({"key": "k", "params": {}}),
        state_field: "state".into(),
        terminal_states: vec![],
        failure_states: vec![],
        interval_ms: 250,
        deadline_ms: None,
    })
    .unwrap();
    // 어느 머신 목록에도 없는 이름이라 회수가 닿을 곳이 없다.
    handle["placed"] = json!({"state": "running", "workspace_id": 4,
        "machine": "no-such-machine-in-tests", "workflow": "w:abc", "run_id": "abc"});
    put_handle(&ctx, &id, handle);
    holds_gpu(&ctx, &id);
    cancel(&ctx, &id);

    purge_and_reload_on_restart(&ctx, 1);
    assert!(handle_left(&ctx, &id));
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert!(!another_request_gets_gpu(&ctx));
}

fn cancel(ctx: &RunnerContext, id: &str) {
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .set_state(1, &id.to_string(), TaskState::Cancelled, 3000)
            .unwrap();
    });
}

/// 두 풀(`gpu`·`db`)의 요소를 쥔 Running run 하나. 프로세스는 살아 있다.
fn running_run_with_holdings(ctx: &RunnerContext) -> String {
    let id = running_holder(ctx, GPU_AND_DB);
    holds_gpu(ctx, &id);
    task_takes(&ctx.pools, "db", 1, &id);
    put_run_handle(ctx, &id, std::process::id());
    id
}

fn handle_left(ctx: &RunnerContext, id: &str) -> bool {
    ctx.with_store(|mem| mem.get(&Scope::Global, &handle_key(id)).unwrap().is_some())
}

/// 러너를 켜기 전에 취소한 run: 다음 정리가 남은 요소를 반환한다.
#[test]
fn a_run_cancelled_while_no_runner_watched_it_returns_its_holdings_on_restart() {
    let (_td, ctx) = ctx();
    let id = running_run_with_holdings(&ctx);
    // 살아 있는 Run 이라 정리가 요소를 그대로 둔다.
    super::super::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert_eq!(gpu_holders(&ctx), vec![id.clone()]);
    assert_eq!(db_holders(&ctx), vec![id.clone()]);

    cancel(&ctx, &id);
    super::super::purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "취소한 run 의 gpu 요소가 남았다"
    );
    assert!(
        db_holders(&ctx).is_empty(),
        "취소한 run 의 db 요소가 남았다"
    );
    assert!(!handle_left(&ctx, &id));
    assert!(another_request_gets_gpu(&ctx));
}

/// 러너를 멈춘 동안 취소한 run: 러너를 다시 켤 때 정리가 남은 요소를 반환한다.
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
        "취소한 run 의 gpu 요소가 남았다"
    );
    assert!(
        db_holders(&ctx).is_empty(),
        "취소한 run 의 db 요소가 남았다"
    );
    assert!(!handle_left(&ctx, &id));
}

/// 저장된 실행 결과가 다른 프로세스의 것이면 이 회차의 결과로 쓰지 않는다. 러너가 꺼진 동안 취소된 앞 회차의
/// 결과는 handle 을 정리한 뒤에도 남을 수 있다.
#[test]
fn a_saved_result_of_another_process_does_not_finish_the_run() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, &[]);
    put_run_handle(&ctx, &id, DEAD_PID);
    put(
        &ctx,
        &run_result_key(&id),
        json!({"kind": "done", "exit_code": 0, "pid": 7, "output": {"pid": 7}}),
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
        let id = running_holder(&ctx, &[]);
        put_handle(
            &ctx,
            &id,
            json!({"kind": "shell_process", "data": {"pid": DEAD_PID}, "started_at": 2}),
        );
        put(
            &ctx,
            &run_result_key(&id),
            json!({"kind": "done", "exit_code": 0, "pid": DEAD_PID, "started_at": saved}),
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

/// 감시할 실행이 없는 회차가 두 풀의 요소를 쥐었으면 둘 다 돌려준다.
#[test]
fn a_holder_of_two_pools_without_a_run_returns_both() {
    let (_td, ctx) = ctx();
    let id = running_holder(&ctx, GPU_AND_DB);
    holds_gpu(&ctx, &id);
    task_takes(&ctx.pools, "db", 1, &id);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"));
    assert!(gpu_holders(&ctx).is_empty());
    assert!(db_holders(&ctx).is_empty());
}

/// 고장을 넣을 수 있는 저장소 위의 같은 문맥.
fn faulty_ctx(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    let (td, mut ctx) = ctx();
    ctx.memory = tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(
        FaultyStore::new(faults.clone()),
    )));
    (td, ctx)
}

/// 그 task 의 예산 승인 예약(메모리 1Gi)을 장부에 넣는다.
fn reserve_memory(ctx: &RunnerContext, id: &str) {
    let at = budget::Context {
        budget: Budget {
            cpu_millis: None,
            memory_mib: Some(8 * 1024),
        },
        now_ms: 0,
        pressure: PressureReading::Unmeasured,
        probe: &budget::SystemProbe,
    };
    let amount = Amount {
        cpu_millis: 0,
        memory_mib: 1024,
    };
    let granted = ctx.with_store(|mem| {
        LedgerStore::new(mem, HOST_OWNER)
            .transact(|l| budget::runner_request(l, 1, id, amount, &at))
            .unwrap()
    });
    assert_eq!(granted, budget::GateDecision::Granted);
}

/// 장부에 남은 승인 예약의 수.
fn reservations(ctx: &RunnerContext) -> usize {
    ctx.with_store(|mem| {
        let ledger = LedgerStore::new(mem, HOST_OWNER).load().unwrap();
        let granted = |e: &&budget::Entry| e.state == EntryState::Granted;
        ledger.entries.iter().filter(granted).count()
    })
}

/// 정리가 예산 예약을 돌려주지 못해도 task 는 실패로 끝나고, 저장소를 쓰지 않는 풀 요소는 돌려준다.
/// 남은 handle 로 다음 정리가 예약을 다시 돌려준다. 장부를 읽지 못하게 해 반환을 실패시킨다.
fn failed_holder_with_a_handle_left(
    faults: &Arc<Faults>,
) -> (tempfile::TempDir, RunnerContext, String) {
    let (td, ctx) = faulty_ctx(faults);
    let metadata = json!({"resources": {"memory": "1Gi"}});
    let id = running_holder_of(&ctx, GPU_AND_DB, metadata, sleeps());
    holds_gpu(&ctx, &id);
    task_takes(&ctx.pools, "db", 1, &id);
    reserve_memory(&ctx, &id);
    // 기한이 지난 대기라 이어 가지 않는다.
    let expired = DispatchHandle::AwaitExternal {
        wait_key: "1".into(),
        deadline_ms: 1,
    };
    put_handle(&ctx, &id, serde_json::to_value(expired).unwrap());
    Faults::arm(&faults.key_reads, u32::MAX);
    purge_and_reload_on_restart(&ctx, 1);
    Faults::arm(&faults.key_reads, 0);
    assert!(
        matches!(state_of(&ctx, &id), TaskState::Failed { error } if error == "host restart"),
        "돌려주지 못한 예약이 task 를 붙잡았다"
    );
    assert!(gpu_holders(&ctx).is_empty(), "풀 요소는 돌려준다");
    assert!(db_holders(&ctx).is_empty(), "풀 요소는 돌려준다");
    assert_eq!(reservations(&ctx), 1);
    assert!(handle_left(&ctx, &id));
    (td, ctx, id)
}

#[test]
fn the_next_start_returns_what_the_cleanup_could_not() {
    let faults = Arc::new(Faults::default().reading(budget::STATE_KEY));
    let (_td, ctx, id) = failed_holder_with_a_handle_left(&faults);
    purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(reservations(&ctx), 0);
    assert!(!handle_left(&ctx, &id));
}

#[test]
fn a_running_runner_returns_what_the_cleanup_could_not() {
    let faults = Arc::new(Faults::default().reading(budget::STATE_KEY));
    let (_td, ctx, id) = failed_holder_with_a_handle_left(&faults);
    super::super::settle::settle_unwatched_handles(&ctx, 1, &mut Default::default(), |_| false);
    assert_eq!(reservations(&ctx), 0);
    assert!(!handle_left(&ctx, &id));
}
