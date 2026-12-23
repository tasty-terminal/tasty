//! 함께 맡긴 자리들의 재시도, 새 회차, 취소.

use serde_json::{Value, json};

use super::entrust_tests::{hear, states};
use super::given_tests::{boolean, instead, reader, step};
use super::support::*;
use crate::*;

/// `slot` 이 든 묶음을 맡은 머신에서 `on` 을 한다. 둘째 값은 그 머신의 실행이다.
fn there<T>(w: &mut World, run: &str, slot: &str, on: impl FnOnce(&mut World, &str) -> T) -> T {
    let bundles = w.view(run).run.bundles;
    let holds = |b: &&BundlePlan| b.slots.iter().any(|s| s == slot);
    let first = bundles.iter().find(holds).expect("bundle").id().to_string();
    let far_run = w.far_run(run, &first);
    on(&mut w.tasks.far().borrow_mut(), &far_run)
}

fn far_done(w: &mut World, run: &str, slot: &str, output: Value) {
    there(w, run, slot, |far, id| far.done(id, slot, output));
    hear(w, run);
}

fn far_fail(w: &mut World, run: &str, slot: &str) {
    there(w, run, slot, |far, id| far.fail(id, slot));
    hear(w, run);
}

/// 맡은 실행을 확인하지 못해 새 회차를 연다.
fn place_again(w: &mut World, run: &str, first: &str) {
    let task_run = w.view(run).bundles[first].task_run.clone();
    w.tasks.place_again(&task_run.expect("entrusted"));
    hear(w, run);
}

