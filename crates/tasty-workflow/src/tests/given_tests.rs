//! 묶음만 떼어 돌리는 실행 — 밖의 자리는 결과만 받는다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::entrust_tests::entrusted_as_whole;
use super::support::*;
use crate::*;

/// 시험이 자리를 끝내는 방법. 성공이면 그 값을 낸다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum End {
    Yes,
    No,
    Fail,
    Cancel,
}

pub(super) type Ends = BTreeMap<String, End>;

/// 논리값을 내는 자리.
pub(super) fn step(id: &str, wiring: Value) -> Value {
    slot(id, json!({"output_schema": {"type": "boolean"}}), wiring)
}

/// 앞 자리의 값을 `field` 로 읽는 자리.
pub(super) fn reader(id: &str, schema: Value, binding: Value, wiring: Value) -> Value {
    let content = json!({"output_schema": {"type": "boolean"},
        "input_schema": object(json!({"seen": schema}))});
    let mut out = slot(id, content, wiring);
    out["bindings"] = json!({"seen": binding});
    out
}

pub(super) fn routes(yes: &str, no: &str) -> Value {
    let case = |value: bool, to: &str| json!({"when": {"compare": {"op": "eq", "value": value}}, "to": [to]});
    json!({"no_match": "finish", "cases": [case(true, yes), case(false, no)]})
}

pub(super) fn instead(id: &str) -> Value {
    json!({"kind": "fallback", "task": id})
}

/// 묶음의 정의. 밖의 자리는 결과만 받는 자리로 바꾼다.
fn cut(slots: &[Value], bundle: &Bundle) -> Value {
    let kept = |id: &str| bundle.slots.iter().any(|s| s == id) || bundle.outside.contains(id);
    let mut out = Vec::new();
    for slot in slots {
        let id = slot["id"].as_str().expect("id");
        if bundle.slots.iter().any(|s| s == id) {
            let mut inside = slot.clone();
            inside
                .as_object_mut()
                .expect("slot")
                .remove("same_machine_as");
            out.push(inside);
        } else if bundle.outside.contains(id) {
            let cases = slot["transitions"]["cases"].as_array();
            let selects: BTreeSet<&str> = cases
                .into_iter()
                .flatten()
                .flat_map(|c| c["to"].as_array().expect("to"))
                .filter_map(Value::as_str)
                .filter(|id| kept(id))
                .collect();
            let given = json!({"output": {"type": "boolean"}, "selects": selects});
            let mut stub = json!({"id": id, "given": given});
            if slot["on_failure"]["task"].as_str().is_some_and(kept) {
                stub["on_failure"] = slot["on_failure"].clone();
            }
            out.push(stub);
        }
    }
    one_job(out)
}

/// 열린 자리를 정한 대로 모두 끝낸다. 끝낸 것이 있으면 참.
pub(super) fn finish_open(w: &mut World, run: &str, ends: &Ends) -> bool {
    let open: Vec<String> = w
        .view(run)
        .slots
        .into_iter()
        .filter(|(_, r)| r.state == SlotState::Requested)
        .map(|(id, _)| id)
        .collect();
    for id in &open {
        match ends[id] {
            End::Yes => w.done(run, id, json!(true)),
            End::No => w.done(run, id, json!(false)),
            End::Fail => w.fail(run, id),
            End::Cancel => w.stopped(run, id),
        };
    }
    !open.is_empty()
}

fn entrust(w: &mut World, definition: &Value, inputs: &Value) -> String {
    let prepared = Prepared::entrusted(definition, inputs, &w.tasks).expect("entrusted");
    let started = w.engine().start(prepared, StartOptions::default());
    let started = started.expect("start");
    assert_eq!(started.report.errors, []);
    started.run_id
}

/// 자리가 끝난 모양과 받은 입력. 실행마다 다른 회차 id 는 뺀다.
pub(super) fn seen(w: &mut World, run: &str, id: &str) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(m) => {
                m.remove("attempt_id");
                m.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let rec = w.slot(run, id);
    let input = rec.task_run.is_some().then(|| w.input(run, id));
    let mut out = json!({"end": Outcome::of(&rec), "input": input});
    strip(&mut out);
    out
}

