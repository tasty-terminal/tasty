//! dispatch 게이트의 예산 단계. 예산이 모자라면 앞 게이트의 lease·permit 을 돌려주고 Deferred 다.

use std::sync::atomic::AtomicU64;

use tasty_agent::budget::{self, Amount, Budget, EntryOrigin, EntryState, LedgerStore};
use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{LeaseStore, OnFailure, SemaphoreStore, Task, TaskCommand, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::HostExecutor;
use super::tests::fresh_ctx;

const GI: u32 = 1024;

fn mem_budget(gib: u32) -> Budget {
    Budget {
        cpu_millis: None,
        memory_mib: Some(gib * GI),
    }
}

fn create(mem: &mut dyn MemoryStorage, metadata: serde_json::Value) -> Task {
    let seq = AtomicU64::new(0);
    TaskStore::new(mem, HOST_OWNER, &seq)
        .create(TaskCreateOpts {
            workspace_id: 1,
            name: "build".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                workspace_id: 1,
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata,
            now_ms: 1,
            created_by_surface: None,
        })
        .unwrap()
}

/// 외부 예약으로 예산을 채운다.
fn fill(mem: &mut dyn MemoryStorage, budget: Budget, gib: u32) {
    let ctx = budget::Context {
        budget,
        now_ms: 1,
        pressure: budget::PressureReading::Unmeasured,
        probe: &budget::SystemProbe,
    };
    LedgerStore::new(mem, HOST_OWNER)
        .transact(|l| {
            budget::external_reserve(
                l,
                budget::ReserveRequest {
                    amount: Amount {
                        cpu_millis: 0,
                        memory_mib: gib * GI,
                    },
                    holder: "ci".into(),
                    owner_pid: None,
                    owner_start: None,
                    // 시험의 runner 는 실제 시각을 쓰므로 만료되지 않게 둔다.
                    ttl_ms: Some(u64::MAX),
                    wait: false,
                    request_key: None,
                },
                &ctx,
            )
        })
        .unwrap();
}

fn runner_entries(mem: &mut dyn MemoryStorage) -> Vec<(EntryState, u32)> {
    LedgerStore::new(mem, HOST_OWNER)
        .load()
        .unwrap()
        .entries
        .into_iter()
        .filter_map(|e| match e.origin {
            EntryOrigin::Runner {
                front_gate_failures,
                ..
            } => Some((e.state, front_gate_failures)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_budget_shortage_returns_the_lease_and_the_permit() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let task = ctx.with_store(|mem| {
        SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .create(1, "build", 1, 1)
            .unwrap();
        fill(mem, mem_budget(4), 4);
        create(
            mem,
            serde_json::json!({
                "lease": {"resource": "gpu-0"},
                "semaphore": {"name": "build"},
                "resources": {"memory": "2Gi"},
            }),
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    assert!(exec.held_permits.is_empty() && exec.held_leases.is_empty());
    ctx.with_store(|mem| {
        let sem = SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .get(1, "build")
            .unwrap()
            .unwrap();
        assert!(sem.holders.is_empty(), "the permit went back");
        let lease = LeaseStore::new(&mut *mem, HOST_OWNER)
            .get(1, "gpu-0")
            .unwrap();
        assert!(
            lease.is_none_or(|l| l.holder != task.id),
            "the lease went back"
        );
        assert_eq!(runner_entries(mem), vec![(EntryState::Waiting, 0)]);
    });
}

#[test]
fn a_task_without_resources_does_not_touch_the_ledger() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(1));
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(1), 1);
        create(mem, serde_json::json!({}))
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    let zero = ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {}})));
    assert_eq!(exec.try_acquire_budget(&zero), Ok(true));
    ctx.with_store(|mem| assert!(runner_entries(mem).is_empty()));
}

#[test]
fn a_granted_reservation_goes_back_when_the_attempt_releases_its_resources() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let task =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "6Gi"}})));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![(EntryState::Granted, 0)]));
    let other =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "6Gi"}})));
    assert_eq!(exec.try_acquire_budget(&other), Ok(false));
    exec.release_resources(&task.id);
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![(EntryState::Waiting, 0)]));
    assert_eq!(exec.try_acquire_budget(&other), Ok(true));
}

