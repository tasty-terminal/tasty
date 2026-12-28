//! 같은 tick 에 요소 1개짜리 풀을 요구한 두 task. 요소는 한쪽만 받고 다른 쪽은 받지 못한 채 미뤄진다.
//! 러너 둘이 동시에 요구해도 같다(배정 표는 호스트에 하나다).

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Barrier, Mutex, OnceLock};

use tasty_agent::Task;
use tasty_memory::writer::MemoryAccess;
use tasty_memory::{MemoryStorage, MemoryStore};

use super::elements::{Claim, Short};
use super::{HostExecutor, RunnerContext};
use crate::pool::fixture::{define_slots, holders, wants};
use crate::test_runs::{run_of, sh};

fn ctx() -> RunnerContext {
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(MemoryStore::open_in_memory().unwrap()));
    RunnerContext {
        scope_stopping: Arc::new(AtomicBool::new(false)),
        memory: MemoryAccess::inline(memory),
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
    }
}

fn task(id: &str) -> Task {
    wants(run_of(id, sh("true")), "slot", "gpu")
}

/// 한 러너의 같은 tick 에서 앞 task 가 요소를 받으면 뒤 task 는 Deferred 다. 앞 task 가 끝나 요소가 풀로
/// 돌아오면 받는다.
#[cfg(unix)]
#[test]
fn two_tasks_wanting_a_single_element_in_one_tick_start_one_and_defer_the_other() {
    use tasty_agent::TaskStore;
    use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
    use tasty_memory::HOST_OWNER;

    use crate::test_runs::stored_in;

    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx();
    define_slots(&ctx.pools, dir.path(), "gpu", 1);
    let mut exec = HostExecutor::new(ctx.clone());
    let (first, second) = (stored_in(&ctx, task("tr-a")), stored_in(&ctx, task("tr-b")));

    let outcome = exec.dispatch(&first);
    assert!(
        matches!(outcome, DispatchOutcome::Started(_)),
        "{outcome:?}"
    );
    assert!(matches!(exec.dispatch(&second), DispatchOutcome::Deferred));
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&first.id));

    // 끝나지 않은 task 의 요소는 회차를 놓아도 그 task 에 남는다.
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .cancel(1, &first.id, 1)
            .unwrap();
    });
    exec.release_resources(&first.id);
    assert!(matches!(
        exec.dispatch(&second),
        DispatchOutcome::Started(_)
    ));
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&second.id));
}

#[test]
fn two_runners_asking_at_once_grant_a_single_element_once() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx();
    define_slots(&ctx.pools, dir.path(), "gpu", 1);
    let start = Arc::new(Barrier::new(2));
    let racers: Vec<_> = ["tr-a", "tr-b"]
        .into_iter()
        .map(|id| {
            let (ctx, start) = (ctx.clone(), start.clone());
            std::thread::spawn(move || {
                let mut exec = HostExecutor::new(ctx);
                start.wait();
                (id, exec.claim(&task(id)))
            })
        })
        .collect();
    let got: Vec<(&str, Result<Claim, String>)> =
        racers.into_iter().map(|t| t.join().unwrap()).collect();

    let granted: Vec<&str> = got
        .iter()
        .filter(|(_, g)| *g == Ok(Claim::Ready))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(granted.len(), 1, "a single element went to {got:?}");
    // 진 쪽은 차례를 기다리지 않는다. 이긴 쪽이 고르는 중이었으면 차례를 얻지 못했다는 답을, 고른 뒤였으면 빈
    // 요소가 없다는 답을 받는다.
    assert_eq!(
        got.iter()
            .filter(|(_, g)| {
                *g == Ok(Claim::Unavailable(Short::Pool("gpu".into())))
                    || *g == Ok(Claim::Unavailable(Short::Turn("gpu".into())))
            })
            .count(),
        1,
        "{got:?}"
    );
    assert_eq!(holders(&ctx.pools, "gpu"), granted);
}