/// 자리마다의 끝을 모두 바꿔 가며, 묶음만 떼어 돌려도 한 실행으로 돌린 것과 같은지 본다. `inside` 는 `a` 와 한
/// 묶음이어야 하는 자리다.
fn same_as_whole(slots: Vec<Value>, inside: &[&str]) {
    let definition = one_job(slots.clone());
    let ids: Vec<String> = slots
        .iter()
        .map(|s| s["id"].as_str().expect("id").to_string())
        .collect();
    for n in 0..4usize.pow(ids.len() as u32) {
        let end =
            |i: usize| [End::Yes, End::No, End::Fail, End::Cancel][n / 4usize.pow(i as u32) % 4];
        let ends: Ends = ids.iter().cloned().zip((0..).map(end)).collect();
        let mut whole = World::new();
        let run = whole.submit(local(definition.clone()));
        while finish_open(&mut whole, &run, &ends) {}
        let view = whole.view(&run);
        assert_eq!(view.run.state, RunState::Finished, "{ends:?}");

        let split = bundles(&view.run.jobs[0], &|_| true, &|_, _| false).expect("bundles");
        let bundle = split.iter().find(|b| b.slots[0] == "a").expect("bundle");
        assert_eq!(bundle.slots, inside);
        let part = cut(&slots, bundle);
        let outcome = |id: &String| json!({ id: Outcome::of(&view.slots[id]) });

        // 밖의 결과를 모두 받고 시작한다.
        let mut early = World::new();
        let mut all = json!({});
        for id in &bundle.outside {
            all[id] = outcome(id)[id].clone();
        }
        let first = entrust(&mut early, &part, &all);
        while finish_open(&mut early, &first, &ends) {}

        // 더 나아갈 수 없을 때마다 하나씩 받는다.
        let mut late = World::new();
        let second = entrust(&mut late, &part, &Value::Null);
        while finish_open(&mut late, &second, &ends) {}
        for id in &bundle.outside {
            let report = late.engine().fill(&second, &outcome(id)).expect("fill");
            assert_eq!(report.errors, []);
            while finish_open(&mut late, &second, &ends) {}
        }

        entrusted_as_whole(&definition, &ends, &mut whole, &run);

        for (w, run) in [(&mut early, &first), (&mut late, &second)] {
            assert_eq!(w.view(run).run.state, RunState::Finished, "{ends:?}");
            for id in inside {
                let want = seen(&mut whole, &view.run.run_id, id);
                assert_eq!(seen(w, run, id), want, "{id} {ends:?}");
            }
        }
    }
}

pub(super) fn boolean() -> Value {
    json!({"type": "boolean"})
}

/// `a` → `x`(밖) → `b`(안). 간선의 종류마다 하나씩이다.
#[test]
fn a_value_an_order_and_a_failure_come_from_outside() {
    let a = step("a", json!({}));
    let x = step("x", json!({"depends_on": ["a"]}));
    let with_a = |mut wiring: Value| {
        wiring["same_machine_as"] = json!("a");
        wiring
    };
    let value = reader("b", boolean(), json!({"from_task": "x"}), with_a(json!({})));
    same_as_whole(vec![a.clone(), x.clone(), value], &["a", "b"]);

    let order = step("b", with_a(json!({"depends_on": ["x"]})));
    same_as_whole(vec![a.clone(), x.clone(), order], &["a", "b"]);

    let anyway =
        with_a(json!({"depends_on": ["x"], "on_failure": {"kind": "continue_downstream"}}));
    let c = step("c", json!({"depends_on": ["b"], "same_machine_as": "b"}));
    same_as_whole(vec![a, x, step("b", anyway), c], &["a", "b", "c"]);
}

