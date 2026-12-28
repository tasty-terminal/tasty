//! 취소, 재시도, 삭제.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};
use tasty_contract::types::TypeSchema;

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
    w.cancel(&run, "a").expect("cancel");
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
    w.cancel(&run, "b").expect("cancel");
    assert_eq!(w.state(&run, "b"), SlotState::Cancelled);
    assert!(w.tasks.cancels.borrow().is_empty());
    w.done(&run, "a", json!({}));
    assert_eq!(w.tasks.runs.borrow().len(), 1);
}

/// 자리의 기록과 보고에 취소한 까닭이 남는다. 다시 돌리면 지워진다.
#[test]
fn a_cancelled_slot_keeps_why_until_it_is_retried() {
    for cause in [CancelCause::Requested, CancelCause::Stopped] {
        let mut w = World::new();
        let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
        w.cancel_for(&run, "b", cause).expect("cancel");
        w.cancel_for(&run, "a", cause).expect("cancel");
        for id in ["a", "b"] {
            let slot = w.slot(&run, id);
            assert_eq!(slot.state, SlotState::Cancelled, "{id}");
            assert_eq!(slot.cancel_cause, Some(cause), "{id}");
            assert_eq!(SlotReport::of(&slot).cancel_cause, Some(cause), "{id}");
        }
        w.retry(&run, "a").expect("retry");
        assert_eq!(w.slot(&run, "a").cancel_cause, None);
    }
}

/// 호출 자리를 취소하면 그 자리에만 까닭이 남고 함께 닫힌 하위 실행에는 없다.
#[test]
fn a_cancelled_call_keeps_why_and_its_child_runs_do_not() {
    let mut w = World::new();
    let (run, children) = with_children(&mut w);
    w.cancel_for(&run, "call", CancelCause::Stopped)
        .expect("cancel");
    let call = w.slot(&run, "call");
    assert_eq!(call.state, SlotState::Cancelled);
    assert_eq!(call.cancel_cause, Some(CancelCause::Stopped));
    for child in children {
        let item = w.slot(&child, "item");
        assert_eq!(item.state, SlotState::Cancelled);
        assert_eq!(item.cancel_cause, None);
    }
}

/// 결과만 받는 자리와 그것을 기다리는 자리만 남은 실행도 실행 전체의 취소로 닫힌다.
#[test]
fn a_run_left_with_only_given_tasks_is_closed_by_cancelling_the_run() {
    let mut w = World::new();
    let given = json!({"id": "merged", "given": {"output": {"type": "json"}}});
    let definition = one_job(vec![plain("branch"), given, after("release", &["merged"])]);
    let prepared = Prepared::entrusted(&definition, &Value::Null, &w.tasks).expect("entrusted");
    let started = w.engine().start(prepared, StartOptions::default());
    let run = started.expect("start").run_id;
    w.done(&run, "branch", json!({}));
    assert_eq!(refusal(w.cancel(&run, "merged")), Refusal::SlotState);
    assert_eq!(w.view(&run).run.state, RunState::Open);

    let report = w.engine().cancel_run(&run, CancelCause::Requested);
    assert_eq!(
        report.expect("cancel").finished_runs,
        std::slice::from_ref(&run)
    );
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.slots["branch"].state, SlotState::Succeeded);
    assert_eq!(view.slots["merged"].state, SlotState::Pending);
    let release = &view.slots["release"];
    assert_eq!(release.state, SlotState::Cancelled);
    assert_eq!(release.cancel_cause, Some(CancelCause::Requested));
    let again = w.engine().cancel_run(&run, CancelCause::Requested);
    assert_eq!(refusal(again), Refusal::SlotState);
    let missing = w.engine().cancel_run("w-0", CancelCause::Requested);
    assert_eq!(missing, Err(Error::RunNotFound("w-0".into())));
}

