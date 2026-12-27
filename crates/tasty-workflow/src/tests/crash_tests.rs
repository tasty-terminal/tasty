//! 요청이 두 번 돌지 않는지 — 쓰기 사이에 멈추고, 답을 잃고, 같은 종결을 여러 번 받는다.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn chain() -> Value {
    one_job(vec![plain("a"), after("b", &["a"])])
}

/// 요청이 닿기 전에 멈춘 실행: 자리에는 키만 있다.
fn before_request(definition: Value) -> (World, String) {
    let mut w = World::new();
    w.tasks.refuse_requests.set(true);
    let submitted = w
        .engine()
        .submit(&definition, &Value::Null, None)
        .expect("submit");
    assert_eq!(submitted.report.errors.len(), 1);
    w.tasks.refuse_requests.set(false);
    assert_eq!(w.state(&submitted.run_id, "a"), SlotState::Requesting);
    (w, submitted.run_id)
}

/// 요청은 닿았지만 실행 id 를 적지 못하고 멈춘 실행.
fn after_request(definition: Value) -> (World, String) {
    let mut w = World::new();
    w.disk.left = Some(1);
    let submitted = w
        .engine()
        .submit(&definition, &Value::Null, None)
        .expect("submit");
    assert_eq!(submitted.report.errors.len(), 1);
    w.disk.left = None;
    assert_eq!(w.state(&submitted.run_id, "a"), SlotState::Requesting);
    assert_eq!(w.tasks.runs.borrow().len(), 1);
    (w, submitted.run_id)
}

fn key(w: &mut World, run: &str, slot: &str) -> String {
    w.slot(run, slot).request_key.expect("request key")
}

#[test]
fn a_submission_that_cannot_be_written_leaves_nothing_and_requests_nothing() {
    let mut w = World::new();
    w.disk.left = Some(0);
    let e = w
        .engine()
        .submit(&chain(), &Value::Null, None)
        .expect_err("stopped");
    assert_eq!(e, Error::Store("stopped".into()));
    assert!(w.disk.entries.is_empty());
    assert_eq!(w.tasks.requests.get(), 0);
}

/// 키를 적고 요청하기 전에 꺼졌다. 같은 키로 조회하고, 없으므로 같은 키로 요청한다.
#[test]
fn a_stored_key_without_a_run_is_requested_with_the_same_key() {
    let (mut w, run) = before_request(chain());
    let stored = key(&mut w, &run, "a");
    assert_eq!(w.reconcile().errors, []);
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    assert_eq!(key(&mut w, &run, "a"), stored);
    let runs = w.tasks.runs.borrow();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs["r-0"].key, stored);
}

/// 요청이 닿고 실행 id 를 적기 전에 꺼졌다. 같은 키로 그 실행을 찾고 다시 요청하지 않는다.
#[test]
fn a_run_made_before_the_stop_is_found_by_its_key_and_not_requested_again() {
    let (mut w, run) = after_request(chain());
    assert_eq!(w.reconcile().errors, []);
    assert_eq!(w.task_run(&run, "a"), "r-0");
    assert_eq!(w.tasks.requests.get(), 1);
    w.check_indexes();
}

/// 꺼진 사이에 그 실행이 끝났다. 자리를 모르는 알림은 지나갔으므로, 찾은 자리에서 결과까지 읽는다.
#[test]
fn a_run_found_by_its_key_after_it_ended_opens_the_next_slot_at_once() {
    let (mut w, run) = after_request(chain());
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    assert_eq!(w.notify("r-0"), Report::default());
    assert_eq!(w.reconcile().errors, []);
    assert_eq!(w.state(&run, "a"), SlotState::Succeeded);
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
    assert_eq!(w.tasks.requests.get(), 2);
}

/// 답을 잃은 요청도 같다.
#[test]
fn a_lost_reply_is_recovered_by_the_key() {
    let mut w = World::new();
    w.tasks.lose_reply.set(true);
    let submitted = w
        .engine()
        .submit(&chain(), &Value::Null, None)
        .expect("submit");
    assert_eq!(submitted.report.errors[0].slot_id.as_deref(), Some("a"));
    w.tasks.lose_reply.set(false);
    w.reconcile();
    assert_eq!(w.task_run(&submitted.run_id, "a"), "r-0");
    assert_eq!(w.tasks.requests.get(), 1);
}

/// 조회가 실패하면 그대로 두고 다시 조회한다. 없다는 답으로 읽어 새로 요청하지 않는다.
#[test]
fn a_failed_lookup_keeps_the_slot_and_its_key() {
    let (mut w, run) = after_request(chain());
    let stored = key(&mut w, &run, "a");
    w.tasks.find_down.set(true);
    let report = w.reconcile();
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.written, 0);
    assert_eq!(w.state(&run, "a"), SlotState::Requesting);
    assert_eq!(key(&mut w, &run, "a"), stored);
    assert_eq!(w.tasks.requests.get(), 1);
    w.tasks.find_down.set(false);
    w.reconcile();
    assert_eq!(w.task_run(&run, "a"), "r-0");
}

