//! 취소, 재시도, 삭제.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn refusal(result: Result<impl std::fmt::Debug>) -> Refusal {
    match result.expect_err("refused") {
        Error::Refused { reason, .. } => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn recovering() -> Vec<Value> {
    vec![
        slot(
            "first",
            json!({}),
            json!({"on_failure": {"kind": "fallback", "task": "recover"}}),
        ),
        plain("recover"),
        after("use", &["first"]),
        plain("other"),
    ]
}

#[test]
fn a_running_slot_is_cancelled_through_its_task_run() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"])]);
    w.tasks.slow_cancel.set(true);
    w.engine().cancel_slot(&run, "a").expect("cancel");
    // 실행이 끝났다고 알려 올 때까지 자리는 끝나지 않는다.
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    w.tasks.end("r-0", TaskRunState::Cancelled, None);
    w.notify("r-0");
    assert_eq!(w.state(&run, "a"), SlotState::Cancelled);
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    assert_eq!(w.job(&run, "main").state, JobState::Cancelled);
}

#[test]
fn a_waiting_slot_is_cancelled_without_the_task_side() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"])]);
    w.engine().cancel_slot(&run, "b").expect("cancel");
    assert_eq!(w.state(&run, "b"), SlotState::Cancelled);
    assert!(w.tasks.cancels.borrow().is_empty());
    w.done(&run, "a", json!({}));
    assert_eq!(w.tasks.runs.borrow().len(), 1);
}

#[test]
fn a_retry_opens_a_new_attempt_of_the_same_run_and_rewinds_nothing_after_it() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
    w.fail(&run, "a");
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    w.engine().retry_slot(&run, "a").expect("retry");
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Requested);
    assert_eq!((a.error, a.finished_at, a.attempt_id), (None, None, None));
    // 앞 회차의 알림이 늦게 다시 와도 새 회차를 끝내지 않는다.
    assert_eq!(w.notify("r-0").written, 0);
    w.done(&run, "a", json!({}));
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Succeeded);
    assert_eq!(a.attempt_id.as_deref(), Some("r-0#2"));
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    assert_eq!(w.tasks.runs.borrow().len(), 2);
}

/// 새 회차를 열지 못했으면 다시 맞춰 볼 때 앞 회차의 결과로 돌아간다.
#[test]
fn a_retry_that_did_not_arrive_falls_back_to_the_last_result() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("other")]);
    w.fail(&run, "a");
    w.tasks.down.set(true);
    w.engine()
        .retry_slot(&run, "a")
        .expect_err("task side down");
    w.tasks.down.set(false);
    w.reconcile();
    assert_eq!(w.state(&run, "a"), SlotState::Failed);
    w.engine().retry_slot(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
}

#[test]
fn a_skipped_slot_is_retried_with_a_request_of_its_own() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
    w.fail(&run, "a");
    w.engine().retry_slot(&run, "a").expect("retry");
    w.done(&run, "a", json!({}));
    w.engine().retry_slot(&run, "b").expect("retry");
    let b = w.slot(&run, "b");
    assert_eq!((b.state, b.skip), (SlotState::Requested, None));
}

#[test]
fn a_slot_whose_fallback_ran_cannot_be_retried() {
    let mut w = World::new();
    let run = w.graph(recovering());
    w.fail(&run, "first");
    // 대신할 자리가 도는 동안에도 거절한다.
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "first")),
        Refusal::FallbackRan
    );
    w.done(&run, "recover", json!({}));
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "first")),
        Refusal::FallbackRan
    );
    assert_eq!(w.state(&run, "first"), SlotState::Failed);
    assert_eq!(w.state(&run, "use"), SlotState::Requested);
}

#[test]
fn a_slot_whose_fallback_failed_is_retried_without_rewinding_its_consumer() {
    let mut w = World::new();
    let run = w.graph(recovering());
    w.fail(&run, "first");
    w.fail(&run, "recover");
    assert_eq!(w.state(&run, "use"), SlotState::Skipped);
    w.engine().retry_slot(&run, "first").expect("retry");
    w.done(&run, "first", json!({}));
    assert_eq!(w.state(&run, "first"), SlotState::Succeeded);
    assert_eq!(w.state(&run, "use"), SlotState::Skipped);
}

