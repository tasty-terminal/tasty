//! `local` 선언 — 제출받은 머신에서만 도는 workflow 와, 그렇지 않은 workflow 에서 쓸 수 없는 연결.

use serde_json::{Value, json};
use tasty_contract::types::TypeSchema;

use super::support::*;
use crate::*;

fn element(id: &str, binding: Value) -> Value {
    takes(id, "tree", json!({"type": "pool_element"}), binding)
}

fn handed(id: &str, from: &str) -> Value {
    let binding = json!({"from_task": from, "read": "element", "pointer": "/tree"});
    element(id, binding)
}

fn agent(id: &str) -> Value {
    slot(id, json!({"session": {}}), json!({}))
}

fn reads_session(id: &str, binding: Value) -> Value {
    takes(id, "talk", json!({"type": "string"}), binding)
}

/// `child` 를 부르는 workflow.
fn calling(child: Value) -> Value {
    let call = json!({"id": "sub", "call": {"definition": child, "job": "main"}});
    one_job(vec![call])
}

/// `local` 이 아니면 `at` 에서 거절하고, 같은 정의가 `local` 이면 받는다.
fn only_local(definition: Value, inputs: Value, at: &str) {
    let mut w = World::new();
    let error = w.refused_with(definition.clone(), inputs.clone());
    assert_eq!(error.location, at, "{}", error.message);
    let run = w.submit_with(local(definition), inputs);
    assert!(w.view(&run).run.local);
}

#[test]
fn a_run_records_whether_it_stays_on_this_machine() {
    let mut w = World::new();
    let run = w.graph(vec![plain("a")]);
    assert!(!w.view(&run).run.local);
    let run = w.local_graph(vec![plain("a")]);
    assert!(w.view(&run).run.local);
    let mut wrong = one_job(vec![plain("a")]);
    wrong["local"] = json!("yes");
    assert_eq!(w.refused(wrong).location, "/local");
}

/// 정의가 선언하지 않아도 실행을 만드는 쪽이 이 머신에 둘 수 있다.
#[test]
fn the_caller_can_keep_a_run_on_this_machine() {
    let mut w = World::new();
    let definition = one_job(vec![plain("a")]);
    let prepared = Prepared::read(&definition, &Value::Null, &w.tasks).expect("prepare");
    let options = StartOptions {
        local: true,
        ..Default::default()
    };
    let run = w.engine().start(prepared, options).expect("start").run_id;
    assert!(w.view(&run).run.local);
}

#[test]
fn child_runs_inherit_the_declaration_at_every_depth() {
    let inner = calling(one_job(vec![plain("leaf")]));
    for declared in [false, true] {
        let mut w = World::new();
        let mut outer = calling(inner.clone());
        outer["local"] = json!(declared);
        let mut run = w.submit(outer);
        for _ in 0..2 {
            assert_eq!(w.view(&run).run.local, declared);
            let children = w.view(&run).run.children;
            assert_eq!(children.len(), 1);
            run = children[0].run_id.clone();
        }
        assert_eq!(w.view(&run).run.local, declared);
        assert_eq!(w.state(&run, "leaf"), SlotState::Requested);
    }
}

#[test]
fn a_local_workflow_is_called_only_from_a_local_workflow() {
    let child = local(one_job(vec![plain("a")]));
    let at = "/jobs/0/graph/tasks/0/call/definition";
    only_local(calling(child.clone()), Value::Null, &format!("{at}/local"));
    only_local(
        calling(calling(child)),
        Value::Null,
        &format!("{at}{at}/local"),
    );
}

#[test]
fn a_session_is_read_only_inside_a_local_workflow() {
    let from = |id: &str| json!({"from_task": id, "read": "session"});
    let reads = vec![agent("ask"), reads_session("next", from("ask"))];
    let at = "/jobs/0/graph/tasks";
    let first = format!("{at}/1/bindings/talk/read");
    only_local(one_job(reads.clone()), Value::Null, &first);
    // 하위 정의 안의 연결도 그 위치로 거절한다.
    only_local(
        calling(one_job(reads)),
        Value::Null,
        &format!("{at}/0/call/definition{first}"),
    );

    let either = json!({"one_of": [{"from_task": "ask"}, from("again")]});
    let slots = vec![agent("ask"), agent("again"), reads_session("next", either)];
    let mut definition = one_job(slots);
    definition["jobs"][0]["graph"]["tasks"][0]["task"]["output_schema"] = json!({"type": "string"});
    let second = format!("{at}/2/bindings/talk/one_of/1/read");
    only_local(definition, Value::Null, &second);

    let mut kept = one_job(vec![agent("ask")]);
    kept["jobs"][0]["result"] = json!({"talk": from("ask")});
    only_local(kept, Value::Null, "/jobs/0/result/talk/read");
}

