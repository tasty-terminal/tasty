//! 끝난 실행이 많이 쌓인 저장소에서 러너 tick, 개수 세기, 실행 목록(`agent.task_list`)이 읽는 실행 기록.
//! tick 과 개수 세기가 읽는 기록 수는 쌓인 실행의 수와 무관해야 한다. 실행 목록은 전부를 답하므로 전부 읽는다.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde_json::json;
use tasty_agent::{Task, TaskId, TaskState, TaskStore};
use tasty_memory::HOST_OWNER;
use tasty_memory::testing::faults::{Faults, FaultyStore};

use super::{Unread, count_ready_running_in, restart_holders, run_workspaces, tick_snapshot};
use crate::TaskService;
use crate::runner_host::RunnerContext;
use crate::test_runs::{run_in, sh, started, stored};

/// 실행 기록의 키. 요약과 요청 키 색인은 이 접두어로 시작하지 않는다.
const RECORDS: &str = "tasty.task_run.tr-";
/// 실제 기록의 평균 크기(1,162개에 18MB)에 맞춘 여분.
const PADDING: usize = 15 * 1024;
/// workspace 1 의 끝나지 않은 실행.
const OPEN: [&str; 5] = [
    "tr-open-0",
    "tr-open-1",
    "tr-open-2",
    "tr-open-3",
    "tr-open-4",
];

struct Fixture {
    ctx: RunnerContext,
    faults: Arc<Faults>,
    gets: Arc<AtomicUsize>,
}

fn run(workspace_id: u32, id: &str) -> Task {
    let mut content = sh("true");
    content["metadata"] = json!({ "padding": "x".repeat(PADDING) });
    run_in(workspace_id, id, content, serde_json::Value::Null)
}

fn ended_id(n: usize) -> TaskId {
    format!("tr-ended-{n:05}")
}

impl Fixture {
    /// workspace 1 에 ready 3개·running 2개와 끝난 실행 `ended` 개, workspace 2 에 ready 1개와 끝난 실행 1개.
    fn new(ended: usize) -> Self {
        let faults = Arc::new(Faults::default().reading(RECORDS).listing(RECORDS));
        let ctx = RunnerContext {
            scope_stopping: Default::default(),
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(
                FaultyStore::new(faults.clone()),
            ))),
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
        };
        let fixture = Self {
            ctx,
            faults,
            gets: Arc::default(),
        };
        fixture.ctx.with_store(|mem| {
            for (n, id) in OPEN.iter().enumerate() {
                if n % 2 == 0 {
                    stored(mem, run(1, id));
                } else {
                    started(mem, run(1, id));
                }
            }
            stored(mem, run(2, "tr-other-open"));
            stored(mem, finished(2, "tr-other-ended"));
        });
        fixture.add_ended(0..ended);
        let gets = fixture.gets.clone();
        *fixture.faults.on_read.lock().unwrap() = Some(Box::new(move || {
            gets.fetch_add(1, Ordering::SeqCst);
        }));
        fixture
    }

    fn add_ended(&self, ids: std::ops::Range<usize>) {
        self.ctx.with_store(|mem| {
            for n in ids {
                stored(mem, finished(1, &ended_id(n)));
            }
        });
    }

    /// `call` 이 하나씩 읽은 실행 기록 수.
    fn gets_of<R>(&self, call: impl FnOnce(&RunnerContext) -> R) -> (usize, R) {
        self.gets.store(0, Ordering::SeqCst);
        let out = call(&self.ctx);
        (self.gets.load(Ordering::SeqCst), out)
    }

    /// 실행 기록 전체를 목록으로 읽으면 실패하게 한다.
    fn refuse_full_reads(&self) {
        Faults::arm(&self.faults.prefix_lists, u32::MAX);
    }

    /// `call` 이 읽은 실행 기록 수를 재고 시간과 함께 낸다. 목록 읽기 한 번은 저장된 기록 전부를 읽는다.
    fn measure(&self, name: &str, call: impl Fn(&RunnerContext)) -> usize {
        let at = Instant::now();
        let (gets, ()) = self.gets_of(&call);
        let took = at.elapsed();
        self.refuse_full_reads();
        call(&self.ctx);
        let lists = u32::MAX - self.faults.prefix_lists.swap(0, Ordering::SeqCst);
        let stored = self
            .ctx
            .with_store(|mem| TaskStore::read_runs(&*mem).unwrap().len());
        let records = gets + lists as usize * stored;
        tracing::info!("{name}: {records} of {stored} run records read in {took:?}");
        records
    }
}

