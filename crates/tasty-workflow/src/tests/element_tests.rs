//! 풀 요소 — 받기, 넘기기, 회수.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn tree() -> Value {
    json!({"input_schema": object(json!({"tree": {"type": "pool_element", "pool": "trees"}}))})
}

fn element_slot(id: &str, binding: Value) -> Value {
    slot(id, tree(), json!({"bindings": {"tree": binding}}))
}

fn taker(id: &str) -> Value {
    element_slot(id, json!({"take": "trees"}))
}

fn receiver(id: &str, from: &str) -> Value {
    element_slot(
        id,
        json!({"from_task": from, "read": "element", "pointer": "/tree"}),
    )
}

fn handover(task_run: &str) -> ElementFrom {
    ElementFrom::Handover {
        task_run: task_run.into(),
        field: "tree".into(),
    }
}

#[test]
fn an_element_moves_along_a_chain_and_only_kept_fields_stay_out_of_the_pool() {
    let mut w = World::new();
    let run = w.local_graph(vec![
        taker("assign"),
        receiver("build", "assign"),
        receiver("clean", "build"),
    ]);
    for slot in ["assign", "build", "clean"] {
        w.done(&run, slot, json!({}));
        // 받는 실행이 만들어졌으므로 넘긴 자리는 더 쥐고 있지 않다.
        assert_eq!(w.slot(&run, slot).elements, Vec::<String>::new(), "{slot}");
    }
    let runs = w.tasks.runs.borrow();
    assert_eq!(
        runs["r-0"].elements["tree"],
        ElementFrom::Take {
            pool: "trees".into(),
            input: None
        }
    );
    assert_eq!(runs["r-1"].elements["tree"], handover("r-0"));
    assert_eq!(runs["r-2"].elements["tree"], handover("r-1"));
    // 마지막 자리의 요소는 받을 자리가 없으므로 끝나면 풀로 돌아간다.
    let keep: Vec<&[String]> = runs.values().map(|r| r.keep.as_slice()).collect();
    assert_eq!(
        keep,
        [&["tree".to_string()][..], &["tree".to_string()], &[]]
    );
    // 요소는 일반 입력에 들지 않는다.
    assert_eq!(runs["r-1"].request["input"], json!({}));
    // 받은 실행이 끝날 때마다 앞 실행에 남은 것이 없는지 회수로 확인한다. 마지막 실행의 것은 부르지 않는다.
    assert_eq!(*w.tasks.releases.borrow(), [tree_of("r-0"), tree_of("r-1")]);
}

fn tree_of(task_run: &str) -> (String, String) {
    (task_run.into(), "tree".into())
}

/// 받는 실행이 요소를 넘겨받기 전에 실패했으면 요소는 앞 실행에 남아 있다. 그 실행이 끝나면 회수한다.
#[test]
fn an_element_left_behind_by_a_receiver_that_never_took_it_is_released() {
    let mut w = World::new();
    let run = w.local_graph(vec![
        taker("assign"),
        receiver("build", "assign"),
        plain("other"),
    ]);
    w.done(&run, "assign", json!({}));
    assert_eq!(w.tasks.releases.borrow().len(), 0);
    w.fail(&run, "build");
    assert_eq!(*w.tasks.releases.borrow(), [tree_of("r-0")]);
    w.reconcile();
    assert_eq!(w.tasks.releases.borrow().len(), 1);
}

/// 결과를 알 수 없던 실행을 재시도해도, 끝나면 앞 실행의 요소를 회수한다.
#[test]
fn a_receiver_retried_from_unknown_still_releases_what_it_left() {
    let mut w = World::new();
    let run = w.local_graph(vec![taker("assign"), receiver("build", "assign")]);
    w.done(&run, "assign", json!({}));
    let build = w.task_run(&run, "build");
    w.tasks.end(&build, TaskRunState::Unknown, None);
    w.notify(&build);
    assert_eq!(w.state(&run, "build"), SlotState::Unknown);
    w.engine().retry_slot(&run, "build").expect("retry");
    w.fail(&run, "build");
    assert_eq!(*w.tasks.releases.borrow(), [tree_of("r-0")]);
}