/// 도는 task 실행에는 취소가 전해지고, 기다리던 job 과 앞이 실패해도 여는 job 도 돌지 않고 닫힌다.
#[test]
fn cancelling_a_run_stops_what_runs_and_opens_nothing_more() {
    let mut w = World::new();
    let run = w.submit(json!({"contract_version": 2, "jobs": [
        {"id": "one", "graph": {"tasks": [plain("a"), after("b", &["a"])]}},
        {"id": "two", "needs": ["one"], "graph": {"tasks": [plain("c")]}},
        {"id": "three", "needs": ["one"], "start_when": "all_finished",
         "graph": {"tasks": [plain("d")]}}]}));
    w.tasks.slow_cancel.set(true);
    let cancelled = w.engine().cancel_run(&run, CancelCause::Stopped);
    assert_eq!(cancelled.expect("cancel").errors, []);
    assert_eq!(*w.tasks.cancels.borrow(), ["r-0"]);
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    assert_eq!(w.view(&run).run.state, RunState::Open);
    assert_eq!(refusal(w.retry(&run, "b")), Refusal::SlotState);

    w.tasks.end("r-0", TaskRunState::Cancelled, None);
    w.notify("r-0");
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    let ends = ["a", "b", "c", "d"].map(|id| (view.slots[id].state, view.slots[id].cancel_cause));
    let stopped = (SlotState::Cancelled, Some(CancelCause::Stopped));
    let skipped = (SlotState::Skipped, None);
    assert_eq!(ends, [stopped, stopped, skipped, stopped]);
    assert_eq!(w.tasks.runs.borrow().len(), 1);
}

/// 맡긴 묶음이 자리마다의 보고 없이 취소로 끝나도, 안의 자리는 실행을 취소한 까닭을 지닌다.
#[test]
fn a_cancelled_run_keeps_why_in_a_group_that_ended_without_its_reports() {
    let mut w = World::with_a_machine();
    let mut b = after("b", &["a"]);
    b["same_machine_as"] = json!("a");
    let run = w.graph(vec![plain("a"), b]);
    assert!(w.view(&run).bundles["a"].is_out());
    w.tasks.far_down.set(true);
    let cancelled = w.engine().cancel_run(&run, CancelCause::Requested);
    assert_eq!(cancelled.expect("cancel").errors, []);
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    for id in ["a", "b"] {
        let slot = &view.slots[id];
        assert_eq!(slot.state, SlotState::Cancelled, "{id}");
        // 가짜 머신은 stopped 로 취소한다. requested 는 여기서 적은 것이다.
        assert_eq!(slot.cancel_cause, Some(CancelCause::Requested), "{id}");
        let report = SlotReport::of(slot);
        assert_eq!(report.cancel_cause, Some(CancelCause::Requested), "{id}");
    }
}

/// 취소한 뒤 맡은 쪽이 새 회차를 열었어도 까닭은 남는다.
#[test]
fn a_cancelled_run_keeps_why_when_its_group_starts_over() {
    let mut w = World::with_a_machine();
    let mut b = after("b", &["a"]);
    b["same_machine_as"] = json!("a");
    let run = w.graph(vec![plain("a"), b]);
    let task_run = w.view(&run).bundles["a"].task_run.clone().expect("sent");
    w.tasks.far_down.set(true);
    w.tasks.slow_cancel.set(true);
    let cancelled = w.engine().cancel_run(&run, CancelCause::Requested);
    assert_eq!(cancelled.expect("cancel").errors, []);
    let round = w.view(&run).bundles["a"].round;
    w.tasks.place_again(&task_run);
    w.notify(&task_run);
    let view = w.view(&run);
    assert_eq!(view.bundles["a"].round, round + 1);
    let why = ["a", "b"].map(|id| view.slots[id].cancel_cause);
    assert_eq!(why, [Some(CancelCause::Requested); 2]);
}

/// 취소를 전하지 못해도 실행은 취소한 것으로 남고, 다시 맞춰 볼 때 전한다.
#[test]
fn a_cancelled_run_is_told_to_stop_again_until_it_is_heard() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"])]);
    w.tasks.down.set(true);
    let cancelled = w.engine().cancel_run(&run, CancelCause::Requested);
    assert!(!cancelled.expect("stored").errors.is_empty());
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    w.tasks.down.set(false);
    w.reconcile();
    assert_eq!(w.state(&run, "a"), SlotState::Cancelled);
    assert_eq!(w.view(&run).run.state, RunState::Finished);
}

/// 하위 실행은 부른 자리로만 취소한다. 부른 실행을 취소하면 함께 닫힌다.
#[test]
fn a_child_run_is_cancelled_only_with_the_run_that_called_it() {
    let mut w = World::new();
    let (run, children) = with_children(&mut w);
    let alone = w.engine().cancel_run(&children[0], CancelCause::Requested);
    assert_eq!(refusal(alone), Refusal::ChildRun);
    assert_eq!(w.view(&children[0]).run.state, RunState::Open);
    let whole = w.engine().cancel_run(&run, CancelCause::Requested);
    whole.expect("cancel");
    for id in children.iter().chain([&run]) {
        assert_eq!(w.view(id).run.state, RunState::Finished, "{id}");
    }
}