#[test]
fn a_route_crosses_the_edge_of_a_bundle_both_ways() {
    let after_a = json!({"depends_on": ["a"], "transitions": routes("b", "y")});
    let slots = vec![
        step("a", json!({})),
        step("x", after_a),
        step("b", json!({"same_machine_as": "a"})),
        step("y", json!({})),
    ];
    same_as_whole(slots, &["a", "b"]);

    // 안에서 고르고, 고른 경로가 안에서 만난다.
    let optional = json!({"type": "boolean", "optional": true});
    let slots = vec![
        step("a", json!({"transitions": routes("b", "x")})),
        step("b", json!({"same_machine_as": "a"})),
        step("x", json!({})),
        reader(
            "c",
            optional,
            json!({"one_of": [{"from_task": "b"}, {"from_task": "x"}]}),
            json!({"same_machine_as": "b"}),
        ),
    ];
    same_as_whole(slots, &["a", "b", "c"]);
}

#[test]
fn a_fallback_stands_on_either_side_of_the_edge() {
    let slots = vec![
        step("a", json!({})),
        step(
            "x",
            json!({"depends_on": ["a"], "on_failure": instead("b")}),
        ),
        step("b", json!({"same_machine_as": "a"})),
        step("c", json!({"depends_on": ["x"], "same_machine_as": "a"})),
    ];
    same_as_whole(slots, &["a", "b", "c"]);

    let slots = vec![
        step("a", json!({"on_failure": instead("x")})),
        step("x", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        reader(
            "c",
            boolean(),
            json!({"one_of": [{"from_task": "a"}, {"from_task": "x"}]}),
            json!({"same_machine_as": "a"}),
        ),
    ];
    same_as_whole(slots, &["a", "b", "c"]);

    // 밖의 자리를 밖의 자리가 대신한다.
    let slots = vec![
        step("a", json!({})),
        step(
            "x",
            json!({"depends_on": ["a"], "on_failure": instead("y")}),
        ),
        step("y", json!({})),
        step("b", json!({"depends_on": ["x"], "same_machine_as": "a"})),
    ];
    same_as_whole(slots, &["a", "b"]);
}

/// 논리값을 내는 자리들을 `records_of` 로 읽는 입력.
fn records() -> Value {
    let record = json!({"type": "object", "fields": {
        "task_id": {"type": "string"},
        "state": {"type": "enum", "values": ["succeeded", "failed", "cancelled", "skipped"]},
        "has_output": {"type": "boolean"},
        "output": {"type": "boolean", "optional": true},
        "attempt_id": {"type": "string", "optional": true}}});
    json!({"type": "list", "items": record})
}

#[test]
fn records_mix_tasks_of_both_sides() {
    let slots = vec![
        step("a", json!({})),
        step("x", json!({"depends_on": ["a"]})),
        reader(
            "b",
            records(),
            json!({"records_of": ["a", "x"]}),
            json!({"same_machine_as": "a"}),
        ),
    ];
    same_as_whole(slots, &["a", "b"]);
}

/// `a` 와, 밖의 `x` 의 값을 읽는 `b`.
fn waiting() -> Value {
    let given = json!({"id": "x", "given": {"output": {"type": "int64"}}});
    let b = takes(
        "b",
        "seen",
        json!({"type": "int64"}),
        json!({"from_task": "x"}),
    );
    one_job(vec![plain("a"), given, b])
}

fn gave(value: Value) -> Value {
    json!({"x": {"state": "succeeded", "output": {"value": value}}})
}

fn refusal(result: Result<Report>) -> Refusal {
    match result {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_first_outcome_filled_stays() {
    let mut w = World::new();
    let run = entrust(&mut w, &waiting(), &Value::Null);
    w.done(&run, "a", json!(1));
    w.reconcile();
    assert_eq!(w.state(&run, "x"), SlotState::Pending);
    assert_eq!(w.state(&run, "b"), SlotState::Pending);
    assert_eq!(w.view(&run).run.state, RunState::Open);

    w.engine().fill(&run, &gave(json!(7))).expect("fill");
    assert_eq!(w.input(&run, "b"), json!({"seen": 7}));
    let again = w.engine().fill(&run, &gave(json!(7))).expect("again");
    assert_eq!(again.written, 0);
    for other in [gave(json!(8)), json!({"x": {"state": "failed"}})] {
        let kept = w.engine().fill(&run, &other).expect("kept");
        assert_eq!(kept.written, 0);
    }
    let first = w.slot(&run, "x").output.expect("output");
    assert_eq!(first.value, json!(7));

    w.done(&run, "b", json!(1));
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.jobs["main"].state, JobState::Succeeded);
    let ended = w.engine().fill(&run, &gave(json!(8))).expect("ended");
    assert_eq!(ended, Report::default());
}

/// 채운 것을 쓰지 못하면 자리는 그대로이고, 같은 값을 다시 채우면 된다.
#[test]
fn a_fill_that_was_not_stored_can_be_sent_again() {
    let mut w = World::new();
    let run = entrust(&mut w, &waiting(), &Value::Null);
    w.disk.left = Some(0);
    let lost = w.engine().fill(&run, &gave(json!(7)));
    assert!(matches!(lost, Err(Error::Store(_))), "{lost:?}");
    w.disk.left = None;
    assert_eq!(w.state(&run, "x"), SlotState::Pending);
    w.engine().fill(&run, &gave(json!(7))).expect("fill");
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
}

/// 너무 커서 싣지 못한 출력은 성공으로 적고, 읽는 자리가 입력을 만들지 못해 실패한다.
#[test]
fn a_succeeded_outcome_without_its_output_fails_the_task_that_reads_it() {
    let mut w = World::new();
    let given = json!({"x": {"state": "succeeded"}});
    let run = entrust(&mut w, &waiting(), &given);
    let b = w.slot(&run, "b");
    assert_eq!(b.state, SlotState::Failed);
    assert_eq!(b.error.expect("error").stage, "input");
}

/// 안의 자리가 모두 끝나면 실행도 끝난다. 쓰이지 않는 밖의 자리는 기다리지 않고 job 의 상태에도 들지 않는다.
#[test]
fn a_run_ends_without_the_outcomes_nobody_reads() {
    let mut w = World::new();
    let target = json!({"id": "x", "given": {"output": {"type": "json"}}});
    let a = step("a", json!({"transitions": routes("x", "b")}));
    let run = entrust(&mut w, &one_job(vec![a, target, plain("b")]), &Value::Null);
    w.done(&run, "a", json!(true));
    let view = w.view(&run);
    assert!(view.run.local);
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.jobs["main"].state, JobState::Succeeded);
    assert_eq!(view.slots["x"].state, SlotState::Pending);
}

/// 이미 채운 자리와 함께 와도 아직 모르는 자리는 채운다.
#[test]
fn an_outcome_already_filled_does_not_hold_back_the_others() {
    let mut w = World::new();
    let mut definition = waiting();
    let other = json!({"id": "y", "given": {"output": {"type": "int64"}}});
    let slots = definition["jobs"][0]["graph"]["tasks"].as_array_mut();
    slots.expect("tasks").push(other);
    let run = entrust(&mut w, &definition, &Value::Null);
    w.engine().fill(&run, &gave(json!(7))).expect("fill");
    let mut both = gave(json!(8));
    both["y"] = json!({"state": "succeeded", "output": {"value": 9}});
    w.engine().fill(&run, &both).expect("both");
    let value = |w: &mut World, id: &str| w.slot(&run, id).output.expect("output").value;
    assert_eq!(
        (value(&mut w, "x"), value(&mut w, "y")),
        (json!(7), json!(9))
    );
}

#[test]
fn an_outcome_that_does_not_fit_is_refused_and_nothing_is_filled() {
    let mut w = World::new();
    let select = json!({"id": "y", "given": {"output": {"type": "json"}, "selects": ["b"]}});
    let mut definition = waiting();
    let slots = definition["jobs"][0]["graph"]["tasks"].as_array_mut();
    slots.expect("tasks").push(select);
    let run = entrust(&mut w, &definition, &Value::Null);
    let before = w.disk.entries.clone();
    let route = json!({"matched": [0], "otherwise": false, "selected": ["b"]});
    let wrong = [
        (gave(json!("seven")), "/inputs/x/output"),
        (json!({"x": {"state": "requested"}}), "/inputs/x/state"),
        (json!({"x": {"state": "skipped"}}), "/inputs/x/skip"),
        (
            json!({"x": {"state": "failed", "output": {"value": 1}}}),
            "/inputs/x/output",
        ),
        (json!({"y": {"state": "succeeded"}}), "/inputs/y/route"),
        (
            json!({"y": {"state": "failed", "route": route}}),
            "/inputs/y/route",
        ),
        (json!({"x": {"state": "failed", "why": 1}}), "/inputs/x"),
        (json!({"a": {"state": "failed"}}), "/inputs/a"),
        (json!({"gone": {"state": "failed"}}), "/inputs/gone"),
        (json!([]), "/inputs"),
        // 맞는 것과 함께 와도 하나도 채우지 않는다.
        (
            json!({"x": {"state": "failed"}, "y": {"state": "succeeded"}}),
            "/inputs/y/route",
        ),
    ];
    for (inputs, at) in wrong {
        match w.engine().fill(&run, &inputs) {
            Err(Error::Definition(e)) => assert_eq!(e.location, at, "{}", e.message),
            other => panic!("{inputs} gave {other:?}"),
        }
    }
    assert_eq!(w.disk.entries, before);
}

/// 끝나지 않은 자리를 모두 취소해 실행을 멈춘다. 결과만 받는 자리는 취소를 거절하지만 실행이 끝나는 것을 막지
/// 않는다.
#[test]
fn a_run_stops_when_every_task_of_its_own_is_cancelled() {
    let mut w = World::new();
    let run = entrust(&mut w, &waiting(), &Value::Null);
    for id in ["a", "b", "x"] {
        match w.cancel(&run, id) {
            Err(refused) if id == "x" => {
                assert_eq!(refusal(Err(refused)), Refusal::SlotState);
            }
            told => assert!(told.is_ok() && id != "x", "{id}: {told:?}"),
        }
    }
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.slots["x"].state, SlotState::Pending);
}