#[test]
fn an_element_taken_from_a_pool_is_handed_on_only_inside_a_local_workflow() {
    let take = json!({"take": "trees"});
    let chain = vec![
        element("a", take.clone()),
        handed("b", "a"),
        handed("c", "b"),
    ];
    let at = "/jobs/0/graph/tasks/1/bindings/tree/read";
    only_local(one_job(chain), Value::Null, at);

    let mut given = one_job(vec![
        element("a", json!({"from_input": "tree"})),
        handed("b", "a"),
    ]);
    given["inputs"] = json!({"tree": {"type": "pool_element"}});
    only_local(given.clone(), json!({"tree": take}), at);
    // 제출한 쪽이 쥐고 있던 요소는 넘길 수 있다. 받기만 하는 자리도 괜찮다.
    let mut w = World::new();
    let held = json!({"tree": {"held": {"pool": "trees", "id": "t1"}}});
    w.submit_with(given, held);
    w.graph(vec![element("a", json!({"take": "trees"}))]);
}

/// 다른 머신에 맡길 수 없는 task 는 자리의 위치에 그 task 안의 위치를 붙여 거절한다.
#[test]
fn a_task_that_cannot_leave_this_machine_needs_a_local_workflow() {
    let stays = |id: &str| slot(id, json!({"stays": "/command/kind"}), json!({}));
    let first = "/jobs/0/graph/tasks/1/task/command/kind";
    let slots = vec![plain("a"), stays("b")];
    only_local(one_job(slots.clone()), Value::Null, first);
    only_local(
        calling(one_job(slots)),
        Value::Null,
        &format!("/jobs/0/graph/tasks/0/call/definition{first}"),
    );
}

/// 답을 잃어 다시 요청할 때도 처음과 같은 곳에서 돌린다.
#[test]
fn a_request_made_again_runs_in_the_same_place() {
    for declared in [false, true] {
        let mut w = World::new();
        w.tasks.refuse_requests.set(true);
        let mut definition = calling(one_job(vec![plain("leaf")]));
        definition["jobs"][0]["graph"]["tasks"]
            .as_array_mut()
            .expect("slots")
            .push(plain("top"));
        definition["local"] = json!(declared);
        let prepared = Prepared::read(&definition, &Value::Null, &w.tasks).expect("prepare");
        let started = w.engine().start(prepared, StartOptions::default());
        started.expect("start");
        assert_eq!(w.tasks.runs.borrow().len(), 0);
        w.tasks.refuse_requests.set(false);
        w.reconcile();
        let runs = w.tasks.runs.borrow();
        let here: Vec<&Value> = runs.values().map(|r| &r.request["here"]).collect();
        assert_eq!(here, [&json!(declared), &json!(declared)]);
    }
}

/// task 하나만 돌리는 정의는 그 task 나 원래 정의가 `local` 이면 `local` 이다.
#[test]
fn a_task_that_runs_alone_keeps_its_declaration() {
    let declared = json!({"contract_version": 2, "jobs": [],
        "tasks": {"here": {"local": true}, "any": {"local": false}, "plain": {}}});
    let alone = |definition: &Value, name: &str| {
        standalone(definition, name).expect("alone")["local"].clone()
    };
    assert_eq!(alone(&declared, "here"), json!(true));
    assert_eq!(alone(&declared, "any"), Value::Null);
    assert_eq!(alone(&declared, "plain"), Value::Null);
    assert_eq!(alone(&local(declared), "plain"), json!(true));

    let stored = |local| single("t", &TypeSchema::unit(), None, local).expect("single");
    assert_eq!(stored(true)["local"], json!(true));
    assert_eq!(stored(false).get("local"), None);
}
