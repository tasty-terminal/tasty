//! metadata 가 holder 를 따로 정한 점유와 candidates 풀에서 얻은 lease 를 재시작 뒤에 되찾는다. 회차는 실제
//! dispatch 로 시작하고, 러너 없이 끝나거나 새 러너가 이어받는다.

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, RunnerLoop, TaskExecutor as _};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{LeaseMode, LeaseStore, SemaphoreStore, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};

use super::lifetime::restored_runner;
use super::{RunnerRegistry, now_ms, purge_and_reload_on_restart};
use crate::process_gone_tests_support::Leftovers;
use crate::runner_host::{
    HANDLE_KEY_PREFIX, HoldingClock, HostExecutor, RunnerContext, handle_key, read_handle,
};

fn ctx() -> RunnerContext {
    ctx_on(MemoryStore::open_in_memory().unwrap())
}

/// 고장을 넣을 수 있는 저장소 위의 문맥.
fn faulty(faults: &Arc<Faults>) -> RunnerContext {
    ctx_on(FaultyStore::new(faults.clone()))
}

fn ctx_on(store: impl tasty_memory::MemoryStorage + 'static) -> RunnerContext {
    let ctx = RunnerContext {
        scope_stopping: Default::default(),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store))),
        agent_seq: Arc::new(AtomicU64::new(0)),
        host_ipc: Arc::new(OnceLock::new()),
        task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
        hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
        agent_turns: Default::default(),
        completion: Arc::new(crate::completion::fixture::Resolver::default()),
        report_limits: Default::default(),
        budget: Default::default(),
        host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
    };
    ctx.with_store(|mem| SemaphoreStore::new(mem, HOST_OWNER).create(1, "gpu", 1, 1))
        .unwrap();
    ctx
}

/// 러너 하나가 시작한 회차들. 남은 프로세스는 시험이 끝날 때 정리한다.
struct Host {
    exec: HostExecutor,
    left: Leftovers,
}

impl Host {
    fn new(ctx: &RunnerContext) -> Self {
        Self {
            exec: HostExecutor::new(ctx.clone()),
            left: Leftovers::default(),
        }
    }

    /// 점유를 얻는 시각을 시험이 정한다.
    fn on_clock(ctx: &RunnerContext, start_ms: u64) -> (Self, Arc<AtomicU64>) {
        let (clock, at) = HoldingClock::manual(start_ms);
        let host = Self {
            exec: HostExecutor::new(ctx.clone()).with_holding_clock(clock),
            left: Leftovers::default(),
        };
        (host, at)
    }

    /// 오래 도는 Run 하나를 실제 경로로 시작한다.
    fn start(&mut self, ctx: &RunnerContext, metadata: Value) -> Run {
        let seq = ctx.agent_seq.clone();
        let task = ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            let command = TaskCommand::Run {
                command: vec!["sleep".into(), "60".into()],
                workspace_id: 1,
                // 비우면 lease 로 얻은 자원을 작업 폴더로 쓴다.
                cwd: Some("/".into()),
            };
            let opts = TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: "holds".into(),
                command,
                depends_on: vec![],
                on_failure: tasty_agent::OnFailure::Abort,
                metadata,
                now_ms: 1,
            };
            store.create(opts).unwrap()
        });
        let pid = match self.exec.dispatch(&task) {
            DispatchOutcome::Started(DispatchHandle::ShellProcess { pid }) => pid,
            DispatchOutcome::PermanentFail(error) => panic!("the run did not start: {error}"),
            _ => panic!("the run did not start"),
        };
        self.left.push(pid);
        set_state(ctx, &task.id, TaskState::Running);
        Run { task, pid }
    }
}

struct Run {
    task: Task,
    pid: u32,
}

impl Run {
    fn kill(&self) {
        // SAFETY: 이 시험이 띄운 프로세스 그룹이다.
        assert_eq!(unsafe { libc::kill(-(self.pid as i32), libc::SIGKILL) }, 0);
    }
}

fn set_state(ctx: &RunnerContext, id: &str, state: TaskState) {
    let (seq, id) = (ctx.agent_seq.clone(), id.to_string());
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .set_state(1, &id, state, 2)
            .unwrap();
    });
}

