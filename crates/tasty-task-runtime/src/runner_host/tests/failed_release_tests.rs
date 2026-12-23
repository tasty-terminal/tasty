//! 예산 예약의 반환을 저장하지 못한 회차. handle 과 예약의 기록을 남겨 다음 tick 이나 다음 복원이 다시
//! 반환한다. 풀 요소는 task 가 끝난 것을 저장소에서 확인한 뒤에 돌려주므로, 장부만 읽지 못할 때는 곧바로
//! 돌아가고 저장소 전체가 멈춘 동안에는 task 에 이어진 채 남는다. 저장 실패는 실제 저장소에서 주입한다.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::json;
use tasty_agent::budget::{self, Budget, EntryOrigin, EntryState, LedgerStore};
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, TaskExecutor};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskId, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, Scope};

use super::elements::{Claim, Short};
use super::{HostExecutor, RunnerContext, handle_key};
use crate::pool::fixture::{define_slots, holders, outsider_takes, wants};

/// 어느 호스트도 쓰지 않는 PID. 끝난 실행의 handle 에 쓴다.
const DEAD_PID: u32 = 0xFFFF_FFFE;

/// 고장을 넣을 수 있는 저장소 위의 문맥. 요소 1개짜리 풀 `gpu` 와 메모리 예산 8Gi 를 둔다. 돌려준 폴더는
/// 풀 정의가 있는 곳이라 시험이 끝날 때까지 쥔다.
fn ctx(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let ctx = RunnerContext {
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
    };
    let dir = tempfile::tempdir().unwrap();
    define_slots(&ctx.pools, dir.path(), "gpu", 1);
    ctx.budget.set_budget(Budget {
        cpu_millis: None,
        memory_mib: Some(8 * 1024),
    });
    (dir, ctx)
}

/// 장부를 읽지 못하게 해 예약 반환이 저장되지 않게 하는 고장.
fn ledger_faults() -> Arc<Faults> {
    Arc::new(Faults::default().reading(budget::STATE_KEY))
}

/// 예산 예약을 요구하는 task 의 metadata.
fn budget_only() -> serde_json::Value {
    json!({"resources": {"memory": "1Gi"}})
}

/// `metadata` 로 만든 Ready task. 풀 `gpu` 의 요소 하나를 입력 `slot` 으로 받는다. 요소와 예약은 아직
/// 받지 않았다.
fn ready(ctx: &RunnerContext, name: &str, metadata: serde_json::Value) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        let mut contract = None;
        wants(&mut contract, "slot", "gpu");
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: name.into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata,
            now_ms: 1000,
        };
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .create_typed(opts, contract.expect("a contract"))
            .unwrap()
    })
}

/// 풀 요소와 예산 예약을 요구하며 도는 task. 요소와 예약은 executor 가 받는다([`acquire_both`]).
fn running(ctx: &RunnerContext) -> Task {
    let task = ready(ctx, "holds", budget_only());
    set_state(ctx, &task.id, TaskState::Running)
}

fn acquire_both(exec: &mut HostExecutor, task: &Task) {
    assert_eq!(exec.claim(task), Ok(Claim::Ready));
    assert_eq!(exec.try_acquire_budget(task), Ok(true));
}

/// 요소와 예약을 받고 그 task 를 지켜보는 executor. 저장된 handle 은 끝난 프로세스의 것이다.
fn watching(ctx: &RunnerContext, task: &Task) -> HostExecutor {
    let mut exec = HostExecutor::new(ctx.clone());
    acquire_both(&mut exec, task);
    exec.persist_handle(
        1,
        &task.id,
        &DispatchHandle::ShellProcess { pid: DEAD_PID },
        None,
    );
    exec.adopt_restored_run(1, task);
    exec
}

fn set_state(ctx: &RunnerContext, id: &TaskId, state: TaskState) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .set_state(1, id, state, 1200)
            .unwrap()
            .0
    })
}

/// (풀 `gpu` 의 요소를 쥔 주인 수, 그 task 의 승인 예약이 있는가, handle 이 있는가)
fn left(ctx: &RunnerContext, id: &TaskId) -> (usize, bool, bool) {
    let held = holders(&ctx.pools, "gpu").len();
    ctx.with_store(|mem| {
        let ledger = LedgerStore::new(&mut *mem, HOST_OWNER).load().unwrap();
        let reserved = ledger.entries.iter().any(|e| {
            e.state == EntryState::Granted
                && matches!(&e.origin, EntryOrigin::Runner { task_id, .. } if task_id == id)
        });
        let handle = mem.get(&Scope::Global, &handle_key(id)).unwrap();
        (held, reserved, handle.is_some())
    })
}

