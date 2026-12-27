//! 자리 상태를 화면 상태로 옮기고 실행을 요약하는지.

use super::*;
use crate::runtime::workflow_query::fixtures::{
    activity, card, cards, edge, host, job, run, run_of, slot, slot_in,
};
use tasty_agent::TaskState;

#[test]
fn only_a_requested_slot_looks_at_its_task_run() {
    let known = cards(vec![
        card("queued", TaskState::Ready),
        card("started", TaskState::Running),
    ]);
    let status = |slot: SlotView| slot_status(&slot, &known);
    assert_eq!(status(slot("a", Some("queued"))), WorkflowStatus::Ready);
    assert_eq!(status(slot("a", Some("started"))), WorkflowStatus::Running);
    assert_eq!(status(slot("a", Some("erased"))), WorkflowStatus::Running);
    // 자리의 결과가 확정됐으면 task 실행이 무엇이든 자리의 상태다.
    for (state, shown) in [
        (SlotState::Pending, WorkflowStatus::Waiting),
        (SlotState::Requesting, WorkflowStatus::Ready),
        (SlotState::Unknown, WorkflowStatus::Unknown),
        (SlotState::Succeeded, WorkflowStatus::Succeeded),
        (SlotState::Failed, WorkflowStatus::Failed),
        (SlotState::Cancelled, WorkflowStatus::Cancelled),
        (SlotState::Skipped, WorkflowStatus::Skipped),
    ] {
        let slot = SlotView {
            state,
            ..slot("a", Some("queued"))
        };
        assert_eq!(status(slot), shown, "{state:?}");
    }
}

#[test]
fn a_failure_beside_a_finished_branch_is_a_partial_failure() {
    let mut run = run(
        "r1",
        vec![(
            "build",
            vec![
                slot_in("a", SlotState::Succeeded),
                slot_in("b", SlotState::Failed),
                slot_in("c", SlotState::Succeeded),
            ],
        )],
    );
    run.edges = vec![edge("a", "b", EdgeKind::DependsOn)];
    let none = Cards::new();
    assert_eq!(
        slot_counts(&run, &none).rollup(),
        WorkflowStatus::PartiallyFailed
    );
    // c 뒤에 b 가 이어지면 끝까지 성공한 갈래가 없다.
    run.edges.push(edge("c", "b", EdgeKind::DependsOn));
    assert_eq!(slot_counts(&run, &none).rollup(), WorkflowStatus::Failed);
    // 대신한 자리가 성공했으면 실패로 세지 않는다.
    run.jobs[0].slots[1].recovered = true;
    assert_eq!(slot_counts(&run, &none).rollup(), WorkflowStatus::Succeeded);
}

#[test]
fn a_blocked_slot_is_not_progress() {
    let blocked = SlotView {
        blocked: true,
        ..slot("b", None)
    };
    let unknown = slot_in("a", SlotState::Unknown);
    let run = run("r1", vec![("build", vec![unknown, blocked])]);
    let summary = summarize(&run, &Cards::new());
    assert_eq!(summary.rollup, WorkflowStatus::Waiting);
    assert_eq!((summary.attention, summary.awaiting), (2, 0));
}

/// 취소로 끝난 job 이 있는 실행은 취소다. 진행이 먼저이고, 다른 job 의 실패보다는 취소가 먼저다.
#[test]
fn a_run_with_a_cancelled_job_is_cancelled_once_it_stops() {
    let cancelled = || {
        let slots = vec![
            slot_in("a", SlotState::Succeeded),
            slot_in("b", SlotState::Cancelled),
        ];
        job("migrate", JobState::Cancelled, &[], slots)
    };
    let beside = |state: JobState, slot: SlotState| {
        let other = job("other", state, &[], vec![slot_in("c", slot)]);
        summarize(&run_of("r1", vec![cancelled(), other]), &Cards::new())
    };
    let alone = summarize(&run_of("r1", vec![cancelled()]), &Cards::new());
    assert_eq!(alone.rollup, WorkflowStatus::Cancelled);
    for (slot, shown) in [
        (SlotState::Requested, WorkflowStatus::Running),
        (SlotState::Requesting, WorkflowStatus::Ready),
        (SlotState::Pending, WorkflowStatus::Waiting),
    ] {
        assert_eq!(beside(JobState::Active, slot).rollup, shown, "{slot:?}");
    }
    let failed = beside(JobState::Failed, SlotState::Failed);
    assert_eq!(failed.rollup, WorkflowStatus::Cancelled);
    assert_eq!(failed.attention, 1);
}

/// 실행의 취소는 job 의 기록으로 정한다. 실패로 끝난 job 안의 취소한 자리는 실행을 취소로 만들지 않는다.
#[test]
fn a_cancelled_slot_in_a_failed_job_leaves_the_run_failed() {
    let slots = vec![
        slot_in("a", SlotState::Failed),
        slot_in("b", SlotState::Cancelled),
    ];
    let run = run_of("r1", vec![job("build", JobState::Failed, &[], slots)]);
    assert_eq!(
        summarize(&run, &Cards::new()).rollup,
        WorkflowStatus::Failed
    );
}

#[test]
fn the_summary_counts_jobs_waits_and_the_last_change() {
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
    assert_eq!(run_name(&run), "r1");
    let summary = summarize(&run, &cards(vec![asking]));
    assert_eq!(
        summary,
        RunSummary {
            rollup: WorkflowStatus::Running,
            jobs: JobCounts {
                done: 2,
                total: 3,
                not_started: 1,
                open: true,
            },
            attention: 1,
            awaiting: 1,
            updated_at: 70,
        }
    );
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
    let timing = run_timing(&host.runs[0], &host, 999);
    assert_eq!((timing.elapsed_ms, timing.executing_ms), (100, 50));
    assert_eq!((timing.waiting_ms, timing.unmeasured_ms), (50, 0));
    assert_eq!(run_timing(&host.runs[1], &host, 999).elapsed_ms, 999);
}
