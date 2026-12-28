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
    let reduce = |strategy| json!({"kind": "reduce", "strategy": strategy});
    let shell = reduce(json!({"kind": "custom", "command": "true"}));
    assert!(starts_something(&argv("tr-any", &["true"])));
    assert!(starts_something(&of(shell)));
    assert!(!starts_something(&of(reduce(json!({"kind": "all"})))));
    assert!(starts_something(&of(custom)));
    assert!(!starts_something(&of(placed)));
    assert!(!starts_something(&of(asks)));
}

/// 시작하지 못한 회차의 표시는 남기지 않는다.
#[test]
fn an_attempt_that_could_not_start_leaves_no_mark() {
    let (dir, mut ctx) = fresh_ctx();
    // 실행 폴더를 만들 수 없다. 없는 프로그램은 감독이 시작한 뒤에 드러난다.
    let root = dir.path().join_local("not-a-folder");
    std::fs::write(&root, "").unwrap();
    ctx.run_root = std::sync::Arc::new(root);
    let task = ready(&ctx, argv("tr-refused", &["true"]));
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

/// 자원을 받은 뒤 시작한다고 적기 전에 저장된 취소는 명령을 띄우지 않는다.
#[test]
fn a_task_cancelled_just_before_its_start_is_recorded_is_not_started() {
    use crate::pool::fixture::{define_slots, holders, wants};
    let (dir, ctx) = fresh_ctx();
    define_slots(&ctx.pools, dir.path(), "gpu", 1);
    let made = dir.path().join_local("made");
    let run = argv("tr-late-cancel", &["mkdir", made.to_str().unwrap()]);
    let task = ready(&ctx, wants(run, "gpu", "gpu"));
    let mut exec = HostExecutor::new(ctx.clone());
    let (of, id) = (ctx.clone(), task.id.clone());
    let held = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = held.clone();
    super::super::BEFORE_START.set(Some(Box::new(move || {
        seen.set(holders(&of.pools, "gpu") == [id.clone()]);
        of.with_store(|mem| TaskStore::new(mem, HOST_OWNER).cancel(1, &id, 1200))
            .unwrap();
    })));
    let outcome = exec.dispatch(&task);
    super::super::BEFORE_START.set(None);

    assert!(held.get(), "요소를 받은 뒤의 취소가 아니다");
    assert!(matches!(outcome, DispatchOutcome::Deferred), "{outcome:?}");
    assert!(!made.exists());
    assert!(!stored(&ctx, &task));
    assert!(!exec.watches(&task.id));
    assert!(holders(&ctx.pools, "gpu").is_empty());
    assert_eq!(current(&ctx, &task).state, TaskState::Cancelled);
}

/// 자원을 받은 뒤 시작한다고 적기 전에 취소와 재시도가 모두 저장되면 다음 회차의 id 는 그대로다. 그래도 취소 전에
/// 읽은 task 로는 시작하지 않고, 새로 읽은 task 로 시작한다. 이미 재시도한 task 도 같다.
#[test]
fn a_task_cancelled_and_retried_just_before_its_start_is_recorded_is_deferred() {
    use crate::pool::fixture::{define_slots, holders, wants};
    fn cancel_and_retry(ctx: &RunnerContext, id: &str) {
        ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER);
            store.cancel(1, &id.to_string(), 1200).unwrap();
            store.retry(1, &id.to_string(), 1300).unwrap();
        });
    }
    for retried_before in [false, true] {
        let (dir, ctx) = fresh_ctx();
        define_slots(&ctx.pools, dir.path(), "gpu", 1);
        let made = dir.path().join_local("made");
        let run = argv("tr-late-retry", &["mkdir", made.to_str().unwrap()]);
        let task = ready(&ctx, wants(run, "gpu", "gpu"));
        if retried_before {
            cancel_and_retry(&ctx, &task.id);
        }
        let task = current(&ctx, &task);
        assert_eq!(task.run.retried, retried_before);
        let mut exec = HostExecutor::new(ctx.clone());
        let (of, id) = (ctx.clone(), task.id.clone());
        let held = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = held.clone();
        super::super::BEFORE_START.set(Some(Box::new(move || {
            seen.set(holders(&of.pools, "gpu") == [id.clone()]);
            cancel_and_retry(&of, &id);
        })));
        let outcome = exec.dispatch(&task);
        super::super::BEFORE_START.set(None);

        assert!(held.get(), "요소를 받은 뒤의 취소가 아니다");
        assert!(matches!(outcome, DispatchOutcome::Deferred), "{outcome:?}");
        assert!(!made.exists());
        assert!(!stored(&ctx, &task));
        assert!(!exec.watches(&task.id));
        assert!(holders(&ctx.pools, "gpu").is_empty());
        let reopened = current(&ctx, &task);
        assert_eq!(reopened.state, TaskState::Ready);
        assert_eq!(dispatch_attempt(&reopened), dispatch_attempt(&task));

        let outcome = exec.dispatch(&reopened);
        assert!(
            matches!(outcome, DispatchOutcome::Started(_)),
            "{outcome:?}"
        );
        assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&task.id));
    }
}