/// tick 에서 예약 반환이 실패하면 handle 을 남기고, 저장소가 돌아온 다음 tick 에 반환하고 지운다. 요소는
/// 반환이 실패한 tick 에 이미 돌아간다(task 가 끝난 것은 읽을 수 있다).
#[test]
fn a_reservation_the_tick_could_not_return_keeps_its_handle_and_is_returned_by_a_later_tick() {
    let faults = ledger_faults();
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);
    assert_eq!(left(&ctx, &task.id), (1, true, true));

    Faults::arm(&faults.key_reads, u32::MAX);
    exec.release_permit(&task.id);
    exec.maintain();
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(
        left(&ctx, &task.id),
        (0, true, true),
        "돌려주지 못한 예약이 있는데 handle 을 지웠거나, 요소를 곧바로 돌려주지 않았다"
    );
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// 저장소 전체가 멈춘 tick 에 끝난 회차는 task 가 끝난 것을 확인하지 못해 요소를 이어 둔다. 저장소가 돌아온
/// 뒤 요소와 예약을 함께 돌려준다.
#[test]
fn holdings_released_while_storage_is_down_are_returned_once_it_works_again() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);

    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.units_before_body, 0);
    assert_eq!(left(&ctx, &task.id), (1, true, true));
    assert!(
        outsider_takes(&ctx.pools, "gpu", 7).is_none(),
        "끝난 것을 확인하지 못한 task 의 요소를 다른 요청이 받았다"
    );
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
    assert!(
        outsider_takes(&ctx.pools, "gpu", 7).is_some(),
        "돌아간 요소를 다른 요청이 받지 못했다"
    );
}

/// handle 없이 받은 예약(시작하지 못한 회차)도 다시 돌려준다. 그 전에는 새 회차를 시작하지 않는다. 끝나지
/// 않은 task 의 요소는 다음 회차가 쓰도록 이어 둔다.
#[test]
fn an_attempt_waits_until_the_reservation_of_the_one_before_it_is_returned() {
    let faults = ledger_faults();
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    acquire_both(&mut exec, &task);
    Faults::arm(&faults.key_reads, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(left(&ctx, &task.id), (1, true, false));

    let outcome = exec.dispatch(&task);
    assert!(
        matches!(outcome, DispatchOutcome::Deferred),
        "앞 회차의 예약이 남았는데 시작했다: {outcome:?}"
    );
    assert_eq!(
        left(&ctx, &task.id),
        (1, true, false),
        "미룬 회차가 요소를 더 받았거나 놓았다"
    );
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (1, false, false));
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&task.id));
}

/// 복원이 끝난 것을 확인한 회차의 예약을 돌려주지 못하면 handle 을 남겨 다음 복원이 돌려준다.
#[test]
fn a_reservation_the_reload_could_not_return_keeps_its_handle_for_the_next_one() {
    let faults = ledger_faults();
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    drop(watching(&ctx, &task));
    assert_eq!(left(&ctx, &task.id), (1, true, true));

    Faults::arm(&faults.key_reads, u32::MAX);
    crate::runner_thread::reload_persistent_handles(&ctx, 1);
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(
        left(&ctx, &task.id),
        (0, true, true),
        "돌려주지 못한 예약이 있는데 handle 을 지웠거나, 끝난 회차의 요소를 돌려주지 않았다"
    );
    crate::runner_thread::reload_persistent_handles(&ctx, 1);
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// 요소와 예약을 받은 뒤 저장소가 멈춘 동안 놓아, 돌려줄 예약이 남은 executor. 요소는 task 에 이어져 있다.
fn owing(ctx: &RunnerContext, faults: &Faults, task: &Task) -> HostExecutor {
    let mut exec = HostExecutor::new(ctx.clone());
    acquire_both(&mut exec, task);
    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.units_before_body, 0);
    assert_eq!(left(ctx, &task.id), (1, true, false));
    exec
}

/// 끝난 것을 확인하지 못한 task 의 요소는 다른 task 가 받지 못한다. 저장소가 돌아온 뒤의 늦은 반환이 끝난
/// task 의 요소를 돌려주면 그때 받는다.
#[test]
fn a_late_return_gives_the_element_back_and_only_then_another_task_takes_it() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let first = ready(&ctx, "first", budget_only());
    let second = ready(&ctx, "second", json!({}));
    let mut exec = owing(&ctx, &faults, &first);
    assert_eq!(
        exec.claim(&second),
        Ok(Claim::Unavailable(Short::Pool("gpu".into())))
    );

    set_state(&ctx, &first.id, TaskState::Cancelled);
    exec.maintain();
    assert_eq!(left(&ctx, &first.id), (0, false, false));
    assert_eq!(exec.claim(&second), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&second.id));
}

