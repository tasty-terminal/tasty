//! 실행 handle 을 저장하지 못한 회차. 저장소가 다시 쓰기를 받으면 다음 tick 에 저장해, 그 뒤에 호스트가
//! 꺼져도 남은 프로세스를 찾을 수 있게 한다. 저장 실패는 실제 저장소에서 주입한다.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::json;
use tasty_agent::runner::{DispatchHandle, TaskExecutor};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskId, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::{HostExecutor, RunnerContext, handle_key};
use crate::pool::fixture::{define_slots, task_takes, wants};

/// 고장을 넣을 수 있는 저장소 위의 문맥. 요소 1개짜리 풀 `gpu` 를 둔다. 돌려준 폴더는 풀 정의가 있는
/// 곳이라 시험이 끝날 때까지 쥔다.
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
    (dir, ctx)
}

fn saved(ctx: &RunnerContext, id: &str) -> Option<serde_json::Value> {
    let key = handle_key(id);
    let entry = ctx.with_store(|mem| mem.get(&Scope::Global, &key).unwrap())?;
    match entry.value {
        MemoryValue::Json(value) => Some(value),
        other => panic!("{other:?}"),
    }
}

/// 풀 `gpu` 의 요소를 하나 쥐고 도는 task.
fn running(ctx: &RunnerContext) -> Task {
    let seq = ctx.agent_seq.clone();
    let task = ctx.with_store(|mem| {
        let mut store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "unsaved".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        };
        let mut contract = None;
        wants(&mut contract, "gpu", "gpu");
        let id = store
            .create_typed(opts, contract.expect("a contract"))
            .unwrap()
            .id;
        store.set_state(1, &id, TaskState::Running, 1100).unwrap();
        store.get(1, &id).unwrap().unwrap()
    });
    task_takes(&ctx.pools, "gpu", 1, &task.id);
    task
}

fn cancel(ctx: &RunnerContext, id: &TaskId) -> Task {
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .cancel(1, id, 1200)
            .unwrap()
            .0
    })
}

/// 풀 `gpu` 의 요소를 쥔 주인 수.
fn holders(ctx: &RunnerContext) -> usize {
    crate::pool::fixture::holders(&ctx.pools, "gpu").len()
}

/// 이미 끝나 회수된 프로세스의 PID.
fn ended_pid() -> u32 {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// 이 동안의 저장은 모두 실패한다. 실행 단위를 시작하지 못하므로 아무것도 남지 않는다.
fn while_storage_fails(faults: &Faults, work: impl FnOnce()) {
    Faults::arm(&faults.units_before_body, u32::MAX);
    work();
    Faults::arm(&faults.units_before_body, 0);
}

/// 정리 본문이 끝까지 돌았지만 writer 가 그 결과를 확정하지 못했다. 본문이 함께 한 일(예산 반환)이 확정되지
/// 않았으므로 본문이 적어 둔 요소의 반납도 실행하지 않는다. 확정된 뒤에야 요소가 풀린다.
#[test]
fn elements_are_not_returned_when_the_cleanup_body_was_not_confirmed() {
    use super::holdings::release_own_holdings;

    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let id: TaskId = running(&ctx).id;
    cancel(&ctx, &id);
    assert_eq!(holders(&ctx), 1);
    let release = |ctx: &RunnerContext| {
        let task = id.clone();
        ctx.settling(&[(1, id.as_str())], move |mem, ops| {
            release_own_holdings(mem, ops, 1, &task)
        })
    };
    Faults::arm(&faults.units_after_body, u32::MAX);
    assert!(release(&ctx).is_err(), "the unit was not confirmed");
    Faults::arm(&faults.units_after_body, 0);
    assert_eq!(holders(&ctx), 1, "the element stays with the task");
    assert!(!ctx.pools.is_clearing(1, &id), "the mark is down again");

    assert!(release(&ctx).is_ok());
    assert!(ctx.pools.wait_settled(std::time::Duration::from_secs(30)));
    assert_eq!(holders(&ctx), 0);
}

#[test]
fn a_handle_that_could_not_be_saved_is_saved_once_storage_works_again() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id: TaskId = running(&ctx).id;
    // 프로세스가 끝났어도 도는 회차의 것이면 저장한다. 다음 복원이 그것으로 결과를 정한다.
    let pid = ended_pid();
    while_storage_fails(&faults, || {
        exec.persist_handle(1, &id, &DispatchHandle::ShellProcess { pid }, None);
        exec.maintain();
    });
    assert_eq!(saved(&ctx, &id), None, "주입이 닿지 않았다");
    exec.maintain();
    let handle = saved(&ctx, &id).expect("the handle is saved");
    assert_eq!(handle["data"]["pid"], pid);
}

