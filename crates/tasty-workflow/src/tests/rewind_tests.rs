//! 고른 자리부터 다시 돌리기 — 되돌리는 범위, 손으로 넣은 앞 출력, 거절.

use serde_json::{Value, json};

use super::entrust_tests::{hear, states};
use super::given_tests::{boolean, reader, step};
use super::support::*;
use crate::*;

fn number() -> Value {
    json!({"type": "int64"})
}

/// `from` 의 출력을 `n` 으로 받고 정수를 내는 자리.
fn passes(id: &str, from: &str) -> Value {
    let mut out = takes(id, "n", number(), json!({"from_task": from}));
    out["task"]["output_schema"] = number();
    out
}

/// `b` 는 `a` 의, `c` 는 `b` 의 출력을 읽는다. `other` 는 job 이 끝나지 않게 한다.
fn chain() -> Vec<Value> {
    vec![
        gives("a", number()),
        passes("b", "a"),
        passes("c", "b"),
        plain("other"),
    ]
}

/// 세 자리가 1, 2, 3 을 내고 성공한 사슬.
fn chained(w: &mut World) -> String {
    let run = w.graph(chain());
    for (slot, output) in [("a", 1), ("b", 2), ("c", 3)] {
        w.done(&run, slot, json!(output));
    }
    run
}

fn reason(result: Result<Report>) -> Refusal {
    match result {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn location(result: Result<Report>) -> String {
    match result {
        Err(Error::Definition(e)) => e.location,
        other => panic!("expected a definition error, got {other:?}"),
    }
}

#[test]
fn a_retry_from_the_middle_keeps_what_comes_before_and_reads_the_supplied_output() {
    let mut w = World::new();
    let run = chained(&mut w);
    let (a, old_b, old_c) = (
        w.slot(&run, "a"),
        w.task_run(&run, "b"),
        w.task_run(&run, "c"),
    );
    w.retry_with(&run, "b", json!({"a": 7})).expect("retry");
    assert_eq!(w.slot(&run, "a"), a);
    let b = w.slot(&run, "b");
    assert_eq!((b.state, b.output), (SlotState::Requested, None));
    assert_ne!(w.task_run(&run, "b"), old_b);
    assert_eq!(w.input(&run, "b"), json!({"n": 7}));
    let c = w.slot(&run, "c");
    assert_eq!(
        (c.state, c.task_run, c.output),
        (SlotState::Pending, None, None)
    );
    w.check_indexes();
    // 떼어 낸 실행의 늦은 알림은 아무 자리의 것도 아니다.
    assert_eq!(w.notify(&old_b), Report::default());

    w.done(&run, "b", json!(8));
    assert_ne!(w.task_run(&run, "c"), old_c);
    assert_eq!(w.input(&run, "c"), json!({"n": 8}));
    w.check_indexes();
}

#[test]
fn a_retry_without_supplied_outputs_reads_the_recorded_one() {
    let mut w = World::new();
    let run = chained(&mut w);
    w.retry_with(&run, "b", json!({"a": 7})).expect("retry");
    w.fail(&run, "b");
    // 앞의 손 값은 남지 않는다.
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.input(&run, "b"), json!({"n": 1}));
    let old = w.task_run(&run, "b");
    w.fail(&run, "b");
    // 입력이 같으면 같은 실행에 새 회차를 연다.
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.task_run(&run, "b"), old);
}

/// 시작 자리가 아니라 그 뒤의 자리가 읽는 값도 넣을 수 있다.
#[test]
fn a_later_task_reads_the_supplied_output_when_it_opens() {
    let mut w = World::new();
    let mut late = passes("c", "a");
    late["depends_on"] = json!(["b"]);
    let run = w.graph(vec![gives("a", number()), plain("b"), late, plain("other")]);
    w.done(&run, "a", json!(1));
    w.fail(&run, "b");
    let b = w.task_run(&run, "b");
    w.retry_with(&run, "b", json!({"a": 5})).expect("retry");
    assert_eq!(w.task_run(&run, "b"), b);
    w.done(&run, "b", json!({}));
    assert_eq!(w.input(&run, "c"), json!({"n": 5}));
}

