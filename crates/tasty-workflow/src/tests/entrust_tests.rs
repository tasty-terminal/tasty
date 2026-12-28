//! 한 머신에 함께 맡긴 자리들 — 마스터와 맡은 머신이 저마다 자기 엔진으로 돌린다.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::given_tests::{End, Ends, boolean, finish_open, instead, reader, routes, seen, step};
use super::support::*;
use crate::*;

/// 맡긴 실행이 바뀐 것을 마스터에 알린다.
pub(super) fn hear(w: &mut World, run: &str) {
    let bundles = w.view(run).bundles;
    for task_run in bundles.into_values().filter_map(|b| b.task_run) {
        assert_eq!(w.notify(&task_run).errors, []);
    }
}

/// 두 머신에서 열린 자리를 정한 대로 끝낸다. 끝낸 것이 있으면 참.
fn finish_both(w: &mut World, run: &str, ends: &Ends) -> bool {
    let mut did = false;
    let bundles = w.view(run).bundles;
    for task_run in bundles.values().filter_map(|b| b.task_run.clone()) {
        let far_run = w.tasks.runs.borrow()[&task_run].entrusted.clone();
        let far_run = far_run.expect("entrusted").run_id;
        did |= finish_open(&mut w.tasks.far().borrow_mut(), &far_run, ends);
    }
    hear(w, run);
    let bundled: Vec<String> = {
        let view = w.view(run);
        view.run
            .bundles
            .iter()
            .flat_map(|b| b.slots.clone())
            .collect()
    };
    let open: Vec<String> = w
        .view(run)
        .slots
        .into_iter()
        .filter(|(id, r)| r.state == SlotState::Requested && !bundled.contains(id))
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
    did || !open.is_empty()
}

fn without_attempts(mut value: Value) -> Value {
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
    strip(&mut value);
    value
}

/// 자리마다의 끝난 모양과 job 의 결과.
fn picture(w: &mut World, run: &str) -> Value {
    let view = w.view(run);
    assert_eq!(view.run.state, RunState::Finished, "{:#?}", view.slots);
    let slots: BTreeMap<_, _> = view
        .slots
        .iter()
        .map(|(id, rec)| (id, Outcome::of(rec)))
        .collect();
    let jobs: BTreeMap<_, _> = view
        .jobs
        .iter()
        .map(|(id, rec)| (id, (rec.state, &rec.result)))
        .collect();
    without_attempts(json!({"slots": slots, "jobs": jobs}))
}

/// `whole` 은 같은 정의를 한 엔진으로 끝까지 돌린 것이다. 두 엔진으로 나눠 돌려도 자리와 job 이 같고 안의 자리가
/// 받은 입력도 같다.
pub(super) fn entrusted_as_whole(definition: &Value, ends: &Ends, whole: &mut World, run: &str) {
    let mut w = World::with_a_machine();
    let split = w.submit(definition.clone());
    while finish_both(&mut w, &split, ends) {}
    w.check_indexes();
    assert_eq!(picture(&mut w, &split), picture(whole, run), "{ends:?}");
    for bundle in w.view(&split).run.bundles {
        if w.view(&split).bundles[bundle.id()].task_run.is_none() {
            continue;
        }
        let far_run = w.far_run(&split, bundle.id());
        for id in &bundle.slots {
            let there = seen(&mut w.tasks.far().borrow_mut(), &far_run, id);
            assert_eq!(there, seen(whole, run, id), "{id} {ends:?}");
        }
    }
}

const ALL: [&str; 4] = ["a", "x", "b", "c"];

fn yes() -> Ends {
    ALL.into_iter()
        .map(|id| (id.to_string(), End::Yes))
        .collect()
}

/// `a` 와 `b` 를 한 머신에서 돌리고, 사이의 `x` 는 따로 돈다. `c` 는 `b` 의 값을 읽는다.
fn sandwich() -> Vec<Value> {
    vec![
        step("a", json!({})),
        reader("x", boolean(), json!({"from_task": "a"}), json!({})),
        reader(
            "b",
            boolean(),
            json!({"from_task": "x"}),
            json!({"same_machine_as": "a"}),
        ),
        reader("c", boolean(), json!({"from_task": "b"}), json!({})),
    ]
}

fn far_done(w: &mut World, run: &str, slot: &str, output: Value) {
    let far_run = w.far_run(run, "a");
    w.tasks.far().borrow_mut().done(&far_run, slot, output);
}

fn far_fail(w: &mut World, run: &str, slot: &str) {
    let far_run = w.far_run(run, "a");
    w.tasks.far().borrow_mut().fail(&far_run, slot);
}

pub(super) fn states(w: &mut World, run: &str) -> String {
    let view = w.view(run);
    let ids = view.run.jobs.iter().flat_map(|j| &j.slots);
    let named = ids.map(|s| format!("{}={}", s.id, view.slots[&s.id].state.name()));
    named.collect::<Vec<_>>().join(" ")
}

fn bundle(w: &mut World, run: &str) -> BundleRecord {
    w.view(run).bundles["a"].clone()
}

fn refusal(result: Result<Report>) -> Refusal {
    match result {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_first_task_to_open_stands_for_the_request_and_the_reports_move_the_rest() {
    let mut w = World::with_a_machine();
    w.tasks.refuse_requests.set(true);
    let submitted = w
        .engine()
        .submit(&one_job(sandwich()), &Value::Null, None)
        .expect("submit");
    let run = submitted.run_id;
    assert_eq!(
        states(&mut w, &run),
        "a=requesting x=pending b=pending c=pending"
    );
    assert_eq!(bundle(&mut w, &run).state, BundleState::Requesting);
    let key = bundle(&mut w, &run).request_key;

    w.tasks.refuse_requests.set(false);
    w.reconcile();
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=pending b=pending c=pending"
    );
    assert_eq!(bundle(&mut w, &run).request_key, key);
    assert_eq!(w.tasks.runs.borrow().len(), 1);

    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=requested b=pending c=pending"
    );
    w.done(&run, "x", json!(false));
    assert_eq!(w.tasks.fills.get(), 1);
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=succeeded b=requested c=pending"
    );
    let far_run = w.far_run(&run, "a");
    let input = w.tasks.far().borrow_mut().input(&far_run, "b");
    assert_eq!(input, json!({"seen": false}));
    far_done(&mut w, &run, "b", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=succeeded b=succeeded c=requested"
    );
    assert_eq!(bundle(&mut w, &run).state, BundleState::Over);
    assert_eq!(w.input(&run, "c"), json!({"seen": true}));
    w.reconcile();
    assert_eq!(
        w.tasks.fills.get(),
        1,
        "a confirmed outcome is not sent again"
    );
    w.done(&run, "c", json!(true));
    let view = w.view(&run);
    assert_eq!(view.jobs["main"].state, JobState::Succeeded);
    w.check_indexes();
    w.engine().delete_run(&run).expect("delete");
    assert_eq!(w.disk.entries, BTreeMap::new());
}