fn running(ctx: &RunnerContext, id: &str) -> bool {
    let (seq, id) = (ctx.agent_seq.clone(), id.to_string());
    let task = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(1, &id));
    task.unwrap().unwrap().state == TaskState::Running
}

/// gpu 의 holder 들과, 자원 a·b 의 lease holder.
fn held(ctx: &RunnerContext) -> (Vec<String>, [Option<String>; 2]) {
    ctx.with_store(|mem| {
        let gpu = SemaphoreStore::new(&mut *mem, HOST_OWNER).get(1, "gpu");
        let holders = gpu.unwrap().unwrap().holders;
        let leases = LeaseStore::new(&mut *mem, HOST_OWNER);
        let lease = |name| leases.get(1, name).unwrap().map(|l| l.holder);
        (
            holders.into_iter().map(|h| h.id).collect(),
            [lease("a"), lease("b")],
        )
    })
}

fn holds(mut what: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| what())
}

/// 새 러너를 세워 회차와 점유를 이어받게 한다.
fn taken_over(ctx: &RunnerContext, run: &Run) -> RunnerLoop<HostExecutor> {
    let (runner, unread) = restored_runner(ctx, 1, Arc::new(AtomicBool::new(false)));
    assert!(!unread.is_left());
    assert!(runner.running.contains_key(&run.task.id));
    assert!(runner.executor.watches(&run.task.id), "not adopted");
    runner
}

fn tick(ctx: &RunnerContext, runner: &mut RunnerLoop<HostExecutor>) {
    let seq = ctx.agent_seq.clone();
    let snapshot = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER, &seq).list(1).unwrap());
    let (states, done) = (ctx.clone(), ctx.clone());
    runner.tick(
        1,
        now_ms(),
        &snapshot,
        move |ws, id, state, now| {
            let seq = states.agent_seq.clone();
            states.with_store(|mem| {
                let mut tasks = TaskStore::new(mem, HOST_OWNER, &seq);
                tasks.set_state(ws, id, state, now).map(drop)
            })
        },
        move |ws, id, completion, now| {
            let seq = done.agent_seq.clone();
            done.with_store(|mem| {
                let mut tasks = TaskStore::new(mem, HOST_OWNER, &seq);
                tasks.complete(ws, id, completion, now).map(drop)
            })
        },
    );
}

fn named_and_pooled() -> Value {
    json!({"semaphore": {"name": "gpu", "holder": "team"}, "lease": {"candidates": ["a", "b"]}})
}

/// 먼저 a 를 다른 쪽이 쥐게 해, 풀에서 둘째 후보를 얻게 한다.
fn lease_a_elsewhere(ctx: &RunnerContext) {
    let acquired = ctx.with_store(|mem| {
        LeaseStore::new(mem, HOST_OWNER).acquire(1, "a", "other", None, LeaseMode::Fail, 1)
    });
    assert!(acquired.unwrap().acquired);
}

fn team() -> Vec<String> {
    vec!["team".to_string()]
}

/// 러너가 꺼진 동안 취소한 회차의 점유는 다음 시작이 돌려준다. 다른 쪽의 lease 는 그대로다.
#[test]
fn holdings_of_a_run_cancelled_without_a_runner_are_returned_at_the_next_start() {
    let ctx = ctx();
    lease_a_elsewhere(&ctx);
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    let other = Some("other".to_string());
    assert_eq!(
        held(&ctx),
        (team(), [other.clone(), Some(run.task.id.clone())])
    );
    let Host { exec, left: _left } = host;
    drop(exec);

    set_state(&ctx, &run.task.id, TaskState::Cancelled);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert_eq!(held(&ctx), (vec![], [other, None]));
}

/// 살아 있는 회차를 이어받은 러너는 끝날 때까지 점유를 쥐고, 끝나면 돌려준다.
#[test]
fn a_restored_run_returns_what_it_acquired_when_it_ends() {
    let ctx = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    let Host { exec, left: _left } = host;
    drop(exec);

    let registry = RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    let mine = Some(run.task.id.clone());
    assert_eq!(held(&ctx), (team(), [mine, None]));
    run.kill();
    assert!(holds(|| !running(&ctx, &run.task.id)));
    assert!(
        holds(|| held(&ctx) == (vec![], [None, None])),
        "left behind: {:?}",
        held(&ctx)
    );
}

