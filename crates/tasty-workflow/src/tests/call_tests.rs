//! 하위 workflow 호출.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

/// 입력 `n` 을 받아 그대로 도는 자리 하나와, 그 출력을 `v` 로 내는 정의.
fn child() -> Value {
    let int = json!({"type": "int64"});
    let mut item = takes("item", "n", int.clone(), json!({"from_input": "n"}));
    item["task"]["output_schema"] = int.clone();
    let mut v = one_job(vec![item]);
    v["inputs"] = json!({ "n": int });
    v["jobs"][0]["result"] = json!({"v": {"from_task": "item"}});
    v
}

fn call(id: &str, extra: Value, bindings: Value) -> Value {
    let mut call = json!({"definition": child(), "job": "main"});
    for (key, value) in extra.as_object().expect("extra") {
        call[key] = value.clone();
    }
    json!({"id": id, "call": call, "bindings": bindings})
}

fn each(extra: Value, items: Value) -> Value {
    let mut foreach = json!({"field": "all", "item": "n"});
    for (key, value) in extra.as_object().expect("extra") {
        foreach[key] = value.clone();
    }
    call(
        "call",
        json!({ "foreach": foreach }),
        json!({"all": {"literal": items}}),
    )
}

fn children(w: &mut World, run: &str) -> Vec<String> {
    let view = w.view(run);
    view.run.children.into_iter().map(|c| c.run_id).collect()
}

fn output(w: &mut World, run: &str) -> Value {
    let rec = w.slot(run, "call");
    rec.output
        .unwrap_or_else(|| panic!("{:?}: {:?}", rec.state, rec.error))
        .value
}

#[test]
fn a_call_runs_a_child_and_hands_its_job_document_on() {
    let mut w = World::new();
    let run = w.graph(vec![
        call("call", json!({}), json!({"n": {"literal": 3}})),
        takes(
            "use",
            "v",
            json!({"type": "int64", "nullable": true}),
            json!({"from_task": "call", "pointer": "/outputs/v"}),
        ),
    ]);
    let kids = children(&mut w, &run);
    assert_eq!(kids.len(), 1);
    assert_eq!(w.input(&kids[0], "item"), json!({"n": 3}));
    assert_eq!(w.state(&run, "call"), SlotState::Requested);
    assert_eq!(
        w.view(&kids[0]).run.parent,
        Some(Parent {
            run_id: run.clone(),
            slot_id: "call".into(),
            round: 1,
            index: 0
        })
    );
    // 하위 실행의 끝, 호출의 결과, 뒤 자리의 키는 한 묶음이다.
    let commits = w.disk.commits;
    w.done(&kids[0], "item", json!(9));
    assert_eq!(w.disk.commits, commits + 2, "the end and the request reply");
    assert_eq!(output(&mut w, &run)["outputs"], json!({"v": 9}));
    assert_eq!(w.input(&run, "use"), json!({"v": 9}));
}

#[test]
fn a_failed_child_fails_the_call() {
    let mut w = World::new();
    let run = w.graph(vec![call("call", json!({}), json!({"n": {"literal": 3}}))]);
    let kid = children(&mut w, &run).remove(0);
    let report = w.fail(&kid, "item");
    let error = w.slot(&run, "call").error.expect("error");
    assert_eq!(error.stage, "call");
    assert!(error.message.contains("job main failed"), "{error:?}");
    assert_eq!(report.finished_runs.len(), 2);
}

#[test]
fn foreach_opens_at_most_the_allowed_number_and_keeps_the_item_order() {
    let mut w = World::new();
    let run = w.graph(vec![each(json!({"concurrency": 2}), json!([10, 20, 30]))]);
    let kids = children(&mut w, &run);
    assert_eq!(kids.len(), 2);
    w.done(&kids[1], "item", json!(21));
    let kids = children(&mut w, &run);
    assert_eq!(kids.len(), 3);
    assert_eq!(w.input(&kids[2], "item"), json!({"n": 30}));
    w.done(&kids[2], "item", json!(31));
    w.done(&kids[0], "item", json!(11));
    let values: Vec<Value> = output(&mut w, &run)
        .as_array()
        .expect("list")
        .iter()
        .map(|d| d["outputs"]["v"].clone())
        .collect();
    assert_eq!(values, [json!(11), json!(21), json!(31)]);
}

#[test]
fn foreach_over_an_empty_list_succeeds_without_a_child() {
    let mut w = World::new();
    let run = w.graph(vec![each(json!({}), json!([]))]);
    assert_eq!(output(&mut w, &run), json!([]));
    assert_eq!(w.view(&run).run.state, RunState::Finished);
}