/// 쓰기 하나를 할 때마다 그 뒤에서 멈췄다 켠다. 요청은 하나이고 끝은 같다.
#[test]
fn a_stop_between_any_two_writes_changes_nothing() {
    let definition = one_job(sandwich());
    let ends = yes();
    let finish = |w: &mut World| {
        let run = w.disk.entries.values().find_map(|v| {
            (v["record_format"] == "tasty.workflow_run/v2").then(|| v["run_id"].clone())
        });
        let run = run.and_then(|id| id.as_str().map(str::to_string));
        let run = run.expect("a stored run");
        w.reconcile();
        while finish_both(w, &run, &ends) {}
        run
    };
    let mut whole = World::with_a_machine();
    whole.submit(definition.clone());
    let run = finish(&mut whole);
    let (writes, want) = (whole.disk.commits, picture(&mut whole, &run));
    assert!(writes > 5, "{writes}");
    for stop in 1..writes {
        let mut w = World::with_a_machine();
        w.disk.left = Some(stop);
        let submitted = w.engine().submit(&definition, &Value::Null, None);
        let run = submitted.expect("submit").run_id;
        // 저장하지 못한 뒤에도 맡은 머신은 계속 돈다.
        for _ in 0..8 {
            let far = w
                .tasks
                .runs
                .borrow()
                .values()
                .find_map(|r| r.entrusted.clone());
            if let Some(far) = far {
                finish_open(&mut w.tasks.far().borrow_mut(), &far.run_id, &ends);
            }
            let alone: Vec<String> = {
                let runs = w.tasks.runs.borrow();
                let open = runs.iter().filter(|(_, r)| {
                    r.entrusted.is_none() && r.report.state == TaskRunState::Running
                });
                open.map(|(id, _)| id.clone()).collect()
            };
            for id in alone {
                w.tasks.end(&id, TaskRunState::Succeeded, Some(json!(true)));
                drop(w.engine().run_finished(&id));
            }
            drop(w.engine().reconcile());
        }
        w.disk.left = None;
        assert_eq!(finish(&mut w), run);
        assert_eq!(picture(&mut w, &run), want, "stopped after {stop}");
        let entrusted = w
            .tasks
            .runs
            .borrow()
            .values()
            .filter(|r| r.entrusted.is_some())
            .count();
        assert_eq!(entrusted, 1, "stopped after {stop}");
        w.check_indexes();
    }
}

/// 답을 잃은 요청은 같은 키로 찾는다.
#[test]
fn a_lost_reply_finds_the_same_run() {
    let mut w = World::with_a_machine();
    w.tasks.lose_reply.set(true);
    let submitted = w.engine().submit(&one_job(sandwich()), &Value::Null, None);
    let run = submitted.expect("submit").run_id;
    w.tasks.lose_reply.set(false);
    far_done_unknown_to_the_master(&mut w);
    w.reconcile();
    // 묶음 하나와 그 뒤에 열린 `x`.
    assert_eq!(w.tasks.runs.borrow().len(), 2);
    assert_eq!(w.tasks.requests.get(), 2);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=requested b=pending c=pending"
    );
}

fn far_done_unknown_to_the_master(w: &mut World) {
    let far = w.tasks.runs.borrow()["r-0"].entrusted.clone();
    let far_run = far.expect("entrusted").run_id;
    w.tasks.far().borrow_mut().done(&far_run, "a", json!(true));
}

/// 채우기가 닿지 않으면 확인받을 때까지 다시 보낸다.
#[test]
fn an_outcome_is_sent_until_it_is_confirmed() {
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    w.tasks.far_down.set(true);
    let id = w.task_run(&run, "x");
    w.tasks.end(&id, TaskRunState::Succeeded, Some(json!(true)));
    assert_eq!(w.notify(&id).errors.len(), 1);
    assert_eq!(w.reconcile().errors.len(), 1);
    assert!(bundle(&mut w, &run).filled.is_empty());
    w.tasks.far_down.set(false);
    w.reconcile();
    assert_eq!(w.tasks.fills.get(), 1);
    assert!(bundle(&mut w, &run).filled.contains("x"));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=succeeded b=requested c=pending"
    );
}

#[test]
fn an_older_report_does_not_undo_an_end() {
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    let task_run = w.task_run(&run, "a");
    let early = w.tasks.status(&task_run).expect("status");
    assert_eq!(early.slots["a"].state, SlotState::Requested);
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    w.tasks
        .change(&task_run, |r| r.report.slots = early.slots.clone());
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=requested b=pending c=pending"
    );
}

/// 맡은 실행을 확인하지 못해 새 회차를 열면 안의 자리는 모두 처음부터고 밖의 자리는 그대로다. 밖의 끝난 모양은
/// 새 실행에 다시 알린다.
#[test]
fn a_new_attempt_starts_every_task_inside_again() {
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    w.done(&run, "x", json!(true));
    hear(&mut w, &run);
    let task_run = w.task_run(&run, "a");
    let old = w.tasks.status(&task_run).expect("status");
    w.tasks.place_again(&task_run);
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=succeeded b=pending c=pending"
    );
    let rec = bundle(&mut w, &run);
    assert_eq!((rec.round, rec.filled.len()), (1, 1));
    assert_eq!(w.tasks.fills.get(), 2);
    let far = w.tasks.runs.borrow()[&task_run]
        .entrusted
        .clone()
        .expect("far");
    assert_eq!(far.before.len(), 1);
    assert_eq!(old.attempt_id.as_deref(), Some("1"));

    far_done(&mut w, &run, "a", json!(false));
    hear(&mut w, &run);
    far_done(&mut w, &run, "b", json!(true));
    hear(&mut w, &run);
    w.done(&run, "c", json!(true));
    assert_eq!(w.view(&run).run.state, RunState::Finished);
    assert_eq!(
        w.slot(&run, "a").output.expect("output").value,
        json!(false)
    );
    w.check_indexes();
}