#[test]
fn a_retry_is_refused_while_a_later_task_runs() {
    let mut w = World::new();
    let run = w.graph(chain());
    w.done(&run, "a", json!(1));
    w.done(&run, "b", json!(2));
    let before = w.disk.entries.clone();
    assert_eq!(reason(w.retry(&run, "b")), Refusal::SlotState);
    assert_eq!(reason(w.retry(&run, "a")), Refusal::SlotState);
    assert_eq!(w.disk.entries, before);
    w.cancel(&run, "c").expect("cancel");
    w.retry(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "b"), SlotState::Pending);
    assert_eq!(w.state(&run, "c"), SlotState::Pending);
}

/// 자리를 취소한다. 그 task 실행의 프로세스는 아직 끝나지 않았다.
fn cancel_lingering(w: &mut World, run: &str, slot: &str) -> String {
    let id = w.task_run(run, slot);
    w.cancel(run, slot).expect("cancel");
    assert_eq!(w.state(run, slot), SlotState::Cancelled);
    w.tasks.lingering.borrow_mut().insert(id.clone());
    id
}

/// 새로 요청한 실행은 떼어 낸 실행의 프로세스를 기다리지 않으므로, 그 종료를 확인하기 전에는 떼지 않는다.
#[test]
fn a_later_task_is_not_reset_before_its_processes_have_ended() {
    let mut w = World::new();
    let run = w.graph(chain());
    w.done(&run, "a", json!(1));
    let b = cancel_lingering(&mut w, &run, "b");
    let before = w.disk.entries.clone();
    let refused = w.retry(&run, "a").expect_err("refused").to_string();
    assert!(refused.contains("task b comes after it"), "{refused}");
    assert!(refused.contains("retry after they have ended"), "{refused}");
    assert_eq!(reason(w.retry(&run, "a")), Refusal::SlotState);
    assert_eq!(w.disk.entries, before);
    assert_eq!(w.task_run(&run, "b"), b);

    w.tasks.lingering.borrow_mut().clear();
    w.retry(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "b"), SlotState::Pending);
}

/// 새로 요청할 시작 자리도 종료를 기다린다. 같은 실행의 새 회차는 task 쪽이 앞 회차를 기다린다.
#[test]
fn only_a_new_request_of_the_chosen_task_waits_for_its_processes() {
    let mut w = World::new();
    let run = w.graph(chain());
    w.done(&run, "a", json!(1));
    let b = cancel_lingering(&mut w, &run, "b");
    let before = w.disk.entries.clone();
    let refused = w.retry_with(&run, "b", json!({"a": 7}));
    assert_eq!(reason(refused), Refusal::SlotState);
    assert_eq!(w.disk.entries, before);
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.task_run(&run, "b"), b);
    assert_eq!(w.state(&run, "b"), SlotState::Requested);
}

/// 묶음째 다시 맡길 때도 묶음 뒤의 자리는 종료를 확인하고 뗀다.
#[test]
fn a_task_after_a_retried_group_is_not_reset_before_its_processes_have_ended() {
    let mut w = World::with_a_machine();
    let run = sandwich(&mut w);
    far_done(&mut w, &run, "a");
    w.done(&run, "x", json!(true));
    far_done(&mut w, &run, "b");
    let c = cancel_lingering(&mut w, &run, "c");
    let before = states(&mut w, &run);
    assert_eq!(reason(w.retry(&run, "b")), Refusal::SlotState);
    assert_eq!(states(&mut w, &run), before);
    assert_eq!(w.task_run(&run, "c"), c);
    w.tasks.lingering.borrow_mut().clear();
    w.retry(&run, "b").expect("retry");
    assert_eq!(w.state(&run, "c"), SlotState::Pending);
}

#[test]
fn only_an_output_that_a_retried_task_reads_is_supplied() {
    let mut w = World::new();
    let run = chained(&mut w);
    let before = w.disk.entries.clone();
    for (outputs, place) in [
        (json!({"b": 1}), "/outputs/b"),
        (json!({"c": 1}), "/outputs/c"),
        (json!({"nope": 1}), "/outputs/nope"),
        (json!({"a": "text"}), "/outputs/a"),
        // 끝나지 않은 자리.
        (json!({"other": 1}), "/outputs/other"),
    ] {
        assert_eq!(location(w.retry_with(&run, "b", outputs)), place);
    }
    // `c` 는 `a` 의 출력을 읽지 않는다.
    let unread = w.retry_with(&run, "c", json!({"a": 1}));
    assert_eq!(location(unread), "/outputs/a");
    assert_eq!(w.disk.entries, before);
}

