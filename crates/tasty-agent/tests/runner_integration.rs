// 테스트 본문은 `let _ =` 사유 주석 정책의 범위 밖이다. 정책이 테스트 본문을 제외하므로, 여기서 나는
// `let_underscore_must_use` 경고는 정책상 조치 대상이 될 수 없다. 끄지 않으면
// 프로덕션의 진짜 신호가 그 안에 묻힌다 — `docs/dev-guide/error-handling.md`.
#![allow(clippy::let_underscore_must_use)]

//! 실제 저장소 위에서 도는 러너. 실제 executor 와 풀 관리자는 이 crate 밖에 있으므로, 여기의 executor 가
//! 같은 규약(자리를 받지 못하면 Deferred, 끝나면 release_permit 으로 반납, BarrierPoll handle)을 쓴다.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, PollOutcome, RunnerLoop, TaskExecutor};
use tasty_agent::task::task_run::{RunDefinition, RunOrigin, new_run};
use tasty_agent::{
    BarrierState, BarrierStore, Task, TaskCommand, TaskId, TaskResult, TaskState, TaskStore,
};
use tasty_memory::MemoryStore;

type Shared = Rc<RefCell<MemoryStore>>;

fn shared() -> Shared {
    Rc::new(RefCell::new(MemoryStore::open_in_memory().expect("mem")))
}

/// 정의 `content` 의 실행을 저장하고 id 를 돌려준다.
fn create(mem: &Shared, key: &str, content: Value) -> TaskId {
    let origin = RunOrigin {
        key: key.into(),
        task_id: key.into(),
        version: "0".repeat(32),
        input: Value::Null,
        elements: BTreeMap::new(),
        keep: Vec::new(),
        refused: None,
        retried: false,
        reopened: 0,
    };
    let run = new_run(1, origin, RunDefinition::read(&content), 1000, 700_000);
    let mut mem = mem.borrow_mut();
    let mut store = TaskStore::new(&mut *mem, "_host");
    store.create_run(&run).expect("create").0
}

fn state_of(mem: &Shared, id: &TaskId) -> TaskState {
    let mut mem = mem.borrow_mut();
    let store = TaskStore::new(&mut *mem, "_host");
    store.get(1, id).unwrap().expect("run").state
}

fn tick<E: TaskExecutor>(runner: &mut RunnerLoop<E>, mem: &Shared, now_ms: u64) {
    let mut snapshot = TaskStore::new(&mut *mem.borrow_mut(), "_host")
        .list_in(1)
        .expect("list");
    snapshot.sort_by(|a, b| a.name.cmp(&b.name));
    runner.tick(
        1,
        now_ms,
        &snapshot,
        |ws, id, state, now| {
            TaskStore::new(&mut *mem.borrow_mut(), "_host")
                .set_state(ws, id, state, now)
                .map(|_| ())
        },
        |ws, id, completion, now| {
            TaskStore::new(&mut *mem.borrow_mut(), "_host")
                .complete(ws, id, completion, now)
                .map(|_| ())
        },
    );
}

fn done() -> PollOutcome {
    PollOutcome::Done(TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    })
}

/// 시험용 키 `metadata.test_gates` 에 적힌 풀마다 자리 하나를 받아야 실행하는 executor. 풀의 남은
/// 자리는 직접 센다.
struct PoolAwareExec {
    /// 풀 이름과 남은 자리 수.
    free: HashMap<String, u32>,
    /// task 가 자리를 받은 풀.
    held: HashMap<TaskId, Vec<String>>,
    polls: HashMap<String, std::collections::VecDeque<PollOutcome>>,
    handle_to_task: HashMap<u32, String>,
    next_pid: u32,
}

impl PoolAwareExec {
    fn new(pools: &[(&str, u32)]) -> Self {
        Self {
            free: pools
                .iter()
                .map(|(name, count)| (name.to_string(), *count))
                .collect(),
            held: HashMap::new(),
            polls: HashMap::new(),
            handle_to_task: HashMap::new(),
            next_pid: 1,
        }
    }
    fn script(&mut self, task_id: &str, outcomes: Vec<PollOutcome>) {
        self.polls
            .insert(task_id.to_string(), outcomes.into_iter().collect());
    }
    /// 자리를 받은 task 의 id.
    fn holders(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.held.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }
}

impl TaskExecutor for PoolAwareExec {
    fn dispatch(&mut self, task: &Task) -> DispatchOutcome {
        let wanted: Vec<String> = task
            .metadata
            .get("test_gates")
            .and_then(|gates| gates.as_array())
            .into_iter()
            .flatten()
            .filter_map(|gate| gate.as_str().map(str::to_string))
            .collect();
        // 요구한 풀에서 모두 받을 수 있을 때만 받는다.
        for request in &wanted {
            match self.free.get(request) {
                None => {
                    return DispatchOutcome::PermanentFail(format!(
                        "pool: '{request}' is not defined"
                    ));
                }
                Some(0) => return DispatchOutcome::Deferred,
                Some(_) => {}
            }
        }
        for request in &wanted {
            if let Some(free) = self.free.get_mut(request) {
                *free -= 1;
            }
        }
        if !wanted.is_empty() {
            self.held.insert(task.id.clone(), wanted);
        }
        let pid = self.next_pid;
        self.next_pid += 1;
        self.handle_to_task.insert(pid, task.id.clone());
        DispatchOutcome::Started(DispatchHandle::ShellProcess { pid })
    }

    fn poll(&mut self, handle: &DispatchHandle) -> PollOutcome {
        let pid = match handle {
            DispatchHandle::ShellProcess { pid } => *pid,
            _ => return PollOutcome::Active,
        };
        let task_id = match self.handle_to_task.get(&pid) {
            Some(t) => t.clone(),
            None => return PollOutcome::Active,
        };
        self.polls
            .get_mut(&task_id)
            .and_then(|q| q.pop_front())
            .unwrap_or(PollOutcome::Active)
    }

