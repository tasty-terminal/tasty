//! 재시작 정리와 장비 예산 장부: 부팅 정리는 장부 전체를 맞추고, 예산 요구량이 있는 대기 회차는
//! 예산용 판정이 유지하면 풀 요소를 돌려주지 않는다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::budget::{self, Amount, Budget, EntryState, LedgerStore, PressureReading};
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::task::contract::TaskContract;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStore, PutOpts, Scope};

use tasty_agent::runner::TaskExecutor;
use tasty_memory::testing::faults::{Faults, FaultyStore};

use super::super::{purge_and_reload_on_restart, purge_stale_agent_state_on_boot};
use super::{adopt_reloaded, rejudge_unwatched_budget_runs};
use crate::pool::fixture::{define_slots, holders, task_takes, wants};
use crate::runner_host::{
    BudgetResume, HANDLE_KEY_PREFIX, HostExecutor, RunnerContext, budget_gate,
    budget_resumes_after_restart, handle_key, handle_value,
};

const GI: u32 = 1024;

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
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    ctx.budget.set_budget(mem_budget(8));
    (td, ctx)
}

/// 고장을 넣을 수 있는 저장소 위의 같은 문맥.
fn faulty(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    let (td, base) = ctx();
    let store = FaultyStore::new(faults.clone());
    let memory = tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store)));
    (td, RunnerContext { memory, ..base })
}

fn mem_budget(gib: u32) -> Budget {
    Budget {
        cpu_millis: None,
        memory_mib: Some(gib * GI),
    }
}

fn gib(n: u32) -> Amount {
    Amount {
        cpu_millis: 0,
        memory_mib: n * GI,
    }
}

fn at(now_ms: u64) -> budget::Context<'static> {
    budget::Context {
        budget: mem_budget(8),
        now_ms,
        pressure: PressureReading::Unmeasured,
        probe: &budget::SystemProbe,
    }
}

fn ledger<R>(ctx: &RunnerContext, f: impl FnOnce(&mut budget::Ledger) -> R) -> R {
    ctx.with_store(|mem| LedgerStore::new(mem, HOST_OWNER).transact(f).unwrap())
}

fn create(ctx: &RunnerContext, metadata: serde_json::Value, running: bool) -> Task {
    create_with(ctx, None, metadata, running)
}

/// 풀 `gpu` 의 요소 하나를 입력 `gpu` 로 받고 메모리 1Gi 를 요구하는 Running task.
fn create_gpu_holder(ctx: &RunnerContext) -> Task {
    let mut contract = None;
    wants(&mut contract, "gpu", "gpu");
    let metadata = serde_json::json!({"resources": {"memory": "1Gi"}});
    create_with(ctx, contract, metadata, true)
}

fn create_with(
    ctx: &RunnerContext,
    contract: Option<TaskContract>,
    metadata: serde_json::Value,
    running: bool,
) -> Task {
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref());
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "budgeted".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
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
        if running {
            store
                .set_state(1, &t.id, TaskState::Running, 1100)
                .unwrap()
                .0
        } else {
            t
        }
    })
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

/// 그 task 의 지금 회차의 handle 을 저장한다.
fn put_handle(ctx: &RunnerContext, task: &Task, handle: &DispatchHandle) {
    let attempt = task.attempt.as_ref().map(|a| a.id.as_str());
    let value = handle_value(serde_json::to_value(handle).unwrap(), attempt);
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &handle_key(&task.id),
            &crate::runner_host::store_keys::with_workspace(&value, 1),
            &PutOpts::default(),
        )
        .unwrap();
    });
}

/// task 에 풀 `gpu` 의 요소가 이어진다. 러너가 실행 전에 받은 상태다.
fn hold_gpu(ctx: &RunnerContext, task: &Task) {
    task_takes(&ctx.pools, "gpu", 1, &task.id);
}

fn gpu_holders(ctx: &RunnerContext) -> Vec<String> {
    holders(&ctx.pools, "gpu")
}

fn has_handle(ctx: &RunnerContext, task: &Task) -> bool {
    ctx.with_store(|mem| {
        mem.get(&Scope::Global, &handle_key(&task.id))
            .unwrap()
            .is_some()
    })
}

/// 풀 요소·예산 승인 예약을 쥐고 기한 `deadline_ms` 의 외부 완료를 기다리는 Running task.
fn awaiting(ctx: &RunnerContext, deadline_ms: u64) -> Task {
    let task = create_gpu_holder(ctx);
    hold_gpu(ctx, &task);
    put_handle(
        ctx,
        &task,
        &DispatchHandle::AwaitExternal {
            wait_key: "hook-1".into(),
            deadline_ms,
        },
    );
    ledger(ctx, |l| {
        budget::runner_request(l, 1, &task.id, gib(1), &at(0));
    });
    task
}

