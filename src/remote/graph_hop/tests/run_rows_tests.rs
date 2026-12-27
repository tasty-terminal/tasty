//! 실행을 행으로 세고, 이 호스트가 자기에게 맡긴 실행을 빼는지.

use super::*;
use crate::runtime::workflow_query::fixtures::{
    activity, card, host, job, run, run_of, slot, slot_in,
};
use tasty_agent::TaskState;

#[test]
fn the_row_counts_jobs_waits_and_the_last_change() {
    let mut asking = card("tr-1", TaskState::Running);
    asking.activity = activity("awaiting_input");
    asking.started_at = Some(70);
    let done = SlotView {
        finished_at: Some(50),
        ..slot_in("a", SlotState::Succeeded)
    };
    let mut run = run_of(
        "r1",
        vec![
            job("build", JobState::Succeeded, &[], vec![done]),
            job(
                "ask",
                JobState::Active,
                &["build"],
                vec![slot("b", Some("tr-1"))],
            ),
            job("site", JobState::NotStarted, &[], Vec::new()),
        ],
    );
    run.created_at = 10;
    let row = host(vec![run], vec![asking]).rows.remove(0);
    assert_eq!(row.name(), "r1");
    let jobs = JobCounts {
        done: 2,
        total: 3,
        not_started: 1,
        open: true,
    };
    assert_eq!(row.jobs, jobs);
    assert_eq!((row.slots.running, row.slots.total()), (1, 2));
    assert_eq!((row.attention, row.awaiting), (1, 1));
    assert_eq!(row.updated_at, 70);
    let wire = serde_json::to_value(&row).expect("a row");
    assert_eq!(
        wire["slots"].get("failed"),
        None,
        "zero counts are left out"
    );
    assert_eq!(serde_json::from_value::<RunRow>(wire).expect("a row"), row);
}

/// 부모의 시간에는 하위 실행이 돈 시간이 들어가고, 겹친 구간은 한 번만 센다.
#[test]
fn the_time_of_a_run_covers_the_runs_it_called() {
    let worked = |id: &str, from: u64, to: u64| {
        let mut card = card(id, TaskState::Succeeded);
        card.activity = serde_json::from_value(serde_json::json!({
            "phase": "finished", "start": from, "end": to, "running": null,
            "executed": to - from, "unknown_from": null, "spans": [[from, to]],
        }))
        .expect("activity");
        card
    };
    let mut parent = run("r1", vec![("build", vec![slot("a", Some("tr-1"))])]);
    parent.created_at = 100;
    parent.finished_at = Some(200);
    parent.children = vec![tasty_workflow::Child {
        slot_id: "call".into(),
        round: 1,
        run_id: "r2".into(),
    }];
    let child = run("r2", vec![("review", vec![slot("b", Some("tr-2"))])]);
    let cards = vec![worked("tr-1", 110, 140), worked("tr-2", 130, 160)];
    let host = host(vec![parent, child], cards);
    let host = host.with_rows(999);
    let timing = host.rows[0].timing;
    assert_eq!((timing.elapsed_ms, timing.executing_ms), (100, 50));
    assert_eq!((timing.waiting_ms, timing.unmeasured_ms), (50, 0));
    assert_eq!(host.rows[1].timing.elapsed_ms, 999);
}

/// 이 호스트가 자기에게 맡겨 생긴 단독 실행은 맡긴 실행이 같은 호스트에 있을 때만 뺀다. 사람이 볼 것이 있으면
/// 남긴다.
#[test]
fn a_run_placed_by_a_run_of_this_host_is_left_out() {
    let asker = || run("asker", vec![("build", vec![slot("a", Some("tr-1"))])]);
    let placed = |state, key: &str| {
        let mut placed = run("placed", vec![("task", vec![slot_in("task", state)])]);
        placed.request_key = Some(key.into());
        placed
    };
    let key = tasty_agent::task::placed::submission_key("tr-1#1", 7);
    let ids = |runs| -> Vec<String> {
        let rows = host(runs, Vec::new()).rows;
        rows.into_iter().map(|row| row.run_id).collect()
    };
    let done = || placed(SlotState::Succeeded, &key);
    assert_eq!(ids(vec![asker(), done()]), ["asker"]);
    assert_eq!(ids(vec![done()]), ["placed"], "the asker is elsewhere");
    let failed = placed(SlotState::Failed, &key);
    assert_eq!(ids(vec![asker(), failed]), ["asker", "placed"]);
    let own = placed(SlotState::Succeeded, "nightly");
    assert_eq!(ids(vec![asker(), own]), ["asker", "placed"]);
}
