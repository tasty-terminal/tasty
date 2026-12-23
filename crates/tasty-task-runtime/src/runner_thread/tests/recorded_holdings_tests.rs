//! 실제 dispatch 로 받은 풀 요소는 풀 관리자가 task id 로 기억하고 파일에 쓴다. 호스트가 다시 시작하면 새
//! 관리자가 그 파일에서 배정을 되살리므로 회차를 이어받은 러너가 따로 다시 쥘 것이 없다. 회차는 러너 없이
//! 끝나거나 새 러너가 이어받는다.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, RunnerLoop, TaskExecutor as _};
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};

use super::lifetime::restored_runner;
use super::{RunnerRegistry, now_ms, purge_and_reload_on_restart};
use crate::pool::fixture::{define_slots, holders, outsider_takes, wants};
use crate::process_gone_tests_support::Leftovers;
use crate::runner_host::{HANDLE_KEY_PREFIX, HostExecutor, RunnerContext, handle_key, read_handle};

fn ctx() -> (tempfile::TempDir, RunnerContext) {
    ctx_on(MemoryStore::open_in_memory().unwrap())
}

/// 고장을 넣을 수 있는 저장소 위의 문맥.
fn faulty(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    ctx_on(FaultyStore::new(faults.clone()))
}

fn ctx_on(store: impl tasty_memory::MemoryStorage + 'static) -> (tempfile::TempDir, RunnerContext) {
    let dir = tempfile::tempdir().unwrap();
    let ctx = RunnerContext {
        scope_stopping: Default::default(),
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store))),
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
    define_pools(&ctx, dir.path());
    (dir, ctx)
}

/// 요소 하나짜리 `gpu` 와 요소 둘짜리 `db`.
fn define_pools(ctx: &RunnerContext, dir: &Path) {
    define_slots(&ctx.pools, dir, "gpu", 1);
    define_slots(&ctx.pools, dir, "db", 2);
}

/// 호스트가 다시 시작한 뒤의 문맥. 저장소는 그대로이고, 새 풀 관리자가 같은 폴더의 배정 표를 읽는다.
fn restarted(ctx: &RunnerContext, dir: &Path) -> RunnerContext {
    let ctx = RunnerContext {
        pools: Default::default(),
        ..ctx.clone()
    };
    define_pools(&ctx, dir);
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

    /// 오래 도는 Run 하나를 실제 경로로 시작한다. `pools` 의 풀마다 요소 하나를 그 풀 이름의 입력으로
    /// 받는다.
    fn start(&mut self, ctx: &RunnerContext, pools: &[&str]) -> Run {
        let seq = ctx.agent_seq.clone();
        let task = ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            let command = TaskCommand::Run {
                command: vec!["sleep".into(), "60".into()],
                cwd: None,
            };
            let opts = TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: "holds".into(),
                command,
                depends_on: vec![],
                on_failure: tasty_agent::OnFailure::Abort,
                metadata: Value::Null,
                now_ms: 1,
            };
            let mut contract = None;
            for pool in pools {
                wants(&mut contract, pool, pool);
            }
            store
                .create_typed(opts, contract.expect("a contract"))
                .unwrap()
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

/// `gpu` 와 `db` 의 요소를 쥔 주인들.
fn held(ctx: &RunnerContext) -> (Vec<String>, Vec<String>) {
    (holders(&ctx.pools, "gpu"), holders(&ctx.pools, "db"))
}

/// 그 task 에 이어진 (풀, 요소 id).
fn elements_of(ctx: &RunnerContext, id: &str) -> Vec<(String, String)> {
    let held = ctx.pools.held_by_tasks(Some((1, id)));
    let mut held: Vec<(String, String)> =
        held.into_iter().map(|h| (h.pool, h.element.id)).collect();
    held.sort();
    held
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(pool, id)| (pool.to_string(), id.to_string()))
        .collect()
}

fn holds(mut what: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| what())
}

/// 새 러너를 세워 회차를 이어받게 한다.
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

const GPU_AND_DB: &[&str] = &["gpu", "db"];

fn other() -> Vec<String> {
    vec!["other".to_string()]
}

/// handle 의 종류를 `kind` 로 바꾼다.
fn turn_handle_into(ctx: &RunnerContext, id: &str, kind: &DispatchHandle) {
    let (id, kind) = (id.to_string(), serde_json::to_value(kind).unwrap());
    ctx.with_store(move |mem| {
        let mut stored = read_handle(&*mem, 1, &id).unwrap().unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.extend(kind.as_object().unwrap().clone());
        let (scope, stored) = (Scope::Global, MemoryValue::Json(stored));
        mem.put(
            HOST_OWNER,
            &scope,
            &handle_key(&id),
            &crate::runner_host::store_keys::with_workspace(&stored, 1),
            &PutOpts::default(),
        )
        .unwrap();
    });
}

/// 시작한 회차에는 실제로 받은 요소가 이어진다. 그 기록은 풀 관리자에 있고 handle 에는 적지 않는다.
#[test]
fn a_started_run_is_connected_to_the_elements_it_took() {
    let (_dir, ctx) = ctx();
    // db 의 첫 요소는 터미널이 쥐고 있어 둘째를 받는다.
    assert_eq!(outsider_takes(&ctx.pools, "db", 7).unwrap().id, "e1");
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    assert_eq!(
        elements_of(&ctx, &run.task.id),
        pairs(&[("db", "e2"), ("gpu", "e1")])
    );
    let id = run.task.id.clone();
    let handle = ctx.with_store(move |mem| read_handle(&*mem, 1, &id).unwrap().unwrap());
    assert!(handle.get("holdings").is_none(), "{handle}");
}

