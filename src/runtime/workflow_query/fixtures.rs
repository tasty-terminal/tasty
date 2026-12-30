//! 시험용 실행과 task 실행. 읽기 함수를 거치지 않고 보기 타입의 값을 바로 만든다.

use serde_json::json;
use tasty_agent::TaskState;
use tasty_task_runtime::run_card::TaskRunCard;
use tasty_workflow::{JobState, PinnedTask, RunState, SlotState, StartWhen};
use tasty_workflow_runtime::view::{
    EdgeFrom, EdgeKind, EdgeView, FailurePolicy, JobView, SlotView, SlotWork, WorkflowRun,
};

use super::HostWorkflows;

pub(crate) fn activity(phase: &str) -> tasty_agent::task::timing::Activity {
    serde_json::from_value(
        json!({"phase": phase, "start": 0, "end": null, "running": null,
        "executed": 0, "unknown_from": null}),
    )
    .expect("activity")
}

/// `true` 를 돌리는 run task 의 실행.
pub(crate) fn card(run_id: &str, state: TaskState) -> TaskRunCard {
    let phase = if matches!(state, TaskState::Running) {
        "executing"
    } else {
        "finished"
    };
    TaskRunCard {
        run_id: run_id.to_string(),
        task_id: format!("task-of-{run_id}"),
        task_version: "v1".into(),
        workspace_id: 1,
        name: "a task".into(),
        state,
        command_kind: "run".into(),
        command_text: "true".into(),
        created_at: 0,
        started_at: None,
        finished_at: None,
        attempt: None,
        attempt_id: None,
        activity: activity(phase),
        exit_code: None,
        error_tail: None,
        output_tail: None,
        output_dropped: None,
        output: None,
        provider: None,
        surface_id: None,
        awaiting_input_since: None,
        postprocess: None,
        input_wait: None,
        answer_command: None,
        wait_closed: None,
        budget_wait: None,
        placed_on: None,
        together: Default::default(),
        unconfirmed: Vec::new(),
    }
}

/// `state` 인 자리. task 실행은 없다.
pub(crate) fn slot_in(id: &str, state: SlotState) -> SlotView {
    SlotView {
        id: id.to_string(),
        work: SlotWork::Task(PinnedTask {
            task_id: format!("task-of-{id}"),
            version: "v1".into(),
        }),
        on_failure: FailurePolicy::Abort,
        state,
        task_run: None,
        attempt_id: None,
        exit_code: None,
        skip: None,
        error: None,
        cancel_cause: None,
        finished_at: None,
        output: None,
        recovered: false,
        blocked: false,
    }
}

/// task 실행을 요청한 자리. `task_run` 이 없으면 아직 기다리는 자리다.
pub(crate) fn slot(id: &str, task_run: Option<&str>) -> SlotView {
    let state = if task_run.is_some() {
        SlotState::Requested
    } else {
        SlotState::Pending
    };
    SlotView {
        task_run: task_run.map(str::to_owned),
        ..slot_in(id, state)
    }
}

pub(crate) fn job(id: &str, state: JobState, needs: &[&str], slots: Vec<SlotView>) -> JobView {
    JobView {
        id: id.to_string(),
        needs: needs.iter().map(|n| n.to_string()).collect(),
        start_when: StartWhen::AllSucceeded,
        state,
        opened_at: None,
        finished_at: None,
        not_started: None,
        result: None,
        slots,
    }
}

pub(crate) fn run_of(run_id: &str, jobs: Vec<JobView>) -> WorkflowRun {
    WorkflowRun {
        run_id: run_id.to_string(),
        name: None,
        version: None,
        state: RunState::Open,
        created_at: 0,
        finished_at: None,
        request_key: None,
        created_by_surface: None,
        answerer: None,
        answering: Default::default(),
        inputs: serde_json::Value::Null,
        jobs,
        edges: Vec::new(),
        parent: None,
        children: Vec::new(),
        ran_on: None,
    }
}

/// 서로 기다리지 않는 열린 job 들로 된 실행.
pub(crate) fn run(run_id: &str, jobs: Vec<(&str, Vec<SlotView>)>) -> WorkflowRun {
    let jobs = jobs
        .into_iter()
        .map(|(id, slots)| job(id, JobState::Active, &[], slots))
        .collect();
    run_of(run_id, jobs)
}

pub(crate) fn edge(from: &str, to: &str, kind: EdgeKind) -> EdgeView {
    EdgeView {
        from: EdgeFrom::Slot(from.to_string()),
        to: to.to_string(),
        kind,
        selection: None,
    }
}

pub(crate) fn cards(cards: Vec<TaskRunCard>) -> super::summary::Cards {
    cards.into_iter().map(|c| (c.run_id.clone(), c)).collect()
}

pub(crate) fn host(runs: Vec<WorkflowRun>, runs_of_tasks: Vec<TaskRunCard>) -> HostWorkflows {
    HostWorkflows {
        runs,
        task_runs: cards(runs_of_tasks),
        ..Default::default()
    }
    .with_rows(0)
}