/// 종결 알림을 잃어도 실행 상태를 직접 읽어 잇는다.
#[test]
fn a_lost_notice_is_made_up_by_reading_the_run() {
    let mut w = World::new();
    let run = w.submit(chain());
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    let report = w.reconcile();
    assert_eq!(report.errors, []);
    assert_eq!(w.state(&run, "a"), SlotState::Succeeded);
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
}

/// 종결을 적다가 꺼지면 앞 자리의 결과도 뒤 자리의 키도 남지 않는다. 알림을 다시 받으면 처음부터 한다.
#[test]
fn the_end_of_a_slot_and_the_key_of_the_next_are_written_together() {
    let mut w = World::new();
    let run = w.submit(chain());
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    let before = w.disk.entries.clone();
    w.disk.left = Some(0);
    let e = w.engine().run_finished("r-0").expect_err("stopped");
    assert_eq!(e, Error::Store("stopped".into()));
    assert_eq!(w.disk.entries, before);
    assert_eq!(w.tasks.requests.get(), 1);

    // 한 묶음은 썼지만 요청의 답을 적기 전에 다시 꺼졌다.
    w.disk.left = Some(1);
    w.engine().run_finished("r-0").expect("the end is stored");
    w.disk.left = None;
    assert_eq!(w.state(&run, "a"), SlotState::Succeeded);
    assert_eq!(w.state(&run, "b"), SlotState::Requesting);
    w.notify("r-0");
    w.reconcile();
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
    assert_eq!(w.tasks.runs.borrow().len(), 2);
    assert_eq!(w.tasks.requests.get(), 2);
}

#[test]
fn the_same_end_received_twice_opens_the_next_slot_once() {
    let mut w = World::new();
    let run = w.submit(chain());
    w.done(&run, "a", json!({}));
    let (opened, entries) = (key(&mut w, &run, "b"), w.disk.entries.clone());
    for _ in 0..2 {
        let again = w.notify("r-0");
        assert_eq!(again, Report::default());
    }
    w.reconcile();
    assert_eq!(key(&mut w, &run, "b"), opened);
    assert_eq!(w.disk.entries, entries);
    assert_eq!(w.tasks.requests.get(), 2);
}

#[test]
fn a_notice_that_belongs_to_no_slot_is_ignored() {
    let mut w = World::new();
    assert_eq!(w.notify("r-unknown"), Report::default());
}

/// 상태를 읽지 못하면 오류로 알린다. 호출한 쪽이 알림을 지우지 않고 다시 전한다.
#[test]
fn an_unreadable_end_is_an_error_and_changes_nothing() {
    let mut w = World::new();
    let run = w.submit(chain());
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    w.tasks.down.set(true);
    w.engine().run_finished("r-0").expect_err("task side down");
    w.tasks.down.set(false);
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    w.notify("r-0");
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
}

/// 요청이 닿았는지 모르는 자리의 취소: 실행이 있으면 그 실행을 취소한다.
#[test]
fn cancelling_a_requesting_slot_cancels_the_run_that_was_made() {
    let (mut w, run) = after_request(chain());
    w.cancel(&run, "a").expect("cancel");
    assert_eq!(*w.tasks.cancels.borrow(), ["r-0"]);
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Cancelled);
    assert_eq!(a.task_run.as_deref(), Some("r-0"));
    assert_eq!(a.cancel_cause, Some(CancelCause::Requested));
    w.check_indexes();
}

/// 실행이 없으면 자리만 취소로 끝내고, 뒤늦게 요청하지 않는다.
#[test]
fn cancelling_a_requesting_slot_without_a_run_ends_only_the_slot() {
    let (mut w, run) = before_request(chain());
    w.cancel(&run, "a").expect("cancel");
    let a = w.slot(&run, "a");
    assert_eq!(a.state, SlotState::Cancelled);
    assert_eq!(a.cancel_cause, Some(CancelCause::Requested));
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    w.reconcile();
    assert_eq!(w.tasks.requests.get(), 0);
}

#[test]
fn a_cancel_whose_lookup_fails_leaves_the_slot_open() {
    let (mut w, run) = after_request(chain());
    w.tasks.find_down.set(true);
    w.cancel(&run, "a").expect_err("cannot look up");
    assert_eq!(w.state(&run, "a"), SlotState::Requesting);
    assert!(w.tasks.cancels.borrow().is_empty());
}

/// 갈래, 대신할 자리, 하위 실행, 요소 넘기기가 모두 든 정의.
fn everything() -> Value {
    let tree = || json!({"input_schema": object(json!({"tree": {"type": "pool_element", "pool": "trees"}}))});
    let mut call = json!({"id": "call", "depends_on": ["build"], "call": {
        "definition": one_job(vec![takes("item", "n", json!({"type": "int64"}), json!({"from_input": "n"}))]),
        "job": "main", "foreach": {"field": "all", "item": "n"}}});
    call["call"]["definition"]["inputs"] = json!({"n": {"type": "int64"}});
    call["bindings"] = json!({"all": {"literal": [1, 2, 3]}});
    json!({"contract_version": 2, "local": true, "jobs": [
        {"id": "work", "graph": {"tasks": [
            slot("assign", tree(), json!({"bindings": {"tree": {"take": "trees"}},
                "transitions": {"cases": [
                    {"when": {"compare": {"path": "/go", "op": "eq", "value": true}}, "to": ["build"]}],
                    "otherwise": ["stop"]}})),
            slot("build", tree(), json!({"bindings":
                {"tree": {"from_task": "assign", "read": "element", "pointer": "/tree"}}})),
            plain("stop"),
            call]}},
        {"id": "last", "needs": ["work"], "graph": {"tasks": [plain("end")]}}]})
}