/// 받을 자리가 다른 앞 자리를 기다리는 동안 요소는 앞 실행이 쥔다. 그 자리가 돌지 않게 되면 회수한다.
#[test]
fn an_element_is_released_when_its_receiver_will_not_run() {
    let mut w = World::new();
    let mut build = receiver("build", "assign");
    build["depends_on"] = json!(["check"]);
    let run = w.local_graph(vec![taker("assign"), plain("check"), build]);
    w.done(&run, "assign", json!({}));
    assert_eq!(w.slot(&run, "assign").elements, ["tree"]);
    assert!(w.tasks.releases.borrow().is_empty());
    w.fail(&run, "check");
    assert_eq!(w.state(&run, "build"), SlotState::Skipped);
    assert_eq!(
        *w.tasks.releases.borrow(),
        [("r-0".to_string(), "tree".to_string())]
    );
    assert_eq!(w.slot(&run, "assign").elements, [""; 0]);
    w.reconcile();
    assert_eq!(w.tasks.releases.borrow().len(), 1);
}

/// 받을 자리가 먼저 끝나 있으면 앞 실행이 성공하자마자 회수한다.
#[test]
fn an_element_whose_receiver_was_cancelled_first_is_released_on_success() {
    let mut w = World::new();
    let run = w.local_graph(vec![taker("assign"), receiver("build", "assign")]);
    w.engine().cancel_slot(&run, "build").expect("cancel");
    w.done(&run, "assign", json!({}));
    assert_eq!(w.tasks.releases.borrow().len(), 1);
}

/// 회수를 전하지 못하면 실행이 끝난 뒤에도 남아 다시 전한다.
#[test]
fn a_release_that_did_not_arrive_is_sent_again_after_the_run_has_finished() {
    let mut w = World::new();
    let run = w.local_graph(vec![taker("assign"), receiver("build", "assign")]);
    w.engine().cancel_slot(&run, "build").expect("cancel");
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    // 결과와 회수 기록을 쓴 묶음 뒤에 멈춘다. 전하고도 기록을 지우지 못한다.
    w.disk.left = Some(1);
    let report = w.engine().run_finished("r-0").expect("stored");
    assert_eq!(report.errors.len(), 1);
    w.disk.left = None;
    assert_eq!(w.view(&run).run.state, RunState::Finished);
    w.reconcile();
    // 여러 번 받아도 같으므로 다시 전하는 것은 괜찮다.
    assert_eq!(w.tasks.releases.borrow().len(), 2);
    assert_eq!(w.reconcile().written, 0);
    assert_eq!(w.tasks.releases.borrow().len(), 2);
}

/// 실행은 성공했지만 경로를 고르지 못한 자리의 요소도 회수한다.
#[test]
fn an_element_is_released_when_the_route_fails() {
    let mut w = World::new();
    let mut assign = taker("assign");
    assign["task"]["output_schema"] = object(json!({"n": {"type": "int64", "optional": true}}));
    assign["transitions"] = json!({"cases": [
        {"when": {"compare": {"path": "/n", "op": "eq", "value": 1}}, "to": ["build"]}],
        "no_match": "finish"});
    let run = w.local_graph(vec![assign, receiver("build", "assign")]);
    w.done(&run, "assign", json!({}));
    assert_eq!(w.state(&run, "assign"), SlotState::Failed);
    assert_eq!(w.tasks.releases.borrow().len(), 1);
}

#[test]
fn an_element_that_two_slots_receive_is_rejected() {
    let e = World::new().refused(one_job(vec![
        taker("assign"),
        receiver("build", "assign"),
        receiver("lint", "assign"),
    ]));
    assert!(e.message.contains("one task at a time"), "{}", e.message);
    assert!(
        e.message.contains("build") && e.message.contains("lint"),
        "{}",
        e.message
    );
}

