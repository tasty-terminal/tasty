//! 점유 반환을 저장하지 못한 회차. handle 과 점유의 기록을 남겨 다음 tick 이나 다음 복원이 다시 반환한다.
//! 저장 실패는 실제 저장소에서 주입한다.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::json;
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, TaskExecutor};
use tasty_agent::semaphore::SEMAPHORE_KEY_PREFIX;
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{
    LeaseMode, LeaseStore, OnFailure, SemaphoreStore, Task, TaskCommand, TaskId, TaskState,
    TaskStore,
};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, Scope};

use super::{HostExecutor, RunnerContext, handle_key};

/// 어느 호스트도 쓰지 않는 PID. 끝난 실행의 handle 에 쓴다.
const DEAD_PID: u32 = 0xFFFF_FFFE;

fn ctx(faults: &Arc<Faults>) -> RunnerContext {
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    RunnerContext {
        scope_stopping: Arc::new(AtomicBool::new(false)),
        memory: tasty_memory::writer::MemoryAccess::inline(memory),
        agent_seq: Arc::new(AtomicU64::new(0)),
        host_ipc: Arc::new(OnceLock::new()),
        task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
        hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
        agent_turns: Default::default(),
        completion: Arc::new(crate::completion::fixture::Resolver::default()),
        report_limits: Default::default(),
        budget: Default::default(),
        host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
    }
}

/// semaphore 와 lease 를 하나씩 쥐고 도는 task.
fn running(ctx: &RunnerContext) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
        let id = store
            .create(TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: "holds".into(),
                command: TaskCommand::Run {
                    command: vec!["true".into()],
                    workspace_id: 1,
                    cwd: None,
                },
                depends_on: vec![],
                on_failure: OnFailure::Abort,
                metadata: json!({"semaphore": {"name": "gpu"}, "lease": {"resource": "db"}}),
                now_ms: 1000,
            })
            .unwrap()
            .id;
        store.set_state(1, &id, TaskState::Running, 1100).unwrap();
        let task = store.get(1, &id).unwrap().unwrap();
        let mut semaphores = SemaphoreStore::new(&mut *mem, HOST_OWNER);
        semaphores.create(1, "gpu", 1, 1000).unwrap();
        semaphores.acquire(1, "gpu", &id, None, 1100).unwrap();
        LeaseStore::new(&mut *mem, HOST_OWNER)
            .acquire(1, "db", &id, None, LeaseMode::Fail, 1100)
            .unwrap();
        task
    })
}

/// 그 task 를 지켜보는 executor. 저장된 handle 은 끝난 프로세스의 것이다.
fn watching(ctx: &RunnerContext, task: &Task) -> HostExecutor {
    let mut exec = HostExecutor::new(ctx.clone());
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

/// (permit 을 쥔 수, lease 가 있는가, handle 이 있는가)
fn left(ctx: &RunnerContext, id: &TaskId) -> (usize, bool, bool) {
    ctx.with_store(|mem| {
        let gpu = SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .get(1, "gpu")
            .unwrap()
            .expect("the semaphore");
        let db = LeaseStore::new(&mut *mem, HOST_OWNER).get(1, "db").unwrap();
        let handle = mem.get(&Scope::Workspace(1), &handle_key(id)).unwrap();
        (gpu.holders.len(), db.is_some(), handle.is_some())
    })
}

/// tick 에서 permit 반환이 실패하면 handle 을 남기고, 저장소가 돌아온 다음 tick 에 반환하고 지운다.
#[test]
fn a_permit_the_tick_could_not_return_keeps_its_handle_and_is_returned_by_a_later_tick() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let ctx = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);
    assert_eq!(left(&ctx, &task.id), (1, true, true));

    Faults::arm(&faults.key_writes, u32::MAX);
    exec.release_permit(&task.id);
    exec.maintain();
    assert_eq!(
        left(&ctx, &task.id),
        (1, false, true),
        "돌려주지 못한 permit 이 있는데 handle 을 지웠다"
    );
    Faults::arm(&faults.key_writes, 0);
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// 저장소 전체가 멈춘 tick 에 끝난 회차도 permit 과 lease 를 모두 돌려준다.
#[test]
fn holdings_released_while_storage_is_down_are_returned_once_it_works_again() {
    let faults = Arc::new(Faults::default());
    let ctx = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);

    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.units_before_body, 0);
    assert_eq!(left(&ctx, &task.id), (1, true, true));
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// handle 없이 얻은 점유(시작하지 못한 회차)도 다시 돌려준다. 그 전에는 새 회차를 시작하지 않는다. 시작하면
/// 늦은 반환이 새 회차의 점유를 놓는다.
#[test]
fn an_attempt_waits_until_the_holdings_of_the_one_before_it_are_returned() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let ctx = ctx(&faults);
    let task = running(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_semaphore(&task), Ok(Some(true)));
    Faults::arm(&faults.key_writes, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.key_writes, 0);

    let outcome = exec.dispatch(&task);
    assert!(
        matches!(outcome, DispatchOutcome::Deferred),
        "앞 회차의 점유가 남았는데 시작했다: {outcome:?}"
    );
    exec.maintain();
    assert_eq!(left(&ctx, &task.id).0, 0);
}

