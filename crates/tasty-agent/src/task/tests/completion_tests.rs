//! 완료 경계 — 회차, 한 번의 쓰기, 중복·충돌·옛 회차 보고.

use serde_json::json;

use super::runs::{create, fresh_store, ping};
use super::store::FAIL_COMPLETION_PUT;
use super::*;
use crate::{AgentError, CompletionRejection};

/// int64 n 을 내는 custom 실행 p.
fn submit(store: &mut TaskStore) {
    let rules = json!({"output_schema": {"type": "object", "fields": {"n": {"type": "int64"}}}});
    create(store, "p", ping(), rules);
}

fn get(store: &TaskStore, id: &str) -> Task {
    store.get(1, &id.to_string()).unwrap().expect("task")
}

fn ok(n: i64) -> TaskResult {
    TaskResult {
        exit_code: None,
        output: Some(json!({"n": n})),
        error: None,
    }
}

fn start(store: &mut TaskStore, id: &str, now: u64) -> String {
    store
        .set_state(1, &id.to_string(), TaskState::Running, now)
        .expect("running");
    get(store, id).attempt.expect("attempt").id
}

fn rejection(e: AgentError) -> CompletionRejection {
    match e {
        AgentError::CompletionRejected { reason, .. } => reason,
        other => panic!("expected a rejected completion, got {other:?}"),
    }
}

#[test]
fn each_start_gets_a_new_attempt() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    assert_eq!(start(&mut store, "p", 1), "p#1");
    let p = "p".to_string();
    store
        .complete(
            1,
            &p,
            Completion::failed(Some("p#1".into()), "boom".into()),
            2,
        )
        .expect("failed");
    store.retry(1, &p, 3).expect("retry");
    let p_task = get(&store, "p");
    assert_eq!(p_task.attempt.as_ref().map(|a| a.number), Some(1));
    assert_eq!(start(&mut store, "p", 4), "p#2");
}

#[test]
fn a_completion_writes_result_and_terminal_state_together() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let attempt = start(&mut store, "p", 1);
    let receipt = store
        .complete(
            1,
            &"p".into(),
            Completion::succeeded(Some(attempt), ok(3)),
            2,
        )
        .expect("complete");
    assert!(!receipt.duplicate);
    assert_eq!(receipt.task.state, TaskState::Succeeded);
    assert!(receipt.task.typed_result.is_some());
    assert!(receipt.task.attempt.unwrap().completion.is_some());
}

#[test]
fn an_output_that_breaks_the_contract_fails_in_the_same_write() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    start(&mut store, "p", 1);
    let bad = TaskResult {
        exit_code: None,
        output: Some(json!({"n": "three"})),
        error: None,
    };
    let receipt = store
        .complete(1, &"p".into(), Completion::succeeded(None, bad), 2)
        .expect("recorded");
    assert!(matches!(receipt.task.state, TaskState::Failed { .. }));
}

#[test]
fn a_failed_write_changes_nothing_and_the_same_report_can_be_sent_again() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let attempt = start(&mut store, "p", 1);
    let report = Completion::succeeded(Some(attempt), ok(3));
    FAIL_COMPLETION_PUT.with(|f| f.set(true));
    store
        .complete(1, &"p".into(), report.clone(), 2)
        .expect_err("injected failure");
    let p = get(&store, "p");
    assert_eq!(p.state, TaskState::Running);
    assert!(p.result.is_none() && p.typed_result.is_none());

    let receipt = store.complete(1, &"p".into(), report, 3).expect("retry");
    assert!(!receipt.duplicate);
}

#[test]
fn the_same_report_twice_answers_the_same_and_a_different_one_is_refused() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let attempt = start(&mut store, "p", 1);
    let first = store
        .complete(
            1,
            &"p".into(),
            Completion::succeeded(Some(attempt.clone()), ok(3)),
            2,
        )
        .expect("first");
    let again = store
        .complete(
            1,
            &"p".into(),
            Completion::succeeded(Some(attempt.clone()), ok(3)),
            9,
        )
        .expect("duplicate");
    assert!(again.duplicate);
    assert_eq!(again.task, first.task);
    // 회차 id 없이 같은 내용을 내도 같은 회차의 재전송이다.
    assert!(
        store
            .complete(1, &"p".into(), Completion::succeeded(None, ok(3)), 9)
            .expect("duplicate without id")
            .duplicate
    );
    let different = store
        .complete(
            1,
            &"p".into(),
            Completion::succeeded(Some(attempt), ok(4)),
            9,
        )
        .expect_err("different report");
    assert_eq!(rejection(different), CompletionRejection::DifferentReport);
    assert_eq!(get(&store, "p").finished_at, Some(2));
}

#[test]
fn a_report_for_an_earlier_attempt_does_not_finish_the_current_one() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let p = "p".to_string();
    start(&mut store, "p", 1);
    store
        .complete(
            1,
            &p,
            Completion::failed(Some("p#1".into()), "boom".into()),
            2,
        )
        .unwrap();
    store.retry(1, &p, 3).unwrap();
    start(&mut store, "p", 4);
    let stale = store
        .complete(1, &p, Completion::succeeded(Some("p#1".into()), ok(3)), 5)
        .expect_err("stale");
    assert_eq!(rejection(stale), CompletionRejection::StaleAttempt);
    assert_eq!(get(&store, "p").state, TaskState::Running);
}

#[test]
fn a_terminal_task_finished_without_an_attempt_record_refuses_reports() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let p = "p".to_string();
    start(&mut store, "p", 1);
    store.cancel(1, &p, 2).expect("cancel");
    let e = store
        .complete(1, &p, Completion::succeeded(None, ok(3)), 3)
        .expect_err("cancelled");
    assert_eq!(rejection(e), CompletionRejection::AlreadyTerminal);
}

// 결과를 회수할 수 없는 회차는 Unknown 으로 남는다. 늦은 보고는 받지 않으며, retry 가 새 회차를 연다.
#[test]
fn a_lost_result_leaves_the_task_unknown_until_a_retry() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    submit(&mut store);
    let attempt = start(&mut store, "p", 1);
    let p = "p".to_string();
    store
        .complete(
            1,
            &p,
            Completion::lost(Some(attempt.clone()), "run result lost: pid 7".into()),
            2,
        )
        .expect("lost");
    let task = get(&store, "p");
    assert_eq!(
        task.state,
        TaskState::Unknown {
            reason: Some("run result lost: pid 7".into())
        }
    );
    assert!(task.typed_result.is_none(), "no result is made up");
    assert_eq!(task.finished_at, None, "unknown is not a terminal state");

    // 같은 회차의 늦은 보고는 Unknown 을 끝내지 않는다.
    assert!(
        store
            .complete(1, &p, Completion::succeeded(Some(attempt), ok(1)), 3)
            .is_err()
    );
    assert!(matches!(get(&store, "p").state, TaskState::Unknown { .. }));

    store.retry(1, &p, 4).expect("retry from unknown");
    assert_eq!(start(&mut store, "p", 5), "p#2");
    store
        .complete(1, &p, Completion::succeeded(Some("p#2".into()), ok(3)), 6)
        .expect("second attempt");
}

// 이유 없는 unknown 도 읽힌다.
#[test]
fn an_unknown_state_without_a_reason_still_reads() {
    let state: TaskState = serde_json::from_value(json!({"kind": "unknown"})).expect("old form");
    assert_eq!(state, TaskState::Unknown { reason: None });
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        json!({"kind": "unknown"})
    );
}
