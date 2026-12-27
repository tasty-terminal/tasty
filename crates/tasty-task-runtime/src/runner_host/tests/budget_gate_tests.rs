//! dispatch 게이트가 task 의 조건(풀 요소·이름 붙인 한도·예산)을 한꺼번에 차지하는지. 하나라도 모자라면
//! Deferred 이고, 기다리는 task 는 요소도 예약도 쥐지 않는다. 기다리지 않는 task 는 실패한다.

use tasty_agent::budget::{self, Amount, Budget, EntryOrigin, EntryState, LedgerStore};
use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
use tasty_agent::{Task, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::HostExecutor;
use super::tests::fresh_ctx;
use crate::pool::fixture::{define_slots, holders, outsider_takes, task_takes, wants};
use crate::test_runs::{run_of, stored};

const GI: u32 = 1024;

fn mem_budget(gib: u32) -> Budget {
    Budget {
        cpu_millis: None,
        memory_mib: Some(gib * GI),
    }
}

/// 바로 성공으로 끝나는 명령. Windows 에는 `true` 실행 파일이 없다.
fn succeeding_command() -> &'static [&'static str] {
    if cfg!(windows) {
        &["cmd", "/C", "exit", "0"]
    } else {
        &["true"]
    }
}

fn create(mem: &mut dyn MemoryStorage, metadata: serde_json::Value) -> Task {
    create_wanting(mem, metadata, &[])
}

/// 풀마다 요소 하나를 그 풀 이름의 입력으로 받는 task. 부를 때마다 새 실행이다.
fn create_wanting(
    mem: &mut dyn MemoryStorage,
    metadata: serde_json::Value,
    pools: &[&str],
) -> Task {
    let earlier = TaskStore::read_runs(&*mem).expect("the stored runs").len();
    let content = serde_json::json!({
        "command": {"kind": "run", "command": succeeding_command()},
        "metadata": metadata,
    });
    let run = run_of(&format!("tr-build-{earlier}"), content);
    let run = pools.iter().fold(run, |run, pool| wants(run, pool, pool));
    stored(mem, run)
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
fn a_task_waiting_for_the_budget_holds_no_pool_element() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    define_slots(&ctx.pools, td.path(), "build", 1);
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(4), 4);
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["gpu", "build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    for _ in 0..2 {
        assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
        for pool in ["gpu", "build"] {
            assert!(
                holders(&ctx.pools, pool).is_empty(),
                "no element of {pool} is taken while the budget is short"
            );
        }
    }
    // 기다리는 task 가 쥐지 않았으므로 다른 요청이 받는다.
    assert!(outsider_takes(&ctx.pools, "gpu", 7).is_some());
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![(EntryState::Waiting, 0)]));
}

#[test]
fn a_task_waiting_for_a_pool_element_holds_no_budget_and_takes_everything_once_all_fit() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    define_slots(&ctx.pools, td.path(), "build", 1);
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "3Gi"}}),
            &["build", "gpu"],
        )
    });
    let taken = outsider_takes(&ctx.pools, "gpu", 7).expect("the only gpu");
    let mut exec = HostExecutor::new(ctx.clone());
    for _ in 0..2 {
        assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
        assert!(
            holders(&ctx.pools, "build").is_empty(),
            "the free element of the other pool is not kept"
        );
        ctx.with_store(|mem| {
            let entries = runner_entries(mem);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].0, EntryState::Waiting, "the grant went back");
            assert!(entries[0].1 >= 1, "counted as blocked before the budget");
        });
    }
    // 예산을 쥐지 않았으므로 다른 요청이 그 몫을 받는다.
    let other =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "3Gi"}})));
    assert_eq!(exec.try_acquire_budget(&other), Ok(true));
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    assert!(holders(&ctx.pools, "build").is_empty());

    // 요소와 예산이 모두 비면 한 번에 차지하고 실행한다.
    exec.release_resources(&other.id);
    ctx.pools
        .release_terminal("gpu", &taken.id)
        .expect("the outsider returns it");
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Started(_)));
    for pool in ["gpu", "build"] {
        assert_eq!(holders(&ctx.pools, pool), std::slice::from_ref(&task.id));
    }
    ctx.with_store(|mem| {
        let granted = runner_entries(mem)
            .into_iter()
            .filter(|(state, _)| *state == EntryState::Granted)
            .count();
        assert_eq!(granted, 1);
    });
}