/// strict 는 하나라도 실패하면 실패하고, settled 는 실패도 데이터로 담는다.
#[test]
fn collect_decides_what_a_failed_item_means() {
    for (collect, outputs) in [
        ("strict", None),
        ("settled", Some(true)),
        ("references", Some(false)),
    ] {
        let mut w = World::new();
        let run = w.graph(vec![each(json!({"collect": collect}), json!([1, 2]))]);
        let kids = children(&mut w, &run);
        w.fail(&kids[0], "item");
        assert_eq!(w.state(&run, "call"), SlotState::Requested, "{collect}");
        w.done(&kids[1], "item", json!(5));
        let Some(has_outputs) = outputs else {
            assert_eq!(w.state(&run, "call"), SlotState::Failed);
            continue;
        };
        let items = output(&mut w, &run);
        assert_eq!(items[0]["state"], "failed");
        assert_eq!(items[0]["run_id"], json!(kids[0]));
        assert_eq!(items[0]["errors"][0]["task_id"], "item");
        assert_eq!(items[1]["state"], "succeeded");
        assert_eq!(items[1].get("outputs").is_some(), has_outputs, "{collect}");
    }
}

fn repeat(max: u32) -> Value {
    json!({"repeat": {"max_iterations": max,
        "until": {"compare": {"path": "/outputs/v", "op": "ge", "value": 3}}}})
}

#[test]
fn repeat_runs_until_its_condition_holds_or_the_limit_is_reached() {
    for (max, ends, exhausted) in [(5, vec![1, 2, 3], false), (2, vec![1, 2], true)] {
        let mut w = World::new();
        let run = w.graph(vec![call(
            "call",
            repeat(max),
            json!({"n": {"literal": 0}}),
        )]);
        for v in &ends {
            let last = children(&mut w, &run).pop().expect("child");
            w.done(&last, "item", json!(v));
        }
        assert_eq!(children(&mut w, &run).len(), ends.len());
        let out = output(&mut w, &run);
        assert_eq!(out["exhausted"], json!(exhausted));
        assert_eq!(out["outputs"]["v"], json!(ends[ends.len() - 1]));
    }
}

/// `previous` 는 두 번째부터 직전 결과를 하위 입력으로 넣는다.
#[test]
fn repeat_hands_the_previous_result_to_the_next_child() {
    let mut definition = child();
    definition["inputs"]["last"] = json!({"type": "json", "optional": true});
    let item = &mut definition["jobs"][0]["graph"]["tasks"][0];
    item["task"]["input_schema"]["fields"]["last"] = json!({"type": "json", "optional": true});
    item["bindings"]["last"] = json!({"from_input": "last"});
    let mut slot = call("call", repeat(5), json!({"n": {"literal": 0}}));
    slot["call"]["definition"] = definition;
    slot["call"]["repeat"]["previous"] = json!("last");
    let mut w = World::new();
    let run = w.graph(vec![slot]);
    let first = children(&mut w, &run).remove(0);
    assert_eq!(w.input(&first, "item"), json!({"n": 0}));
    w.done(&first, "item", json!(1));
    let second = children(&mut w, &run).remove(1);
    assert_eq!(w.input(&second, "item")["last"]["outputs"]["v"], json!(1));
}

/// 호출을 취소하면 하위 실행의 도는 자리는 취소하고, 뒤에 열릴 job 의 자리도 닫는다.
#[test]
fn cancelling_a_call_closes_every_child_and_opens_nothing_more() {
    let mut definition = child();
    definition["jobs"].as_array_mut().expect("jobs").push(
        json!({"id": "cleanup", "needs": ["main"], "start_when": "all_finished",
            "graph": {"tasks": [plain("sweep")]}}),
    );
    let mut inner = call("call", json!({}), json!({"n": {"from_input": "n"}}));
    inner["call"]["definition"] = definition;
    // 두 겹 호출이다.
    let mut middle = one_job(vec![inner]);
    middle["inputs"] = json!({"n": {"type": "int64"}});
    let mut outer = call("call", json!({}), json!({"n": {"literal": 1}}));
    outer["call"]["definition"] = middle;
    let mut w = World::new();
    let run = w.graph(vec![outer, after("next", &["call"])]);
    let kid = children(&mut w, &run).remove(0);
    let grandkid = children(&mut w, &kid).remove(0);

    w.tasks.slow_cancel.set(true);
    w.cancel(&run, "call").expect("cancel");
    assert_eq!(w.state(&run, "call"), SlotState::Cancelled);
    assert_eq!(w.state(&run, "next"), SlotState::Skipped);
    assert_eq!(w.state(&kid, "call"), SlotState::Cancelled);
    assert_eq!(*w.tasks.cancels.borrow(), ["r-0"]);
    assert_eq!(w.state(&grandkid, "item"), SlotState::Requested);

    // 취소가 닿지 않았을 수 있으므로 끝날 때까지 다시 전한다.
    w.reconcile();
    assert_eq!(w.tasks.cancels.borrow().len(), 2);
    w.tasks.end("r-0", TaskRunState::Cancelled, None);
    w.notify("r-0");
    assert_eq!(w.state(&grandkid, "sweep"), SlotState::Cancelled);
    assert_eq!(w.view(&grandkid).run.state, RunState::Finished);
    assert_eq!(w.tasks.requests.get(), 1);
}