/// 이 시험 프로세스를 Run 으로 삼아 풀 요소·예산 승인 예약을 쥔 Running task.
fn running_shell(ctx: &RunnerContext) -> Task {
    let task = create_gpu_holder(ctx);
    hold_gpu(ctx, &task);
    put_handle(
        ctx,
        &task,
        &DispatchHandle::ShellProcess {
            pid: std::process::id(),
        },
    );
    ledger(ctx, |l| {
        budget::runner_request(l, 1, &task.id, gib(1), &at(0));
    });
    task
}

fn runner_states(ctx: &RunnerContext) -> Vec<(u32, EntryState)> {
    ledger(ctx, |l| {
        l.entries
            .iter()
            .filter_map(|e| match e.origin {
                budget::EntryOrigin::Runner { workspace_id, .. } => Some((workspace_id, e.state)),
                _ => None,
            })
            .collect()
    })
}

#[test]
fn a_waiting_runner_entry_left_by_the_boot_cleanup_does_not_hold_protection() {
    let (_td, ctx) = ctx();
    let task = create(
        &ctx,
        serde_json::json!({"resources": {"memory": "8Gi"}}),
        false,
    );
    let ci = ledger(&ctx, |l| {
        let ci = match budget::external_reserve(
            l,
            budget::ReserveRequest {
                amount: gib(8),
                holder: "ci".into(),
                owner_pid: None,
                owner_start: None,
                ttl_ms: Some(u64::MAX / 2),
                wait: false,
                request_key: None,
            },
            &at(0),
        ) {
            budget::ReserveOutcome::Entry(id) => id,
            budget::ReserveOutcome::NoCandidate => panic!("no candidate"),
        };
        budget::runner_request(l, 1, &task.id, gib(8), &at(0));
        ci
    });
    // runner 없이 부팅 정리만 돈다.
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    let later = at(budget::PROTECT_AFTER_MS + 1);
    let (granted, protected) = ledger(&ctx, |l| {
        budget::external_release(l, &ci, &later);
        let next = match budget::external_reserve(
            l,
            budget::ReserveRequest {
                amount: gib(8),
                holder: "next".into(),
                owner_pid: None,
                owner_start: None,
                ttl_ms: Some(u64::MAX / 2),
                wait: false,
                request_key: None,
            },
            &later,
        ) {
            budget::ReserveOutcome::Entry(id) => id,
            budget::ReserveOutcome::NoCandidate => panic!("no candidate"),
        };
        (l.get(&next).map(|e| e.state), l.state.protected.clone())
    });
    assert_eq!(granted, Some(EntryState::Granted), "no protected_for wait");
    assert_eq!(protected, None);
}

#[test]
fn the_boot_cleanup_reconciles_a_granted_entry_of_a_workspace_it_did_not_restore() {
    let (_td, ctx) = ctx();
    ledger(&ctx, |l| {
        assert_eq!(
            budget::runner_request(l, 7, "gone-task", gib(2), &at(0)),
            budget::GateDecision::Granted
        );
    });
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(runner_states(&ctx).is_empty(), "ws 7 was not restored");
}

#[test]
fn an_awaiting_task_with_budget_demand_keeps_its_pool_member_through_the_boot_cleanup() {
    let (_td, ctx) = ctx();
    let task = awaiting(&ctx, u64::MAX);
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert_eq!(state_of(&ctx, &task.id), TaskState::Running);
    assert_eq!(gpu_holders(&ctx), vec![task.id.clone()]);
    assert_eq!(runner_states(&ctx), vec![(1, EntryState::Granted)]);
}

#[test]
fn an_awaiting_task_whose_deadline_passed_returns_its_pool_member_through_the_boot_cleanup() {
    let (_td, ctx) = ctx();
    let task = awaiting(&ctx, 1);
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(matches!(state_of(&ctx, &task.id), TaskState::Failed { .. }));
    assert!(
        gpu_holders(&ctx).is_empty(),
        "the expired wait kept its pool member"
    );
    assert!(runner_states(&ctx).is_empty());
}

#[test]
fn a_restored_wait_returns_its_pool_member_in_the_tick_it_ends() {
    let (_td, ctx) = ctx();
    let task = awaiting(&ctx, u64::MAX);
    let restored = purge_and_reload_on_restart(&ctx, 1);
    assert_eq!(restored.len(), 1);
    let mut exec = HostExecutor::new(ctx.clone());
    adopt_reloaded(&ctx, 1, &mut exec, &task.id).unwrap();
    // 외부 완료로 회차가 끝나면 러너가 같은 tick 에 요소와 예약을 놓는다.
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .set_state(1, &task.id, TaskState::Succeeded, 1200)
            .unwrap();
    });
    exec.release_permit(&task.id);
    assert!(
        gpu_holders(&ctx).is_empty(),
        "the pool member waited for a later tick"
    );
    assert!(runner_states(&ctx).is_empty());
    assert!(!has_handle(&ctx, &task));
}