/// 결과를 알 수 없는 실행. 돌던 자리만 그렇고 뒤는 기다린다. 다시 확인되면 이어 간다.
#[test]
fn an_unknown_outcome_holds_what_comes_after() {
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    let task_run = w.task_run(&run, "a");
    w.tasks
        .change(&task_run, |r| r.report.state = TaskRunState::Unknown);
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=unknown x=pending b=pending c=pending"
    );
    w.tasks
        .change(&task_run, |r| r.report.state = TaskRunState::Running);
    w.reconcile();
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=pending b=pending c=pending"
    );

    // 맡은 쪽의 자리가 결과 불명이다. 다시 돌리면 앞의 실행을 취소하고 새로 맡긴다.
    let far_run = w.far_run(&run, "a");
    {
        let mut far = w.tasks.far().borrow_mut();
        let id = far.task_run(&far_run, "a");
        far.tasks
            .change(&id, |r| r.report.state = TaskRunState::Unknown);
        far.reconcile();
    }
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=unknown x=pending b=pending c=pending"
    );
    w.retry(&run, "a").expect("retry");
    assert_eq!(*w.tasks.cancels.borrow(), std::slice::from_ref(&task_run));
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=pending b=pending c=pending"
    );
    let next = w.task_run(&run, "a");
    assert_ne!(next, task_run);
    assert!(
        w.tasks.runs.borrow()[&next]
            .entrusted
            .as_ref()
            .expect("far")
            .asked
            .again
    );
    w.check_indexes();
    // 앞 실행의 늦은 끝은 아무 자리의 것도 아니다.
    assert_eq!(w.notify(&task_run), Report::default());
}

/// 맡긴 실행이 자리를 끝내지 못하고 실패했다. 열 수 있던 자리가 그 까닭으로 실패하고 뒤는 보통 실패를 따른다.
#[test]
fn a_run_that_fails_fails_the_task_that_would_open() {
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    let task_run = w.task_run(&run, "a");
    w.tasks.change(&task_run, |r| {
        r.report.state = TaskRunState::Failed;
        r.report.error = Some(Failure::new("execution", "no machine has the labels"));
    });
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed x=skipped b=skipped c=skipped"
    );
    let error = w.slot(&run, "a").error.expect("error");
    assert_eq!(error.message, "no machine has the labels");
    assert_eq!(w.view(&run).jobs["main"].state, JobState::Failed);

    // 뒤늦게 열리는 자리도 기다리지 않고 끝난다.
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    let task_run = w.task_run(&run, "a");
    w.tasks.change(&task_run, |r| {
        r.report.state = TaskRunState::Failed;
        r.report.error = Some(Failure::new("execution", "the result is too large"));
    });
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=requested b=pending c=pending"
    );
    w.done(&run, "x", json!(true));
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=succeeded b=failed c=skipped"
    );
}

/// 맡긴 자리의 까닭은 맡은 쪽의 보고로 오고, 아무도 맡지 않은 자리의 까닭은 여기서 적는다. 따라서 건너뛴 자리에는
/// 없다.
#[test]
fn a_cancelled_task_keeps_why_wherever_it_was_cancelled() {
    for unplaced in [false, true] {
        let mut w = World::with_a_machine();
        let run = w.graph(sandwich());
        w.tasks.unplaced.set(unplaced);
        w.cancel(&run, "a").expect("cancel");
        hear(&mut w, &run);
        let a = w.slot(&run, "a");
        assert_eq!(a.state, SlotState::Cancelled);
        assert_eq!(a.cancel_cause, Some(CancelCause::Requested));
        assert_eq!(w.slot(&run, "b").cancel_cause, None);
    }
}

#[test]
fn a_task_is_cancelled_where_it_runs() {
    // 맡긴 뒤: 맡은 쪽이 취소하고 그 보고로 바뀐다.
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    w.tasks.far_down.set(true);
    let lost = w.cancel(&run, "a");
    assert!(matches!(lost, Err(Error::Tasks(_))), "{lost:?}");
    assert_eq!(w.state(&run, "a"), SlotState::Requested);
    w.tasks.far_down.set(false);
    w.cancel(&run, "a").expect("cancel");
    let after = "a=cancelled x=skipped b=skipped c=skipped";
    hear(&mut w, &run);
    assert_eq!(states(&mut w, &run), after);
    assert_eq!(*w.tasks.cancels.borrow(), Vec::<String>::new());

    // 아직 열리지 않은 안의 자리.
    let mut w = World::with_a_machine();
    let run = w.graph(sandwich());
    w.cancel(&run, "b").expect("cancel");
    assert_eq!(
        states(&mut w, &run),
        "a=requested x=pending b=cancelled c=skipped"
    );

    // 받을 머신을 아직 찾지 못했을 때: 맡긴 실행을 거두고, 열릴 자리가 남았으면 새 요청으로 맡긴다.
    for (slot, expected, requests) in [
        ("a", after, 1),
        ("b", "a=requested x=pending b=cancelled c=skipped", 2),
    ] {
        let mut w = World::with_a_machine();
        let run = w.graph(sandwich());
        let first = w.task_run(&run, "a");
        w.tasks.unplaced.set(true);
        w.tasks.far_down.set(true);
        let cancelled = w.engine().cancel_slot(&run, slot, CancelCause::Requested);
        assert!(matches!(cancelled, Ok(Cancel::Done(_))), "{cancelled:?}");
        w.tasks.far_down.set(false);
        assert_eq!(states(&mut w, &run), expected);
        let runs = w.tasks.runs.borrow().clone();
        assert_eq!(runs.len(), requests, "{slot}");
        assert_eq!(runs[&first].report.state, TaskRunState::Cancelled);
        // 거둔 실행이 쥐었던 요소는 풀로 돌아갔으므로 새 요청은 처음이 아니라고 알린다.
        let second = runs.iter().find(|(id, _)| **id != first);
        assert!(second.is_none_or(|(_, run)| run.entrusted.as_ref().unwrap().asked.again));
        // 거둔 실행의 끝은 아무것도 바꾸지 않는다.
        w.notify(&first);
        assert_eq!(states(&mut w, &run), expected);
        w.check_indexes();
    }

    // 요청이 닿기 전: 맡기지 않고 바로 끝난다.
    let mut w = World::with_a_machine();
    w.tasks.refuse_requests.set(true);
    let submitted = w.engine().submit(&one_job(sandwich()), &Value::Null, None);
    let run = submitted.expect("submit").run_id;
    w.tasks.refuse_requests.set(false);
    w.cancel(&run, "a").expect("cancel");
    assert_eq!(states(&mut w, &run), after);
    assert_eq!(w.tasks.runs.borrow().len(), 0);
    assert_eq!(w.view(&run).run.state, RunState::Finished);
}