fn reason(result: Result<Report>) -> Refusal {
    match result {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// 묶음을 다시 돌리면 그 안의 자리가 모두 되돌아간다. 그 가운데 하나의 결과라도 다른 묶음이 받았으면 거절한다.
#[test]
fn a_group_is_not_retried_while_another_group_has_an_outcome_of_it() {
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        step("a", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        step("x", json!({})),
        step(
            "y",
            json!({"depends_on": ["x", "a"], "same_machine_as": "x"}),
        ),
        step("z", json!({})),
    ]);
    far_done(&mut w, &run, "a", json!(true));
    far_fail(&mut w, &run, "b");
    let before = "a=succeeded b=failed x=requested y=pending z=requested";
    assert_eq!(states(&mut w, &run), before);
    assert_eq!(reason(w.retry(&run, "b")), Refusal::BundleOpen);
    assert_eq!(states(&mut w, &run), before);

    far_done(&mut w, &run, "x", json!(true));
    far_done(&mut w, &run, "y", json!(true));
    w.retry(&run, "b").expect("retry");
    assert_eq!(
        states(&mut w, &run),
        "a=requested b=pending x=succeeded y=succeeded z=requested"
    );
}

/// 묶음 `a`·`b` 가 다른 묶음의 `x` 를 읽는다. `x` 의 묶음이 새 회차를 열어 `x` 가 다른 값을 내도 `b` 는 처음 전한
/// 값을 읽고, 뒤에 끝난 `z` 도 전해진다. `x` 는 묶음을 맡길 때 함께 갔거나 뒤에 전했다.
#[test]
fn an_outcome_once_sent_stays_the_same_in_every_attempt() {
    for sent_with_the_request in [true, false] {
        let mut w = World::with_a_machine();
        let mut b = reader(
            "b",
            boolean(),
            json!({"from_task": "x"}),
            json!({"depends_on": ["a", "z"], "same_machine_as": "a"}),
        );
        b["depends_on"] = json!(["a", "z"]);
        let run = w.graph(vec![
            step("first", json!({})),
            step("a", json!({"depends_on": ["first"]})),
            step("x", json!({})),
            step("w", json!({"depends_on": ["x"], "same_machine_as": "x"})),
            step("z", json!({})),
            b,
        ]);
        if !sent_with_the_request {
            w.done(&run, "first", json!(true));
        }
        far_done(&mut w, &run, "x", json!(true));
        if sent_with_the_request {
            w.done(&run, "first", json!(true));
        }
        assert!(w.view(&run).bundles["a"].filled.contains("x"));

        place_again(&mut w, &run, "x");
        assert_eq!(w.state(&run, "x"), SlotState::Requested);
        // `x` 가 다시 도는 동안에도 전한 값은 남아 있다.
        place_again(&mut w, &run, "a");
        assert!(w.view(&run).bundles["a"].filled.contains("x"));
        far_done(&mut w, &run, "x", json!(false));
        place_again(&mut w, &run, "a");

        w.done(&run, "z", json!(true));
        far_done(&mut w, &run, "a", json!(true));
        assert_eq!(w.reconcile().errors, []);
        let read = there(&mut w, &run, "b", |far, id| far.input(id, "b"));
        assert_eq!(read, json!({"seen": true}), "{sent_with_the_request}");
        let own = w.slot(&run, "x").output.expect("output");
        assert_eq!(own.value, json!(false));
        w.check_indexes();
    }
}

/// 남겨 둘 값이 기록 하나에 들지 않으면 큰 출력부터 비운다. 비우지 않으면 새 회차를 적지 못한다.
#[test]
fn a_kept_outcome_too_large_to_store_loses_its_output() {
    let mut w = World::with_a_machine();
    let long = json!({"output_schema": {"type": "string"}});
    let mut b = slot(
        "b",
        json!({}),
        json!({"depends_on": ["a", "x", "y"], "same_machine_as": "a"}),
    );
    b["same_machine_as"] = json!("a");
    let run = w.graph(vec![
        step("a", json!({})),
        slot("x", long.clone(), json!({})),
        slot(
            "y",
            long,
            json!({"depends_on": ["x"], "same_machine_as": "x"}),
        ),
        step("w", json!({"depends_on": ["y"], "same_machine_as": "x"})),
        b,
    ]);
    far_done(&mut w, &run, "x", json!("x".repeat(500)));
    far_done(&mut w, &run, "y", json!("y".repeat(900)));
    w.disk.entry_max = 1800;
    place_again(&mut w, &run, "x");
    let kept = &w.view(&run).bundles["a"].kept;
    let has_output = |id: &str| kept[id].output.is_some();
    assert_eq!((has_output("x"), has_output("y")), (true, false));
    assert_eq!(kept["y"].state, SlotState::Succeeded);
}

/// 취소한 하위 실행의 묶음은 도는 자리가 없어도 멈춘다. 멈추기 전에 밖의 결과를 알리면 맡은 머신이 다음 자리를 연다.
#[test]
fn a_cancelled_child_stops_a_group_that_only_waits() {
    let child = one_job(vec![
        step("a", json!({})),
        step("x", json!({"depends_on": ["a"]})),
        step(
            "b",
            json!({"depends_on": ["x"], "same_machine_as": "a",
                "on_failure": {"kind": "continue_downstream"}}),
        ),
    ]);
    let call = json!({"id": "sub", "call": {"definition": child, "job": "main"}});
    let mut w = World::with_a_machine();
    let run = w.submit(one_job(vec![call]));
    let child = w.view(&run).run.children[0].run_id.clone();
    far_done(&mut w, &child, "a", json!(true));
    assert_eq!(states(&mut w, &child), "a=succeeded x=requested b=pending");
    w.cancel(&run, "sub").expect("cancel");
    let bundle = w.view(&child).bundles["a"].clone();
    let stopped = bundle.task_run.expect("entrusted");
    assert!(w.tasks.cancels.borrow().contains(&stopped));
    assert_eq!(w.tasks.fills.get(), 0);
    let ran = w.tasks.far().borrow().tasks.runs.borrow().len();
    assert_eq!(ran, 1, "only a ran there");
    assert_eq!(
        states(&mut w, &child),
        "a=succeeded x=cancelled b=cancelled"
    );
    assert_eq!(w.view(&child).run.state, RunState::Finished);
}

/// 멈춤이 끝나기 전에 밖의 자리가 끝나도 취소한 실행의 묶음에는 알리지 않는다.
#[test]
fn nothing_is_sent_to_a_group_of_a_cancelled_run() {
    let child = one_job(vec![
        step("a", json!({})),
        step("x", json!({})),
        step(
            "b",
            json!({"depends_on": ["a", "x"], "same_machine_as": "a"}),
        ),
    ]);
    let call = json!({"id": "sub", "call": {"definition": child, "job": "main"}});
    let mut w = World::with_a_machine();
    let run = w.submit(one_job(vec![call]));
    let child = w.view(&run).run.children[0].run_id.clone();
    let task_run = w.view(&child).bundles["a"].task_run.clone();
    let task_run = task_run.expect("entrusted");
    // 맡은 머신의 답이 아직 앞의 것이다.
    let early = w.tasks.status(&task_run).expect("status").slots;
    w.tasks.change(&task_run, |r| r.report.slots = early);
    w.tasks.slow_cancel.set(true);
    w.cancel(&run, "sub").expect("cancel");
    assert_eq!(w.state(&child, "a"), SlotState::Requested);
    w.stopped(&child, "x");
    w.reconcile();
    assert_eq!(w.tasks.fills.get(), 0);
}

/// 저장된 상태가 결과 불명이어도 맡긴 실행이 이미 답을 가졌으면 그것부터 적는다.
#[test]
fn a_retry_first_records_how_the_group_really_ended() {
    let unknown = |w: &mut World| {
        let run = w.graph(vec![
            step("a", json!({})),
            step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        ]);
        far_done(w, &run, "a", json!(true));
        there(w, &run, "b", |far, id| {
            let task_run = far.task_run(id, "b");
            let state = TaskRunState::Unknown;
            far.tasks.change(&task_run, |r| r.report.state = state);
            far.reconcile();
        });
        hear(w, &run);
        assert_eq!(states(w, &run), "a=succeeded b=unknown");
        run
    };
    let mut w = World::with_a_machine();
    let run = unknown(&mut w);
    there(&mut w, &run, "b", |far, id| far.done(id, "b", json!(true)));
    let mut report = Report::default();
    let refused = w.engine().retry_slot(&run, "b", &mut report);
    assert_eq!(
        reason(refused.map(|()| Report::default())),
        Refusal::SlotState
    );
    assert_eq!(states(&mut w, &run), "a=succeeded b=succeeded");
    assert_eq!(w.tasks.runs.borrow().len(), 1);
    // 거절했어도 그 사이 끝난 실행은 알린다.
    assert_eq!(report.finished_runs, std::slice::from_ref(&run));

    // 실제로 실패했으면 다시 돌릴 까닭이 남아 있다. 이 결과로 job 이 먼저 끝나지 않는다.
    let mut w = World::with_a_machine();
    let run = unknown(&mut w);
    there(&mut w, &run, "b", |far, id| far.fail(id, "b"));
    w.retry(&run, "b").expect("retry");
    assert_eq!(states(&mut w, &run), "a=requested b=pending");
    assert_eq!(*w.tasks.cancels.borrow(), Vec::<String>::new());
    w.check_indexes();
}

/// 대신할 자리가 같은 묶음에서 이미 돌았어도 원래 자리는 다시 돌리지 않는다.
#[test]
fn a_task_whose_fallback_ran_beside_it_is_not_retried() {
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        step("a", json!({"on_failure": instead("f")})),
        step("f", json!({"same_machine_as": "a"})),
        step("x", json!({})),
    ]);
    far_fail(&mut w, &run, "a");
    far_done(&mut w, &run, "f", json!(true));
    let after = "a=failed f=succeeded x=requested";
    assert_eq!(states(&mut w, &run), after);
    assert_eq!(reason(w.retry(&run, "a")), Refusal::FallbackRan);
    assert_eq!(states(&mut w, &run), after);
}