/// 결과를 모르는 실행은 아직 돌 수 있다. 입력을 바꾸려면 먼저 취소한다.
#[test]
fn an_unknown_task_takes_no_other_input_until_it_is_cancelled() {
    let mut w = World::new();
    let run = w.graph(chain());
    w.done(&run, "a", json!(1));
    let b = w.task_run(&run, "b");
    w.tasks.end(&b, TaskRunState::Unknown, None);
    w.notify(&b);
    let outputs = json!({"a": 7});
    let refused = w.retry_with(&run, "b", outputs.clone());
    assert_eq!(reason(refused), Refusal::SlotState);
    w.cancel(&run, "b").expect("cancel");
    assert_eq!(w.state(&run, "b"), SlotState::Cancelled);
    w.retry_with(&run, "b", outputs).expect("retry");
    assert_eq!(w.input(&run, "b"), json!({"n": 7}));
}

/// 되돌린 자리가 쥐던 요소는 풀로 돌아가고 새 요청은 풀에서 새로 받는다.
#[test]
fn reset_tasks_return_their_elements_and_take_new_ones() {
    let element = |id: &str, binding: Value, deps: &[&str]| {
        let schema = json!({"type": "pool_element", "pool": "trees"});
        let mut out = takes(id, "tree", schema, binding);
        out["depends_on"] = json!(deps);
        out
    };
    let take = ElementFrom::Take {
        pool: "trees".into(),
        input: None,
    };
    for from in ["first", "assign"] {
        let mut w = World::new();
        let handed = json!({"from_task": "assign", "read": "element", "pointer": "/tree"});
        let run = w.local_graph(vec![
            plain("first"),
            element("assign", json!({"take": "trees"}), &["first"]),
            plain("check"),
            element("build", handed, &["check"]),
        ]);
        w.done(&run, "first", json!({}));
        w.done(&run, "assign", json!({}));
        assert_eq!(w.slot(&run, "assign").elements, ["tree"]);
        let old = w.task_run(&run, "assign");
        w.retry(&run, from).expect("retry");
        let released = w.tasks.releases.borrow().clone();
        assert_eq!(released, [(old.clone(), "tree".to_string())], "{from}");
        assert_eq!(w.slot(&run, "assign").elements, [""; 0]);
        if from == "first" {
            w.done(&run, "first", json!({}));
        }
        let next = w.task_run(&run, "assign");
        assert_ne!(next, old);
        assert_eq!(w.tasks.runs.borrow()[&next].elements["tree"], take);
        w.check_indexes();
    }
}

/// 되돌린 호출 자리는 새 하위 실행을 연다. 앞의 하위 실행이 열려 있으면 거절한다.
#[test]
fn a_reset_call_opens_a_new_child() {
    let child = one_job(vec![plain("item")]);
    let mut call = json!({"id": "call", "call": {"definition": child, "job": "main"}});
    call["depends_on"] = json!(["a"]);
    let mut w = World::new();
    let run = w.graph(vec![plain("a"), call, plain("other")]);
    w.done(&run, "a", json!({}));
    w.tasks.slow_cancel.set(true);
    w.cancel(&run, "call").expect("cancel");
    let kid = w.view(&run).run.children[0].run_id.clone();
    assert_eq!(reason(w.retry(&run, "a")), Refusal::ChildRunOpen);
    w.stopped(&kid, "item");
    w.retry(&run, "a").expect("retry");
    assert_eq!(w.state(&run, "call"), SlotState::Pending);
    w.done(&run, "a", json!({}));
    let kids = w.view(&run).run.children;
    assert_eq!(kids.len(), 2);
    w.done(&kids[1].run_id, "item", json!({}));
    assert_eq!(w.state(&run, "call"), SlotState::Succeeded);
}

/// 한 머신의 `a`·`b` 사이에 `x` 가 따로 돌고 `c` 가 `b` 를 읽는다. `y` 는 job 이 끝나지 않게 한다.
fn sandwich(w: &mut World) -> String {
    let with = |wiring: Value, id: &str, from: &str| {
        reader(id, boolean(), json!({"from_task": from}), wiring)
    };
    w.graph(vec![
        step("a", json!({})),
        with(json!({}), "x", "a"),
        with(json!({"same_machine_as": "a"}), "b", "x"),
        with(json!({}), "c", "b"),
        step("y", json!({})),
    ])
}