#[test]
fn a_front_gate_block_counts_against_the_waiting_entry() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let task = ctx.with_store(|mem| {
        SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .create(1, "build", 1, 1)
            .unwrap();
        fill(mem, mem_budget(4), 4);
        create(
            mem,
            serde_json::json!({"semaphore": {"name": "build"}, "resources": {"memory": "2Gi"}}),
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    ctx.with_store(|mem| {
        SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .acquire(1, "build", "someone-else", None, 1)
            .unwrap();
    });
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![(EntryState::Waiting, 1)]));
}

#[test]
fn an_invalid_resources_declaration_fails_the_attempt_and_returns_the_permit() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let task = ctx.with_store(|mem| {
        SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .create(1, "build", 1, 1)
            .unwrap();
        create(
            mem,
            serde_json::json!({"semaphore": {"name": "build"}, "resources": {"memory": "lots"}}),
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => assert!(e.starts_with("resources:"), "{e}"),
        _ => panic!("expected a permanent failure"),
    }
    assert!(exec.held_permits.is_empty());
}

#[test]
fn the_runner_tick_drops_waiting_entries_of_tasks_that_left_ready() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(4), 4);
        create(mem, serde_json::json!({"resources": {"memory": "2Gi"}}))
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(false));
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert_eq!(runner_entries(mem).len(), 1, "still Ready"));
    ctx.with_store(|mem| {
        let seq = AtomicU64::new(0);
        TaskStore::new(mem, HOST_OWNER, &seq)
            .cancel(1, &task.id, 2)
            .unwrap();
    });
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert!(runner_entries(mem).is_empty()));
}

#[test]
fn a_stopped_runner_takes_its_waiting_entries_out_of_the_order() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(4), 4);
        create(mem, serde_json::json!({"resources": {"memory": "2Gi"}}))
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(false));
    crate::budget::runner_presence(&ctx, 1, true);
    let stopped = ctx.with_store(|mem| {
        LedgerStore::new(mem, HOST_OWNER)
            .load()
            .unwrap()
            .entries
            .iter()
            .any(|e| {
                matches!(
                    e.origin,
                    EntryOrigin::Runner {
                        runner_stopped: true,
                        ..
                    }
                )
            })
    });
    assert!(stopped);
    crate::budget::runner_presence(&ctx, 1, false);
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![(EntryState::Waiting, 0)]));
}

/// 시험이 값을 바꾸는 메모리 측정기.
struct FakeMemory(std::sync::Mutex<u64>);

impl crate::budget::MemoryProbe for FakeMemory {
    fn read(&self) -> budget::PressureReading {
        budget::PressureReading::Measured {
            available_mib: *self.0.lock().unwrap(),
            total_mib: 16_000,
        }
    }
}

#[test]
fn memory_pressure_holds_new_grants_until_the_release_line() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let probe = std::sync::Arc::new(FakeMemory(std::sync::Mutex::new(3_000)));
    ctx.budget.set_probe(probe.clone());
    let task =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "1Gi"}})));
    let mut exec = HostExecutor::new(ctx.clone());
    // 전체 16000 MiB: 진입선 4096, 해제선 6144.
    assert_eq!(exec.try_acquire_budget(&task), Ok(false));
    let view = ctx.with_store(|mem| {
        let ledger = LedgerStore::new(mem, HOST_OWNER).load().unwrap();
        let snap = ctx.budget.snapshot(1);
        budget::view(&ledger, &snap.context())
    });
    assert_eq!(view.pressure, Some(budget::PressureStatus::Hold));
    assert_eq!(
        view.entries[0].reasons,
        vec![budget::WaitReason::MemoryPressure]
    );
    let zero = ctx.with_store(|mem| create(mem, serde_json::json!({})));
    assert_eq!(
        exec.try_acquire_budget(&zero),
        Ok(true),
        "no demand, no hold"
    );
    *probe.0.lock().unwrap() = 5_000;
    assert_eq!(
        exec.try_acquire_budget(&task),
        Ok(false),
        "above E, below R"
    );
    *probe.0.lock().unwrap() = 6_144;
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
}