#[test]
fn a_task_waiting_for_a_named_limit_holds_no_pool_element() {
    let (td, ctx) = fresh_ctx();
    ctx.budget
        .set_limits([("xxx_run".to_string(), 1)].into_iter().collect());
    define_slots(&ctx.pools, td.path(), "build", 1);
    let uses = serde_json::json!({"resources": {"limits": {"xxx_run": 1}}});
    let (first, second) = ctx.with_store(|mem| {
        (
            create(mem, uses.clone()),
            create_wanting(mem, uses.clone(), &["build"]),
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&first), Ok(true));
    assert!(matches!(exec.dispatch(&second), DispatchOutcome::Deferred));
    assert!(holders(&ctx.pools, "build").is_empty());

    exec.release_resources(&first.id);
    assert!(matches!(
        exec.dispatch(&second),
        DispatchOutcome::Started(_)
    ));
    assert_eq!(
        holders(&ctx.pools, "build"),
        std::slice::from_ref(&second.id)
    );
}

/// 스크립트로 요소를 읽는 풀은 러너 밖에서 받는다. 받는 동안에는 승인받은 예약을 유지하고, 빈 요소가 없다는
/// 답이 오면 예약을 대기로 되돌린다.
#[cfg(unix)]
#[test]
fn a_scripted_pool_without_a_free_element_gives_the_grant_back() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "build", "read": {
            "command": ["sh", "-c", "echo '[{\"id\":\"a\",\"value\":\"/a\"}]'"],
            "timeout_ms": 10_000}}),
    );
    outsider_takes(&ctx.pools, "build", 7).expect("the only element");
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    let mut settled = false;
    for _ in 0..500 {
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
        exec.maintain();
        assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
        let entries = ctx.with_store(runner_entries);
        if entries == vec![(EntryState::Waiting, 1)] {
            settled = true;
            break;
        }
        assert_eq!(entries, vec![(EntryState::Granted, 0)], "held while asking");
    }
    assert!(settled, "the grant goes back once the pool answers");
    assert_eq!(holders(&ctx.pools, "build"), ["other"]);
}

#[test]
fn a_task_that_does_not_wait_fails_on_a_budget_shortage_and_returns_its_elements() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "build", 1);
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(4), 4);
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}, "on_unavailable": "fail"}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => assert_eq!(
            e,
            "the machine budget is not available and the task does not wait"
        ),
        _ => panic!("expected a permanent failure"),
    }
    assert!(holders(&ctx.pools, "build").is_empty());
    assert!(outsider_takes(&ctx.pools, "build", 7).is_some());
}