/// 맡기기 전에 끝난 안의 자리는 다시 돌지 않는다.
#[test]
fn a_task_that_ended_before_the_rest_was_placed_stays_ended() {
    let mut w = World::with_a_machine();
    let last = json!({"depends_on": ["x", "a"], "same_machine_as": "a",
        "on_failure": {"kind": "continue_downstream"}});
    let run = w.graph(vec![
        step("x", json!({})),
        step("a", json!({"depends_on": ["x"]})),
        step("b", last),
    ]);
    w.cancel(&run, "a").expect("cancel");
    assert_eq!(states(&mut w, &run), "x=requested a=cancelled b=pending");
    w.done(&run, "x", json!(true));
    assert_eq!(states(&mut w, &run), "x=succeeded a=cancelled b=requested");
    // 맡는 머신은 돌지 않을 자리에 자원을 마련하지 않아도 된다.
    let task_run = w.slot(&run, "b").task_run.expect("a task run");
    let asked = w.tasks.runs.borrow()[&task_run].entrusted.clone();
    let tasks = asked.expect("entrusted").asked.tasks;
    assert_eq!((tasks["a"].ended, tasks["b"].ended), (true, false));
    let far_run = w.far_run(&run, "a");
    let there = w.tasks.far().borrow_mut().state(&far_run, "a");
    assert_eq!(there, SlotState::Cancelled);

    // 맡은 쪽이 새 회차를 열어도 그대로다.
    let task_run = w.task_run(&run, "b");
    w.tasks.place_again(&task_run);
    hear(&mut w, &run);
    assert_eq!(states(&mut w, &run), "x=succeeded a=cancelled b=requested");
    far_done(&mut w, &run, "b", json!(true));
    hear(&mut w, &run);
    assert_eq!(w.job(&run, "main").state, JobState::Cancelled);
    w.check_indexes();
}

/// `a`·`b` 가 한 머신에서 돌고 `x` 가 따로 도는 job. `b` 는 `a` 뒤에 돈다.
fn beside() -> Vec<Value> {
    vec![
        step("a", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        step("x", json!({})),
    ]
}

/// 안의 자리를 다시 돌리면 성공한 앞 자리까지 새 실행으로 다시 돈다.
#[test]
fn a_retry_runs_every_task_placed_together_again() {
    let mut w = World::with_a_machine();
    let run = w.graph(beside());
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    let old = w.task_run(&run, "a");
    let running = w.cancel(&run, "a");
    assert_eq!(refusal(running), Refusal::SlotState);
    far_fail(&mut w, &run, "b");
    hear(&mut w, &run);
    assert_eq!(states(&mut w, &run), "a=succeeded b=failed x=requested");
    w.retry(&run, "b").expect("retry");
    assert_eq!(states(&mut w, &run), "a=requested b=pending x=requested");
    assert_ne!(w.task_run(&run, "a"), old);
    assert_eq!(bundle(&mut w, &run).round, 1);
    w.check_indexes();
    far_done(&mut w, &run, "a", json!(true));
    far_done(&mut w, &run, "b", json!(true));
    hear(&mut w, &run);
    w.done(&run, "x", json!(true));
    assert_eq!(w.job(&run, "main").state, JobState::Succeeded);
    let frozen = w.retry(&run, "b");
    assert_eq!(refusal(frozen), Refusal::JobResultFrozen);
}

/// `a` 와 `c` 가 한 머신에서 돌고, `c` 는 밖의 `b` 도 기다린다.
fn around_b(c: Value) -> Vec<Value> {
    let mut wiring = json!({"depends_on": ["a", "b"], "same_machine_as": "a"});
    for (field, value) in c.as_object().expect("fields") {
        wiring[field] = value.clone();
    }
    let alone = |id: &str| step(id, json!({}));
    vec![alone("a"), alone("b"), alone("x"), step("c", wiring)]
}

#[test]
fn a_retry_waits_for_the_tasks_still_running_together() {
    let mut w = World::with_a_machine();
    let run = w.graph(around_b(
        json!({"on_failure": {"kind": "continue_downstream"}}),
    ));
    // `a` 가 실패해도 여는 `c` 는 `b` 를 기다린다.
    far_fail(&mut w, &run, "a");
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed b=requested x=requested c=pending"
    );
    let early = w.retry(&run, "a");
    assert_eq!(refusal(early), Refusal::BundleOpen);
    w.done(&run, "b", json!(true));
    hear(&mut w, &run);
    far_done(&mut w, &run, "c", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed b=succeeded x=requested c=succeeded"
    );
    w.retry(&run, "a").expect("retry");
    assert_eq!(
        states(&mut w, &run),
        "a=requested b=succeeded x=requested c=pending"
    );
    // 이미 끝난 밖의 자리는 요청에 함께 갔다.
    assert_eq!(bundle(&mut w, &run).filled.len(), 1);
}

/// 안의 자리가 실패해 밖의 결과를 기다리지 않고 끝난 묶음은, 밖의 자리가 아직 돌아도 다시 돌릴 수 있다. 다시 도는
/// 묶음은 그 결과를 받는다.
#[test]
fn a_group_that_ended_before_the_task_outside_runs_again_and_gets_its_outcome() {
    let mut w = World::with_a_machine();
    let run = w.graph(around_b(json!({})));
    far_fail(&mut w, &run, "a");
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed b=requested x=requested c=skipped"
    );
    w.retry(&run, "a").expect("retry");
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded b=requested x=requested c=pending"
    );
    w.done(&run, "b", json!(true));
    hear(&mut w, &run);
    far_done(&mut w, &run, "c", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded b=succeeded x=requested c=succeeded"
    );
}