    fn release_permit(&mut self, task_id: &TaskId) {
        // 이미 돌려준 task 는 다시 돌려주지 않는다.
        for pool in self.held.remove(task_id).unwrap_or_default() {
            if let Some(free) = self.free.get_mut(&pool) {
                *free += 1;
            }
        }
    }
}

/// 자리가 하나뿐인 풀을 두 실행이 차례로 쓴다.
#[test]
fn pool_gated_dispatch_serializes_two_tasks() {
    let mem = shared();
    let gated = |key: &str| {
        let content = json!({"command": {"kind": "run", "command": ["true"]},
            "metadata": {"test_gates": ["g"]}});
        create(&mem, key, content)
    };
    let (id1, id2) = (gated("t1"), gated("t2"));
    let mut exec = PoolAwareExec::new(&[("g", 1)]);
    exec.script(&id1, vec![done()]);
    exec.script(&id2, vec![done()]);
    let mut runner = RunnerLoop::new(exec);

    tick(&mut runner, &mem, 2000);
    assert_eq!(state_of(&mem, &id1), TaskState::Running, "t1 took it");
    assert_eq!(state_of(&mem, &id2), TaskState::Ready, "t2 deferred");
    assert_eq!(runner.executor.holders(), [id1.as_str()]);

    tick(&mut runner, &mem, 2500);
    assert_eq!(state_of(&mem, &id1), TaskState::Succeeded);
    assert_eq!(state_of(&mem, &id2), TaskState::Running, "t2 after release");
    assert_eq!(runner.executor.holders(), [id2.as_str()]);

    tick(&mut runner, &mem, 3000);
    assert_eq!(state_of(&mem, &id2), TaskState::Succeeded);
    assert!(runner.executor.holders().is_empty());
    assert_eq!(runner.executor.free["g"], 1);
}

struct BarrierAwareExec {
    mem: Rc<RefCell<MemoryStore>>,
}

impl TaskExecutor for BarrierAwareExec {
    fn dispatch(&mut self, task: &Task) -> DispatchOutcome {
        match &task.command {
            TaskCommand::WaitBarrier { .. } => {
                DispatchOutcome::Started(DispatchHandle::BarrierPoll {
                    name: task.barrier_name().expect("barrier name").to_string(),
                })
            }
            _ => DispatchOutcome::PermanentFail("unsupported in test".into()),
        }
    }
    fn poll(&mut self, handle: &DispatchHandle) -> PollOutcome {
        match handle {
            DispatchHandle::BarrierPoll { name } => {
                let mut m = self.mem.borrow_mut();
                let mut store = BarrierStore::new(&mut *m, "_host");
                match store.state(name, 9_999_000) {
                    Ok(b) => match b.state {
                        BarrierState::Open => PollOutcome::Active,
                        BarrierState::Closed => PollOutcome::Done(TaskResult {
                            exit_code: Some(0),
                            output: None,
                            error: None,
                        }),
                        BarrierState::TimedOut => {
                            PollOutcome::Failed(format!("barrier '{name}' timed out"))
                        }
                    },
                    Err(e) => PollOutcome::Failed(format!("barrier: {e}")),
                }
            }
            _ => PollOutcome::Active,
        }
    }
}

#[test]
fn wait_barrier_task_succeeds_after_signals() {
    let mem = shared();
    BarrierStore::new(&mut *mem.borrow_mut(), "_host")
        .create("b", 2, None, 1000)
        .unwrap();
    let id = create(
        &mem,
        "wb",
        json!({"command": {"kind": "wait_barrier", "name": "b"}}),
    );
    let mut runner = RunnerLoop::new(BarrierAwareExec { mem: mem.clone() });
    for now in [2000, 2500] {
        tick(&mut runner, &mem, now);
        assert_eq!(state_of(&mem, &id), TaskState::Running);
    }
    for now in [2600, 2601] {
        BarrierStore::new(&mut *mem.borrow_mut(), "_host")
            .signal("b", now)
            .unwrap();
    }
    tick(&mut runner, &mem, 3000);
    assert_eq!(state_of(&mem, &id), TaskState::Succeeded);
}

// runner_host / runner_thread 는 이 crate 밖에 있으므로 여기서는 저장 형식의 왕복만 본다.

#[test]
fn dispatch_handle_persistence_round_trip_all_variants() {
    use tasty_agent::DispatchHandle;
    let variants = vec![
        DispatchHandle::PolledDispatch {
            workspace_id: 1,
            poll_method: "fake.poll".into(),
            poll_params: serde_json::json!({ "surface_id": 42, "child_index": 3 }),
            state_field: "state".into(),
            terminal_states: vec!["idle".into(), "needs_input".into()],
            failure_states: vec!["exited".into()],
            interval_ms: 500,
            deadline_ms: None,
        },
        DispatchHandle::ShellProcess { pid: 99999 },
        DispatchHandle::ReduceImmediate(TaskResult {
            exit_code: Some(0),
            output: Some(serde_json::json!({"x": 1})),
            error: None,
        }),
        DispatchHandle::CustomImmediate(TaskResult {
            exit_code: Some(0),
            output: None,
            error: None,
        }),
        DispatchHandle::ImmediateFail("dispatch error".into()),
        DispatchHandle::BarrierPoll { name: "b".into() },
    ];
    for h in variants {
        let json = serde_json::to_string(&h).expect("serialize");
        let back: DispatchHandle = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(
            format!("{h:?}"),
            format!("{back:?}"),
            "round-trip mismatch for {h:?}"
        );
    }
}