/// 러너가 꺼진 동안 끝난 회차의 점유도 결과를 정하는 시작이 돌려준다.
#[test]
fn a_run_that_ended_without_a_runner_returns_what_it_acquired() {
    let ctx = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    run.kill();
    // 이 실행을 띄운 쪽이 끝을 확인하고 결과를 저장할 때까지 기다린다.
    assert!(holds(|| !ctx.task_waker_hub.is_collecting(
        1,
        &run.task.id,
        run.pid
    )));
    let Host { exec, left: _left } = host;
    drop(exec);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (vec![], [None, None]));
}

/// 같은 holder 를 함께 쓰는 다른 회차가 돌고 있으면, 러너 없이 끝난 회차의 정리는 그 점유를 풀지 않는다.
#[test]
fn a_shared_holder_stays_while_another_run_uses_it() {
    let ctx = ctx();
    let shared = json!({"semaphore": {"name": "gpu", "holder": "team"}});
    let (mut host, at) = Host::on_clock(&ctx, 1_000);
    let first = host.start(&ctx, shared.clone());
    at.store(2_000, std::sync::atomic::Ordering::SeqCst);
    let second = host.start(&ctx, shared);
    let Host { exec, left: _left } = host;
    drop(exec);
    // 같은 holder 를 다시 얻어 저장소의 시각이 바뀌었으니 먼저 얻은 회차의 기록도 그 시각이다.
    let since = |id: &str| {
        let id = id.to_string();
        let handle = ctx.with_store(move |mem| read_handle(&*mem, 1, &id).unwrap().unwrap());
        handle["holdings"]["semaphore"]["acquired_at"].as_u64()
    };
    assert_eq!(since(&first.task.id), Some(2_000));
    assert_eq!(since(&second.task.id), Some(2_000));

    // 나중에 얻은 회차가 먼저 끝나도, 남은 회차가 끝날 때 돌려준다.
    set_state(&ctx, &second.task.id, TaskState::Cancelled);
    assert_eq!(purge_and_reload_on_restart(&ctx, 1).len(), 1);
    assert_eq!(held(&ctx).0, team(), "another run still uses it");
    set_state(&ctx, &first.task.id, TaskState::Cancelled);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert!(held(&ctx).0.is_empty());
}

/// 회차가 얻은 뒤에 러너 밖에서 같은 holder 로 다시 얻은 점유와, 다른 holder 가 얻은 자원은 풀지 않는다.
#[test]
fn what_someone_acquired_later_is_not_released() {
    let ctx = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    let Host { exec, left: _left } = host;
    drop(exec);
    let later = u64::MAX / 2;
    ctx.with_store(|mem| {
        let mut permits = SemaphoreStore::new(&mut *mem, HOST_OWNER);
        assert!(
            permits
                .acquire(1, "gpu", "team", None, later)
                .unwrap()
                .acquired
        );
        let mut leases = LeaseStore::new(&mut *mem, HOST_OWNER);
        leases.release(1, "a", &run.task.id).unwrap();
        let taken = leases.acquire(1, "a", "other", None, LeaseMode::Fail, later);
        assert!(taken.unwrap().acquired);
    });
    set_state(&ctx, &run.task.id, TaskState::Cancelled);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert_eq!(held(&ctx), (team(), [Some("other".to_string()), None]));
}

/// 러너 밖에서 같은 holder 로 다시 얻은 점유는 이어받은 회차가 끝나도 풀지 않는다. 자기 id 로 얻은 것은 푼다.
#[test]
fn a_restored_run_leaves_what_someone_acquired_again_while_no_runner_was_on() {
    let ctx = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    let Host { exec, left: _left } = host;
    drop(exec);
    let again = ctx.with_store(|mem| {
        SemaphoreStore::new(mem, HOST_OWNER).acquire(1, "gpu", "team", None, u64::MAX / 2)
    });
    assert!(again.unwrap().acquired);

    let mut runner = taken_over(&ctx, &run);
    run.kill();
    assert!(holds(|| {
        tick(&ctx, &mut runner);
        held(&ctx).1 == [None, None]
    }));
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx).0, team());
}