/// 까닭은 취소를 전하기 전에 적고, 뒤의 명령이 바꾸고, 취소가 닿기 전에 스스로 끝난 자리에서는 지운다.
#[test]
fn the_cause_is_kept_only_when_the_slot_ends_as_cancelled() {
    let cancelled = Some(CancelCause::Stopped);
    for (end, kept) in [
        (TaskRunState::Cancelled, cancelled),
        (TaskRunState::Succeeded, None),
        (TaskRunState::Failed, None),
    ] {
        let mut w = World::new();
        let run = w.graph(vec![plain("a"), plain("other")]);
        w.tasks.down.set(true);
        w.cancel(&run, "a").expect_err("not told");
        let slot = w.slot(&run, "a");
        assert_eq!(slot.state, SlotState::Requested);
        assert_eq!(slot.cancel_cause, Some(CancelCause::Requested));
        w.tasks.down.set(false);
        w.tasks.slow_cancel.set(true);
        w.cancel_for(&run, "a", CancelCause::Stopped)
            .expect("cancel");
        w.tasks.end("r-0", end, Some(json!({})));
        w.notify("r-0");
        assert_eq!(w.slot(&run, "a").cancel_cause, kept, "{end:?}");
    }
}

#[test]
fn a_retry_opens_a_new_attempt_of_the_same_run_and_resets_what_follows() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
    w.fail(&run, "a");
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    w.retry(&run, "a").expect("retry");
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Requested);
    assert_eq!((a.error, a.finished_at, a.attempt_id), (None, None, None));
    let b = w.slot(&run, "b");
    assert_eq!((b.state, b.skip), (SlotState::Pending, None));
    // 앞 회차의 알림이 늦게 다시 와도 새 회차를 끝내지 않는다.
    assert_eq!(w.notify("r-0").written, 0);
    w.done(&run, "a", json!({}));
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Succeeded);
    assert_eq!(a.attempt_id.as_deref(), Some("r-0#2"));
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
    assert_eq!(w.tasks.runs.borrow().len(), 3);
    w.check_indexes();
}

/// 새 회차를 열지 못했으면 다시 맞춰 볼 때 앞 회차의 결과로 돌아간다.
#[test]
fn a_retry_that_did_not_arrive_falls_back_to_the_last_result() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("other")]);
    w.fail(&run, "a");
    w.tasks.down.set(true);
    w.retry(&run, "a").expect_err("task side down");
    w.tasks.down.set(false);
    w.reconcile();
    assert_eq!(w.state(&run, "a"), SlotState::Failed);
    w.retry(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
}

#[test]
fn a_slot_that_never_ran_is_retried_with_a_request_of_its_own() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
    w.cancel(&run, "b").expect("cancel");
    w.done(&run, "a", json!({}));
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
    assert_eq!(w.state(&run, "a"), SlotState::Succeeded);
}

/// 앞 자리가 실패한 채면 건너뛴 자리만 다시 돌려도 다시 건너뛴다.
#[test]
fn a_skipped_slot_is_judged_again_when_it_is_retried() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), after("b", &["a"]), plain("other")]);
    w.fail(&run, "a");
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
}

#[test]
fn a_slot_whose_fallback_ran_cannot_be_retried() {
    let mut w = World::new();
    let run = w.graph(recovering());
    w.fail(&run, "first");
    // 대신할 자리가 도는 동안에도 거절한다.
    assert_eq!(refusal(w.retry(&run, "first")), Refusal::FallbackRan);
    w.done(&run, "recover", json!({}));
    assert_eq!(refusal(w.retry(&run, "first")), Refusal::FallbackRan);
    assert_eq!(w.state(&run, "first"), SlotState::Failed);
    assert_eq!(w.state(&run, "use"), SlotState::Requested);
}

#[test]
fn a_slot_whose_fallback_failed_is_retried_with_its_fallback_and_consumer() {
    let mut w = World::new();
    let run = w.graph(recovering());
    w.fail(&run, "first");
    w.fail(&run, "recover");
    assert_eq!(w.state(&run, "use"), SlotState::Skipped);
    w.retry(&run, "first").expect("retry");
    assert_eq!(w.state(&run, "recover"), SlotState::Pending);
    assert_eq!(w.state(&run, "use"), SlotState::Pending);
    w.done(&run, "first", json!({}));
    assert_eq!(w.state(&run, "first"), SlotState::Succeeded);
    assert!(w.not_selected(&run, "recover"));
    assert_eq!(w.state(&run, "use"), SlotState::Requested);
}

