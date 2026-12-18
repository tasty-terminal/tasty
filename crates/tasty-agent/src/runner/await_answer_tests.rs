//! human_input 의 답 대기 handle — 루프가 task 레코드의 기한으로 판정하고, Running 저장이 실패한
//! 동안에는 대기가 없다.

use std::cell::{Cell, RefCell};
use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::json;
use tasty_memory::MemoryStore;

use super::*;
use crate::task::input_wait::Responder;
use crate::task::{
    AnswerOutcome, AnswerRefusal, AnswerRequest, FailureCode, InputAnswer, TaskGraphSpec, TaskStore,
};

#[derive(Default)]
struct Waiting {
    dispatches: Cell<u32>,
    released: RefCell<Vec<TaskId>>,
}

impl TaskExecutor for Waiting {
    fn dispatch(&mut self, _t: &Task) -> DispatchOutcome {
        self.dispatches.set(self.dispatches.get() + 1);
        DispatchOutcome::Started(DispatchHandle::AwaitAnswer {
            wait_id: "1.1".into(),
            deadline_ms: None,
        })
    }
    fn poll(&mut self, handle: &DispatchHandle) -> PollOutcome {
        panic!("the loop handles the answer wait itself, but polled {handle:?}");
    }
    fn release_permit(&mut self, task_id: &TaskId) {
        self.released.borrow_mut().push(task_id.clone());
    }
}

struct Bench {
    _td: tempfile::TempDir,
    mem: MemoryStore,
    seq: AtomicU64,
    runner: RunnerLoop<Waiting>,
}

fn bench(timeout_ms: Option<u64>) -> Bench {
    let td = tempfile::tempdir().expect("tempdir");
    let mut mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    let seq = AtomicU64::new(0);
    let mut command = json!({"kind": "human_input", "prompt": "Go?"});
    if let Some(t) = timeout_ms {
        command["timeout_ms"] = json!(t);
    }
    let spec: TaskGraphSpec = serde_json::from_value(
        json!({"contract_version": 2, "tasks": [{"id": "ask", "command": command}]}),
    )
    .expect("spec");
    TaskStore::new(&mut mem, "_host", &seq)
        .submit_graph(1, spec, 0)
        .expect("submit");
    Bench {
        _td: td,
        mem,
        seq,
        runner: RunnerLoop::new(Waiting::default()),
    }
}

impl Bench {
    fn task(&mut self) -> Task {
        TaskStore::new(&mut self.mem, "_host", &self.seq)
            .get(1, &"ask".to_string())
            .unwrap()
            .expect("task")
    }

    /// 저장소의 지금 상태로 한 tick 을 돈다. `running_ok` 가 거짓이면 Running 저장이 실패한다.
    fn tick(&mut self, now: u64, running_ok: bool) {
        let tasks = vec![self.task()];
        let store = RefCell::new(TaskStore::new(&mut self.mem, "_host", &self.seq));
        self.runner.tick(
            1,
            now,
            &tasks,
            |ws, id, state, at| {
                if matches!(state, TaskState::Running) && !running_ok {
                    return Err(AgentError::InvalidArgument("store unavailable".into()));
                }
                store.borrow_mut().set_state(ws, id, state, at).map(|_| ())
            },
            |ws, id, completion, at| {
                store
                    .borrow_mut()
                    .complete(ws, id, completion, at)
                    .map(|_| ())
            },
        );
    }

    fn answer(&mut self, now: u64) -> AnswerOutcome {
        let request = AnswerRequest {
            wait_id: "1.1".into(),
            answer: InputAnswer {
                answer: Some(json!("go")),
                ..Default::default()
            },
            by: Responder::User,
            caller_surface: None,
        };
        TaskStore::new(&mut self.mem, "_host", &self.seq)
            .answer_input(1, &"ask".to_string(), request, now)
            .expect("answer_input")
    }
}

#[test]
fn the_loop_fails_the_wait_with_input_timeout_once_the_stored_deadline_passes() {
    let mut b = bench(Some(100));
    b.tick(10, true);
    assert_eq!(b.task().state, TaskState::Running);
    b.tick(109, true);
    assert_eq!(b.task().state, TaskState::Running, "기한 전에 끝냈다");
    assert!(b.runner.running.contains_key("ask"));

    b.tick(110, true);
    let task = b.task();
    assert!(matches!(task.state, TaskState::Failed { .. }));
    let failure = task.typed_result.and_then(|t| t.error).expect("failure");
    assert_eq!(failure.code, Some(FailureCode::InputTimeout));
    assert!(!b.runner.running.contains_key("ask"));
    assert_eq!(
        *b.runner.executor.released.borrow(),
        vec!["ask".to_string()]
    );
    // 같은 기한 규칙: 닫힌 뒤의 답은 닫힌 이유로 거절된다.
    assert!(matches!(
        b.answer(120),
        AnswerOutcome::Refused(AnswerRefusal::WaitClosed { settled: None, .. })
    ));
}

#[test]
fn an_answer_ends_the_task_and_the_next_tick_drops_the_handle() {
    let mut b = bench(None);
    b.tick(10, true);
    b.tick(1_000_000, true);
    assert_eq!(
        b.task().state,
        TaskState::Running,
        "기한 없는 대기가 끝났다"
    );

    assert!(matches!(
        b.answer(1_000_001),
        AnswerOutcome::Accepted { .. }
    ));
    assert_eq!(b.task().state, TaskState::Succeeded);
    b.tick(1_000_002, true);
    assert!(!b.runner.running.contains_key("ask"));
    assert_eq!(
        *b.runner.executor.released.borrow(),
        vec!["ask".to_string()]
    );
    assert_eq!(b.runner.executor.dispatches.get(), 1);
}

#[test]
fn no_wait_exists_while_the_running_write_fails_and_the_retry_opens_it() {
    let mut b = bench(None);
    b.tick(10, false);
    assert_eq!(b.task().state, TaskState::Ready);
    assert!(matches!(
        b.answer(11),
        AnswerOutcome::Refused(AnswerRefusal::NotWaiting)
    ));

    b.tick(20, true);
    let task = b.task();
    assert_eq!(task.state, TaskState::Running);
    assert_eq!(task.attempt.unwrap().input_wait.unwrap().opened_at, 20);
    assert_eq!(
        b.runner.executor.dispatches.get(),
        1,
        "같은 회차를 다시 시작했다"
    );
    assert!(matches!(b.answer(21), AnswerOutcome::Accepted { .. }));
}

#[test]
fn the_answer_wait_handle_survives_a_serde_round_trip() {
    let handle = DispatchHandle::AwaitAnswer {
        wait_id: "2.1".into(),
        deadline_ms: Some(5),
    };
    let value = serde_json::to_value(&handle).expect("serialize");
    assert_eq!(
        value,
        json!({"kind": "await_answer", "data": {"wait_id": "2.1", "deadline_ms": 5}})
    );
    let back: DispatchHandle = serde_json::from_value(value).expect("deserialize");
    assert_eq!(format!("{back:?}"), format!("{handle:?}"));
}
