//! Commit-after-write failure injection exercises recovery, without replaying an external action.
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::task::Completion;
use tasty_agent::{Task, TaskResult, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::{MemoryAccess, settle};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::event_feed::AgentEvent;
use crate::task_waker::{AwaitOutcome, TerminalSnapshot};
use crate::test_runs::{custom, run_of, started};
use crate::{RunWatcher, TaskScope, TaskService};

struct Fixture {
    faults: Arc<Faults>,
    service: TaskService,
    scope: TaskScope,
    task: Task,
}

fn now_ms() -> u64 {
    tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .unwrap()
        .as_millis() as u64
}

fn fixture() -> Fixture {
    fixture_with_prefix("tasty.task_run.tr-")
}

fn fixture_with_prefix(prefix: &str) -> Fixture {
    let faults = Arc::new(
        Faults::default()
            .writing(prefix)
            .listing(tasty_agent::task::terminal::PREFIX),
    );
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let service = TaskService::new(
        MemoryAccess::inline(memory),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(service.runner_registry().clone());
    let ctx = service.runner_context(&scope);
    let task = ctx.with_store(|mem| started(mem, run_of("tr-run", custom("system.ping"))));
    Fixture {
        faults,
        service,
        scope,
        task,
    }
}

fn completed() -> Completion {
    Completion::succeeded(
        None,
        TaskResult {
            exit_code: Some(0),
            output: Some(serde_json::json!({"ok": true})),
            error: None,
        },
    )
}

fn registered_waiter(f: &Fixture) -> mpsc::Receiver<AwaitOutcome> {
    let hub = f.scope.waker_hub().clone();
    let task = f.task.clone();
    let (registered_tx, registered_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let outcome = hub.await_terminal(&task.id, Some(0), || {
            registered_tx.send(()).unwrap();
            Some(TerminalSnapshot::of(&task, None))
        });
        // The receiver may have reported a failed assertion and gone away.
        drop(done_tx.send(outcome));
    });
    registered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    done_rx
}

fn receive(f: &Fixture, rx: mpsc::Receiver<AwaitOutcome>) -> TerminalSnapshot {
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(AwaitOutcome::Terminal(snapshot)) => snapshot,
        other => {
            // Release our own timeout-zero waiter even when a mutation makes this test fail.
            f.scope
                .waker_hub()
                .fire(&f.task.id, TerminalSnapshot::of(&f.task, None));
            panic!("confirmed terminal did not wake waiter: {other:?}");
        }
    }
}

fn events(scope: &TaskScope) -> Vec<(String, String)> {
    scope
        .event_queue()
        .take_pending()
        .0
        .into_iter()
        .filter_map(|e| match e {
            AgentEvent::TaskFinished {
                run_id,
                terminal_id,
                ..
            } => Some((run_id, terminal_id.expect("durable identity"))),
            _ => None,
        })
        .collect()
}

fn fault(f: &Fixture) {
    Faults::arm(&f.faults.units_after_writing, 1);
}
fn consumed(f: &Fixture) {
    assert_eq!(f.faults.units_after_writing.load(Ordering::SeqCst), 0);
}

#[test]
fn unknown_completion_wakes_timeout_zero_without_changing_the_error_or_replaying() {
    let f = fixture();
    let waiter = registered_waiter(&f);
    fault(&f);
    assert!(
        f.service
            .task_complete(&f.scope, &f.task.id, completed(), 3)
            .is_err()
    );
    consumed(&f);
    assert_eq!(receive(&f, waiter).state, TaskState::Succeeded);
    assert_eq!(events(&f.scope).len(), 1);
    let again = f
        .service
        .task_complete(&f.scope, &f.task.id, completed(), 4)
        .unwrap();
    assert!(again.duplicate);
    assert!(events(&f.scope).is_empty());
}