/// 기다리지 않고 실패한 task 의 대기 항목은 그 자리에서 없어진다. 남으면 뒤에 온 task 가 빈 몫을 두고도 그
/// 항목의 뒤에 줄을 선다.
#[test]
fn a_task_that_failed_without_waiting_does_not_stand_before_later_ones() {
    use tasty_agent::task::placed;
    let on_unavailable = serde_json::json!({"on_unavailable": "fail"});
    let at_once = serde_json::json!({placed::ADMISSION_KEY: placed::ADMISSION_TRY});
    for (policy, pools) in [
        (&on_unavailable, &[][..]),
        (&at_once, &[][..]),
        // 예산은 승인받았지만 빈 요소가 없어 예약을 대기로 되돌린 경우다.
        (&at_once, &["build"][..]),
    ] {
        let (td, ctx) = fresh_ctx();
        ctx.budget.set_budget(mem_budget(4));
        define_slots(&ctx.pools, td.path(), "build", 1);
        outsider_takes(&ctx.pools, "build", 7).expect("the only element");
        let mut metadata = policy.clone();
        metadata["resources"] = serde_json::json!({"memory": "3Gi"});
        let refused = ctx.with_store(|mem| {
            if pools.is_empty() {
                fill(mem, mem_budget(4), 2);
            }
            create_wanting(mem, metadata, pools)
        });
        let mut exec = HostExecutor::new(ctx.clone());
        assert!(matches!(
            exec.dispatch(&refused),
            DispatchOutcome::PermanentFail(_)
        ));
        ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![], "{policy} {pools:?}"));
        let later = serde_json::json!({"resources": {"memory": "1Gi"}, "on_unavailable": "fail"});
        let later = ctx.with_store(|mem| create(mem, later));
        assert_eq!(exec.try_acquire_budget(&later), Ok(true));
    }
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
fn a_task_that_does_not_wait_fails_on_an_empty_pool_and_returns_its_grant() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "build", 1);
    outsider_takes(&ctx.pools, "build", 7).expect("the only element");
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}, "on_unavailable": "fail"}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => assert_eq!(
            e,
            "a free element of pool 'build' is not available and the task does not wait"
        ),
        _ => panic!("expected a permanent failure"),
    }
    ctx.with_store(|mem| {
        let granted = runner_entries(mem)
            .into_iter()
            .filter(|(state, _)| *state == EntryState::Granted)
            .count();
        assert_eq!(granted, 0, "a failed task keeps no reservation");
    });
}

#[test]
fn an_invalid_resources_declaration_fails_the_attempt_and_returns_the_pool_element() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "build", 1);
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "lots"}}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => assert!(e.starts_with("resources:"), "{e}"),
        _ => panic!("expected a permanent failure"),
    }
    assert!(holders(&ctx.pools, "build").is_empty());
    assert!(outsider_takes(&ctx.pools, "build", 7).is_some());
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
        TaskStore::new(mem, HOST_OWNER)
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

/// 시험이 정한 판정 입력을 그대로 돌려주는 측정기.
struct FixedReading(std::sync::Mutex<budget::PressureReading>);

impl crate::budget::MemoryProbe for FixedReading {
    fn read(&self) -> budget::PressureReading {
        *self.0.lock().unwrap()
    }
}

#[test]
fn a_kernel_pressure_level_holds_and_releases_new_grants() {
    use budget::PressureReading::KernelLevel;
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let probe = std::sync::Arc::new(FixedReading(std::sync::Mutex::new(KernelLevel(2))));
    ctx.budget.set_probe(probe.clone());
    let task =
        ctx.with_store(|mem| create(mem, serde_json::json!({"resources": {"memory": "1Gi"}})));
    let mut exec = HostExecutor::new(ctx.clone());
    let view = || {
        ctx.with_store(|mem| {
            let ledger = LedgerStore::new(mem, HOST_OWNER).load().unwrap();
            budget::view(&ledger, &ctx.budget.snapshot(1).context())
        })
    };
    assert_eq!(exec.try_acquire_budget(&task), Ok(false));
    let held = view();
    assert_eq!(held.pressure, Some(budget::PressureStatus::Hold));
    assert_eq!(
        held.entries[0].reasons,
        vec![budget::WaitReason::MemoryPressure]
    );
    *probe.0.lock().unwrap() = KernelLevel(1);
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    assert_eq!(view().pressure, Some(budget::PressureStatus::Normal));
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
        &tasty_memory::Scope::Global,
        &super::handle_key(&task.id),
        &crate::runner_host::store_keys::with_workspace(
            &super::handle_value(serde_json::to_value(handle).unwrap(), attempt),
            1,
        ),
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
        TaskStore::new(mem, HOST_OWNER)
            .set_state(1, &task.id, tasty_agent::TaskState::Running, 2)
            .unwrap()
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
        let scope = tasty_memory::Scope::Global;
        let entry = mem
            .list(&scope, &tasty_memory::ListOpts::default())
            .unwrap()
            .into_iter()
            .find(|e| {
                // 요청 키의 색인은 실행 id 만 담는다. The run summary ends with the id as well.
                e.key.ends_with(task.id.as_str())
                    && !e.key.contains(".key.")
                    && !e.key.contains(".summary.")
            })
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
            &tasty_memory::Scope::Global,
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
fn the_cleanup_without_a_runner_returns_the_reservation_and_the_pool_element() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = granted_running(&ctx, &mut exec);
    task_takes(&ctx.pools, "gpu", 1, &task.id);
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&task.id));
    let ops = super::PoolOps::new(ctx.pools.clone());
    ctx.with_store(|mem| {
        super::release_own_holdings(mem, &ops, 1, &task.id).unwrap();
        assert!(granted_tasks(mem).is_empty());
    });
    ops.apply();
    assert!(holders(&ctx.pools, "gpu").is_empty());
}