/// 다른 회차가 도는 동안 앞 회차의 끝난 handle 은 저장하지 않는다. 새 회차의 기록으로 읽힌다.
#[test]
fn an_unsaved_handle_of_another_attempt_is_not_saved_for_the_running_one() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id = running(&ctx).id;
    let handle = DispatchHandle::ShellProcess { pid: ended_pid() };
    while_storage_fails(&faults, || {
        exec.persist_handle(1, &id, &handle, Some("an earlier attempt"))
    });
    exec.maintain();
    exec.settle_unsaved_handles();
    assert_eq!((saved(&ctx, &id), holders(&ctx)), (None, 1));
}

/// 놓은 task 의 handle 은 다시 저장하지 않는다.
#[test]
fn a_released_task_is_not_given_its_unsaved_handle_back() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id: TaskId = "t-unsaved".into();
    while_storage_fails(&faults, || {
        exec.persist_handle(1, &id, &DispatchHandle::ShellProcess { pid: 7 }, None);
    });
    exec.release_permit(&id);
    exec.maintain();
    assert_eq!(saved(&ctx, &id), None);
}

/// 그 사이 맡긴 곳이 적힌 handle 이 저장됐으면 그것을 남긴다. 덮으면 맡긴 곳을 잃는다.
#[test]
fn an_unsaved_handle_does_not_replace_one_that_names_where_the_task_was_placed() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id: TaskId = "t-unsaved".into();
    while_storage_fails(&faults, || {
        exec.persist_handle(1, &id, &DispatchHandle::ShellProcess { pid: 7 }, None);
    });
    let placed = json!({"placed": {"state": "running", "machine": "m"}, "workspace_id": 1});
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &handle_key(&id),
            &MemoryValue::Json(placed.clone()),
            &PutOpts::default(),
        )
        .unwrap()
    });
    exec.maintain();
    assert_eq!(saved(&ctx, &id), Some(placed));
}

/// 저장했다는 답을 잃었지만 실제로는 저장된 handle 을 러너 밖의 정리가 이미 지웠다. 다시 저장하면 끝난
/// 회차의 handle 이 되살아나 다음 회차를 막는다. tick 의 저장과 러너가 끝날 때의 저장이 모두 같다.
#[test]
fn a_handle_that_was_already_settled_is_not_brought_back() {
    for last in [false, true] {
        let faults = Arc::new(Faults::default());
        let (_dir, ctx) = ctx(&faults);
        let mut exec = HostExecutor::new(ctx.clone());
        let id = running(&ctx).id;
        let handle = DispatchHandle::ShellProcess { pid: ended_pid() };
        while_storage_fails(&faults, || exec.persist_handle(1, &id, &handle, None));
        ctx.with_store(|mem| {
            let value = MemoryValue::Json(serde_json::to_value(&handle).unwrap());
            let (scope, key) = (Scope::Global, handle_key(&id));
            mem.put(HOST_OWNER, &scope, &key, &value, &PutOpts::default())
                .unwrap()
        });
        let ended = cancel(&ctx, &id);
        assert!(crate::runner_thread::settle_ended_task(&ctx, 1, &ended));
        assert_eq!(saved(&ctx, &id), None);
        if last {
            exec.settle_unsaved_handles();
        } else {
            exec.maintain();
        }
        assert_eq!(saved(&ctx, &id), None, "last={last}");
    }
}

/// 취소됐어도 프로세스가 남았으면 그 기록을 남긴다. 다음 정리가 그것으로 끝낼 프로세스를 찾는다.
#[test]
fn the_unsaved_handle_of_a_cancelled_task_is_saved_while_its_process_is_left() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id = running(&ctx).id;
    let pid = std::process::id();
    let handle = DispatchHandle::ShellProcess { pid };
    while_storage_fails(&faults, || exec.persist_handle(1, &id, &handle, None));
    cancel(&ctx, &id);
    exec.settle_unsaved_handles();
    let left = saved(&ctx, &id).expect("the process is still there");
    assert_eq!(left["data"]["pid"], pid);
    assert_eq!(holders(&ctx), 1);
}

/// 저장하지 못한 채 프로세스가 끝났으면 handle 을 남기지 않는다. 러너가 끝날 때면 점유도 돌려준다. 그
/// 뒤로는 돌려줄 곳이 없다. 러너가 도는 동안은 task 를 놓는 tick 의 몫이다.
#[test]
fn an_ended_task_whose_handle_was_never_saved_does_not_keep_its_pool_member() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id = running(&ctx).id;
    let handle = DispatchHandle::ShellProcess { pid: ended_pid() };
    while_storage_fails(&faults, || exec.persist_handle(1, &id, &handle, None));
    cancel(&ctx, &id);
    exec.maintain();
    assert_eq!((saved(&ctx, &id), holders(&ctx)), (None, 1));
    exec.settle_unsaved_handles();
    assert_eq!((saved(&ctx, &id), holders(&ctx)), (None, 0));
}