/// 원래 자리를 기다리는 자리는 대신할 자리의 결과로도 판정하므로, 대신할 자리부터 다시 돌려도 되돌린다.
#[test]
fn retrying_a_fallback_resets_what_waits_for_its_main() {
    let mut w = World::new();
    let run = w.graph(recovering());
    w.fail(&run, "first");
    w.fail(&run, "recover");
    w.retry(&run, "recover").expect("retry");
    assert_eq!(w.state(&run, "first"), SlotState::Failed);
    assert_eq!(w.state(&run, "use"), SlotState::Pending);
    w.done(&run, "recover", json!({}));
    assert_eq!(w.state(&run, "use"), SlotState::Requested);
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
    assert_eq!(refusal(w.retry(&run, "one")), Refusal::NotSelected);
    assert_eq!(w.disk.entries, before);
}

/// task 실행은 성공했으므로 새 회차를 열 것이 없다.
#[test]
fn retrying_a_slot_that_failed_to_choose_a_route_is_refused() {
    let mut w = World::new();
    let run = w.graph(choosing());
    w.done(&run, "pick", json!({}));
    assert_eq!(w.slot(&run, "pick").error.expect("error").stage, "route");
    assert_eq!(refusal(w.retry(&run, "pick")), Refusal::SlotState);
}

#[test]
fn commands_follow_the_state_of_the_job_and_the_slot() {
    let mut w = World::new();
    let run = w.submit(json!({"contract_version": 2, "jobs": [
        {"id": "one", "graph": {"tasks": [plain("a")]}},
        {"id": "two", "needs": ["one"], "start_when": "all_finished",
         "graph": {"tasks": [plain("b")]}}]}));
    assert_eq!(refusal(w.cancel(&run, "b")), Refusal::JobNotOpen);
    assert_eq!(refusal(w.retry(&run, "b")), Refusal::JobNotOpen);
    assert_eq!(refusal(w.retry(&run, "a")), Refusal::SlotState);
    w.fail(&run, "a");
    assert_eq!(refusal(w.cancel(&run, "a")), Refusal::SlotState);
    assert_eq!(refusal(w.retry(&run, "a")), Refusal::JobResultFrozen);
    let missing = w.cancel(&run, "nope").expect_err("no slot");
    assert!(matches!(missing, Error::SlotNotFound { .. }));
    let missing = w.cancel("w-0", "a").expect_err("no run");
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

/// 원소 둘을 저마다 하위 실행으로 여는 workflow. 반환: 실행 id 와 하위 실행 id.
fn with_children(w: &mut World) -> (String, Vec<String>) {
    let mut child = one_job(vec![takes(
        "item",
        "n",
        json!({"type": "int64"}),
        json!({"from_input": "n"}),
    )]);
    child["inputs"] = json!({"n": {"type": "int64"}});
    let run = w.graph(vec![json!({"id": "call",
        "call": {"definition": child, "job": "main", "foreach": {"field": "all", "item": "n"}},
        "bindings": {"all": {"literal": [1, 2]}}})]);
    let kids = w.view(&run).run.children;
    (run, kids.into_iter().map(|c| c.run_id).collect())
}

#[test]
fn child_runs_are_deleted_only_with_the_run_that_called_them() {
    let mut w = World::new();
    let (run, kids) = with_children(&mut w);
    w.done(&kids[0], "item", json!({}));
    assert_eq!(refusal(w.engine().delete_run(&kids[0])), Refusal::ChildRun);
    assert_eq!(refusal(w.engine().delete_run(&run)), Refusal::RunOpen);
    w.done(&kids[1], "item", json!({}));
    assert_eq!(refusal(w.engine().delete_run(&kids[0])), Refusal::ChildRun);
    let mut deleted = w.engine().delete_run(&run).expect("delete");
    deleted.sort();
    let mut all = [vec![run], kids].concat();
    all.sort();
    assert_eq!(deleted, all);
    assert!(w.disk.entries.is_empty(), "{:?}", w.disk.entries.keys());
}

#[test]
fn old_finished_runs_are_deleted_and_open_or_newer_ones_stay() {
    let mut w = World::new();
    let (old, kids) = with_children(&mut w);
    for kid in &kids {
        w.done(kid, "item", json!({}));
    }
    let open = w.graph(vec![plain("a")]);
    let newer = w.graph(vec![plain("a")]);
    w.done(&newer, "a", json!({}));
    let cutoff = w.view(&old).run.finished_at.expect("finished");
    let none_kept = BTreeSet::new();
    let none = w.engine().delete_finished_before(cutoff - 1, &none_kept);
    assert_eq!(none, Ok(vec![]));
    let deleted = w
        .engine()
        .delete_finished_before(cutoff, &none_kept)
        .expect("delete");
    assert_eq!(deleted.len(), 3);
    assert!(deleted.contains(&old));
    let left = load_all(&w.disk).expect("read");
    let mut ids: Vec<String> = left.runs.into_iter().map(|v| v.run.run_id).collect();
    ids.sort();
    let mut expected = vec![open, newer];
    expected.sort();
    assert_eq!(ids, expected);
}

#[test]
fn an_old_run_stays_while_its_request_key_is_needed() {
    let mut w = World::new();
    let definition = one_job(vec![plain("a")]);
    let submitted = w.engine().submit(&definition, &Value::Null, Some("key"));
    let submitted = submitted.expect("submitted").run_id;
    w.done(&submitted, "a", json!({}));
    let cutoff = w.view(&submitted).run.finished_at.expect("finished");
    let needed = BTreeSet::from(["key".to_string()]);
    let kept = w.engine().delete_finished_before(cutoff, &needed);
    assert_eq!(kept, Ok(vec![]));
    let other = BTreeSet::from(["other".to_string()]);
    let deleted = w.engine().delete_finished_before(cutoff, &other);
    assert_eq!(deleted, Ok(vec![submitted]));
}

#[test]
fn a_slot_whose_task_run_record_is_gone_is_not_reopened() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("b")]);
    w.fail(&run, "a");
    let task_run = w.task_run(&run, "a");
    w.tasks.runs.borrow_mut().remove(&task_run);
    let before = w.disk.entries.clone();
    assert_eq!(refusal(w.retry(&run, "a")), Refusal::TaskRunGone);
    assert_eq!(w.disk.entries, before);
}