#[test]
fn a_stored_task_with_a_removed_gate_fails_at_its_turn_with_the_submit_reason() {
    let (_td, ctx) = fresh_ctx();
    for key in ["lease", "semaphore", "holder"] {
        // 이 표기를 받던 판이 저장한 task. 저장소는 표기를 보지 않는다.
        let task = ctx.with_store(|mem| create(mem, serde_json::json!({key: {"name": "db"}})));
        let mut exec = HostExecutor::new(ctx.clone());
        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => {
                let reason = tasty_agent::pool::removed_gate_reason(&task.metadata)
                    .expect("the reason given at submit");
                assert_eq!(e, format!("task {}: {reason}", task.id));
                assert!(e.contains(&format!("metadata.{key} is no longer supported")));
            }
            _ => panic!("a task with metadata.{key} must not run"),
        }
    }
}

#[test]
fn a_missing_pool_definition_fails_the_task_even_while_the_budget_is_short() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    ctx.pools.set_dir(td.path().to_path_buf());
    let task = ctx.with_store(|mem| {
        fill(mem, mem_budget(4), 4);
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["no-such-pool"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => {
            assert!(e.starts_with("pool: "), "{e}");
            assert!(e.contains("no-such-pool"), "{e}");
        }
        _ => panic!("the wrong pool name is not hidden by the budget wait"),
    }
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![]));
}

#[test]
fn a_task_takes_nothing_while_the_saved_assignments_cannot_be_read() {
    use tasty_utils::local_path::LocalPathExt as _;

    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    define_slots(&ctx.pools, td.path(), "build", 1);
    let file = td.path().join_local(".assignments.json");
    std::fs::write(&file, "{ not json").expect("a broken file");
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    ctx.with_store(|mem| {
        let granted = runner_entries(mem)
            .into_iter()
            .filter(|(state, _)| *state == EntryState::Granted)
            .count();
        assert_eq!(
            granted, 0,
            "no budget is held while nothing can be assigned"
        );
    });
    // 파일을 고치면 받는다.
    std::fs::remove_file(&file).expect("the file removed");
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Started(_)));
    assert_eq!(holders(&ctx.pools, "build"), std::slice::from_ref(&task.id));
}