/// 러너가 꺼진 동안 취소한 회차의 요소는 다음 시작이 돌려준다. 다른 주인의 배정은 그대로다.
#[test]
fn elements_of_a_run_cancelled_without_a_runner_are_returned_at_the_next_start() {
    let (_dir, ctx) = ctx();
    assert!(outsider_takes(&ctx.pools, "db", 7).is_some());
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    let mine = run.task.id.clone();
    assert_eq!(
        held(&ctx),
        (vec![mine.clone()], vec!["other".to_string(), mine])
    );
    let Host { exec, left: _left } = host;
    drop(exec);

    set_state(&ctx, &run.task.id, TaskState::Cancelled);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert_eq!(held(&ctx), (vec![], other()));
}

/// 호스트가 다시 시작해도 살아 있는 회차의 요소는 그 task 에 이어져 있고, 회차가 끝나면 돌려준다.
#[test]
fn a_restored_run_keeps_what_it_acquired_and_returns_it_when_it_ends() {
    let (dir, ctx) = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    let Host { exec, left: _left } = host;
    drop(exec);

    let ctx = restarted(&ctx, dir.path());
    let mine = vec![run.task.id.clone()];
    assert_eq!(
        held(&ctx),
        (mine.clone(), mine.clone()),
        "새 호스트가 task 의 배정을 되살리지 않았다"
    );
    assert!(
        outsider_takes(&ctx.pools, "gpu", 7).is_none(),
        "이어진 요소를 다른 요청에 넘겼다"
    );
    let registry = RunnerRegistry::new();
    assert!(registry.start(ctx.clone(), 1));
    assert!(running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (mine.clone(), mine));
    run.kill();
    assert!(holds(|| !running(&ctx, &run.task.id)));
    assert!(
        holds(|| held(&ctx) == (vec![], vec![])),
        "left behind: {:?}",
        held(&ctx)
    );
}

/// 러너가 꺼진 동안 끝난 회차의 요소도 결과를 정하는 시작이 돌려준다.
#[test]
fn a_run_that_ended_without_a_runner_returns_what_it_acquired() {
    let (_dir, ctx) = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    let collecting = || ctx.task_waker_hub.is_collecting(1, &run.task.id, run.pid);
    assert!(collecting(), "a started run is not marked as collecting");
    run.kill();
    // 이 실행을 띄운 쪽이 끝을 확인하고 결과를 저장할 때까지 기다린다.
    assert!(holds(|| !collecting()));
    let Host { exec, left: _left } = host;
    drop(exec);
    purge_and_reload_on_restart(&ctx, 1);
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (vec![], vec![]));
}

/// 호스트가 다시 시작한 뒤 취소한 회차의 정리는 그 task 의 요소만 돌려준다. 터미널이 쥔 요소는 그대로다.
#[test]
fn settling_a_cancelled_run_after_the_restart_returns_only_its_own_elements() {
    let (dir, ctx) = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    let Host { exec, left: _left } = host;
    drop(exec);

    let ctx = restarted(&ctx, dir.path());
    assert_eq!(
        elements_of(&ctx, &run.task.id),
        pairs(&[("db", "e1"), ("gpu", "e1")])
    );
    assert_eq!(outsider_takes(&ctx.pools, "db", 8).unwrap().id, "e2");
    set_state(&ctx, &run.task.id, TaskState::Cancelled);
    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    assert_eq!(held(&ctx), (vec![], other()));
}

/// 이어받은 회차가 끝나면 러너의 tick 이 그 요소를 돌려준다.
#[test]
fn a_taken_over_run_returns_its_elements_on_the_tick_that_sees_it_end() {
    let (dir, ctx) = ctx();
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    let Host { exec, left: _left } = host;
    drop(exec);

    let ctx = restarted(&ctx, dir.path());
    let mut runner = taken_over(&ctx, &run);
    assert_eq!(
        elements_of(&ctx, &run.task.id),
        pairs(&[("db", "e1"), ("gpu", "e1")])
    );
    run.kill();
    assert!(holds(|| {
        tick(&ctx, &mut runner);
        elements_of(&ctx, &run.task.id).is_empty()
    }));
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (vec![], vec![]));
}

/// 정리 대상으로 판정한 회차의 요소는 그 뒤 handle 을 다시 읽지 못해도 돌려준다.
#[test]
fn a_purged_run_returns_its_elements_even_if_a_later_handle_read_fails() {
    let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
    let (_dir, ctx) = faulty(&faults);
    let mut host = Host::new(&ctx);
    let run = host.start(&ctx, GPU_AND_DB);
    run.kill();
    let Host { exec, left: _left } = host;
    drop(exec);
    // 이어 갈 수 없는 회차로 만든다.
    let lost = DispatchHandle::AwaitDispatchAnswer {
        workspace_id: 1,
        task_id: run.task.id.clone(),
        ipc_method: "acme.start".into(),
    };
    turn_handle_into(&ctx, &run.task.id, &lost);
    let mine = vec![run.task.id.clone()];
    assert_eq!(held(&ctx), (mine.clone(), mine));

    Faults::arm(&faults.key_reads_passed, 1);
    Faults::arm(&faults.key_reads, 1);
    let mut unread = super::Unread::default();
    super::restart_holders::purge_stale_holders(&ctx, 1, &mut unread, &|_| false);
    Faults::arm(&faults.key_reads_passed, 0);
    Faults::arm(&faults.key_reads, 0);
    assert!(!running(&ctx, &run.task.id));
    assert_eq!(held(&ctx), (vec![], vec![]));
}
