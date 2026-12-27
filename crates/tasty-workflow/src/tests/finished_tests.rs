//! 다른 머신에서 끝난 실행의 기록을 옮겨 끝난 실행으로 저장하기.

use serde_json::{Map, Value, json};

use super::given_tests::step;
use super::support::*;
use crate::*;

fn definition() -> Value {
    one_job(vec![
        gives("make", object(json!({"n": {"type": "int64"}}))),
        after("then", &["make"]),
    ])
}

/// 한 머신에서 돌아 끝난 실행의 기록.
fn finished_elsewhere() -> FinishedRun {
    let mut w = World::new();
    let run = w.submit(definition());
    assert_eq!(FinishedRun::of(&w.view(&run)), None);
    w.done(&run, "make", json!({"n": 7}));
    w.fail(&run, "then");
    FinishedRun::of(&w.view(&run)).expect("a finished run")
}

fn options(id: &str) -> KeepOptions {
    KeepOptions {
        run_id: id.into(),
        request_key: "key".into(),
        request_digest: "digest of key".into(),
        ran_on: RanOn {
            device_id: "laptop".into(),
            recorded_at: 40,
            received_at: 50,
        },
    }
}

fn keep(w: &mut World, id: &str, definition: &Value, finished: FinishedRun) -> Result<()> {
    let prepared = Prepared::read(definition, &Value::Null, &w.tasks)?;
    keep_finished(&mut w.disk, prepared, finished, options(id))
}

#[test]
fn a_record_from_another_machine_becomes_a_finished_run_without_running() {
    let finished = finished_elsewhere();
    // 기록은 글로 바꿔 보낸다.
    let sent = serde_json::to_value(&finished).expect("json");
    let finished: FinishedRun = serde_json::from_value(sent).expect("read");
    let mut w = World::new();
    keep(&mut w, "moved", &definition(), finished.clone()).expect("kept");

    let view = w.view("moved");
    assert_eq!(view.run.state, RunState::Finished);
    assert_eq!(view.run.ran_on, Some(options("moved").ran_on));
    assert_eq!(view.run.request_key.as_deref(), Some("key"));
    assert_eq!(view.run.finished_at, Some(finished.finished_at));
    assert_eq!(view.jobs["main"].state, finished.jobs["main"].state);
    let make = w.slot("moved", "make");
    assert_eq!(make.output.expect("an output").value, json!({"n": 7}));
    assert_eq!(make.task_run, None);
    assert_eq!(w.state("moved", "then"), SlotState::Failed);

    // 다시 확인해도 도는 것이 없고 색인도 맞다.
    w.reconcile();
    assert_eq!(w.view("moved").run.state, RunState::Finished);
    assert!(
        w.engine()
            .retry_slot("moved", "then", &Map::new(), &mut Report::default())
            .is_err()
    );
    w.check_indexes();
}

#[test]
fn a_record_that_does_not_fit_its_definition_stores_nothing() {
    let finished = finished_elsewhere();
    let mut w = World::new();
    let other = one_job(vec![plain("make")]);
    assert!(keep(&mut w, "a", &other, finished.clone()).is_err());

    let mut open = finished.clone();
    open.slots.get_mut("then").expect("a slot").state = SlotState::Pending;
    assert!(keep(&mut w, "b", &definition(), open).is_err());
    assert!(w.disk.entries.is_empty());

    keep(&mut w, "c", &definition(), finished.clone()).expect("kept");
    assert!(keep(&mut w, "c", &definition(), finished).is_err());
}

#[test]
fn a_record_is_kept_from_the_time_it_was_received() {
    let mut w = World::new();
    keep(&mut w, "moved", &definition(), finished_elsewhere()).expect("kept");
    let since = |w: &World, cutoff| received_since(&w.disk, cutoff).expect("read");
    assert_eq!(since(&w, 49), ["key".to_string()].into());
    assert!(since(&w, 50).is_empty());
}

/// 이 머신에서 돌았으면 함께 맡겼을 정의도, 옮겨 온 실행에는 맡긴 기록이 없다. 그대로 읽히고 재시도는 거절된다.
#[test]
fn a_record_of_steps_that_share_a_machine_keeps_no_entrusted_run() {
    let shared = one_job(vec![
        step("make", json!({})),
        step(
            "then",
            json!({"depends_on": ["make"], "same_machine_as": "make"}),
        ),
    ]);
    let mut elsewhere = World::new();
    let run = elsewhere.submit(local(shared.clone()));
    elsewhere.done(&run, "make", json!(true));
    elsewhere.fail(&run, "then");
    let finished = FinishedRun::of(&elsewhere.view(&run)).expect("a finished run");

    let mut w = World::with_a_machine();
    let placed = w.submit(shared.clone());
    assert_eq!(w.view(&placed).bundles.len(), 1);
    keep(&mut w, "moved", &shared, finished).expect("kept");
    let view = w.view("moved");
    assert!(view.run.bundles.is_empty() && view.bundles.is_empty());
    w.reconcile();
    assert_eq!(w.state("moved", "make"), SlotState::Succeeded);
    assert_eq!(w.state("moved", "then"), SlotState::Failed);
    let mut report = Report::default();
    assert!(
        w.engine()
            .retry_slot("moved", "then", &Map::new(), &mut report)
            .is_err()
    );
    w.check_indexes();
}