#[test]
fn the_boot_reconcile_keeps_the_reservation_of_an_ended_task_whose_handle_remains() {
    let (_td, ctx) = ctx();
    let task = running_shell(&ctx);
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .cancel(1, &task.id, 1200)
            .unwrap();
    });
    // 취소는 저장됐지만 Run 이 끝난 것은 아직 확인하지 못했다(handle 이 남았다).
    budget_gate::reconcile_on_boot(&ctx);
    assert_eq!(runner_states(&ctx), vec![(1, EntryState::Granted)]);
}

#[test]
fn a_task_read_failure_during_the_restore_keeps_the_handle_and_the_reservation() {
    let faults = Arc::new(Faults::default().reading("tasty.agent.typed_task."));
    let (_td, ctx) = faulty(&faults);
    let task = running_shell(&ctx);
    Faults::arm(&faults.key_reads, 1);
    let restored = super::super::reload_persistent_handles(&ctx, 1);
    assert!(restored.is_empty());
    assert!(
        has_handle(&ctx, &task),
        "the unread task's handle was evicted"
    );
    // 읽기가 돌아온 다음 판정은 남은 handle 로 회차를 유지한다.
    rejudge_unwatched_budget_runs(&ctx, 1, &|_| false);
    assert_eq!(state_of(&ctx, &task.id), TaskState::Running);
    assert_eq!(runner_states(&ctx), vec![(1, EntryState::Granted)]);
    assert_eq!(gpu_holders(&ctx), vec![task.id.clone()]);
}

#[test]
fn a_second_handle_read_failure_does_not_return_the_reservation() {
    let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
    let (_td, ctx) = faulty(&faults);
    let task = running_shell(&ctx);
    // 첫 읽기는 되고 두 번째 읽기가 실패한다. 판정은 처음 읽은 handle 로 한다.
    Faults::arm(&faults.key_reads_passed, 1);
    Faults::arm(&faults.key_reads, 1);
    let resume = ctx.with_store(|mem| budget_resumes_after_restart(mem, 1, &task));
    assert_ne!(resume, BudgetResume::Return);
    Faults::arm(&faults.key_reads_passed, 1);
    Faults::arm(&faults.key_reads, 1);
    budget_gate::reconcile_after_restart(&ctx, 1);
    assert_eq!(runner_states(&ctx), vec![(1, EntryState::Granted)]);
}

#[test]
fn the_runner_tick_returns_an_unwatched_budget_run_without_a_handle() {
    let (_td, ctx) = ctx();
    let task = create(
        &ctx,
        serde_json::json!({"resources": {"memory": "1Gi"}}),
        true,
    );
    ledger(&ctx, |l| {
        budget::runner_request(l, 1, &task.id, gib(1), &at(0));
    });
    // 이 runner 가 지켜보는 회차는 건드리지 않는다.
    rejudge_unwatched_budget_runs(&ctx, 1, &|_| true);
    assert_eq!(state_of(&ctx, &task.id), TaskState::Running);
    rejudge_unwatched_budget_runs(&ctx, 1, &|_| false);
    assert!(matches!(state_of(&ctx, &task.id), TaskState::Failed { .. }));
    assert!(runner_states(&ctx).is_empty());
}

/// 다시 판정할 때 handle 을 한 번만 읽는다. 그 뒤 읽기가 실패해도 요소와 예약을 돌려주고 회차도 실패로 끝낸다.
#[test]
fn a_rejudged_run_is_settled_with_the_handle_read_for_the_judgement() {
    let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
    let (_td, ctx) = faulty(&faults);
    let task = create_gpu_holder(&ctx);
    hold_gpu(&ctx, &task);
    ledger(&ctx, |l| {
        budget::runner_request(l, 1, &task.id, gib(1), &at(0));
    });
    Faults::arm(&faults.key_reads_passed, 1);
    Faults::arm(&faults.key_reads, 1);
    rejudge_unwatched_budget_runs(&ctx, 1, &|_| false);
    Faults::arm(&faults.key_reads_passed, 0);
    Faults::arm(&faults.key_reads, 0);
    assert!(matches!(state_of(&ctx, &task.id), TaskState::Failed { .. }));
    assert!(gpu_holders(&ctx).is_empty());
    assert!(runner_states(&ctx).is_empty());
}
