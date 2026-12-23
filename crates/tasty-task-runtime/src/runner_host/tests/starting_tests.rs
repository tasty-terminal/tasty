//! 시작 표시만 남기고 호스트가 꺼진 회차.

use serde_json::json;
use tasty_agent::runner::{DispatchOutcome, TaskExecutor};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{MemoryValue, Scope};
use tasty_utils::local_path::LocalPathExt as _;

use super::super::tests::fresh_ctx;
use super::super::{HANDLE_KEY_PREFIX, RunnerContext, handle_key, has_stored_handle};
use super::*;
use crate::runner_thread::purge_stale_agent_state_on_boot;
use crate::test_runs::{run_of, started};

fn argv(id: &str, command: &[&str]) -> Task {
    run_of(id, json!({"command": {"kind": "run", "command": command}}))
}

fn ready(ctx: &RunnerContext, run: Task) -> Task {
    ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).create_run(&run).unwrap());
    run
}

fn current(ctx: &RunnerContext, task: &Task) -> Task {
    ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).get(1, &task.id))
        .unwrap()
        .unwrap()
}

fn stored(ctx: &RunnerContext, task: &Task) -> bool {
    ctx.with_store(|mem| has_stored_handle(mem, &task.id))
}

fn is_unknown_start(task: &Task) -> bool {
    matches!(&task.state, TaskState::Unknown { reason: Some(why) } if why.starts_with(RUN_START_UNKNOWN))
}

/// 시작한다고 적은 뒤 꺼진 회차는 다시 실행하지 않는다. 적지 않은 `ready` 는 시작한 적이 없어 그대로 둔다.
#[test]
fn a_ready_task_marked_as_starting_ends_unknown_after_a_restart() {
    let (_dir, ctx) = fresh_ctx();
    let marked = ready(&ctx, argv("tr-marked", &["true"]));
    let untouched = ready(&ctx, argv("tr-untouched", &["true"]));
    HostExecutor::new(ctx.clone())
        .mark_starting(&marked)
        .unwrap();
    purge_stale_agent_state_on_boot(&ctx, &[1]);

    let ended = current(&ctx, &marked);
    assert!(is_unknown_start(&ended), "{:?}", ended.state);
    // 다시 시도한 회차가 앞 회차와 다른 id 를 갖는다.
    assert_eq!(dispatch_attempt(&ended), format!("{}#2", marked.id));
    assert!(!stored(&ctx, &marked));
    assert_eq!(current(&ctx, &untouched).state, TaskState::Ready);
}

/// 실제 handle 까지 저장하고 `running` 을 적기 전에 꺼진 회차도 같다.
#[test]
fn a_ready_task_with_the_handle_of_its_next_attempt_ends_unknown_after_a_restart() {
    let (_dir, ctx) = fresh_ctx();
    let task = ready(&ctx, argv("tr-spawned", &["true"]));
    let mut exec = HostExecutor::new(ctx.clone());
    let handle = DispatchHandle::ShellProcess { pid: u32::MAX - 1 };
    exec.persist_handle(1, &task.id, &handle, Some(&dispatch_attempt(&task)));
    drop(exec);
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert!(is_unknown_start(&current(&ctx, &task)));
}

/// 앞 회차의 handle 은 새 회차를 시작했다는 뜻이 아니다.
#[test]
fn a_retried_task_with_the_handle_of_its_earlier_attempt_stays_ready() {
    let (_dir, ctx) = fresh_ctx();
    let task = ctx.with_store(|mem| started(&mut *mem, argv("tr-retried", &["true"])));
    let of = task.attempt.as_ref().unwrap().id.clone();
    let mut exec = HostExecutor::new(ctx.clone());
    let handle = DispatchHandle::ShellProcess { pid: u32::MAX - 1 };
    exec.persist_handle(1, &task.id, &handle, Some(&of));
    drop(exec);
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER);
        store.cancel(1, &task.id, 1200).unwrap();
        store.retry(1, &task.id, 1300).unwrap();
    });
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    assert_eq!(current(&ctx, &task).state, TaskState::Ready);
    assert!(!stored(&ctx, &task));
}

#[test]
fn a_running_task_with_only_the_mark_ends_unknown_after_a_restart() {
    let (_dir, ctx) = fresh_ctx();
    let task = ready(&ctx, argv("tr-running", &["true"]));
    HostExecutor::new(ctx.clone()).mark_starting(&task).unwrap();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .set_state(1, &task.id, TaskState::Running, 1100)
            .unwrap();
    });
    purge_stale_agent_state_on_boot(&ctx, &[1]);
    let ended = current(&ctx, &task);
    assert!(is_unknown_start(&ended), "{:?}", ended.state);
    assert!(!stored(&ctx, &task));
}

/// 표시는 되돌릴 수 없는 일을 하는 task 에만 남긴다. 다른 머신에 맡기는 task 는 맡길 곳을 따로 적는다.
#[test]
fn only_a_task_that_starts_something_is_marked() {
    let of = |command| run_of("tr-any", json!({ "command": command }));
    let placed = json!({"kind": "custom", "ipc_method": tasty_agent::task::placed::RUN_METHOD,
        "params": {}});
    let custom = json!({"kind": "custom", "ipc_method": "x.y", "params": {}});
    let asks = json!({"kind": "human_input", "prompt": "?"});
    assert!(starts_something(&argv("tr-any", &["true"])));
    assert!(starts_something(&of(custom)));
    assert!(!starts_something(&of(placed)));
    assert!(!starts_something(&of(asks)));
}

/// 시작하지 못한 회차의 표시는 남기지 않는다.
#[test]
fn an_attempt_that_could_not_start_leaves_no_mark() {
    let (_dir, ctx) = fresh_ctx();
    let program = "/no/such/program/in-tests";
    let task = ready(&ctx, argv("tr-refused", &[program]));
    let mut exec = HostExecutor::new(ctx.clone());
    let outcome = exec.dispatch(&task);
    assert!(
        matches!(outcome, DispatchOutcome::PermanentFail(_)),
        "{outcome:?}"
    );
    assert!(!stored(&ctx, &task));
    assert!(!exec.watches(&task.id));
}

/// 적지 못했으면 시작하지 않는다.
#[test]
fn an_attempt_whose_start_cannot_be_recorded_is_not_started() {
    let faults = std::sync::Arc::new(Faults::default().writing(HANDLE_KEY_PREFIX));
    let (dir, mut ctx) = fresh_ctx();
    let store = FaultyStore::new(faults.clone());
    ctx.memory = tasty_memory::writer::MemoryAccess::inline(std::sync::Arc::new(
        std::sync::Mutex::new(store),
    ));
    let made = dir.path().join_local("made");
    let made_text = made.to_str().unwrap();
    let task = ready(&ctx, argv("tr-unrecorded", &["mkdir", made_text]));
    let mut exec = HostExecutor::new(ctx.clone());
    Faults::arm(&faults.key_writes, 1);
    assert!(matches!(exec.dispatch(&task), DispatchOutcome::Deferred));
    assert!(!made.exists());
    assert!(!stored(&ctx, &task));
    let entry = ctx.with_store(|mem| mem.get(&Scope::Global, &handle_key(&task.id)).unwrap());
    assert!(!matches!(
        entry.map(|e| e.value),
        Some(MemoryValue::Json(_))
    ));
}