fn finished(workspace_id: u32, id: &str) -> Task {
    let mut task = run(workspace_id, id);
    task.state = TaskState::Succeeded;
    task.finished_at = Some(2000);
    task
}

fn snapshot(ctx: &RunnerContext, held: &[TaskId]) -> Vec<TaskId> {
    let held: HashSet<TaskId> = held.iter().cloned().collect();
    let failures = AtomicU32::new(0);
    let tasks = tick_snapshot(ctx, 1, held, &failures);
    tasks.into_iter().map(|t| t.id).collect()
}

fn purge(ctx: &RunnerContext) {
    restart_holders::purge_stale_holders(ctx, 1, &mut Unread::default(), &|_| false);
}

/// 러너의 호출과 실행 목록이 읽은 기록 수와 걸린 시간을 낸다(`--nocapture`). 시간은 머신에 따라 달라 단언하지 않는다.
#[test]
fn the_records_each_call_reads_are_measured() {
    let printed = tracing_subscriber::fmt().with_test_writer().finish();
    let _printing = tracing::subscriber::set_default(printed);
    let f = Fixture::new(1000);
    let cards = TaskService::new(
        f.ctx.memory.clone(),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    )
    .cards();
    let all = f.measure("list_in (every record)", |ctx| {
        // 이유: 목록을 막고 다시 부를 때의 실패는 읽은 횟수를 세는 데 쓰므로 결과를 보지 않는다.
        ctx.with_store(|mem| drop(TaskStore::new(mem, HOST_OWNER).list_in(1)));
    });
    let listed = f.measure("read_all (agent.task_list)", |ctx| {
        // 이유: `list_in` 과 같다. 목록을 막고 다시 부를 때의 실패는 읽은 횟수를 세는 데만 쓴다.
        ctx.with_store(|mem| drop(cards.read_all(mem, 3000)));
    });
    let tick = f.measure("tick_snapshot", |ctx| drop(snapshot(ctx, &[])));
    let count = f.measure("count_ready_running_in", |ctx| {
        ctx.with_store(|mem| drop(count_ready_running_in(mem, 1)));
    });
    let workspaces = f.measure("run_workspaces", |ctx| {
        ctx.with_store(|mem| drop(run_workspaces(&*mem)));
    });
    let restart = f.measure("purge_stale_holders", purge);
    assert_eq!(all, 1000 + OPEN.len() + 2);
    // 목록 읽기 한 번이 전부다. 함께 맡긴 실행이 없어 카드를 만들 때 실행 기록을 더 읽지 않는다.
    assert_eq!(listed, 1000 + OPEN.len() + 2);
    assert_eq!(
        [tick, count, workspaces, restart],
        [OPEN.len(), 0, 0, OPEN.len()]
    );
}

/// 끝난 실행이 늘어도 tick 은 끝나지 않은 실행과 러너가 든 실행의 기록만 읽는다.
#[test]
fn a_tick_reads_only_the_open_and_held_runs() {
    let f = Fixture::new(1000);
    f.refuse_full_reads();
    let open = OPEN.map(String::from).to_vec();
    let held = [ended_id(7)];
    let with_held: Vec<TaskId> = held.iter().cloned().chain(open.clone()).collect();
    for ended in [1000, 2000] {
        f.add_ended((ended - 1000).max(1000)..ended);
        assert_eq!(
            f.gets_of(|ctx| snapshot(ctx, &[])),
            (OPEN.len(), open.clone()),
            "{ended} ended runs"
        );
        assert_eq!(
            f.gets_of(|ctx| snapshot(ctx, &held)),
            (OPEN.len() + 1, with_held.clone()),
            "{ended} ended runs"
        );
    }
}

/// 개수와 workspace 는 요약으로 답하고 실행 기록을 읽지 않는다.
#[test]
fn counts_and_workspaces_read_no_run_record() {
    let f = Fixture::new(10);
    f.refuse_full_reads();
    let counts = |ws| f.gets_of(|ctx| ctx.with_store(|mem| count_ready_running_in(mem, ws)));
    assert_eq!(counts(1), (0, Ok((3, 2))));
    assert_eq!(counts(2), (0, Ok((1, 0))));
    let (gets, workspaces) = f.gets_of(|ctx| ctx.with_store(|mem| run_workspaces(&*mem)));
    assert_eq!((gets, workspaces.unwrap()), (0, vec![1, 2]));
}