/// 복원이 끝난 것을 확인한 회차의 permit 을 돌려주지 못하면 handle 을 남겨 다음 복원이 돌려준다.
#[test]
fn a_permit_the_reload_could_not_return_keeps_its_handle_for_the_next_one() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let ctx = ctx(&faults);
    let task = running(&ctx);
    drop(watching(&ctx, &task));

    Faults::arm(&faults.key_writes, u32::MAX);
    crate::runner_thread::reload_persistent_handles(&ctx, 1);
    assert_eq!(
        left(&ctx, &task.id),
        (1, false, true),
        "돌려주지 못한 permit 이 있는데 handle 을 지웠다"
    );
    Faults::arm(&faults.key_writes, 0);
    crate::runner_thread::reload_persistent_handles(&ctx, 1);
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// `metadata` 로 만든 Ready task. 점유는 아직 얻지 않았다.
fn ready(ctx: &RunnerContext, name: &str, metadata: serde_json::Value) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .create(TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: name.into(),
                command: TaskCommand::Run {
                    command: vec!["true".into()],
                    workspace_id: 1,
                    cwd: None,
                },
                depends_on: vec![],
                on_failure: OnFailure::Abort,
                metadata,
                now_ms: 1000,
            })
            .unwrap()
    })
}

/// 같은 holder 를 쓰는 task 의 metadata.
fn shared_holder() -> serde_json::Value {
    json!({"semaphore": {"name": "gpu", "holder": "shared"},
           "lease": {"resource": "db", "holder": "shared"}})
}

fn acquire_both(exec: &mut HostExecutor, task: &Task) {
    assert_eq!(exec.try_acquire_lease(task), Ok(Some(true)));
    assert_eq!(exec.try_acquire_semaphore(task), Ok(Some(true)));
}

/// 점유를 얻은 뒤 저장소가 멈춘 동안 놓아, 돌려줄 것이 남은 executor.
fn owing(ctx: &RunnerContext, faults: &Faults, task: &Task) -> HostExecutor {
    ctx.with_store(|mem| {
        SemaphoreStore::new(mem, HOST_OWNER)
            .create(1, "gpu", 1, 1000)
            .unwrap()
    });
    let mut exec = HostExecutor::new(ctx.clone());
    acquire_both(&mut exec, task);
    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.release_permit(&task.id);
    Faults::arm(&faults.units_before_body, 0);
    exec
}

/// 반환이 늦어진 사이 다른 task 가 같은 holder 로 얻은 점유는 늦은 반환이 풀지 않는다.
#[test]
fn a_late_return_leaves_what_another_task_took_with_the_same_holder() {
    let faults = Arc::new(Faults::default());
    let ctx = ctx(&faults);
    let first = ready(&ctx, "first", shared_holder());
    let second = ready(&ctx, "second", shared_holder());
    let mut exec = owing(&ctx, &faults, &first);
    acquire_both(&mut exec, &second);

    exec.maintain();
    let (permits, lease, _) = left(&ctx, &second.id);
    assert_eq!((permits, lease), (1, true), "다른 task 가 쥔 점유를 풀었다");
    exec.release_permit(&second.id);
    let (permits, lease, _) = left(&ctx, &second.id);
    assert_eq!((permits, lease), (0, false));
}

/// 러너 밖에서 같은 holder 로 다시 얻은 점유도 그대로 둔다.
#[test]
fn a_late_return_leaves_what_was_taken_again_outside_the_runner() {
    let faults = Arc::new(Faults::default());
    let ctx = ctx(&faults);
    let task = ready(&ctx, "first", shared_holder());
    let mut exec = owing(&ctx, &faults, &task);
    let later = super::now_ms() + 60_000;
    ctx.with_store(|mem| {
        SemaphoreStore::new(&mut *mem, HOST_OWNER)
            .acquire(1, "gpu", "shared", None, later)
            .unwrap();
        LeaseStore::new(mem, HOST_OWNER)
            .acquire(1, "db", "shared", None, LeaseMode::Fail, later)
            .unwrap();
    });
    exec.maintain();
    let (permits, lease, _) = left(&ctx, &task.id);
    assert_eq!((permits, lease), (1, true), "밖에서 얻은 점유를 풀었다");
}