#[test]
fn an_element_is_received_only_from_a_slot_that_has_that_element_input() {
    let e = World::new().refused(one_job(vec![plain("other"), receiver("build", "other")]));
    assert!(
        e.message
            .contains("task other has no pool element input to hand on"),
        "{}",
        e.message
    );
    let mut other = receiver("build", "assign");
    other["bindings"]["tree"]["pointer"] = json!("/other");
    let e = World::new().refused(one_job(vec![taker("assign"), other]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/1/bindings/tree/pointer");
}

#[test]
fn an_element_input_needs_an_element_source() {
    for (binding, expected) in [
        (
            json!({"literal": "/x"}),
            "a pool element input is filled by",
        ),
        (
            json!({"take": "gpus"}),
            "the input takes an element of pool 'trees' but 'take' names pool 'gpus'",
        ),
        (
            json!({"from_task": "assign", "pointer": "/tree"}),
            "a pool element comes from another task as",
        ),
    ] {
        let e = World::new().refused(one_job(vec![
            taker("assign"),
            element_slot("build", binding),
        ]));
        assert!(e.message.contains(expected), "{}", e.message);
    }
    let e = World::new().refused(one_job(vec![takes(
        "other",
        "n",
        json!({"type": "string"}),
        json!({"take": "trees"}),
    )]));
    assert!(
        e.message
            .contains("'take' fills an input field of type pool_element"),
        "{}",
        e.message
    );
}

/// 실행 입력으로 받은 요소의 출처는 그 자리의 요청으로 그대로 간다.
#[test]
fn a_run_input_supplies_the_source_of_an_element() {
    let definition = || {
        let mut v = one_job(vec![element_slot("build", json!({"from_input": "where"}))]);
        v["inputs"] = json!({"where": {"type": "pool_element", "pool": "trees"}});
        v
    };
    let mut w = World::new();
    w.submit_with(
        definition(),
        json!({"where": {"held": {"pool": "trees", "id": "t-7"}}}),
    );
    assert_eq!(
        w.tasks.runs.borrow()["r-0"].elements["tree"],
        ElementFrom::Held {
            pool: "trees".into(),
            id: "t-7".into()
        }
    );
    // 출처를 주지 않은 요소 입력도 값을 받지 못한 입력이다.
    let run = w.submit_with(definition(), json!({}));
    assert_eq!(w.state(&run, "build"), SlotState::Pending);
    for wrong in [json!({"where": "t-7"}), json!({"where": {"take": "gpus"}})] {
        let e = w.refused_with(definition(), wrong);
        assert_eq!(e.location, "/inputs/where");
    }
}

/// 회수할 실행의 기록이 지워졌으면 돌려줄 것이 없으므로 다시 전하지 않는다. 답을 못 받은 동안은 남는다.
#[test]
fn a_release_for_a_deleted_task_run_is_given_up() {
    let mut w = World::new();
    let run = w.local_graph(vec![taker("assign"), receiver("build", "assign")]);
    w.engine().cancel_slot(&run, "build").expect("cancel");
    w.tasks.end("r-0", TaskRunState::Succeeded, Some(json!({})));
    w.disk.left = Some(1);
    w.engine().run_finished("r-0").expect("stored");
    w.disk.left = None;
    let waiting = |w: &World| {
        let mut keys = w.disk.entries.keys();
        keys.any(|k| k.starts_with("tasty.workflow.release."))
    };
    w.tasks.down.set(true);
    assert_eq!(w.reconcile().errors.len(), 1);
    assert!(waiting(&w));
    w.tasks.down.set(false);
    w.tasks.runs.borrow_mut().remove("r-0");
    assert_eq!(w.reconcile().errors, []);
    assert!(!waiting(&w));
}
