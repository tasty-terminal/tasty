//! 같은 머신에서 도는 자리의 묶음과, 묶는 표기 `same_machine_as`.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

/// `deps` 뒤에 도는, `with` 와 같은 머신의 자리.
fn beside(id: &str, deps: &[&str], with: &str) -> Value {
    slot(
        id,
        json!({}),
        json!({"depends_on": deps, "same_machine_as": with}),
    )
}

fn agent(id: &str) -> Value {
    slot(id, json!({"session": {}}), json!({}))
}

fn session_of(id: &str) -> Value {
    json!({"from_task": id, "read": "session"})
}

fn talks(id: &str, binding: Value) -> Value {
    takes(id, "talk", json!({"type": "string"}), binding)
}

fn job_of(definition: &Value) -> Job {
    let w = World::new();
    let read = Definition::from_json(&extract(definition, &w.tasks).expect("extract"));
    let planned = plan(&read.expect("definition"), &w.tasks).expect("plan");
    planned.template.jobs[0].clone()
}

/// 묶음마다 `안의 자리 | 밖의 자리`.
fn split(slots: Vec<Value>, tied: &dyn Fn(&Slot, &str) -> bool) -> Vec<String> {
    bundles(&job_of(&local(one_job(slots))), &|_| true, tied)
        .expect("bundles")
        .into_iter()
        .map(|b| {
            let outside: Vec<String> = b.outside.into_iter().collect();
            format!("{} | {}", b.slots.join(" "), outside.join(" "))
        })
        .collect()
}

fn split_plain(slots: Vec<Value>) -> Vec<String> {
    split(slots, &|_, _| false)
}

#[test]
fn a_task_without_a_connection_is_a_bundle_of_its_own() {
    let found = split_plain(vec![
        plain("a"),
        after("b", &["a"]),
        after("c", &["a", "b"]),
    ]);
    assert_eq!(found, ["a | ", "b | a", "c | a b"]);
}

/// 이어진 연결은 끝까지 따라간다. 사이에 낀 자리는 연결이 없으면 밖에 남는다.
#[test]
fn connections_are_followed_to_the_end() {
    let slots = vec![
        plain("a"),
        after("x", &["a"]),
        beside("b", &["x"], "a"),
        beside("c", &["b"], "b"),
        after("last", &["c"]),
    ];
    assert_eq!(split_plain(slots), ["a b c | x", "x | a", "last | c"]);

    // 두 묶음이 뒤의 자리 하나로 이어진다.
    let slots = vec![
        agent("p"),
        agent("q"),
        beside("r", &["p"], "p"),
        slot(
            "s",
            json!({"input_schema": object(json!({"talk": {"type": "string"}}))}),
            json!({"depends_on": ["r"], "same_machine_as": "r", "bindings": {"talk": session_of("q")}}),
        ),
    ];
    assert_eq!(split_plain(slots), ["p q r s | "]);
}

#[test]
fn a_session_ties_every_task_it_may_come_from() {
    let slots = vec![agent("ask"), talks("next", session_of("ask"))];
    assert_eq!(split_plain(slots), ["ask next | "]);

    let either = json!({"one_of": [session_of("ask"), session_of("again")]});
    let slots = vec![agent("ask"), agent("again"), talks("next", either)];
    assert_eq!(split_plain(slots), ["ask again next | "]);
}

/// 넘겨받는 요소가 자리를 묶는지는 부르는 쪽이 정한다.
#[test]
fn a_handed_element_ties_only_when_the_caller_says_so() {
    let tree =
        |id: &str, binding: Value| takes(id, "tree", json!({"type": "pool_element"}), binding);
    let handed = json!({"from_task": "a", "read": "element", "pointer": "/tree"});
    let slots = vec![tree("a", json!({"take": "trees"})), tree("b", handed)];
    assert_eq!(split_plain(slots.clone()), ["a | ", "b | a"]);
    let tied = |slot: &Slot, field: &str| slot.id == "b" && field == "tree";
    assert_eq!(split(slots, &tied), ["a b | "]);
}

/// 밖의 자리는 판정에 결과가 쓰이거나 안에서 가리키는 것 모두다.
#[test]
fn the_outside_holds_every_task_on_an_edge_of_the_bundle() {
    let routed = slot(
        "pick",
        json!({"output_schema": {"type": "boolean"}}),
        json!({"transitions": {"no_match": "finish", "cases": [
            {"when": {"compare": {"op": "eq", "value": true}}, "to": ["yes"]},
            {"when": {"compare": {"op": "eq", "value": false}}, "to": ["no"]}]}}),
    );
    assert_eq!(
        split_plain(vec![routed, plain("yes"), plain("no")]),
        ["pick | no yes", "yes | pick", "no | pick"]
    );

    // `end` 는 `main` 이 실패하면 `spare` 의 결과를 본다.
    let main = slot(
        "main",
        json!({}),
        json!({"on_failure": {"kind": "fallback", "task": "spare"}}),
    );
    assert_eq!(
        split_plain(vec![main, plain("spare"), after("end", &["main"])]),
        ["main | spare", "spare | main", "end | main spare"]
    );
}