/// 밖의 `merged` 를 사이에 두고 `branch` 의 값을 읽는 `release`.
fn around_a_merge(branch: Value, release: Value) -> Vec<Value> {
    let merged = json!({"id": "merged", "given": {"output": {"type": "json"}}});
    vec![branch, merged, release]
}

/// 앞 자리가 실패해 결과와 상관없이 건너뛸 자리는 밖의 결과를 기다리지 않는다. 채워 줄 쪽이 없어도 실행이 끝난다.
#[test]
fn a_run_whose_own_task_failed_ends_without_the_outcome_it_waited_for() {
    let mut w = World::new();
    let from = json!({"from_task": "branch"});
    let release = reader(
        "release",
        boolean(),
        from,
        json!({"depends_on": ["merged"]}),
    );
    let slots = around_a_merge(step("branch", json!({})), release);
    let run = entrust(&mut w, &one_job(slots), &Value::Null);
    assert_eq!(w.state(&run, "release"), SlotState::Pending);
    let report = w.fail(&run, "branch");
    assert_eq!(report.finished_runs, std::slice::from_ref(&run));
    let view = w.view(&run);
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.jobs["main"].state, JobState::Failed);
    assert_eq!(view.slots["merged"].state, SlotState::Pending);
    let release = &view.slots["release"];
    assert_eq!(release.state, SlotState::Skipped);
    let why = SkipReason::UpstreamUnavailable {
        source: "branch".into(),
        source_state: "failed".into(),
    };
    assert_eq!(release.skip, Some(why));
    // 원래 실행이 살아 있어 뒤늦게 채워도 바뀌지 않는다.
    let late = json!({"merged": {"state": "succeeded", "output": {"value": 1}}});
    assert_eq!(w.engine().fill(&run, &late), Ok(Report::default()));
}