/// 지금 회차의 handle 을 저장한다.
fn put_handle(
    mem: &mut dyn MemoryStorage,
    task: &Task,
    handle: &tasty_agent::runner::DispatchHandle,
) {
    let attempt = task.attempt.as_ref().map(|a| a.id.as_str());
    mem.put(
        HOST_OWNER,
        &tasty_memory::Scope::Workspace(1),
        &super::handle_key(&task.id),
        &super::handle_value(serde_json::to_value(handle).unwrap(), attempt),
        &tasty_memory::PutOpts::default(),
    )
    .unwrap();
}

fn granted_tasks(mem: &mut dyn MemoryStorage) -> Vec<String> {
    LedgerStore::new(mem, HOST_OWNER)
        .load()
        .unwrap()
        .entries
        .into_iter()
        .filter(|e| e.state == EntryState::Granted)
        .filter_map(|e| match e.origin {
            EntryOrigin::Runner { task_id, .. } => Some(task_id),
            _ => None,
        })
        .collect()
}

/// 승인 예약을 받고 Running 으로 둔 task.
fn granted_running(ctx: &super::RunnerContext, exec: &mut HostExecutor) -> Task {
    let task =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "1Gi"}})));
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    ctx.with_store(|mem| {
        let seq = AtomicU64::new(100);
        TaskStore::new(mem, HOST_OWNER, &seq)
            .set_state(1, &task.id, tasty_agent::TaskState::Running, 2)
            .unwrap()
            .0
    })
}

#[test]
fn a_restart_keeps_reservations_of_restored_waits_and_returns_the_rest() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let mut exec = HostExecutor::new(ctx.clone());
    let waiting = granted_running(&ctx, &mut exec);
    let lost = granted_running(&ctx, &mut exec);
    ctx.with_store(|mem| {
        put_handle(
            mem,
            &waiting,
            &tasty_agent::runner::DispatchHandle::AwaitExternal {
                wait_key: "hook-1".into(),
                deadline_ms: u64::MAX,
            },
        );
    });
    super::budget_gate::reconcile_after_restart(&ctx, 1);
    ctx.with_store(|mem| assert_eq!(granted_tasks(mem), vec![waiting.id.clone()]));
    let mut restarted = HostExecutor::new(ctx.clone());
    restarted.adopt_budget(1, &waiting.id);
    restarted.adopt_budget(1, &lost.id);
    assert_eq!(restarted.held_budget.len(), 1, "only the kept reservation");
    restarted.release_resources(&waiting.id);
    ctx.with_store(|mem| assert!(granted_tasks(mem).is_empty()));
}

#[test]
fn a_restart_keeps_a_reservation_whose_task_cannot_be_read() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let mut exec = HostExecutor::new(ctx.clone());
    let task = granted_running(&ctx, &mut exec);
    // 키 형식을 복제하지 않고 실제 저장된 task 키의 값만 손상시킨다.
    let (key, saved) = ctx.with_store(|mem| {
        let scope = tasty_memory::Scope::Workspace(1);
        let entry = mem
            .list(&scope, &tasty_memory::ListOpts::default())
            .unwrap()
            .into_iter()
            .find(|e| e.key.contains("task") && e.key.contains(task.id.as_str()))
            .expect("task key");
        mem.put(
            HOST_OWNER,
            &scope,
            &entry.key,
            &tasty_memory::MemoryValue::Json(serde_json::json!({"not": "a task"})),
            &tasty_memory::PutOpts::default(),
        )
        .unwrap();
        (entry.key, entry.value)
    });
    super::budget_gate::reconcile_after_restart(&ctx, 1);
    ctx.with_store(|mem| assert_eq!(granted_tasks(mem), vec![task.id.clone()]));
    // 다음 복원이 다시 판정한다: handle 이 없는 Running 회차는 반환한다.
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &tasty_memory::Scope::Workspace(1),
            &key,
            &saved,
            &tasty_memory::PutOpts::default(),
        )
        .unwrap();
    });
    super::budget_gate::reconcile_after_restart(&ctx, 1);
    ctx.with_store(|mem| assert!(granted_tasks(mem).is_empty()));
}

#[test]
fn the_cleanup_without_a_runner_returns_the_reservation() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let mut exec = HostExecutor::new(ctx.clone());
    let task = granted_running(&ctx, &mut exec);
    ctx.with_store(|mem| {
        super::release_own_holdings(mem, 1, &task).unwrap();
        assert!(granted_tasks(mem).is_empty());
    });
}