/// 밖의 대신할 자리가 이미 돌았으면 그 결과가 남는다.
#[test]
fn a_retry_keeps_the_outcome_of_a_fallback_that_ran_outside() {
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        step("a", json!({"on_failure": instead("x")})),
        step("x", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        step("c", json!({})),
    ]);
    far_fail(&mut w, &run, "a");
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed x=requested b=pending c=requested"
    );
    w.done(&run, "x", json!(true));
    hear(&mut w, &run);
    far_fail(&mut w, &run, "b");
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=failed x=succeeded b=failed c=requested"
    );
    let refused = w.retry(&run, "b");
    assert_eq!(refusal(refused), Refusal::FallbackRan);
}

/// 끝난 모양을 전하는 중이거나 이미 받은 묶음이 도는 동안에는 밖의 자리를 다시 돌리지 않는다.
#[test]
fn an_outside_task_is_retried_only_after_the_tasks_that_read_it_ended() {
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        step("a", json!({})),
        step("x", json!({})),
        step(
            "b",
            json!({"depends_on": ["a", "x"], "same_machine_as": "a"}),
        ),
        step("y", json!({})),
    ]);
    w.tasks.far_down.set(true);
    let id = w.task_run(&run, "x");
    w.tasks.end(&id, TaskRunState::Failed, None);
    w.notify(&id);
    let early = w.retry(&run, "x");
    assert_eq!(refusal(early), Refusal::BundleOpen);
    w.tasks.far_down.set(false);
    w.reconcile();
    assert!(bundle(&mut w, &run).filled.contains("x"));
    let received = w.retry(&run, "x");
    assert_eq!(refusal(received), Refusal::BundleOpen);
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    let ended = "a=succeeded x=failed b=skipped y=requested";
    assert_eq!(states(&mut w, &run), ended);
    // `b` 가 뒤이므로 함께 맡겼던 `a` 까지 처음부터 돈다.
    w.retry(&run, "x").expect("retry");
    let again = "a=requested x=requested b=pending y=requested";
    assert_eq!(states(&mut w, &run), again);
    assert_eq!(bundle(&mut w, &run).round, 1);
    w.check_indexes();
}