/// 앞 자리가 모두 끝나지 않았는데 안의 자리가 그 가운데 있으면 아직 정하지 않는다.
#[test]
fn a_task_still_running_inside_is_waited_for() {
    let mut w = World::new();
    let release = after("release", &["branch", "merged", "other"]);
    let mut slots = around_a_merge(plain("branch"), release);
    slots.push(plain("other"));
    let run = entrust(&mut w, &one_job(slots), &Value::Null);
    w.fail(&run, "branch");
    assert_eq!(w.state(&run, "release"), SlotState::Pending);
    w.done(&run, "other", json!({}));
    assert_eq!(w.state(&run, "release"), SlotState::Skipped);
    assert_eq!(w.view(&run).run.state, RunState::Finished);
}

/// 건너뛰면 풀로 돌아갈 요소는 밖의 작업이 아직 쓰고 있을 수 있다. 그 자리가 직접 받든 뒤의 자리가 받든 기다린다.
#[test]
fn a_skip_that_returns_an_element_waits_for_the_outcome() {
    let element = json!({"input_schema":
        object(json!({"tree": {"type": "pool_element", "pool": "trees"}}))});
    let wired = |id: &str, binding: Value, needs: &[&str]| {
        let wiring = json!({"depends_on": needs, "bindings": {"tree": binding}});
        slot(id, element.clone(), wiring)
    };
    let handed = json!({"from_task": "branch", "read": "element", "pointer": "/tree"});
    let direct = vec![wired("release", handed.clone(), &["merged", "check"])];
    let later = vec![
        after("release", &["merged", "check"]),
        wired("last", handed, &["release"]),
    ];
    for releases in [direct, later] {
        let mut w = World::new();
        let branch = wired("branch", json!({"take": "trees"}), &[]);
        let merged = json!({"id": "merged", "given": {"output": {"type": "json"}}});
        let mut slots = vec![branch, merged, plain("check")];
        slots.extend(releases);
        let run = entrust(&mut w, &one_job(slots), &Value::Null);
        // 요소를 쥐게 될 자리가 도는 동안에도 기다린다.
        w.fail(&run, "check");
        assert_eq!(w.state(&run, "release"), SlotState::Pending);
        w.done(&run, "branch", json!({}));
        assert_eq!(w.state(&run, "release"), SlotState::Pending);
        assert_eq!(w.slot(&run, "branch").elements, ["tree"]);
        assert!(w.tasks.releases.borrow().is_empty());
        let ended = json!({"merged": {"state": "failed"}});
        w.engine().fill(&run, &ended).expect("fill");
        assert_eq!(w.state(&run, "release"), SlotState::Skipped);
        assert_eq!(w.tasks.releases.borrow().len(), 1);
        assert_eq!(w.view(&run).run.state, RunState::Finished);
    }
}