/// 이 스레드에서 난 경고의 수.
struct Warnings(Arc<std::sync::atomic::AtomicUsize>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn warnings_in(f: impl FnOnce()) -> usize {
    // 수신자가 하나뿐이면 tracing 은 처음 불린 로그 지점을 켤지를 부른 스레드의 수신자로 정한다. 다른 시험이 먼저
    // 부르면 꺼진 채 남아 여기서 세지 못하므로, 수신자를 늘 둘 이상으로 둔다.
    static OTHER: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    OTHER.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    tracing::subscriber::with_default(Warnings(seen.clone()), f);
    seen.load(std::sync::atomic::Ordering::SeqCst)
}

/// 주입한 장부 읽기 실패가 일어난 수.
fn failed_reads(faults: &Faults) -> u32 {
    u32::MAX - faults.key_reads.load(std::sync::atomic::Ordering::SeqCst)
}

/// 반환이 계속 실패하면 tick 마다 한 번만 시도하고, 경고는 처음 실패할 때만 남긴다.
#[test]
fn a_return_that_keeps_failing_is_tried_once_a_tick_and_warned_about_once() {
    let faults = ledger_faults();
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);
    // 신호를 보낼 것이 없는 종료 대기. 다음 tick 의 maintain 이 놓는다.
    exec.run_procs.remove(&task.id);
    exec.stopping_runs.insert(task.id.clone(), false);

    Faults::arm(&faults.key_reads, u32::MAX);
    let warnings = warnings_in(|| {
        exec.maintain();
        assert_eq!(failed_reads(&faults), 1, "같은 tick 에 다시 시도했다");
        for tick in 2..=5 {
            exec.maintain();
            exec.release_permit(&task.id);
            assert_eq!(failed_reads(&faults), tick, "tick 마다 한 번이 아니다");
        }
    });
    assert_eq!(warnings, 1, "같은 경고를 되풀이했다");
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(left(&ctx, &task.id), (0, true, true));
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// handle 을 저장하기 전에 돌려주지 못한 예약은 러너가 끝날 때 한 번 더 돌려준다. 끝나지 않은 task 의 요소는
/// 그 task 에 이어진 채 남고, 다음 러너가 그 요소로 실행한다.
#[test]
fn a_runner_that_ends_returns_what_it_still_owes_without_a_handle() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let task = ready(&ctx, "waits", budget_only());
    let exec = owing(&ctx, &faults, &task);
    let element = |ctx: &RunnerContext| -> Vec<String> {
        let held = ctx.pools.held_by_tasks(Some((1, &task.id)));
        held.into_iter().map(|h| h.element.id).collect()
    };
    let before = element(&ctx);
    assert_eq!(before.len(), 1);
    let runner = tasty_agent::runner::RunnerLoop::new(exec);
    crate::runner_thread::end_runner(&ctx, 1, runner);
    assert_eq!(left(&ctx, &task.id), (1, false, false));

    let mut next = HostExecutor::new(ctx.clone());
    assert_eq!(next.claim(&task), Ok(Claim::Ready));
    assert_eq!(element(&ctx), before, "다음 러너가 다른 요소를 받았다");
}

/// 러너가 지켜보지 않는 handle 의 예약을 돌려주지 못해도 경고는 처음 한 번만 남기고 tick 마다 다시 한다.
/// 끝난 회차의 요소는 처음 정리에서 돌아간다.
#[test]
fn an_unwatched_handle_that_cannot_be_settled_is_warned_about_once() {
    let faults = ledger_faults();
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    drop(watching(&ctx, &task));
    set_state(&ctx, &task.id, TaskState::Cancelled);
    assert_eq!(left(&ctx, &task.id), (1, true, true));

    let mut unreturned = Default::default();
    let mut settle = || {
        crate::runner_thread::settle::settle_unwatched_handles(&ctx, 1, &mut unreturned, |_| false);
    };
    Faults::arm(&faults.key_reads, u32::MAX);
    let warnings = warnings_in(|| {
        for tick in 1..=4 {
            settle();
            assert_eq!(failed_reads(&faults), tick);
        }
    });
    assert_eq!(warnings, 1, "같은 경고를 되풀이했다");
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(left(&ctx, &task.id), (0, true, true));
    settle();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// task 의 상태를 계속 읽지 못하면 tick 마다 다시 읽고, 경고는 처음 한 번만 남긴다. 끝난 것을 확인하지
/// 못했으므로 요소와 예약을 그대로 둔다.
#[test]
fn a_state_that_keeps_failing_to_read_is_warned_about_once() {
    let faults = Arc::new(Faults::default().reading("tasty.agent.task."));
    let (_dir, ctx) = ctx(&faults);
    let task = running(&ctx);
    drop(watching(&ctx, &task));
    set_state(&ctx, &task.id, TaskState::Cancelled);
    let mut unreturned = Default::default();
    Faults::arm(&faults.key_reads, u32::MAX);
    let warnings = warnings_in(|| {
        for _ in 0..5 {
            crate::runner_thread::settle::settle_unwatched_handles(
                &ctx,
                1,
                &mut unreturned,
                |_| false,
            );
        }
    });
    let reads = u32::MAX - faults.key_reads.load(std::sync::atomic::Ordering::SeqCst);
    Faults::arm(&faults.key_reads, 0);
    assert_eq!((reads, warnings), (5, 1));
    assert_eq!(left(&ctx, &task.id), (1, true, true));
}