fn far_done(w: &mut World, run: &str, slot: &str) {
    let far_run = w.far_run(run, "a");
    let far = w.tasks.far();
    far.borrow_mut().done(&far_run, slot, json!(true));
    hear(w, run);
}

/// 맡겼던 묶음은 통째로만 다시 돈다. 시작 자리의 앞 자리가 그 묶음에 있으면 시작 자리는 그것을 기다린다.
#[test]
fn a_later_task_placed_with_others_brings_its_whole_group_back() {
    for from in ["x", "b"] {
        let mut w = World::with_a_machine();
        let run = sandwich(&mut w);
        far_done(&mut w, &run, "a");
        w.done(&run, "x", json!(true));
        far_done(&mut w, &run, "b");
        w.done(&run, "c", json!(true));
        let ended = "a=succeeded x=succeeded b=succeeded c=succeeded y=requested";
        assert_eq!(states(&mut w, &run), ended);
        let supplied = w.retry_with(&run, from, json!({"a": true}));
        assert_eq!(location(supplied), "/outputs/a");
        w.retry(&run, from).expect("retry");
        assert_eq!(
            states(&mut w, &run),
            "a=requested x=pending b=pending c=pending y=requested",
            "{from}"
        );
        w.check_indexes();
        far_done(&mut w, &run, "a");
        w.done(&run, "x", json!(true));
        far_done(&mut w, &run, "b");
        assert_eq!(w.state(&run, "c"), SlotState::Requested);
    }
}

/// 끝난 묶음도 맡긴 실행의 프로세스가 끝난 것을 확인하기 전에는 다시 맡기지 않고, 그 실행과의 연결을 지킨다.
#[test]
fn a_later_group_is_not_reset_before_the_processes_of_its_run_have_ended() {
    let mut w = World::with_a_machine();
    let run = sandwich(&mut w);
    far_done(&mut w, &run, "a");
    w.done(&run, "x", json!(true));
    far_done(&mut w, &run, "b");
    w.done(&run, "c", json!(true));
    let placed = w.view(&run).bundles["a"].clone();
    assert_eq!(placed.state, BundleState::Over);
    let far_run = placed.task_run.clone().expect("the entrusted run");
    w.tasks.lingering.borrow_mut().insert(far_run);

    let before = w.disk.entries.clone();
    assert_eq!(reason(w.retry(&run, "x")), Refusal::SlotState);
    assert_eq!(w.disk.entries, before);
    assert_eq!(w.view(&run).bundles["a"], placed);
    w.check_indexes();

    w.tasks.lingering.borrow_mut().clear();
    w.retry(&run, "x").expect("retry");
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=pending b=pending c=pending y=requested"
    );
}

/// 도는 묶음의 자리가 아직 앞을 기다리고 있어도, 그 묶음이 끝나기 전에는 앞 자리를 다시 돌리지 않는다.
#[test]
fn a_task_that_a_running_group_still_waits_for_is_not_retried() {
    let mut w = World::with_a_machine();
    let run = sandwich(&mut w);
    far_done(&mut w, &run, "a");
    let x = w.task_run(&run, "x");
    w.tasks.end(&x, TaskRunState::Unknown, None);
    w.notify(&x);
    let placed = w.view(&run).bundles["a"].clone();
    let before = w.disk.entries.clone();
    assert_eq!(reason(w.retry(&run, "x")), Refusal::BundleOpen);
    assert_eq!(w.disk.entries, before);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=unknown b=pending c=pending y=requested"
    );
    assert_eq!(w.view(&run).bundles["a"], placed);
}

/// 맡은 머신에는 앞 자리의 끝난 모양이 가므로 손으로 넣은 값이 닿지 않는다.
#[test]
fn an_output_is_not_supplied_to_tasks_placed_together() {
    let mut w = World::with_a_machine();
    let read = json!({"from_task": "first"});
    let run = w.graph(vec![
        step("first", json!({})),
        step("start", json!({})),
        reader("a", boolean(), read, json!({"depends_on": ["start"]})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        step("y", json!({})),
    ]);
    w.done(&run, "first", json!(true));
    w.fail(&run, "start");
    let before = w.disk.entries.clone();
    let refused = w.retry_with(&run, "start", json!({"first": false}));
    assert_eq!(location(refused), "/outputs/first");
    assert_eq!(w.disk.entries, before);
    w.retry(&run, "start").expect("retry");
}