/// 선택되지 않은 것으로 끝날 수 있는 자리, 앞 자리가 실패해도 여는 자리, 그런 자리를 뒤에 둔 자리는 기다린다.
#[test]
fn a_skip_that_is_not_settled_or_opens_another_task_waits_for_the_outcome() {
    let given = |selects: Value| json!({"id": "merged", "given": {"output": {"type": "json"}, "selects": selects}});
    let both = ["branch", "merged"];
    let anyway = json!({"on_failure": {"kind": "continue_downstream"}, "depends_on": both});
    let clean = json!({"on_failure": {"kind": "continue_downstream"}, "depends_on": ["release"]});
    let cases = [
        vec![given(json!([])), slot("release", json!({}), anyway)],
        vec![given(json!(["release"])), after("release", &["branch"])],
        vec![
            given(json!([])),
            after("release", &both),
            slot("clean", json!({}), clean),
        ],
    ];
    for case in cases {
        let mut w = World::new();
        let slots = [vec![plain("branch")], case].concat();
        let run = entrust(&mut w, &one_job(slots), &Value::Null);
        w.fail(&run, "branch");
        assert_eq!(w.state(&run, "release"), SlotState::Pending);
        assert_eq!(w.view(&run).run.state, RunState::Open);
    }
}

/// 앞 자리의 성공이 없어도 되는 연결이 있어도, 성공해야 하는 앞 자리가 건너뛰면 열리지 않으므로 기다리지 않는다.
#[test]
fn a_task_that_reads_records_but_needs_the_skipped_task_does_not_hold_the_run_open() {
    let binding = json!({"records_of": ["branch"]});
    let needs = |on: &str| json!({"depends_on": [on]});
    let chains = [
        vec![reader(
            "verify",
            records(),
            binding.clone(),
            needs("release"),
        )],
        // 사이에 다른 자리가 있어도 같다.
        vec![
            after("middle", &["release"]),
            reader("verify", records(), binding, needs("middle")),
        ],
    ];
    for chain in chains {
        let mut w = World::new();
        let release = after("release", &["branch", "merged"]);
        let slots = [around_a_merge(step("branch", json!({})), release), chain].concat();
        let run = entrust(&mut w, &one_job(slots), &Value::Null);
        w.fail(&run, "branch");
        let view = w.view(&run);
        assert_eq!(view.slots["release"].state, SlotState::Skipped);
        assert_eq!(view.slots["verify"].state, SlotState::Skipped);
        assert_eq!(view.slots["merged"].state, SlotState::Pending);
        assert_eq!(view.jobs["main"].state, JobState::Failed);
        assert_eq!(view.run.state, RunState::Finished);
    }
}