#[cfg(unix)]
#[test]
fn a_task_holds_no_budget_while_another_request_reads_the_pool() {
    use tasty_utils::local_path::LocalPathExt as _;

    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let log = td.path().join_local("read.log");
    let script = format!(
        "echo read >> '{}'; sleep 1; echo '[{{\"id\":\"a\",\"value\":\"/a\"}},{{\"id\":\"b\",\"value\":\"/b\"}}]'",
        log.display()
    );
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "build", "read": {
            "command": ["sh", "-c", script], "timeout_ms": 20_000}}),
    );
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["build"],
        )
    });
    // 다른 요청이 풀을 읽는 중이다.
    let pools = ctx.pools.clone();
    let other = std::thread::spawn(move || outsider_takes(&pools, "build", 7));
    for _ in 0..2_000 {
        if ctx.pools.turn_taken("build") {
            break;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        ctx.pools.turn_taken("build"),
        "the other request is reading"
    );

    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    ctx.with_store(|mem| {
        assert_eq!(
            runner_entries(mem),
            vec![],
            "the budget is not asked for before the pool's turn is free"
        );
    });
    other
        .join()
        .expect("the other request")
        .expect("its element");

    // 차례가 비면 예산을 승인받고 요소를 받아 실행한다.
    let mut started = false;
    for _ in 0..2_000 {
        exec.maintain();
        if matches!(exec.dispatch(&task), DispatchOutcome::Started(_)) {
            started = true;
            break;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
    }
    assert!(started, "the task runs once the pool is free");
    assert_eq!(holders(&ctx.pools, "build").len(), 2);
}

/// 읽기가 `secs` 초 걸리는 풀 `build` 를 정의하고, 다른 요청이 그 풀을 읽는 중인 상태를 만든다.
#[cfg(unix)]
fn another_request_reading(
    ctx: &super::RunnerContext,
    dir: &std::path::Path,
    secs: u32,
) -> std::thread::JoinHandle<Option<tasty_agent::pool::PoolElement>> {
    let script = format!("sleep {secs}; echo '[{{\"id\":\"a\",\"value\":\"/a\"}}]'");
    crate::pool::fixture::define(
        &ctx.pools,
        dir,
        serde_json::json!({"name": "build", "read": {
            "command": ["sh", "-c", script], "timeout_ms": 20_000}}),
    );
    let pools = ctx.pools.clone();
    let other = std::thread::spawn(move || outsider_takes(&pools, "build", 7));
    for _ in 0..2_000 {
        if ctx.pools.turn_taken("build") {
            break;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        ctx.pools.turn_taken("build"),
        "the other request is reading"
    );
    other
}

/// 차례를 얻지 못한 것은 빈 요소가 없는 것이 아니다. 바로 실패하는 정책의 task 도 미루고, 차례를 얻어 목록을
/// 본 뒤 실제로 빈 요소가 없을 때 실패한다.
#[cfg(unix)]
#[test]
fn a_task_that_does_not_wait_is_held_back_while_another_request_reads_the_pool() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let other = another_request_reading(&ctx, td.path(), 1);
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}, "on_unavailable": "fail"}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![], "no budget is asked for"));
    // 다른 요청이 하나뿐인 요소를 받아 갔다. 이제 목록을 보고 빈 요소가 없어 실패한다.
    other
        .join()
        .expect("the other request")
        .expect("its element");
    let mut failed = None;
    for _ in 0..2_000 {
        exec.maintain();
        match exec.dispatch(&task) {
            DispatchOutcome::PermanentFail(e) => {
                failed = Some(e);
                break;
            }
            DispatchOutcome::Deferred => {}
            _ => panic!("the task has no element to run with"),
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        failed.as_deref(),
        Some("a free element of pool 'build' is not available and the task does not wait")
    );
}

/// 예산을 쥘 러너는 다른 요청의 스크립트를 기다리지 않는다. 앞 정의의 읽기가 차례를 쥔 채로 정의가 고정
/// 목록으로 바뀌어도 같다.
#[cfg(unix)]
#[test]
fn a_task_does_not_wait_for_a_read_of_the_definition_the_pool_had_before() {
    let (td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(4));
    let other = another_request_reading(&ctx, td.path(), 2);
    define_slots(&ctx.pools, td.path(), "build", 2);
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"resources": {"memory": "2Gi"}}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    let asked = std::time::Instant::now();
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    assert!(
        asked.elapsed() < std::time::Duration::from_secs(1),
        "the runner did not wait for the other request's script"
    );
    assert!(ctx.pools.turn_taken("build"), "the read is still running");
    ctx.with_store(|mem| assert_eq!(runner_entries(mem), vec![], "no budget is held"));
    drop(other.join().expect("the other request"));
}