/// 하위 실행은 자기 정의로 묶고 자기 머신을 갖는다. 부른 자리를 취소하면 맡긴 실행에도 취소가 간다.
#[test]
fn each_child_run_places_its_own_tasks_together() {
    let child = one_job(vec![
        step("a", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
    ]);
    let call = json!({"id": "sub", "call": {"definition": child, "job": "main"}});
    let mut w = World::with_a_machine();
    let run = w.submit(one_job(vec![call]));
    let child = w.view(&run).run.children[0].run_id.clone();
    assert_eq!(states(&mut w, &child), "a=requested b=pending");
    w.tasks.slow_cancel.set(true);
    w.cancel(&run, "sub").expect("cancel");
    let task_run = bundle(&mut w, &child).task_run.expect("entrusted");
    assert_eq!(*w.tasks.cancels.borrow(), [task_run]);
    assert_eq!(states(&mut w, &child), "a=cancelled b=skipped");
    assert_eq!(w.view(&child).run.state, RunState::Finished);
    w.check_indexes();

    // 요청이 닿지 않은 묶음은 바로 끝난다.
    let mut w = World::with_a_machine();
    w.tasks.refuse_requests.set(true);
    let again = one_job(vec![
        step("a", json!({})),
        step("b", json!({"same_machine_as": "a", "depends_on": ["a"]})),
    ]);
    let call = json!({"id": "sub", "call": {"definition": again, "job": "main"}});
    let submitted = w.engine().submit(&one_job(vec![call]), &Value::Null, None);
    let run = submitted.expect("submit").run_id;
    let child = w.view(&run).run.children[0].run_id.clone();
    w.tasks.refuse_requests.set(false);
    w.cancel(&run, "sub").expect("cancel");
    assert_eq!(states(&mut w, &child), "a=cancelled b=cancelled");
    assert_eq!(w.view(&child).run.state, RunState::Finished);
}

/// 실행 입력, 앞 job 의 결과, 값이 없어도 되는 입력이 한 엔진에서와 같은 값으로 온다. 입력의 이름은 자리와 겹쳐도
/// 된다.
#[test]
fn inputs_and_earlier_jobs_reach_the_tasks_inside() {
    let content = json!({"output_schema": {"type": "boolean"}, "input_schema": object(json!({
        "path": {"ref": "Path"}, "count": {"type": "int64"}, "seen": {"type": "string", "optional": true},
        "from": {"type": "json"}}))});
    let mut content = content;
    content["input_schema"]["fields"]["path"] = object(json!({"dir": {"type": "string"}}));
    let mut a = slot("a", content, json!({}));
    a["bindings"] = json!({
        "path": {"from_input": "b"},
        "count": {"from_job": "first", "pointer": "/outputs/n", "convert": "assert"},
        "seen": {"from_input": "note"},
        "from": {"literal": {"k": [1, null]}},
    });
    let b = step("b", json!({"depends_on": ["a"], "same_machine_as": "a"}));
    let definition = json!({
        "contract_version": 2,
        "types": {"Path": object(json!({"dir": {"type": "string"}}))},
        "inputs": {"b": {"ref": "Path"}, "note": {"type": "string", "optional": true}},
        "jobs": [
            {"id": "first", "graph": {"tasks": [gives("n", json!({"type": "int64"}))]},
             "result": {"n": {"from_task": "n"}}},
            {"id": "main", "needs": ["first"], "graph": {"tasks": [a, b]}},
        ],
    });
    let inputs = json!({"b": {"dir": "src"}});
    let mut whole = World::new();
    let first = whole.submit_with(local(definition.clone()), inputs.clone());
    whole.done(&first, "n", json!(9_007_199_254_740_993_i64));
    let mut w = World::with_a_machine();
    let run = w.submit_with(definition, inputs);
    w.done(&run, "n", json!(9_007_199_254_740_993_i64));
    let far_run = w.far_run(&run, "a");
    let there = w.tasks.far().borrow_mut().input(&far_run, "a");
    assert_eq!(there, whole.input(&first, "a"));
    assert_eq!(there["path"], json!({"dir": "src"}));
}

/// 제출한 머신이 쥔 요소는 그 머신의 실행이 끝까지 쥐고 맡은 머신에는 내용만 간다. 풀에서 받는 것은 맡은 머신이
/// 받는다.
#[test]
fn a_held_element_stays_and_a_taken_one_is_taken_there() {
    let tree = json!({"tree": {"type": "pool_element"}});
    let takes_tree = |id: &str, binding: Value, wiring: Value| {
        let mut out = slot(id, json!({"input_schema": object(tree.clone())}), wiring);
        out["bindings"] = json!({"tree": binding});
        out
    };
    let handed = json!({"from_task": "a", "read": "element", "pointer": "/tree"});
    let together = json!({"same_machine_as": "a"});
    let mut definition = one_job(vec![
        takes_tree("a", json!({"take": "trees"}), json!({})),
        takes_tree("b", handed.clone(), json!({})),
        takes_tree(
            "c",
            json!({"from_input": "mine"}),
            json!({"depends_on": ["a"], "same_machine_as": "a"}),
        ),
    ]);
    definition["inputs"] = json!({"mine": {"type": "pool_element"}});
    let held = json!({"held": {"pool": "trees", "id": "t1"}});
    let mut w = World::with_a_machine();
    let run = w.submit_with(definition.clone(), json!({"mine": held}));
    let asked = {
        let task_run = w.task_run(&run, "a");
        w.tasks.runs.borrow()[&task_run]
            .entrusted
            .clone()
            .expect("far")
            .asked
    };
    let own = ElementFrom::Held {
        pool: "trees".into(),
        id: "t1".into(),
    };
    assert_eq!(
        asked.elements,
        BTreeMap::from([("element:c.tree".to_string(), own)])
    );
    let far_run = w.far_run(&run, "a");
    far_done(&mut w, &run, "a", json!(1));
    {
        let mut far = w.tasks.far().borrow_mut();
        let first = far.task_run(&far_run, "a");
        let (b, c) = (far.task_run(&far_run, "b"), far.task_run(&far_run, "c"));
        let runs = far.tasks.runs.borrow();
        let take = ElementFrom::Take {
            pool: "trees".into(),
            input: None,
        };
        assert_eq!(runs[&first].elements["tree"], take);
        let from = ElementFrom::Handover {
            task_run: first,
            field: "tree".into(),
        };
        assert_eq!(runs[&b].elements["tree"], from);
        assert!(runs[&c].elements.is_empty());
        assert!(runs[&c].request["input"]["tree"]["element"].is_object());
    }

    // 제출한 머신이 쥔 요소는 함께 맡긴 자리에서 넘길 수 없다.
    let mut wrong = one_job(vec![
        takes_tree("a", json!({"from_input": "mine"}), json!({})),
        takes_tree("b", handed, together),
    ]);
    wrong["inputs"] = definition["inputs"].clone();
    let refused = w.refused_with(wrong, json!({"mine": held}));
    assert_eq!(refused.location, "/jobs/0/graph/tasks/1/bindings/tree/read");
}

/// 풀에서 받은 요소를 넘기는 자리들은 `same_machine_as` 를 적지 않아도 실행 하나로 맡긴다. 풀은 바인딩에 적었든
/// 실행 입력으로 주었든 같다. 제출한 쪽이 쥔 요소는 이 머신의 실행에서 실행으로 넘어가므로 자리마다 맡긴다.
#[test]
fn tasks_that_hand_an_element_on_are_placed_together() {
    let tree = |id: &str, binding: Value| {
        let schema = object(json!({"tree": {"type": "pool_element"}}));
        let mut out = slot(id, json!({"input_schema": schema}), json!({}));
        out["bindings"] = json!({"tree": binding});
        out
    };
    let handed = |from: &str| json!({"from_task": from, "read": "element", "pointer": "/tree"});
    let placed = |first: Value, inputs: Value| {
        let mut definition = one_job(vec![
            tree("a", first),
            step("x", json!({"depends_on": ["a"]})),
            tree("b", handed("a")),
            tree("c", handed("b")),
        ]);
        definition["inputs"] = json!({"mine": {"type": "pool_element"}});
        let mut w = World::with_a_machine();
        let run = w.submit_with(definition, inputs);
        let bundles = w.view(&run).run.bundles.clone();
        bundles.into_iter().map(|b| b.slots).collect::<Vec<_>>()
    };
    let mine = json!({"from_input": "mine"});
    let taken = json!({"mine": {"take": "trees"}});
    let held = json!({"mine": {"held": {"pool": "trees", "id": "t1"}}});
    assert_eq!(
        placed(json!({"take": "trees"}), json!({})),
        [["a", "b", "c"]]
    );
    assert_eq!(placed(mine.clone(), taken), [["a", "b", "c"]]);
    assert_eq!(placed(mine, held), Vec::<Vec<String>>::new());
}

/// 세션을 읽는 자리는 연 자리와 한 머신에 간다. 이어받는 agent 는 그 연결이 있어야 한다.
#[test]
fn a_session_is_continued_on_the_machine_that_opened_it() {
    let ask = slot("a", json!({"session": {}}), json!({}));
    let next = |binding: Value| {
        let content = json!({"continues": "/talk", "input_schema": object(json!({"talk": {"type": "string"}}))});
        let mut out = slot("b", content, json!({}));
        out["bindings"] = json!({"talk": binding});
        out
    };
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        ask.clone(),
        next(json!({"from_task": "a", "read": "session"})),
    ]);
    let far_run = w.far_run(&run, "a");
    {
        let mut far = w.tasks.far().borrow_mut();
        let id = far.task_run(&far_run, "a");
        far.tasks
            .change(&id, |r| r.report.session = Some(json!("s-1")));
        far.done(&far_run, "a", json!(1));
        assert_eq!(far.input(&far_run, "b"), json!({"talk": "s-1"}));
    }
    hear(&mut w, &run);
    assert_eq!(w.slot(&run, "a").session, Some(json!("s-1")));

    let refused = w.refused(one_job(vec![ask, next(json!({"literal": "s-1"}))]));
    assert_eq!(
        refused.location,
        "/jobs/0/graph/tasks/1/task/command/session"
    );
}

/// 마스터가 직접 돌리는 자리와 하위 호출은 묶을 수 없다.
#[test]
fn a_task_without_a_machine_of_its_own_cannot_share_one() {
    let mut w = World::with_a_machine();
    let here = slot(
        "b",
        json!({"here": true}),
        json!({"depends_on": ["a"], "same_machine_as": "a"}),
    );
    let refused = w.refused(one_job(vec![step("a", json!({})), here]));
    assert_eq!(refused.location, "/jobs/0/graph/tasks/1/same_machine_as");
}