/// 그런 연결로만 이어진 뒤의 자리는 앞 자리를 건너뛰면 열리므로 밖의 결과를 기다린다.
#[test]
fn a_task_that_only_reads_records_or_one_of_waits_for_the_outcome() {
    let all = json!({"records_of": ["release"]});
    let either = json!({"one_of": [{"from_task": "release"}, {"from_task": "other"}]});
    for (schema, binding) in [(records(), all), (boolean(), either)] {
        let mut w = World::new();
        let release = step("release", json!({"depends_on": ["branch", "merged"]}));
        let mut slots = around_a_merge(plain("branch"), release);
        slots.push(step("other", json!({})));
        slots.push(reader("verify", schema, binding, json!({})));
        let run = entrust(&mut w, &one_job(slots), &Value::Null);
        w.done(&run, "other", json!(true));
        w.fail(&run, "branch");
        assert_eq!(w.state(&run, "release"), SlotState::Pending);
        assert_eq!(w.view(&run).run.state, RunState::Open);
        let ended = json!({"merged": {"state": "failed"}});
        w.engine().fill(&run, &ended).expect("fill");
        assert_eq!(w.state(&run, "release"), SlotState::Skipped);
        assert_eq!(w.state(&run, "verify"), SlotState::Requested);
    }
}

/// 그런 뒤의 자리도 이미 끝났으면 다시 열리지 않으므로 기다리지 않는다. 취소와 실패의 순서는 상관없다.
#[test]
fn a_later_task_that_already_ended_does_not_hold_the_run_open() {
    for cancelled_first in [true, false] {
        let mut w = World::new();
        let from = json!({"from_task": "branch"});
        let wiring = json!({"depends_on": ["merged"]});
        let release = reader("release", boolean(), from, wiring);
        let mut slots = around_a_merge(step("branch", json!({})), release);
        let all = json!({"records_of": ["release"]});
        slots.push(reader("verify", records(), all, json!({})));
        let run = entrust(&mut w, &one_job(slots), &Value::Null);
        if cancelled_first {
            w.cancel(&run, "verify").expect("cancel");
            w.fail(&run, "branch");
        } else {
            w.fail(&run, "branch");
            assert_eq!(w.state(&run, "release"), SlotState::Pending);
            assert_eq!(w.view(&run).run.state, RunState::Open);
            w.cancel(&run, "verify").expect("cancel");
        }
        let view = w.view(&run);
        assert_eq!(view.slots["verify"].state, SlotState::Cancelled);
        assert_eq!(view.slots["release"].state, SlotState::Skipped);
        let why = SkipReason::UpstreamUnavailable {
            source: "branch".into(),
            source_state: "failed".into(),
        };
        assert_eq!(view.slots["release"].skip, Some(why));
        assert_eq!(view.slots["merged"].state, SlotState::Pending);
        assert!(view.jobs["main"].state.is_terminal());
        assert_eq!(view.run.state, RunState::Finished);
    }
}