#[cfg(unix)]
mod reduce_shell {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use tasty_agent::budget::{EntryOrigin, EntryState, LedgerStore};
    use tasty_agent::runner::PollOutcome;

    use super::*;
    use crate::runner_host::DISPATCH_OUTCOME_UNKNOWN;
    use crate::test_runs::run_with;

    const WAIT: Duration = Duration::from_secs(10);

    /// `go` 가 생길 때까지 도는 custom reduce. 시작할 때마다 `ran` 에 한 줄을 남긴다.
    struct Reduce {
        dir: tempfile::TempDir,
        ctx: RunnerContext,
        task: Task,
    }

    impl Reduce {
        fn new() -> Self {
            Self::with_metadata(json!({}))
        }

        fn with_metadata(metadata: serde_json::Value) -> Self {
            let (dir, ctx) = fresh_ctx();
            // 시험이 실패해도 셸이 남지 않게 도는 횟수를 막는다.
            let command = format!(
                "echo ran >> '{0}/ran'; i=0; while [ ! -e '{0}/go' ] && [ $i -lt 3000 ]; \
                 do sleep 0.01; i=$((i+1)); done; printf '\"merged\"'",
                dir.path().display()
            );
            let content = json!({"output_schema": {"type": "string"}, "metadata": metadata,
                "command": {"kind": "reduce", "strategy": {"kind": "custom", "command": command}}});
            let records = json!({"records": [
                {"task_id": "a", "state": "succeeded", "has_output": false}]});
            let task = ready(&ctx, run_with("tr-reduce", content, records));
            Self { dir, ctx, task }
        }

        fn at(&self, name: &str) -> PathBuf {
            self.dir.path().join_local(name)
        }

        fn go(&self) {
            std::fs::write(self.at("go"), "").unwrap();
        }

        /// 다른 스레드에서 시작한다. 셸이 끝나기 전에 답하지 않으면 셸을 끝내고 실패한다.
        fn dispatched(&self) -> (HostExecutor, DispatchHandle) {
            let (ctx, task) = (self.ctx.clone(), self.task.clone());
            let starter = std::thread::spawn(move || {
                let mut exec = HostExecutor::new(ctx);
                let outcome = exec.dispatch(&task);
                (exec, outcome)
            });
            let answered = tasty_utils::test_wait::holds_by_every(
                Instant::now() + WAIT,
                Duration::from_millis(5),
                |_| starter.is_finished(),
            );
            if !answered {
                self.go();
            }
            let (exec, outcome) = starter.join().unwrap();
            assert!(answered, "셸이 끝날 때까지 dispatch 가 돌아오지 않았다");
            let DispatchOutcome::Started(handle) = outcome else {
                panic!("{outcome:?}");
            };
            (exec, handle)
        }

        fn wait_ran(&self) {
            assert!(tasty_utils::test_wait::holds_by_every(
                Instant::now() + WAIT,
                Duration::from_millis(5),
                |_| self.at("ran").exists(),
            ));
        }
    }