/// 성공했지만 너무 커서 오지 못한 출력. 읽는 자리가 입력을 만들지 못해 실패하고, 결과에는 그 까닭이 남는다.
#[test]
fn an_output_too_large_to_send_fails_only_the_task_that_reads_it() {
    let mut w = World::with_a_machine();
    let mut definition = one_job(vec![
        step("a", json!({})),
        step("b", json!({"depends_on": ["a"], "same_machine_as": "a"})),
        reader("x", boolean(), json!({"from_task": "a"}), json!({})),
    ]);
    definition["jobs"][0]["result"] = json!({"big": {"from_task": "a"}});
    let run = w.submit(definition);
    far_done(&mut w, &run, "a", json!(true));
    let task_run = w.task_run(&run, "a");
    let mut report = w.tasks.status(&task_run).expect("status");
    report.slots.get_mut("a").expect("a").output = None;
    w.tasks.change(&task_run, |r| r.report.slots = report.slots);
    hear(&mut w, &run);
    assert_eq!(states(&mut w, &run), "a=succeeded b=requested x=failed");
    w.tasks.change(&task_run, |r| r.report.slots.clear());
    far_done(&mut w, &run, "b", json!(true));
    hear(&mut w, &run);
    let missing = w.doc(&run, "main")["output_missing"].clone();
    assert_eq!(missing, json!([{"name": "big", "reason": "too_large"}]));
}

/// 지금 받을 수 없어 시작하지 않은 실행은 다른 자리를 열지 않고 끝난다.
#[test]
fn a_run_that_was_not_admitted_opens_nothing_else() {
    let mut w = World::new();
    let run = w.local_graph(vec![
        step("a", json!({"on_failure": instead("x")})),
        step("x", json!({})),
        step(
            "b",
            json!({"depends_on": ["x"], "on_failure": {"kind": "continue_downstream"}}),
        ),
    ]);
    let id = w.task_run(&run, "a");
    w.tasks.end(&id, TaskRunState::Failed, None);
    w.tasks.change(&id, |r| {
        r.report.error.as_mut().expect("error").code = Some(json!("admission_busy"));
    });
    w.notify(&id);
    assert_eq!(states(&mut w, &run), "a=failed x=cancelled b=cancelled");
    assert_eq!(w.view(&run).run.state, RunState::Finished);
    assert_eq!(w.tasks.runs.borrow().len(), 1);
}

/// 안에서 고른 경로가 밖을 열고, 밖에서 고른 경로가 안을 연다. 자리마다의 끝을 바꾼 비교는 `given_tests` 에 있다.
#[test]
fn a_route_opens_tasks_on_the_other_machine() {
    let mut w = World::with_a_machine();
    let run = w.graph(vec![
        step("a", json!({"transitions": routes("x", "y")})),
        step("x", json!({"transitions": routes("b", "c")})),
        step("y", json!({})),
        step("b", json!({"same_machine_as": "a"})),
        step("c", json!({"same_machine_as": "a"})),
    ]);
    far_done(&mut w, &run, "a", json!(true));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=requested y=skipped b=pending c=pending"
    );
    w.done(&run, "x", json!(false));
    hear(&mut w, &run);
    assert_eq!(
        states(&mut w, &run),
        "a=succeeded x=succeeded y=skipped b=skipped c=requested"
    );
}

/// 함께 맡는 task 마다, 고르는 쪽이 머신과 세션을 정하는 데 볼 것을 싣는다.
#[test]
fn a_request_says_what_each_task_takes_and_continues() {
    let mut w = World::with_a_machine();
    let element = |extra: Value| {
        json!({"input_schema": object(json!({"tree": {"type": "pool_element"}})), "session": {},
            "output_schema": {"type": "boolean"}, "more": extra})
    };
    let mut a = slot("a", element(json!(1)), json!({}));
    a["bindings"] = json!({"tree": {"take": "trees"}});
    let content = json!({"continues": "/before", "input_schema":
        object(json!({"before": {"type": "string"}}))});
    let mut b = slot("b", content, json!({}));
    b["bindings"] = json!({"before": {"from_task": "a", "read": "session"}});
    let run = w.graph(vec![a, b]);
    let task_run = w.slot(&run, "a").task_run.expect("a task run");
    let asked = w.tasks.runs.borrow()[&task_run].entrusted.clone();
    let asked = asked.expect("entrusted").asked;
    let of = |id: &str| {
        let task = &asked.tasks[id];
        let pools: Vec<&str> = task.pools.iter().map(String::as_str).collect();
        let sessions: Vec<&str> = task.sessions.iter().map(String::as_str).collect();
        (pools.join(" "), sessions.join(" "), task.opens, task.ended)
    };
    assert_eq!(of("a"), ("trees".into(), String::new(), true, false));
    assert_eq!(of("b"), (String::new(), "a".into(), false, false));
}

/// 맡는 쪽은 맡자마자 열리는 자리를 제출만 보고 안다. 맡기는 쪽이 적은 것과 같다.
#[test]
fn what_opens_at_once_is_known_from_the_submission() {
    let w = World::new();
    let two = json!({"contract_version": 2, "jobs": [
        {"id": "one", "graph": {"tasks": [step("a", json!({})), step("b", json!({"depends_on": ["a"]}))]}},
        {"id": "two", "needs": ["one"], "graph": {"tasks": [step("c", json!({}))]}},
        {"id": "three", "graph": {"tasks": [step("d", json!({}))]}}]});
    let prepared = Prepared::read(&two, &Value::Null, &w.tasks).expect("a workflow");
    assert_eq!(prepared.opening(), ["a", "d"]);

    let given = json!({"id": "x", "given": {"output": {"type": "boolean"}}});
    let after = step("b", json!({"depends_on": ["x"]}));
    let stopped = step("s", json!({}));
    let definition = one_job(vec![given, after, stopped]);
    let opening = |inputs: Value| {
        let prepared = Prepared::entrusted(&definition, &inputs, &w.tasks).expect("entrusted");
        let opening = prepared.opening().into_iter().map(String::from);
        opening.collect::<Vec<_>>()
    };
    assert_eq!(opening(json!({})), ["s"]);
    let done = json!({"state": "succeeded", "output": {"value": true}});
    let ended = json!({"state": "cancelled"});
    assert_eq!(opening(json!({"x": done, "s": ended})), ["b"]);
}