#[test]
fn ipc_transition_request_retains_unknown_response_but_recovers_confirmed_terminal() {
    let f = fixture();
    let waiter = registered_waiter(&f);
    let scope = f.scope.clone();
    let id = f.task.id.clone();
    let (request, recovery) = f.service.unit_request_with_recovery(0, move |tx| {
        tx.task_set_state(&scope, &id, TaskState::Cancelled, 3)
    });
    fault(&f);
    let mut ticket = f.service.memory_access().submit(request).unwrap();
    let response = settle(ticket.try_take().unwrap());
    assert!(response.is_err(), "IPC must retain an unsettled response");
    consumed(&f);
    recovery.schedule(f.service.memory_access());
    assert_eq!(receive(&f, waiter).state, TaskState::Cancelled);
    assert_eq!(events(&f.scope).len(), 1);
    recovery.schedule(f.service.memory_access());
    assert!(events(&f.scope).is_empty());
}

#[test]
fn consumed_hook_mapping_still_recovers_after_commit_without_an_answer() {
    let f = fixture();
    let waiter = registered_waiter(&f);
    f.service.hook_task_waits().register_owned(
        71,
        1,
        f.task.id.clone(),
        u64::MAX,
        crate::hook_wait::HookWaitOwner {
            completion: f.scope.waker_hub().clone(),
        },
        None,
    );
    fault(&f);
    f.service.resolve_hook_task_wait(&f.scope, 71, Some(0), 3);
    consumed(&f);
    assert_eq!(receive(&f, waiter).state, TaskState::Succeeded);
    assert_eq!(events(&f.scope).len(), 1);
    f.service.resolve_hook_task_wait(&f.scope, 71, Some(0), 4);
    assert!(events(&f.scope).is_empty());
}

#[test]
fn restart_recovers_a_lost_response_once() {
    let f = fixture();
    let waiter = registered_waiter(&f);
    fault(&f);
    // Deliberately drop the response before any runtime continuation can reconcile it.
    let id = f.task.id.clone();
    let unknown = f.service.memory_access().run_blocking(0, move |mem| {
        TaskStore::new(mem, HOST_OWNER).set_state(
            1,
            &id,
            TaskState::Failed {
                error: "failed".into(),
            },
            now_ms(),
        )
    });
    assert!(unknown.is_err());
    consumed(&f);
    assert!(events(&f.scope).is_empty());
    f.service.purge_stale_agent_state_on_boot(&f.scope, &[1]);
    assert!(matches!(
        receive(&f, waiter).state,
        TaskState::Failed { .. }
    ));
    assert_eq!(events(&f.scope).len(), 1);
    f.service.purge_stale_agent_state_on_boot(&f.scope, &[1]);
    assert!(events(&f.scope).is_empty());
}

#[test]
fn an_old_round_obligation_never_finishes_a_new_running_round_waiter() {
    let mut f = fixture();
    let ctx = f.service.runner_context(&f.scope);
    ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER);
        store
            .set_state(
                1,
                &f.task.id,
                TaskState::Failed {
                    error: "old".into(),
                },
                3,
            )
            .unwrap();
        store.retry(1, &f.task.id, 4).unwrap();
        f.task = store
            .set_state(1, &f.task.id, TaskState::Running, 5)
            .unwrap();
    });
    let waiter = registered_waiter(&f);
    super::terminal_recovery::reconcile(&ctx, 1);
    assert_eq!(events(&f.scope).len(), 1);
    assert!(matches!(waiter.try_recv(), Err(mpsc::TryRecvError::Empty)));
    f.service
        .task_complete(&f.scope, &f.task.id, completed(), 6)
        .unwrap();
    assert_eq!(receive(&f, waiter).state, TaskState::Succeeded);
    assert_eq!(events(&f.scope).len(), 1);
}

