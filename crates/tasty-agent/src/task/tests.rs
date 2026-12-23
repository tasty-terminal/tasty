use serde_json::{Value, json};
use tasty_memory::{MemoryValue, PutOpts, Scope};

use super::runs::{create, echo, fresh_store, run_of};
use super::*;
use crate::AgentError;

fn failed(error: &str) -> TaskState {
    TaskState::Failed {
        error: error.into(),
    }
}

#[test]
fn a_new_run_is_ready_and_the_first_start_records_its_time() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = create(&mut store, "a", echo(), Value::Null);
    assert_eq!((&a.state, a.started_at), (&TaskState::Ready, None));
    let a = store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    assert_eq!((a.started_at, a.finished_at), (Some(2000), None));
}

#[test]
fn every_terminal_state_sets_the_finish_time() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    for (id, state) in [
        ("a", TaskState::Succeeded),
        ("b", failed("boom")),
        ("c", TaskState::Cancelled),
    ] {
        let run = create(&mut store, id, echo(), Value::Null);
        store
            .set_state(1, &run.id, TaskState::Running, 2000)
            .unwrap();
        let ended = store.set_state(1, &run.id, state, 3000).unwrap();
        assert_eq!(ended.finished_at, Some(3000), "{id}");
    }
}

#[test]
fn a_run_that_has_not_started_can_be_cancelled_once() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = create(&mut store, "a", echo(), Value::Null);
    let cancelled = store.cancel(1, &a.id, 1500).unwrap();
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert_eq!(cancelled.finished_at, Some(1500));
    assert!(matches!(
        store.cancel(1, &a.id, 1600),
        Err(AgentError::AlreadyTerminal(_))
    ));
}

/// `ready` 에서 바로 끝나는 길은 취소뿐이고, 결과를 모르는 실행은 재시도나 취소로만 벗어난다.
#[test]
fn only_the_listed_transitions_are_taken() {
    let unknown = || TaskState::Unknown { reason: None };
    let all = [
        TaskState::Ready,
        TaskState::Running,
        TaskState::Succeeded,
        failed("e"),
        TaskState::Cancelled,
        unknown(),
    ];
    let taken = [
        (TaskState::Ready, TaskState::Running),
        (TaskState::Ready, TaskState::Cancelled),
        (TaskState::Running, TaskState::Succeeded),
        (TaskState::Running, failed("e")),
        (TaskState::Running, TaskState::Cancelled),
        (TaskState::Running, unknown()),
        (unknown(), TaskState::Ready),
        (unknown(), TaskState::Cancelled),
    ];
    for from in &all {
        for to in &all {
            let listed = taken.contains(&(from.clone(), to.clone()));
            assert_eq!(is_valid_transition(from, to), listed, "{from:?} -> {to:?}");
        }
    }
}

#[test]
fn retry_opens_an_ended_run_again() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = create(&mut store, "a", echo(), Value::Null);
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store.set_state(1, &a.id, failed("e"), 3000).unwrap();
    let retried = store.retry(1, &a.id, 4000).unwrap();
    assert_eq!(retried.state, TaskState::Ready);
    assert!(retried.finished_at.is_none());
}

#[test]
fn a_corrupt_record_is_an_error_and_not_an_empty_list() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    create(&mut store, "tr-a", echo(), Value::Null);
    assert_eq!(store.list_runs().unwrap().len(), 1);
    let inner = serde_json::to_value(run_of("tr-b", echo(), Value::Null)).unwrap();
    for record in [
        json!({"not": "a run"}),
        json!({"record_format": "tasty.task_run/v9", "task": inner}),
    ] {
        mem.put(
            "_host",
            &Scope::Global,
            "tasty.task_run.tr-b",
            &MemoryValue::Json(record),
            &PutOpts::default(),
        )
        .expect("put");
        let store = TaskStore::new(&mut mem, "_host");
        assert!(store.list_runs().is_err());
        assert!(store.get(1, &"tr-b".to_string()).is_err());
    }
}

/// revision 은 레코드를 쓸 때마다 커지고, 없는 실행은 `None` 이다.
#[test]
fn revision_grows_with_each_write_of_the_record() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let t = create(&mut store, "a", echo(), Value::Null);
    let created = store.revision(1, &t.id).unwrap().expect("revision");
    store.set_state(1, &t.id, TaskState::Running, 1100).unwrap();
    let running = store.revision(1, &t.id).unwrap().expect("revision");
    assert!(running > created, "{created} -> {running}");
    assert_eq!(store.revision(1, &"missing".to_string()).unwrap(), None);
}
