use std::collections::HashSet;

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

/// The names in `name_is_terminal` are a second copy of the terminal states.
#[test]
fn a_state_name_is_terminal_when_its_state_is() {
    for state in [
        TaskState::Ready,
        TaskState::Running,
        TaskState::Succeeded,
        failed("e"),
        TaskState::Cancelled,
        TaskState::Unknown { reason: None },
    ] {
        assert_eq!(
            TaskState::name_is_terminal(state.name()),
            state.is_terminal(),
            "{state:?}"
        );
    }
}

fn summary_states(mem: &dyn tasty_memory::MemoryStorage) -> Vec<(String, String)> {
    let found = TaskStore::read_summaries(mem).unwrap();
    found.into_iter().map(|(id, s)| (id, s.state)).collect()
}

fn pair(id: &str, state: &str) -> (String, String) {
    (id.to_string(), state.to_string())
}

/// A count by state reads the summaries, so every write of a record has to move its summary.
#[test]
fn the_summary_follows_each_write_of_the_record() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = create(&mut store, "tr-a", echo(), Value::Null);
    let b = create(&mut store, "tr-b", echo(), Value::Null);
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    assert_eq!(
        summary_states(&mem),
        [pair(&a.id, "running"), pair(&b.id, "ready")]
    );
    let mut store = TaskStore::new(&mut mem, "_host");
    store.cancel(1, &a.id, 3000).unwrap();
    store.delete(1, &b.id).unwrap();
    assert_eq!(summary_states(&mem), [pair(&a.id, "cancelled")]);
}

/// A store from before summaries has records without one, and may hold a summary whose record
/// is gone. Deleting such a record must not fail on the missing summary.
#[test]
fn rebuilding_writes_missing_summaries_and_drops_orphans() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = create(&mut store, "tr-a", echo(), Value::Null);
    let b = create(&mut store, "tr-b", echo(), Value::Null);
    for key in [
        format!("tasty.task_run.summary.{}", a.id),
        format!("tasty.task_run.summary.{}", b.id),
    ] {
        mem.delete("_host", &Scope::Global, &key, None).unwrap();
    }
    let orphan = json!({"workspace_id": 1, "state": "running"});
    mem.put(
        "_host",
        &Scope::Global,
        "tasty.task_run.summary.tr-gone",
        &MemoryValue::Json(orphan),
        &PutOpts::default(),
    )
    .unwrap();
    let mut store = TaskStore::new(&mut mem, "_host");
    store.delete(1, &b.id).unwrap();
    store.rebuild_summaries().unwrap();
    assert_eq!(summary_states(&mem), [pair(&a.id, "ready")]);
}

/// One unreadable summary fails every lookup through the summaries, so the rebuild must not stop
/// at it.
#[test]
fn rebuilding_rewrites_unreadable_summaries_from_the_records() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = put_run(&mut store, 1, "a", TaskState::Ready);
    let b = put_run(&mut store, 1, "b", TaskState::Running);
    for id in [b.as_str(), "tr-gone"] {
        mem.put(
            "_host",
            &Scope::Global,
            &format!("tasty.task_run.summary.{id}"),
            &MemoryValue::Json(json!({"not": "a summary"})),
            &PutOpts::default(),
        )
        .unwrap();
    }
    let mut store = TaskStore::new(&mut mem, "_host");
    assert!(matches!(
        store.list_open_in(1, &HashSet::new()),
        Err(AgentError::UnreadableRecord(_))
    ));
    store.rebuild_summaries().unwrap();
    let open = store.list_open_in(1, &HashSet::new()).unwrap();
    let ids: Vec<&TaskId> = open.iter().map(|task| &task.id).collect();
    assert_eq!(ids, [&a, &b]);
    assert_eq!(
        summary_states(&mem),
        [pair(&a, "ready"), pair(&b, "running")]
    );
}

/// Stores `tr-<name>` in the workspace and moves it to `state`.
fn put_run(store: &mut TaskStore, workspace_id: u32, name: &str, state: TaskState) -> TaskId {
    let mut run = run_of(&format!("tr-{name}"), echo(), Value::Null);
    run.workspace_id = workspace_id;
    run.state = state;
    store.create_run(&run).unwrap().0
}

#[test]
fn open_runs_are_listed_in_id_order_with_the_ended_runs_asked_for() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    put_run(&mut store, 1, "e", TaskState::Unknown { reason: None });
    put_run(&mut store, 1, "d", TaskState::Running);
    let held = put_run(&mut store, 1, "c", TaskState::Succeeded);
    put_run(&mut store, 1, "b", failed("e"));
    put_run(&mut store, 1, "a", TaskState::Ready);
    put_run(&mut store, 2, "0", TaskState::Ready);
    let other = put_run(&mut store, 2, "1", TaskState::Cancelled);
    let gone = put_run(&mut store, 1, "gone", TaskState::Ready);
    mem.delete(
        "_host",
        &Scope::Global,
        &format!("tasty.task_run.{gone}"),
        None,
    )
    .unwrap();
    let store = TaskStore::new(&mut mem, "_host");
    let ids = |also: &[&TaskId]| -> Vec<TaskId> {
        let also = also.iter().map(|id| id.to_string()).collect();
        let found = store.list_open_in(1, &also).unwrap();
        found.into_iter().map(|t| t.id).collect()
    };
    assert_eq!(ids(&[]), ["tr-a", "tr-d", "tr-e"]);
    assert_eq!(ids(&[&held, &other]), ["tr-a", "tr-c", "tr-d", "tr-e"]);
}

#[test]
fn counts_and_workspaces_come_from_the_summaries() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    put_run(&mut store, 1, "a", TaskState::Ready);
    put_run(&mut store, 1, "b", TaskState::Ready);
    put_run(&mut store, 1, "c", TaskState::Running);
    put_run(&mut store, 1, "d", TaskState::Succeeded);
    put_run(&mut store, 7, "e", TaskState::Running);
    put_run(&mut store, 3, "f", TaskState::Cancelled);
    let count = |workspace| TaskStore::count_ready_running(&mem, workspace).unwrap();
    assert_eq!(count(Some(1)), (2, 1));
    assert_eq!(count(Some(3)), (0, 0));
    assert_eq!(count(None), (2, 2));
    assert_eq!(TaskStore::summary_workspaces(&mem).unwrap(), [1, 3, 7]);
}