#[test]
fn a_restart_completion_commit_can_lose_its_response_without_losing_notification() {
    let f = fixture();
    let ctx = f.service.runner_context(&f.scope);
    ctx.with_store(|mem| {
        let scope = tasty_memory::Scope::Global;
        let handle = serde_json::json!({"kind":"shell_process", "data":{"pid":0xFFFF_FFFEu32}});
        mem.put(
            HOST_OWNER,
            &scope,
            &crate::runner_host::handle_key(&f.task.id),
            &crate::runner_host::store_keys::with_workspace(&tasty_memory::MemoryValue::Json(handle), 1),
            &Default::default(),
        )
        .unwrap();
        let result = serde_json::json!({"kind":"failed", "pid":0xFFFF_FFFEu32, "error":"stored before restart"});
        mem.put(
            HOST_OWNER,
            &scope,
            &crate::runner_host::run_result_key(&f.task.id),
            &tasty_memory::MemoryValue::Json(result),
            &Default::default(),
        )
        .unwrap();
    });
    let waiter = registered_waiter(&f);
    fault(&f);
    f.service.purge_stale_agent_state_on_boot(&f.scope, &[1]);
    consumed(&f);
    assert!(matches!(
        receive(&f, waiter).state,
        TaskState::Failed { .. }
    ));
    assert_eq!(events(&f.scope).len(), 1);
    f.service.purge_stale_agent_state_on_boot(&f.scope, &[1]);
    assert!(events(&f.scope).is_empty());
}

#[test]
fn an_unacknowledged_obligation_is_deduplicated_and_survives_until_a_confirmed_ack() {
    let f = fixture();
    let ctx = f.service.runner_context(&f.scope);
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .set_state(1, &f.task.id, TaskState::Succeeded, 3)
            .unwrap()
    });
    // Read barriers do not open units. The next unit is the acknowledgement, not the task write.
    Faults::arm(&f.faults.units_before_body, 1);
    super::terminal_recovery::reconcile(&ctx, 1);
    assert_eq!(events(&f.scope).len(), 1);
    assert_eq!(
        ctx.with_store(|mem| tasty_agent::task::terminal::pending(mem, 1).unwrap().len()),
        1
    );
    super::terminal_recovery::reconcile(&ctx, 1);
    assert!(events(&f.scope).is_empty());
    assert_eq!(
        ctx.with_store(|mem| tasty_agent::task::terminal::pending(mem, 1).unwrap().len()),
        0
    );
}

#[test]
fn unknown_schema_is_preserved_and_no_notification_is_invented() {
    let f = fixture();
    let ctx = f.service.runner_context(&f.scope);
    let key = format!("{}foreign", tasty_agent::task::terminal::PREFIX);
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &tasty_memory::Scope::Global,
            &key,
            &tasty_memory::MemoryValue::Json(serde_json::json!({"schema":99})),
            &Default::default(),
        )
        .unwrap()
    });
    super::terminal_recovery::reconcile(&ctx, 1);
    assert!(events(&f.scope).is_empty());
    assert!(
        ctx.with_store(|mem| mem.get(&tasty_memory::Scope::Global, &key).unwrap())
            .is_some()
    );
}

#[test]
fn a_transient_confirmation_read_failure_is_retried_without_repeating_the_mutation() {
    let f = fixture();
    let waiter = registered_waiter(&f);
    fault(&f);
    Faults::arm(&f.faults.prefix_lists, 1);
    assert!(
        f.service
            .task_complete(&f.scope, &f.task.id, completed(), 3)
            .is_err()
    );
    consumed(&f);
    assert_eq!(f.faults.prefix_lists.load(Ordering::SeqCst), 0);
    assert_eq!(receive(&f, waiter).state, TaskState::Succeeded);
    assert_eq!(events(&f.scope).len(), 1);
}