/// 같은 holder 를 함께 쥔 두 task 의 반환이 모두 늦어져도 점유가 남지 않는다.
#[test]
fn late_returns_of_tasks_sharing_one_holder_leave_nothing_held() {
    let faults = Arc::new(Faults::default());
    let ctx = ctx(&faults);
    let first = ready(&ctx, "first", shared_holder());
    let second = ready(&ctx, "second", shared_holder());
    ctx.with_store(|mem| {
        SemaphoreStore::new(mem, HOST_OWNER)
            .create(1, "gpu", 1, 1000)
            .unwrap()
    });
    let mut exec = HostExecutor::new(ctx.clone());
    acquire_both(&mut exec, &first);
    acquire_both(&mut exec, &second);
    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.release_permit(&first.id);
    exec.release_permit(&second.id);
    Faults::arm(&faults.units_before_body, 0);
    exec.maintain();
    let (permits, lease, _) = left(&ctx, &first.id);
    assert_eq!((permits, lease), (0, false));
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

/// 주입한 permit 쓰기 실패가 일어난 수.
fn failed_writes(faults: &Faults) -> u32 {
    u32::MAX - faults.key_writes.load(std::sync::atomic::Ordering::SeqCst)
}

/// 반환이 계속 실패하면 tick 마다 한 번만 시도하고, 경고는 처음 실패할 때만 남긴다.
#[test]
fn a_return_that_keeps_failing_is_tried_once_a_tick_and_warned_about_once() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let ctx = ctx(&faults);
    let task = running(&ctx);
    let mut exec = watching(&ctx, &task);
    set_state(&ctx, &task.id, TaskState::Cancelled);
    // 신호를 보낼 것이 없는 종료 대기. 다음 tick 의 maintain 이 놓는다.
    exec.run_procs.remove(&task.id);
    exec.stopping_runs.insert(task.id.clone(), false);

    Faults::arm(&faults.key_writes, u32::MAX);
    let warnings = warnings_in(|| {
        exec.maintain();
        assert_eq!(failed_writes(&faults), 1, "같은 tick 에 다시 시도했다");
        for tick in 2..=5 {
            exec.maintain();
            exec.release_permit(&task.id);
            assert_eq!(failed_writes(&faults), tick, "tick 마다 한 번이 아니다");
        }
    });
    assert_eq!(warnings, 1, "같은 경고를 되풀이했다");
    Faults::arm(&faults.key_writes, 0);
    exec.maintain();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// handle 을 저장하기 전(예산 대기 등)에 돌려주지 못한 점유는 러너가 끝날 때 한 번 더 돌려준다.
#[test]
fn a_runner_that_ends_returns_what_it_still_owes_without_a_handle() {
    let faults = Arc::new(Faults::default());
    let ctx = ctx(&faults);
    let task = ready(&ctx, "waits", shared_holder());
    let exec = owing(&ctx, &faults, &task);
    let runner = tasty_agent::runner::RunnerLoop::new(exec);
    crate::runner_thread::end_runner(&ctx, 1, runner);
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// 러너가 지켜보지 않는 handle 의 점유를 돌려주지 못해도 경고는 처음 한 번만 남기고 tick 마다 다시 한다.
#[test]
fn an_unwatched_handle_that_cannot_be_settled_is_warned_about_once() {
    let faults = Arc::new(Faults::default().writing(SEMAPHORE_KEY_PREFIX));
    let ctx = ctx(&faults);
    let task = running(&ctx);
    drop(watching(&ctx, &task));
    set_state(&ctx, &task.id, TaskState::Cancelled);

    let mut unreturned = Default::default();
    let mut settle = || {
        crate::runner_thread::settle::settle_unwatched_handles(&ctx, 1, &mut unreturned, |_| false);
    };
    Faults::arm(&faults.key_writes, u32::MAX);
    let warnings = warnings_in(|| {
        for tick in 1..=4 {
            settle();
            assert_eq!(failed_writes(&faults), tick);
        }
    });
    assert_eq!(warnings, 1, "같은 경고를 되풀이했다");
    Faults::arm(&faults.key_writes, 0);
    settle();
    assert_eq!(left(&ctx, &task.id), (0, false, false));
}

/// task 의 상태를 계속 읽지 못하면 tick 마다 다시 읽고, 경고는 처음 한 번만 남긴다.
#[test]
fn a_state_that_keeps_failing_to_read_is_warned_about_once() {
    let faults = Arc::new(Faults::default().reading("tasty.agent.task."));
    let ctx = ctx(&faults);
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
