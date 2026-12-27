//! 자리 상태를 화면 상태로 옮기고 행의 대표 상태를 정하는지.

use super::*;
use crate::runtime::workflow_query::fixtures::{
    card, cards, edge, host, job, run, run_of, slot, slot_in,
};
use tasty_agent::TaskState;
use tasty_workflow::{JobState, SlotState};
use tasty_workflow_runtime::view::{EdgeKind, WorkflowRun};

fn row(run: &WorkflowRun) -> RunRow {
    host(vec![run.clone()], Vec::new()).rows.remove(0)
}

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
    let rollup = |run: &_| row(run).slots.rollup();
    assert_eq!(rollup(&run), WorkflowStatus::PartiallyFailed);
    // c 뒤에 b 가 이어지면 끝까지 성공한 갈래가 없다.
    run.edges.push(edge("c", "b", EdgeKind::DependsOn));
    assert_eq!(rollup(&run), WorkflowStatus::Failed);
    // 대신한 자리가 성공했으면 실패로 세지 않는다.
    run.jobs[0].slots[1].recovered = true;
    assert_eq!(rollup(&run), WorkflowStatus::Succeeded);
}

#[test]
fn a_blocked_slot_is_not_progress() {
    let blocked = SlotView {
        blocked: true,
        ..slot("b", None)
    };
    let unknown = slot_in("a", SlotState::Unknown);
    let row = row(&run("r1", vec![("build", vec![unknown, blocked])]));
    assert_eq!(row.slots.rollup(), WorkflowStatus::Waiting);
    assert_eq!((row.attention, row.awaiting), (2, 0));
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
        row(&run_of("r1", vec![cancelled(), other]))
    };
    let alone = row(&run_of("r1", vec![cancelled()]));
    assert_eq!(alone.slots.rollup(), WorkflowStatus::Cancelled);
    for (slot, shown) in [
        (SlotState::Requested, WorkflowStatus::Running),
        (SlotState::Requesting, WorkflowStatus::Ready),
        (SlotState::Pending, WorkflowStatus::Waiting),
    ] {
        assert_eq!(
            beside(JobState::Active, slot).slots.rollup(),
            shown,
            "{slot:?}"
        );
    }
    let failed = beside(JobState::Failed, SlotState::Failed);
    assert_eq!(failed.slots.rollup(), WorkflowStatus::Cancelled);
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
    assert_eq!(row(&run).slots.rollup(), WorkflowStatus::Failed);
}