#[test]
fn file_backed_terminal_obligation_survives_close_and_is_acknowledged_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("owned-memory.db");
    let mut task = fixture().task;
    task.state = TaskState::Succeeded;
    let identity = {
        let mut mem = tasty_memory::MemoryStore::open(&path).unwrap();
        TaskStore::new(&mut mem, HOST_OWNER).put(&task).unwrap();
        tasty_agent::task::terminal::pending(&mem, 1)
            .unwrap()
            .pop()
            .unwrap()
            .id
    };
    let mem = tasty_memory::MemoryStore::open(&path).unwrap();
    let service = TaskService::new(
        MemoryAccess::inline(Arc::new(Mutex::new(mem))),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(service.runner_registry().clone());
    service.purge_stale_agent_state_on_boot(&scope, &[1]);
    assert_eq!(events(&scope), vec![(task.id, identity)]);
    drop(service);
    drop(scope);
    let mem = tasty_memory::MemoryStore::open(&path).unwrap();
    assert!(
        tasty_agent::task::terminal::pending(&mem, 1)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_committed_ack_with_a_lost_response_does_not_reissue_a_terminal_event() {
    let f = fixture_with_prefix(tasty_agent::task::terminal::PREFIX);
    let ctx = f.service.runner_context(&f.scope);
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .set_state(1, &f.task.id, TaskState::Succeeded, 3)
            .unwrap()
    });
    fault(&f);
    super::terminal_recovery::reconcile(&ctx, 1);
    consumed(&f);
    assert_eq!(events(&f.scope).len(), 1);
    assert!(
        ctx.with_store(|mem| tasty_agent::task::terminal::pending(mem, 1).unwrap())
            .is_empty()
    );
    super::terminal_recovery::reconcile(&ctx, 1);
    assert!(events(&f.scope).is_empty());
}

#[test]
fn failed_confirmation_reads_leave_the_obligation_pending_without_fabricating_success() {
    let f = fixture();
    let ctx = f.service.runner_context(&f.scope);
    let waiter = registered_waiter(&f);
    fault(&f);
    Faults::arm(&f.faults.prefix_lists, 3);
    assert!(
        f.service
            .task_complete(&f.scope, &f.task.id, completed(), 3)
            .is_err()
    );
    consumed(&f);
    assert_eq!(f.faults.prefix_lists.load(Ordering::SeqCst), 0);
    assert!(events(&f.scope).is_empty());
    assert!(matches!(waiter.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(
        ctx.with_store(|mem| tasty_agent::task::terminal::pending(mem, 1).unwrap().len()),
        1
    );
    super::terminal_recovery::reconcile(&ctx, 1);
    assert_eq!(receive(&f, waiter).state, TaskState::Succeeded);
    assert_eq!(events(&f.scope).len(), 1);
}

/// 받은 쪽이 처리했다고 답할 때까지 알림이 남아 다시 알린다. 앱의 사건 줄에는 한 번만 싣는다.
#[test]
fn a_notice_the_watcher_did_not_take_is_told_again() {
    #[derive(Default)]
    struct Watching {
        told: Mutex<Vec<String>>,
        takes: std::sync::atomic::AtomicBool,
    }
    impl RunWatcher for Watching {
        fn finished(&self, task_run: &str, done: Box<dyn FnOnce(bool) + Send>) {
            self.told.lock().unwrap().push(task_run.to_string());
            done(self.takes.load(Ordering::SeqCst));
        }
        fn progressed(&self, _: &str) {}
    }
    let f = fixture();
    let watching = Arc::new(Watching::default());
    f.service.set_run_watcher(watching.clone());
    let ctx = f.service.runner_context(&f.scope);
    let pending =
        || ctx.with_store(|mem| tasty_agent::task::terminal::pending(mem, 1).unwrap().len());
    f.service
        .task_complete(&f.scope, &f.task.id, completed(), 3)
        .unwrap();
    super::terminal_recovery::reconcile(&ctx, 1);
    let told = || watching.told.lock().unwrap().clone();
    assert_eq!(told(), [&*f.task.id, &*f.task.id]);
    assert_eq!(pending(), 1);
    // 다시 뜬 호스트도 알린다.
    f.service.purge_stale_agent_state_on_boot(&f.scope, &[1]);
    let before = told().len();
    assert!(before > 2, "{before}");
    assert_eq!(pending(), 1);

    watching.takes.store(true, Ordering::SeqCst);
    super::terminal_recovery::reconcile(&ctx, 1);
    assert_eq!(told().len(), before + 1);
    assert_eq!(pending(), 0);
    super::terminal_recovery::reconcile(&ctx, 1);
    assert_eq!(told().len(), before + 1);
    assert_eq!(events(&f.scope).len(), 1);
}