/// 하위 workflow 의 task 도 머신을 골라 맡긴다. 이 머신에서만 도는 정의는 맡기지 않는다.
#[test]
fn the_tasks_placed_together_are_listed_with_those_of_called_workflows() {
    let w = World::new();
    let child = one_job(vec![step("inner", json!({}))]);
    let mut slots = sandwich();
    slots.push(json!({"id": "call", "call": {"definition": child, "job": "main"}}));
    let definition = one_job(slots);
    let shared = |definition: Value| {
        let prepared = Prepared::read(&definition, &Value::Null, &w.tasks).expect("a workflow");
        let shared = prepared.shared(&w.tasks).expect("bundles");
        let shared = shared.into_iter().map(|s| (s.location, s.tasks.len()));
        shared.collect::<Vec<_>>()
    };
    let at = |n: usize| format!("/jobs/0/graph/tasks/{n}");
    let inner = format!("{}/call/definition/jobs/0/graph/tasks/0", at(4));
    assert_eq!(
        shared(definition.clone()),
        [(at(0), 2), (at(1), 1), (at(3), 1), (inner, 1)]
    );
    let mut own = local(definition);
    own["jobs"][0]["graph"]["tasks"][4]["call"]["definition"]["local"] = json!(true);
    assert_eq!(shared(own), []);
}

/// 묶음 밖의 입력과 job 의 결과가 읽는 출력만 표시한다. 순서만 기다리는 것과 안에서만 읽는 것은 표시하지 않는다.
#[test]
fn the_outputs_read_outside_are_marked_where_the_tasks_run() {
    let inside = |id: &str, more: Value| {
        let mut wiring = json!({"same_machine_as": "a"});
        for (key, value) in more.as_object().expect("wiring") {
            wiring[key] = value.clone();
        }
        step(id, wiring)
    };
    let after = json!({"depends_on": ["a"]});
    let mut gather = slot(
        "gather",
        json!({"here": true, "input_schema": object(json!({"records": {"type": "json"}}))}),
        json!({}),
    );
    gather["bindings"] = json!({"records": {"records_of": ["recorded"]}});
    let either = json!({"one_of": [{"from_task": "left"}, {"from_task": "right"}]});
    let mut definition = one_job(vec![
        step("a", json!({})),
        reader(
            "within",
            boolean(),
            json!({"from_task": "a"}),
            json!({"same_machine_as": "a"}),
        ),
        inside("value", after.clone()),
        inside("left", after.clone()),
        inside("right", after.clone()),
        inside("recorded", after.clone()),
        inside("result", after.clone()),
        inside("order", after),
        reader("x", boolean(), json!({"from_task": "value"}), json!({})),
        reader("y", boolean(), either, json!({})),
        step("z", json!({"depends_on": ["order"]})),
        gather,
    ]);
    definition["jobs"][0]["result"] = json!({"out": {"from_task": "result"}});
    let mut w = World::with_a_machine();
    let run = w.submit(definition.clone());
    let far_run = w.far_run(&run, "a");
    let there = w.tasks.far().borrow_mut().view(&far_run).run;
    let slots = there.jobs[0].slots.iter();
    let marked = slots.filter(|s| s.read_outside).map(|s| s.id.as_str());
    assert_eq!(
        marked.collect::<Vec<_>>(),
        ["value", "left", "right", "recorded", "result"]
    );

    // 직접 낸 정의에는 적을 수 없다.
    definition["jobs"][0]["graph"]["tasks"][0]["read_outside"] = json!(true);
    let refused = w.refused(definition);
    assert_eq!(refused.location, "/jobs/0/graph/tasks/0/read_outside");
}

/// 제출할 때 재는 요청은 실제로 맡길 요청과 같고, 하위 workflow 의 묶음도 든다.
#[test]
fn what_will_be_placed_together_is_known_from_the_submission() {
    let child = one_job(vec![
        step("first", json!({})),
        step("in", json!({})),
        step("on", json!({"depends_on": ["in"], "same_machine_as": "in"})),
    ]);
    let mut slots = sandwich();
    slots.push(json!({"id": "call", "call": {"definition": child, "job": "main"}}));
    let definition = one_job(slots);
    let mut w = World::with_a_machine();
    let planned = |w: &World, definition: &Value| {
        let prepared = Prepared::read(definition, &Value::Null, &w.tasks).expect("a workflow");
        prepared.planned(&w.tasks).expect("requests")
    };
    let found = planned(&w, &definition);
    let at: Vec<&str> = found
        .iter()
        .flat_map(|p| &p.locations)
        .map(String::as_str)
        .collect();
    assert_eq!(
        at,
        [
            "/jobs/0/graph/tasks/0",
            "/jobs/0/graph/tasks/2",
            "/jobs/0/graph/tasks/4/call/definition/jobs/0/graph/tasks/1",
            "/jobs/0/graph/tasks/4/call/definition/jobs/0/graph/tasks/2"
        ]
    );
    let run = w.submit(definition.clone());
    let child = w.view(&run).run.children[0].run_id.clone();
    for (found, (run, slot)) in found.into_iter().zip([(run, "a"), (child, "in")]) {
        let task_run = w.task_run(&run, slot);
        let asked = w.tasks.runs.borrow()[&task_run].entrusted.clone();
        let mut asked = asked.expect("entrusted").asked;
        asked.key = String::new();
        assert_eq!(found.request, asked);
    }
    assert_eq!(planned(&w, &local(definition)), []);
}

/// 요청 키로 낸 실행은 자리가 바뀔 때마다 보고에 든다. 바뀌지 않았거나 키가 없으면 들지 않는다.
#[test]
fn a_submission_with_a_key_is_named_whenever_a_task_of_it_moves() {
    let mut w = World::new();
    let definition = local(one_job(beside()));
    let options = StartOptions {
        request_key: Some("k".into()),
        request_digest: Some("d".into()),
        ..StartOptions::default()
    };
    let prepared = Prepared::read(&definition, &Value::Null, &w.tasks).expect("prepared");
    let started = w.engine().start(prepared, options).expect("start");
    let run = started.run_id;
    let named = |report: Report| report.moved_runs.into_iter().collect::<Vec<_>>();
    assert_eq!(named(started.report), std::slice::from_ref(&run));
    assert_eq!(named(w.reconcile()), Vec::<String>::new());
    assert_eq!(
        named(w.done(&run, "a", json!(true))),
        std::slice::from_ref(&run)
    );

    let submitted = w.engine().submit(&definition, &Value::Null, None);
    let submitted = submitted.expect("submit");
    assert!(submitted.report.written > 0);
    assert_eq!(named(submitted.report), Vec::<String>::new());
}