fn assert_failed_for_a_gone_record(w: &mut World, run: &str, slot: &str, task_run: &str) {
    let rec = w.slot(run, slot);
    assert_eq!(rec.state, SlotState::Failed);
    let error = rec.error.expect("a reason");
    assert_eq!(error.stage, "persistence");
    assert!(error.message.contains(task_run), "{}", error.message);
}

/// 기록이 있음을 확인한 뒤 새 회차를 열기 전에 정리가 그 기록을 지운다.
#[test]
fn a_slot_whose_task_run_record_vanishes_during_a_retry_fails() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("other")]);
    w.fail(&run, "a");
    let task_run = w.task_run(&run, "a");
    w.tasks.vanish_on_retry.set(true);
    let mut report = Report::default();
    let retried = w.engine().retry_slot(&run, "a", &Map::new(), &mut report);
    assert_eq!(refusal(retried), Refusal::TaskRunGone);
    assert_eq!(report.errors, []);
    assert_failed_for_a_gone_record(&mut w, &run, "a", &task_run);
    // 자리가 남지 않으므로 다른 자리가 끝나면 실행도 끝난다.
    let report = w.done(&run, "other", json!({}));
    assert_eq!(report.finished_runs, [run]);
}

#[test]
fn a_reopened_slot_whose_task_run_record_is_deleted_fails_at_the_next_reconcile() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("other")]);
    w.fail(&run, "a");
    w.retry(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    let task_run = w.task_run(&run, "a");
    w.tasks.runs.borrow_mut().remove(&task_run);
    assert_eq!(w.reconcile().errors, []);
    assert_failed_for_a_gone_record(&mut w, &run, "a", &task_run);
    let again = w.reconcile();
    assert_eq!((again.written, again.errors), (0, vec![]));
    assert_eq!(refusal(w.retry(&run, "a")), Refusal::TaskRunGone);
}

/// 기록이 없다고 확인하지 못했으면 자리를 끝내지 않는다.
#[test]
fn a_slot_stays_requested_while_the_task_side_does_not_answer() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), plain("other")]);
    w.fail(&run, "a");
    w.retry(&run, "a").expect("retry");
    w.tasks.down.set(true);
    assert!(!w.reconcile().errors.is_empty());
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
}