    /// 셸을 기다리는 동안 러너 스레드를 잡지 않고, 끝난 결과는 다음 조회가 받는다.
    #[test]
    fn a_reduce_shell_runs_off_the_runner_thread() {
        let reduce = Reduce::new();
        let (mut exec, handle) = reduce.dispatched();
        assert!(
            matches!(handle, DispatchHandle::AwaitDispatchAnswer { .. }),
            "{handle:?}"
        );
        assert!(stored(&reduce.ctx, &reduce.task));
        reduce.wait_ran();
        let id = &reduce.task.id;
        assert!(matches!(exec.poll_task(id, &handle), PollOutcome::Active));

        reduce.go();
        let mut outcome = PollOutcome::Active;
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(5),
            |_| {
                outcome = exec.poll_task(id, &handle);
                !matches!(outcome, PollOutcome::Active)
            },
        );
        let PollOutcome::Done(result) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(result.exit_code, None);
        assert_eq!(result.output, Some(json!("merged")));
    }

    /// 셸이 도는 동안 호스트가 꺼지면 그 회차를 다시 실행하지 않고 결과 불명으로 끝낸다.
    #[test]
    fn a_reduce_shell_is_not_run_again_after_a_restart() {
        let reduce = Reduce::new();
        let (exec, _handle) = reduce.dispatched();
        reduce.wait_ran();
        reduce.ctx.with_store(|mem| {
            TaskStore::new(mem, HOST_OWNER)
                .set_state(1, &reduce.task.id, TaskState::Running, 1100)
                .unwrap();
        });
        drop(exec);
        purge_stale_agent_state_on_boot(&reduce.ctx, &[1]);
        let ended = current(&reduce.ctx, &reduce.task);
        reduce.go();
        assert!(
            matches!(&ended.state, TaskState::Unknown { reason: Some(why) }
                if why.starts_with(DISPATCH_OUTCOME_UNKNOWN) && why.contains("'reduce'")),
            "{:?}",
            ended.state
        );
        assert!(!stored(&reduce.ctx, &reduce.task));
        let ran = std::fs::read_to_string(reduce.at("ran")).unwrap();
        assert_eq!(ran.lines().count(), 1);
    }

    /// 시작한다고 적은 뒤 꺼진 reduce 셸도 다시 실행하지 않는다.
    #[test]
    fn a_reduce_shell_marked_as_starting_ends_unknown_after_a_restart() {
        let reduce = Reduce::new();
        HostExecutor::new(reduce.ctx.clone())
            .mark_starting(&reduce.task)
            .unwrap();
        purge_stale_agent_state_on_boot(&reduce.ctx, &[1]);
        assert!(is_unknown_start(&current(&reduce.ctx, &reduce.task)));
        assert!(!reduce.at("ran").exists());
    }

    /// 승인된 예약을 쥔 task 의 id.
    fn granted(ctx: &RunnerContext) -> Vec<String> {
        let ledger = ctx
            .with_store(|mem| LedgerStore::new(mem, HOST_OWNER).load())
            .unwrap();
        let held = ledger
            .entries
            .into_iter()
            .filter(|e| e.state == EntryState::Granted);
        held.filter_map(|e| match e.origin {
            EntryOrigin::Runner { task_id, .. } => Some(task_id),
            _ => None,
        })
        .collect()
    }

    /// 취소한 reduce 의 셸이 도는 동안에는 점유를 놓지 않고, 셸이 끝난 뒤의 tick 에 놓는다.
    #[test]
    fn a_cancelled_reduce_keeps_its_holdings_until_its_shell_ends() {
        let uses = json!({"resources": {"limits": {"merge": 1}}});
        let reduce = Reduce::with_metadata(uses.clone());
        let (ctx, id) = (&reduce.ctx, &reduce.task.id);
        ctx.budget
            .set_limits([("merge".to_string(), 1)].into_iter().collect());
        let content = json!({"command": {"kind": "run", "command": ["true"]}, "metadata": uses});
        let next = ready(ctx, run_of("tr-next", content));
        let (mut exec, handle) = reduce.dispatched();
        reduce.wait_ran();
        ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER);
            store.set_state(1, id, TaskState::Running, 1100).unwrap();
            store.cancel(1, id, 1200).unwrap();
        });
        exec.release_permit(id);
        for _ in 0..2 {
            exec.maintain();
            let outcome = exec.dispatch(&next);
            assert!(matches!(outcome, DispatchOutcome::Deferred), "{outcome:?}");
            assert_eq!(granted(ctx), std::slice::from_ref(id));
            assert!(stored(ctx, &reduce.task));
        }
        assert_eq!(current(ctx, &reduce.task).state, TaskState::Cancelled);

        reduce.go();
        // 셸이 끝났어도 그 결과는 이 회차의 결과가 아니다. 점유는 maintain 만 놓는다.
        assert!(tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(5),
            |_| {
                assert!(matches!(exec.poll_task(id, &handle), PollOutcome::Active));
                exec.maintain();
                !stored(ctx, &reduce.task)
            },
        ));
        assert!(granted(ctx).is_empty());
        let outcome = exec.dispatch(&next);
        assert!(
            matches!(outcome, DispatchOutcome::Started(_)),
            "{outcome:?}"
        );
    }
}