#[cfg(unix)]
#[test]
fn a_task_that_waits_a_while_fails_once_the_pool_was_being_read_that_long() {
    let (td, ctx) = fresh_ctx();
    let other = another_request_reading(&ctx, td.path(), 2);
    let task = ctx.with_store(|mem| {
        create_wanting(
            mem,
            serde_json::json!({"on_unavailable": {"wait_ms": 50}}),
            &["build"],
        )
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    tasty_utils::time::sleep(std::time::Duration::from_millis(120));
    assert!(ctx.pools.turn_taken("build"), "the read is still running");
    match exec.dispatch(&task) {
        DispatchOutcome::PermanentFail(e) => assert_eq!(
            e,
            "pool 'build', which another request is reading, is not available after waiting 50 ms"
        ),
        _ => panic!("expected a permanent failure"),
    }
    other.join().expect("the other request");
}

/// 요소를 받는 요청의 결과를 러너가 읽기 전에 러너가 사라졌다. 그 요청이 받은 요소는 풀로 돌아온다.
#[cfg(unix)]
#[test]
fn an_element_a_runner_never_picked_up_goes_back_to_the_pool() {
    let (td, ctx) = fresh_ctx();
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "build", "read": {
            "command": ["sh", "-c", "echo '[{\"id\":\"a\",\"value\":\"/a\"}]'"],
            "timeout_ms": 20_000}}),
    );
    let task = ctx.with_store(|mem| create_wanting(mem, serde_json::json!({}), &["build"]));
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    // 요청 스레드가 요소를 받고 끝났다. 러너는 아직 그 결과를 읽지 않았다.
    exec.wait_element_job(&task.id);
    assert_eq!(holders(&ctx.pools, "build"), std::slice::from_ref(&task.id));
    drop(exec);
    assert!(ctx.pools.wait_settled(std::time::Duration::from_secs(30)));
    assert!(
        holders(&ctx.pools, "build").is_empty(),
        "nothing stays with a task no runner started"
    );
    assert!(outsider_takes(&ctx.pools, "build", 7).is_some());
}

/// 요청 스레드가 배정을 파일에 쓰는 동안 러너가 사라졌다. 쓰기가 끝난 뒤 그 요소도 풀로 돌아온다.
#[cfg(unix)]
#[test]
fn an_element_still_being_recorded_when_its_runner_goes_away_goes_back_to_the_pool() {
    use std::sync::{Mutex, mpsc};
    use std::time::{Duration, Instant};

    const LONG: Duration = Duration::from_secs(30);
    let (td, ctx) = fresh_ctx();
    crate::pool::fixture::define(
        &ctx.pools,
        td.path(),
        serde_json::json!({"name": "build", "read": {
            "command": ["sh", "-c", "echo '[{\"id\":\"a\",\"value\":\"/a\"}]'"],
            "timeout_ms": 20_000}}),
    );
    let (writing, began) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(Some((writing, gate)));
    ctx.pools.before_rename(move || {
        // 첫 쓰기만 멈춘다.
        let first = gate.lock().expect("the gate").take();
        if let Some((writing, gate)) = first {
            writing.send(()).expect("the test waits");
            gate.recv_timeout(LONG).expect("the test lets it go");
        }
    });
    let task = ctx.with_store(|mem| create_wanting(mem, serde_json::json!({}), &["build"]));
    let mut exec = HostExecutor::new(ctx.clone());
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    began.recv_timeout(LONG).expect("the write began");
    drop(exec);
    release.send(()).expect("the write waits");
    let free = tasty_utils::test_wait::holds_by_every(
        Instant::now() + LONG,
        Duration::from_millis(1),
        |_| holders(&ctx.pools, "build").is_empty(),
    );
    assert!(free, "the element stayed with a task no runner started");
    assert!(outsider_takes(&ctx.pools, "build", 7).is_some());
}