#[test]
fn the_caller_chooses_the_run_id_and_who_submitted() {
    let mut w = World::new();
    let start = |w: &mut World| {
        let prepared = Prepared::read(&one_job(vec![plain("a")]), &Value::Null, &w.tasks);
        let options = StartOptions {
            run_id: Some("chosen".into()),
            request_key: Some("k".into()),
            created_by_surface: Some(7),
            ..Default::default()
        };
        w.engine().start(prepared.expect("prepare"), options)
    };
    assert_eq!(start(&mut w).expect("start").run_id, "chosen");
    let record = w.view("chosen").run;
    assert_eq!(record.created_by_surface, Some(7));
    assert_eq!(record.request_key.as_deref(), Some("k"));
    let before = w.disk.entries.clone();
    assert!(matches!(start(&mut w), Err(Error::Definition(_))));
    assert_eq!(w.disk.entries, before);
}

#[test]
fn preparing_reports_unfilled_inputs_and_records_no_run() {
    let mut definition = one_job(vec![takes(
        "a",
        "n",
        json!({"type": "int64"}),
        json!({"from_input": "n"}),
    )]);
    definition["inputs"] = json!({"n": {"type": "int64"}});
    let w = World::new();
    let read = |inputs: Value| Prepared::read(&definition, &inputs, &w.tasks).expect("prepare");
    assert_eq!(read(json!({})).unfilled().collect::<Vec<_>>(), ["n"]);
    assert_eq!(read(json!({"n": 1})).unfilled().count(), 0);
    assert!(w.disk.entries.is_empty());
}

#[test]
fn records_are_read_without_the_engine() {
    let mut w = World::new();
    let (run, kids) = with_children(&mut w);
    let task_run = w.task_run(&kids[0], "item");
    assert_eq!(
        slot_of(&w.disk, &task_run),
        Ok(Some((kids[0].clone(), "item".into())))
    );
    assert_eq!(slot_of(&w.disk, "r-none"), Ok(None));
    let task = w.tasks.contents.borrow().keys().next().cloned();
    let users = runs_using_task(&w.disk, &task.expect("task")).expect("read");
    assert_eq!(users.len(), 3, "the caller holds the task inside its call");
    assert_eq!(runs_using_task(&w.disk, "task-none"), Ok(vec![]));

    let all = load_all(&w.disk).expect("read");
    assert_eq!(all.runs.len(), 3);
    for view in &all.runs {
        assert_eq!(*view, w.view(&view.run.run_id));
    }
    w.disk
        .entries
        .insert(format!("tasty.workflow.run.{run}"), json!({"format": 0}));
    let all = load_all(&w.disk).expect("read");
    assert_eq!((all.runs.len(), all.unreadable), (2, vec![run]));
    assert!(runs_using_task(&w.disk, "task-none").is_err());
}

#[test]
fn a_stored_task_runs_alone_with_its_input_fields_as_run_inputs() {
    let mut w = World::new();
    let content = json!({"input_schema": object(json!({"n": {"type": "int64"}})),
        "output_schema": {"type": "int64"}});
    let id = w.tasks.save(&content).expect("save");
    let input = TypeSchema::from_json(&content["input_schema"]).expect("schema");
    let definition = single(&id, &input, Some("alone"), false).expect("definition");
    let run = w.submit_with(definition, json!({"n": 3}));
    assert_eq!(w.input(&run, "task"), json!({"n": 3}));
    w.done(&run, "task", json!(4));
    assert_eq!(w.doc(&run, "task")["outputs"]["output"], json!(4));
    assert_eq!(w.view(&run).run.name.as_deref(), Some("alone"));

    let id = w.tasks.save(&json!({})).expect("save");
    let run = w.submit(single(&id, &TypeSchema::unit(), None, false).expect("definition"));
    assert_eq!(w.state(&run, "task"), SlotState::Requested);
    assert!(single(&id, &TypeSchema::json(), None, false).is_err());
}

#[test]
fn preparing_names_the_elements_someone_already_holds() {
    let mut definition = one_job(vec![takes(
        "a",
        "dev",
        json!({"type": "pool_element"}),
        json!({"from_input": "dev"}),
    )]);
    definition["inputs"] = json!({"dev": {"type": "pool_element"}});
    let w = World::new();
    let held = |value: Value| {
        let prepared = Prepared::read(&definition, &json!({ "dev": value }), &w.tasks);
        prepared.expect("prepare").held().expect("held")
    };
    let own = held(json!({"held": {"pool": "phones", "id": "p1"}}));
    assert_eq!(own, [("phones".to_string(), "p1".to_string())]);
    assert_eq!(held(json!({"take": "phones"})), []);
}