/// 프로세스 없이 외부 보고를 기다리는 회차도 얻은 점유를 이어받아, 끝나면 돌려준다.
#[test]
fn a_restored_external_wait_returns_what_it_acquired_when_it_ends() {
    a_restored_wait_returns_what_it_acquired(DispatchHandle::AwaitExternal {
        wait_key: "report".into(),
        deadline_ms: u64::MAX / 2,
    });
}

/// 사용자의 답을 기다리는 회차도 같다.
#[test]
fn a_restored_input_wait_returns_what_it_acquired_when_it_ends() {
    a_restored_wait_returns_what_it_acquired(DispatchHandle::AwaitAnswer {
        wait_id: "w1".into(),
        deadline_ms: None,
    });
}

fn a_restored_wait_returns_what_it_acquired(wait: DispatchHandle) {
    let ctx = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, named_and_pooled());
    let Host { exec, left: _left } = host;
    drop(exec);
    // 얻은 점유의 기록은 그대로 두고 handle 만 대기로 바꾼다.
    let id = run.task.id.clone();
    ctx.with_store(move |mem| {
        let mut stored = read_handle(&*mem, 1, &id).unwrap().unwrap();
        let wait = serde_json::to_value(&wait).unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.extend(wait.as_object().unwrap().clone());
        let (scope, stored) = (Scope::Workspace(1), MemoryValue::Json(stored));
        mem.put(
            HOST_OWNER,
            &scope,
            &handle_key(&id),
            &stored,
            &PutOpts::default(),
        )
        .unwrap();
    });

    let mut runner = taken_over(&ctx, &run);
    set_state(&ctx, &run.task.id, TaskState::Succeeded);
    assert!(
        holds(|| {
            tick(&ctx, &mut runner);
            held(&ctx) == (vec![], [None, None])
        }),
        "left behind: {:?}",
        held(&ctx)
    );
}

/// 정리 대상으로 판정한 handle 을 반환에도 쓴다. 다시 읽다가 실패해도 handle 에 적힌 점유까지 돌려준다.
#[test]
fn a_purged_run_returns_what_its_judged_handle_records_even_if_a_later_read_fails() {
    let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
    let ctx = faulty(&faults);
    let mut host = Host::new(&ctx);
    let own_and_pooled = json!({"semaphore": {"name": "gpu"}, "lease": {"candidates": ["a", "b"]}});
    let run = host.start(&ctx, own_and_pooled);
    run.kill();
    let Host { exec, left: _left } = host;
    drop(exec);
    // 이어 갈 수 없는 회차로 만든다. 얻은 점유의 기록은 남긴다.
    let id = run.task.id.clone();
    ctx.with_store(move |mem| {
        let lost = DispatchHandle::AwaitDispatchAnswer {
            workspace_id: 1,
            task_id: id.clone(),
            ipc_method: "acme.start".into(),
        };
        let mut stored = read_handle(&*mem, 1, &id).unwrap().unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.extend(
            serde_json::to_value(&lost)
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        let (scope, stored) = (Scope::Workspace(1), MemoryValue::Json(stored));
        mem.put(
            HOST_OWNER,
            &scope,
            &handle_key(&id),
            &stored,
            &PutOpts::default(),
        )
        .unwrap();
    });
    assert_eq!(
        held(&ctx),
        (vec![run.task.id.clone()], [Some(run.task.id.clone()), None])
    );

    Faults::arm(&faults.key_reads_passed, 1);
    Faults::arm(&faults.key_reads, 1);
    let mut unread = super::Unread::default();
    super::restart_holders::purge_stale_holders(&ctx, 1, &mut unread, &|_| false);
    Faults::arm(&faults.key_reads_passed, 0);
    Faults::arm(&faults.key_reads, 0);
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (vec![], [None, None]));
}