/// 다시 돌린 자리가 자원을 받지 못하면 그 자리만 실패한다. 이미 도는 자리는 그대로다.
#[test]
fn a_retried_task_that_was_not_admitted_fails_alone() {
    let mut w = World::new();
    let run = w.local_graph(vec![
        step("a", json!({"on_failure": {"kind": "continue_downstream"}})),
        step(
            "c",
            json!({"depends_on": ["a"], "on_failure": {"kind": "continue_downstream"}}),
        ),
        step("d", json!({"depends_on": ["c"]})),
    ]);
    w.fail(&run, "a");
    assert_eq!(states(&mut w, &run), "a=failed c=requested d=pending");
    w.retry(&run, "a").expect("retry");
    let id = w.task_run(&run, "a");
    w.tasks.end(&id, TaskRunState::Failed, None);
    w.tasks.change(&id, |r| {
        r.report.error.as_mut().expect("error").code = Some(json!("admission_busy"));
    });
    w.notify(&id);
    w.reconcile();
    assert_eq!(states(&mut w, &run), "a=failed c=requested d=pending");
    assert!(!w.view(&run).run.cancelled);
    assert_eq!(*w.tasks.cancels.borrow(), Vec::<String>::new());
}

/// 제출한 쪽이 쥐고 준 요소는 앞 실행과 함께 풀로 돌아갔다. 다시 돌리면 반드시 실패하므로 결과를 버리지 않는다.
#[test]
fn a_group_that_was_given_a_held_element_is_not_retried() {
    let mut w = World::with_a_machine();
    let content = json!({"input_schema": object(json!({"tree": {"type": "pool_element"}}))});
    let mut a = slot("a", content, json!({}));
    a["bindings"] = json!({"tree": {"from_input": "mine"}});
    let mut definition = one_job(vec![
        a,
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        step("x", json!({})),
    ]);
    definition["inputs"] = json!({"mine": {"type": "pool_element"}});
    let retried = |w: &mut World, mine: Value| {
        let run = w.submit_with(definition.clone(), json!({ "mine": mine }));
        far_done(w, &run, "a", json!(1));
        far_fail(w, &run, "b");
        let result = w.retry(&run, "b");
        (states(w, &run), result)
    };
    let (after, refused) = retried(&mut w, json!({"held": {"pool": "trees", "id": "t1"}}));
    assert_eq!(reason(refused), Refusal::ElementReturned);
    assert_eq!(after, "a=succeeded b=failed x=requested");
    // 대조: 맡은 머신이 풀에서 새로 받는 요소면 다시 돌린다.
    let (after, again) = retried(&mut w, json!({"take": "trees"}));
    again.expect("retry");
    assert_eq!(after, "a=requested b=pending x=requested");
}