#[test]
fn a_call_and_a_task_that_is_not_entrusted_are_in_no_bundle() {
    let call =
        json!({"id": "sub", "call": {"definition": one_job(vec![plain("in")]), "job": "main"}});
    let job = job_of(&one_job(vec![plain("a"), call, plain("here")]));
    let found = bundles(&job, &|s| s.id != "here", &|_, _| false).expect("bundles");
    let slots: Vec<_> = found.into_iter().map(|b| b.slots).collect();
    assert_eq!(slots, [["a"]]);

    let tied = |slots: Vec<Value>, here: &'static str| {
        let job = job_of(&one_job(slots));
        bundles(&job, &|s| s.id != here, &|_, _| false).expect_err("refused")
    };
    for here in ["a", "b"] {
        let error = tied(vec![plain("a"), beside("b", &["a"], "a")], here);
        assert_eq!(error.location, "/graph/tasks/1/same_machine_as");
        let named = format!("task {here} is not placed");
        assert!(error.message.contains(&named), "{}", error.message);
    }
}

#[test]
fn same_machine_as_names_an_earlier_task_of_the_job() {
    let mut w = World::new();
    let at = "/jobs/0/graph/tasks/1/same_machine_as";
    let mut refuse = |slots: Vec<Value>, why: &str| {
        let error = w.refused(one_job(slots));
        assert_eq!(error.location, at, "{}", error.message);
        assert!(error.message.contains(why), "{}", error.message);
    };
    refuse(vec![plain("a"), beside("b", &["a"], "gone")], "not found");
    refuse(vec![plain("a"), beside("b", &["a"], "b")], "before it");
    refuse(vec![plain("a"), beside("b", &[], "a")], "before it");
    let later = vec![plain("a"), beside("b", &["a"], "c"), after("c", &["b"])];
    refuse(later, "before it");
    let call =
        json!({"id": "sub", "call": {"definition": one_job(vec![plain("in")]), "job": "main"}});
    refuse(
        vec![call.clone(), beside("b", &["sub"], "sub")],
        "no machine",
    );
    let mut called = call;
    called["depends_on"] = json!(["a"]);
    called["same_machine_as"] = json!("a");
    refuse(vec![plain("a"), called], "no machine");

    let two = json!({"contract_version": 2, "jobs": [
        {"id": "one", "graph": {"tasks": [plain("a")]}},
        {"id": "two", "needs": ["one"], "graph": {"tasks": [beside("b", &[], "a")]}}]});
    let error = w.refused(two);
    assert_eq!(error.location, "/jobs/1/graph/tasks/0/same_machine_as");
    assert!(error.message.contains("outside job"), "{}", error.message);
}

/// 전이와 fallback 으로만 이어진 자리도 앞 자리다. 표기는 순서를 바꾸지 않고, `local` 실행에서도 받는다.
#[test]
fn same_machine_as_follows_routes_and_fallbacks_and_adds_no_order() {
    let main = slot(
        "main",
        json!({}),
        json!({"on_failure": {"kind": "fallback", "task": "spare"}}),
    );
    let definition = one_job(vec![main, beside("spare", &[], "main")]);
    for away in [true, false] {
        let mut w = World::with_a_machine();
        let run = w.submit(match away {
            true => definition.clone(),
            false => local(definition.clone()),
        });
        assert_eq!(w.state(&run, "spare"), SlotState::Pending);
        if away {
            let far_run = w.far_run(&run, "main");
            let mut far = w.tasks.far().borrow_mut();
            far.done(&far_run, "main", json!(1));
            drop(far);
            let task_run = w.slot(&run, "main").task_run.expect("a task run");
            w.notify(&task_run);
        } else {
            w.done(&run, "main", json!(1));
        }
        assert!(w.not_selected(&run, "spare"));
    }
}

/// 자리의 표기이므로 task 내용에는 적지 못한다.
#[test]
fn a_task_cannot_carry_same_machine_as() {
    let mut w = World::new();
    let wrong = slot("a", json!({"same_machine_as": "b"}), json!({}));
    let error = w.refused(one_job(vec![wrong]));
    assert_eq!(error.location, "/jobs/0/graph/tasks/0/task/same_machine_as");
}