fn choosing() -> Vec<Value> {
    vec![
        slot(
            "pick",
            json!({"output_schema": object(json!({"n": {"type": "int64", "optional": true}}))}),
            json!({"transitions": {"cases": [
                {"when": {"compare": {"path": "/n", "op": "eq", "value": 1}}, "to": ["one"]}],
                "no_match": "finish"}}),
        ),
        plain("one"),
        plain("other"),
    ]
}

#[test]
fn retrying_a_slot_whose_branch_was_not_selected_is_refused() {
    let mut w = World::new();
    let run = w.graph(choosing());
    w.done(&run, "pick", json!({"n": 2}));
    let before = w.disk.entries.clone();
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "one")),
        Refusal::NotSelected
    );
    assert_eq!(w.disk.entries, before);
}

/// task 실행은 성공했으므로 새 회차를 열 것이 없다.
#[test]
fn retrying_a_slot_that_failed_to_choose_a_route_is_refused() {
    let mut w = World::new();
    let run = w.graph(choosing());
    w.done(&run, "pick", json!({}));
    assert_eq!(w.slot(&run, "pick").error.expect("error").stage, "route");
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "pick")),
        Refusal::SlotState
    );
}

#[test]
fn commands_follow_the_state_of_the_job_and_the_slot() {
    let mut w = World::new();
    let run = w.submit(json!({"contract_version": 2, "jobs": [
        {"id": "one", "graph": {"tasks": [plain("a")]}},
        {"id": "two", "needs": ["one"], "start_when": "all_finished",
         "graph": {"tasks": [plain("b")]}}]}));
    assert_eq!(
        refusal(w.engine().cancel_slot(&run, "b")),
        Refusal::JobNotOpen
    );
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "b")),
        Refusal::JobNotOpen
    );
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "a")),
        Refusal::SlotState
    );
    w.fail(&run, "a");
    assert_eq!(
        refusal(w.engine().cancel_slot(&run, "a")),
        Refusal::SlotState
    );
    assert_eq!(
        refusal(w.engine().retry_slot(&run, "a")),
        Refusal::JobResultFrozen
    );
    let missing = w.engine().cancel_slot(&run, "nope").expect_err("no slot");
    assert!(matches!(missing, Error::SlotNotFound { .. }));
    let missing = w.engine().cancel_slot("w-0", "a").expect_err("no run");
    assert_eq!(missing, Error::RunNotFound("w-0".into()));
}

#[test]
fn only_a_finished_run_is_deleted_and_nothing_of_it_stays() {
    let mut w = World::new();
    let kept = w.graph(vec![plain("x")]);
    let before = w.disk.entries.clone();
    let run = w.graph(vec![plain("a"), plain("b")]);
    assert_eq!(refusal(w.engine().delete_run(&run)), Refusal::RunOpen);
    w.done(&run, "a", json!({}));
    w.done(&run, "b", json!({}));
    w.engine().delete_run(&run).expect("delete");
    assert_eq!(w.disk.entries, before);
    assert_eq!(w.state(&kept, "x"), SlotState::Requested);
}

#[test]
fn a_child_run_is_kept_while_its_parent_waits_for_the_others() {
    let mut child = one_job(vec![takes(
        "item",
        "n",
        json!({"type": "int64"}),
        json!({"from_input": "n"}),
    )]);
    child["inputs"] = json!({"n": {"type": "int64"}});
    let mut w = World::new();
    let run = w.graph(vec![json!({"id": "call",
        "call": {"definition": child, "job": "main", "foreach": {"field": "all", "item": "n"}},
        "bindings": {"all": {"literal": [1, 2]}}})]);
    let kids: Vec<String> = w
        .view(&run)
        .run
        .children
        .into_iter()
        .map(|c| c.run_id)
        .collect();
    w.done(&kids[0], "item", json!({}));
    assert_eq!(
        refusal(w.engine().delete_run(&kids[0])),
        Refusal::ParentWaiting
    );
    w.done(&kids[1], "item", json!({}));
    w.engine().delete_run(&kids[0]).expect("delete");
}