fn everything_typed() -> Value {
    let mut v = everything();
    v["jobs"][0]["graph"]["tasks"][0]["task"]["output_schema"] =
        object(json!({"go": {"type": "boolean"}}));
    v
}

/// 도는 실행을 모두 성공시키고 알린다. 알림이 실패하면 남겨 두고 돌려준다.
fn end_all(w: &mut World) -> Vec<String> {
    let running: Vec<String> = w
        .tasks
        .runs
        .borrow()
        .iter()
        .filter(|(_, r)| r.report.state == TaskRunState::Running)
        .map(|(id, _)| id.clone())
        .collect();
    let mut kept = Vec::new();
    for id in running {
        w.tasks
            .end(&id, TaskRunState::Succeeded, Some(json!({"go": true})));
        if w.engine().run_finished(&id).is_err() {
            kept.push(id);
        }
    }
    kept
}

/// 자리마다의 마지막 상태. 하위 실행의 자리도 센다.
fn outcome(w: &World) -> BTreeMap<String, usize> {
    let mut seen = BTreeMap::new();
    for (key, value) in &w.disk.entries {
        if key.starts_with("tasty.workflow.node.") {
            let slot = format!("{} {}", value["slot_id"], value["state"]);
            *seen.entry(slot).or_default() += 1;
        }
    }
    seen
}

/// `stop` 번째 쓰기에서 멈췄다가 다시 켠다. 멈춘 뒤에 남은 알림은 두 번 전한다.
fn run_through(stop: Option<usize>) -> World {
    let mut w = World::new();
    w.disk.left = stop;
    if w.engine()
        .submit(&everything_typed(), &Value::Null, None)
        .is_err()
    {
        w.disk.left = None;
        w.submit(everything_typed());
    }
    for _ in 0..20 {
        let kept = end_all(&mut w);
        if w.disk.left == Some(0) {
            w.disk.left = None;
            w.reconcile();
        }
        for id in kept.iter().chain(&kept) {
            w.notify(id);
        }
    }
    w.reconcile();
    w
}

/// 어느 쓰기에서 멈춰도 끝은 같고, task 실행은 자리마다 하나다.
#[test]
fn stopping_at_any_write_ends_the_same_and_runs_each_slot_once() {
    let whole = run_through(None);
    let expected = outcome(&whole);
    assert_eq!(expected["\"end\" \"succeeded\""], 1);
    assert_eq!(expected["\"item\" \"succeeded\""], 3);
    assert_eq!(whole.tasks.runs.borrow().len(), 6);
    assert!(whole.disk.commits > 8, "{}", whole.disk.commits);
    for stop in 0..whole.disk.commits {
        let mut w = run_through(Some(stop));
        assert_eq!(outcome(&w), expected, "stopped at write {stop}");
        assert_eq!(w.tasks.runs.borrow().len(), 6, "stopped at write {stop}");
        w.check_indexes();
        assert!(
            !w.disk.entries.keys().any(|k| k.contains(".release.")),
            "stopped at write {stop}"
        );
    }
}

/// 닿지 않은 요청이 남은 자리의 앞 자리는 다시 돌리지 않는다. 그 요청은 열 때 정한 입력으로 다시 간다.
#[test]
fn a_producer_is_not_retried_while_a_request_that_read_it_is_unsettled() {
    let mut w = World::new();
    let run = w.graph(vec![
        plain("x"),
        plain("y"),
        takes(
            "use",
            "v",
            json!({"type": "json"}),
            json!({"one_of": [{"from_task": "x"}, {"from_task": "y"}]}),
        ),
    ]);
    w.fail(&run, "x");
    let y = w.task_run(&run, "y");
    w.tasks
        .end(&y, TaskRunState::Succeeded, Some(json!("from y")));
    w.tasks.refuse_requests.set(true);
    assert_eq!(w.notify(&y).errors.len(), 1);
    assert_eq!(w.state(&run, "use"), SlotState::Requesting);
    w.tasks.refuse_requests.set(false);
    w.tasks.find_down.set(true);
    let refused = w.retry(&run, "x").expect_err("refused");
    let Error::Refused { reason, .. } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(reason, Refusal::SlotState);
    assert_eq!(w.state(&run, "x"), SlotState::Failed);
    w.tasks.find_down.set(false);
    assert_eq!(w.reconcile().errors, []);
    assert_eq!(w.input(&run, "use"), json!({"v": "from y"}));
}