#[test]
fn a_given_task_takes_no_command_of_its_own() {
    let mut w = World::new();
    let run = entrust(&mut w, &waiting(), &Value::Null);
    let cancelled = w.cancel(&run, "x");
    assert_eq!(refusal(cancelled), Refusal::SlotState);
    let failed = json!({"x": {"state": "failed"}});
    w.engine().fill(&run, &failed).expect("fill");
    assert_eq!(w.state(&run, "b"), SlotState::Skipped);
    assert_eq!(refusal(w.retry(&run, "x")), Refusal::SlotState);
    // 실패는 밖의 것이다. 이 실행에는 건너뛴 자리만 있다.
    w.done(&run, "a", json!(1));
    assert_eq!(w.job(&run, "main").state, JobState::Cancelled);
}

/// 사용자가 적은 정의와 하위 호출의 정의에는 둘 수 없다.
#[test]
fn only_an_entrusted_definition_holds_a_given_task() {
    let mut w = World::new();
    let error = w.refused(waiting());
    assert_eq!(error.location, "/jobs/0/graph/tasks/1/given");
    assert_eq!(w.refused(local(waiting())).location, error.location);

    let refuse = |definition: Value, inputs: Value, at: &str| {
        let refused = Prepared::entrusted(&definition, &inputs, &w.tasks);
        match refused {
            Err(Error::Definition(e)) => assert_eq!(e.location, at, "{}", e.message),
            other => panic!("expected a refusal, got {other:?}"),
        }
    };
    let call = json!({"id": "sub", "call": {"definition": waiting(), "job": "main"}});
    let at = "/jobs/0/graph/tasks/0/call/definition/jobs/0/graph/tasks/1/given";
    refuse(one_job(vec![call]), Value::Null, at);

    for key in [
        "depends_on",
        "bindings",
        "transitions",
        "task",
        "same_machine_as",
    ] {
        let mut wrong = waiting();
        wrong["jobs"][0]["graph"]["tasks"][1][key] = json!("a");
        refuse(wrong, Value::Null, &format!("/jobs/0/graph/tasks/1/{key}"));
    }
    let mut wrong = waiting();
    wrong["jobs"][0]["graph"]["tasks"][1]["given"]["selects"] = json!(["gone"]);
    refuse(wrong, Value::Null, "/jobs/0/graph/tasks/1/given/selects/0");
    let mut wrong = waiting();
    wrong["jobs"][0]["graph"]["tasks"][1]["given"]["output"] = json!({"ref": "Named"});
    refuse(wrong, Value::Null, "/jobs/0/graph/tasks/1/given/output");
    let mut wrong = waiting();
    wrong["jobs"][0]["result"] = json!({"out": {"from_task": "x"}});
    refuse(wrong, Value::Null, "/jobs/0/result/out/from_task");
    let mut wrong = waiting();
    wrong["inputs"] = json!({"x": {"type": "int64"}});
    refuse(wrong, Value::Null, "/inputs/x");
}

/// 보통 입력과 밖의 결과를 한 번에 받는다.
#[test]
fn ordinary_inputs_and_outcomes_come_together() {
    let mut w = World::new();
    let mut definition = waiting();
    definition["inputs"] = json!({"path": {"type": "string"}});
    let c = takes(
        "c",
        "path",
        json!({"type": "string"}),
        json!({"from_input": "path"}),
    );
    let slots = definition["jobs"][0]["graph"]["tasks"].as_array_mut();
    slots.expect("tasks").push(c);
    let mut inputs = gave(json!(7));
    inputs["path"] = json!("src");
    let run = entrust(&mut w, &definition, &inputs);
    assert_eq!(w.input(&run, "b"), json!({"seen": 7}));
    assert_eq!(w.input(&run, "c"), json!({"path": "src"}));
}