#[test]
fn retrying_a_failed_call_opens_new_children() {
    let mut w = World::new();
    let run = w.graph(vec![
        call("call", json!({}), json!({"n": {"literal": 1}})),
        plain("other"),
    ]);
    let first = children(&mut w, &run).remove(0);
    w.fail(&first, "item");
    w.retry(&run, "call").expect("retry");
    let kids = children(&mut w, &run);
    assert_eq!(kids.len(), 2);
    w.done(&kids[1], "item", json!(4));
    assert_eq!(output(&mut w, &run)["outputs"], json!({"v": 4}));
}

#[test]
fn nested_definition_errors_point_into_the_child() {
    let mut root = one_job(vec![call("call", json!({}), json!({"n": {"literal": 1}}))]);
    let at = "/jobs/0/graph/tasks/0/call";
    root["jobs"][0]["graph"]["tasks"][0]["call"]["definition"]["jobs"][0]["needs"] =
        json!(["missing"]);
    let e = World::new().refused(root.clone());
    assert_eq!(e.location, format!("{at}/definition/jobs/0/needs/0"));
    let call = &mut root["jobs"][0]["graph"]["tasks"][0]["call"];
    call["definition"]["jobs"][0]["needs"] = json!([]);
    call["job"] = json!("no_such_job");
    let e = World::new().refused(root);
    assert_eq!(e.location, format!("{at}/job"));
}