/// 시작한 실행의 handle 을 저장하지 못한 동안은 시작하는 중으로 본다. 저장된 앞의 handle 만 보고 정리하는
/// 쪽이 도는 실행의 점유를 놓지 않는다.
#[test]
fn a_run_counts_as_starting_until_its_handle_is_saved() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let id = running(&ctx).id;
    let handle = DispatchHandle::ShellProcess { pid: ended_pid() };
    let starting = ctx.task_waker_hub.begin_start(1, &id);
    while_storage_fails(&faults, || exec.persist_handle(1, &id, &handle, None));
    drop(starting);
    assert!(ctx.task_waker_hub.is_starting(1, &id));
    exec.maintain();
    assert!(saved(&ctx, &id).is_some());
    assert!(!ctx.task_waker_hub.is_starting(1, &id));
}

/// 전처리의 handle 을 저장하지 못한 채 취소되고 러너가 멈춰도, 마지막에 저장한 handle 과 점유가 남지 않는다.
#[cfg(unix)]
#[test]
fn a_handle_saved_when_the_runner_stops_is_settled_after_its_preparation_ended() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = running(&ctx);
    let spec = serde_json::from_value(json!({"command": ["sleep", "60"], "timeout_ms": 60_000}));
    let handle = exec.start_preprocess(&task, &spec.unwrap()).unwrap();
    while_storage_fails(&faults, || exec.persist_handle(1, &task.id, &handle, None));
    cancel(&ctx, &task.id);
    let runner = tasty_agent::runner::RunnerLoop::new(exec);
    crate::runner_thread::end_runner(&ctx, 1, runner);
    assert_eq!((saved(&ctx, &task.id), holders(&ctx)), (None, 0));
}

/// 러너가 끝날 때는 프로세스를 끝내기 전에 handle 을 저장한다. 끝내는 동안 호스트가 꺼져도 찾을 수 있다.
/// 저장하는 바로 그때 프로세스를 본다. 순서가 바뀌면 그때는 묶음이 빈 것을 이미 확인한 뒤다.
#[cfg(unix)]
#[test]
fn the_last_save_comes_before_the_processes_are_ended() {
    let faults = Arc::new(Faults::default().writing(super::HANDLE_KEY_PREFIX));
    let (_dir, ctx) = ctx(&faults);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = running(&ctx);
    let spec = serde_json::from_value(json!({"command": ["sleep", "60"], "timeout_ms": 60_000}));
    let handle = exec.start_preprocess(&task, &spec.unwrap()).unwrap();
    while_storage_fails(&faults, || exec.persist_handle(1, &task.id, &handle, None));
    assert_eq!(saved(&ctx, &task.id), None);
    let proc = exec.preprocesses.process(&task.id).unwrap();
    let (seen, at_save) = std::sync::mpsc::channel();
    *faults.on_write.lock().unwrap() = Some(Box::new(move || {
        seen.send(proc.is_running()).unwrap();
    }));
    crate::runner_thread::end_runner(&ctx, 1, tasty_agent::runner::RunnerLoop::new(exec));
    assert_eq!(
        at_save.try_iter().collect::<Vec<_>>(),
        vec![true],
        "프로세스를 끝낸 뒤에 저장했다"
    );
    assert!(proc.has_ended());
}

/// 전처리를 지켜볼 스레드를 만들지 못했으면, 끝낸 묶음을 신호를 보낼 대상으로 남기지 않는다.
#[cfg(unix)]
#[test]
fn a_preparation_whose_watcher_did_not_start_is_not_left_registered() {
    use super::preprocess::WATCHER_STACK;
    use super::run_group::WATCHES;
    let (_dir, ctx) = ctx(&Arc::new(Faults::default()));
    let mut exec = HostExecutor::new(ctx.clone());
    let task = running(&ctx);
    let spec = serde_json::from_value(json!({"command": ["sleep", "60"], "timeout_ms": 60_000}));
    let before = WATCHES.get();
    WATCHER_STACK.set(Some(1 << 60));
    let error = exec.start_preprocess(&task, &spec.unwrap()).unwrap_err();
    WATCHER_STACK.set(None);
    assert!(error.contains("watcher thread"), "{error}");
    assert_eq!(WATCHES.get(), before);
}

/// 리더가 없어진 것이 확인됐을 때만 남은 묶음에 신호를 보낸다. 그 PID 를 다른 프로세스가 쓰고 있으면
/// 아무것도 끝내지 않는다.
#[cfg(unix)]
#[test]
fn a_process_that_reused_the_pid_of_a_watched_group_is_not_signalled() {
    use super::run_group;
    use std::os::unix::process::CommandExt as _;
    let mut other = crate::process_gone_tests_support::OwnedChild::leading_group(
        std::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap(),
    );
    let started_at = tasty_agent::platform::process_start::start_time(other.id()).unwrap() + 1;
    run_group::watch(other.id(), started_at);
    let signalled = run_group::terminate(other.id(), Some(started_at));
    run_group::unwatch(other.id(), started_at);
    // 보낸 SIGKILL 은 곧 듣는다. 다시 보낸 신호가 그대로 닿는지로 살아 있는 것을 확인한다.
    assert_eq!(
        signalled,
        run_group::Termination::NothingToEnd,
        "다른 프로세스에 신호를 보냈다"
    );
    assert!(other.try_wait().is_none());
}