/// 호출 자리의 입력은 하위 정의의 입력이다.
#[test]
fn the_input_of_a_call_is_checked_against_the_child_inputs() {
    let e = World::new().refused(one_job(vec![call("call", json!({}), json!({}))]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/n");
    let e = World::new().refused(one_job(vec![each(json!({}), json!(["text"]))]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/all");
    let both = call(
        "call",
        json!({"repeat": repeat(2)["repeat"], "foreach": {"field": "all", "item": "n"}}),
        json!({}),
    );
    let e = World::new().refused(one_job(vec![both]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/call");
}

/// 앞 자리는 그것을 읽는 호출이 도는 동안 다시 돌리지 않는다. 뒤에 여는 하위 실행도 처음 값을 받는다.
#[test]
fn a_producer_is_not_retried_while_a_call_that_read_it_runs() {
    let list = json!({"type": "list", "items": {"type": "int64"}});
    let mut foreach = each(json!({"concurrency": 1}), json!([]));
    foreach["bindings"] = json!({"all": {"one_of": [{"from_task": "x"}, {"from_task": "y"}]}});
    let again = call(
        "again",
        repeat(2),
        json!({"n": {"one_of": [{"from_task": "p"}, {"from_task": "q"}]}}),
    );
    let mut w = World::new();
    let run = w.graph(vec![
        gives("x", list.clone()),
        gives("y", list),
        gives("p", json!({"type": "int64"})),
        gives("q", json!({"type": "int64"})),
        foreach,
        again,
    ]);
    w.fail(&run, "x");
    w.fail(&run, "p");
    w.done(&run, "y", json!([1, 2]));
    w.done(&run, "q", json!(7));
    for (retried, reader) in [("x", "call"), ("p", "again")] {
        let refused = w.retry(&run, retried).expect_err("refused");
        let Error::Refused { reason, detail } = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(reason, Refusal::SlotState);
        assert!(detail.contains(reader), "{detail}");
        assert_eq!(w.state(&run, retried), SlotState::Failed);
    }
    w.reconcile();
    for (slot, second) in [("call", 2), ("again", 7)] {
        let of = |w: &mut World| -> Vec<String> {
            let kids = w.view(&run).run.children.into_iter();
            kids.filter(|c| c.slot_id == slot)
                .map(|c| c.run_id)
                .collect()
        };
        assert_eq!(w.state(&run, slot), SlotState::Requested, "{slot}");
        let first = of(&mut w).remove(0);
        w.done(&first, "item", json!(0));
        let kids = of(&mut w);
        assert_eq!(kids.len(), 2, "{slot}");
        assert_eq!(w.input(&kids[1], "item"), json!({ "n": second }), "{slot}");
    }
}

/// 취소한 호출의 하위 실행이 끝나기 전에는 새 회차를 열지 않는다. 두 겹 아래의 실행도 본다.
#[test]
fn a_call_is_not_retried_while_a_child_of_its_last_round_is_open() {
    let mut middle = one_job(vec![call(
        "call",
        json!({}),
        json!({"n": {"from_input": "n"}}),
    )]);
    middle["inputs"] = json!({"n": {"type": "int64"}});
    let mut outer = call("call", json!({}), json!({"n": {"literal": 1}}));
    outer["call"]["definition"] = middle;
    let mut w = World::new();
    let run = w.graph(vec![outer, plain("other")]);
    w.tasks.slow_cancel.set(true);
    w.cancel(&run, "call").expect("cancel");
    let kid = children(&mut w, &run).remove(0);
    let grandkid = children(&mut w, &kid).remove(0);
    assert_eq!(w.view(&kid).run.state, RunState::Finished);

    let refused = w.retry(&run, "call").expect_err("refused");
    let Error::Refused { detail, .. } = refused else {
        panic!("{refused:?}");
    };
    assert!(detail.contains(&grandkid), "{detail}");
    assert_eq!(children(&mut w, &run).len(), 1);

    let item = w.task_run(&grandkid, "item");
    w.tasks.end(&item, TaskRunState::Cancelled, None);
    w.notify(&item);
    w.retry(&run, "call").expect("retry");
    assert_eq!(children(&mut w, &run).len(), 2);
}

/// 하위 실행을 더한 기록이 저장 상한을 넘으면 호출만 실패한다. 앞 자리의 끝은 적힌다.
#[test]
fn children_that_do_not_fit_in_one_record_fail_the_call() {
    let slots = |n: usize| {
        let mut call = each(json!({}), json!(vec![1; n]));
        call["depends_on"] = json!(["first"]);
        vec![plain("first"), call]
    };
    let mut w = World::new();
    w.disk.entry_max = 8000;
    let run = w.graph(slots(200));
    let report = w.done(&run, "first", json!({}));
    assert_eq!(report.errors, []);
    assert_eq!(w.state(&run, "first"), SlotState::Succeeded);
    let error = w.slot(&run, "call").error.expect("error");
    assert_eq!(error.stage, "call");
    assert!(error.message.contains("one record holds"), "{error:?}");
    assert!(children(&mut w, &run).is_empty());
    assert_eq!(w.view(&run).run.state, RunState::Finished);
    assert_eq!(w.tasks.requests.get(), 1);

    let run = w.graph(slots(3));
    w.done(&run, "first", json!({}));
    assert_eq!(children(&mut w, &run).len(), 3);
}

/// 하위 실행 하나의 기록이 상한을 넘어도 같다.
#[test]
fn a_child_that_does_not_fit_in_one_record_fails_the_call() {
    let text = json!({"type": "string"});
    let mut call = call("call", json!({}), json!({}));
    let mut item = takes("item", "n", text.clone(), json!({"from_input": "n"}));
    item["task"]["output_schema"] = text.clone();
    call["call"]["definition"]["jobs"][0]["graph"]["tasks"][0] = item;
    call["call"]["definition"]["inputs"] = json!({ "n": text });
    call["bindings"] = json!({"n": {"from_task": "first"}});
    let mut w = World::new();
    w.disk.entry_max = 6000;
    let run = w.graph(vec![gives("first", json!({"type": "string"})), call]);
    w.done(&run, "first", json!("x".repeat(5400)));
    assert_eq!(w.state(&run, "first"), SlotState::Succeeded);
    let rec = w.slot(&run, "call");
    let error = rec.error.expect("error");
    assert!(
        error.message.contains("the child workflow run takes"),
        "{error:?}"
    );
    assert!(children(&mut w, &run).is_empty());
}

/// 직전 결과를 받을 입력의 타입은 제출할 때 본다.
#[test]
fn the_previous_result_must_fit_the_input_that_receives_it() {
    let with = |name: &str| {
        let mut slot = call("call", repeat(2), json!({"n": {"literal": 0}}));
        slot["call"]["repeat"]["previous"] = json!(name);
        one_job(vec![slot])
    };
    for name in ["n", "missing"] {
        let e = World::new().refused(with(name));
        assert_eq!(e.location, "/jobs/0/graph/tasks/0/call/repeat/previous");
    }
}
