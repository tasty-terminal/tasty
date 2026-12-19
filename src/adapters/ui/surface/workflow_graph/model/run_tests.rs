//! 실행의 job 층과 입력 대기가 화면 데이터로 옮겨지는지.

use serde_json::json;
use tasty_agent::task::workflow::record::{Blocking, RunState};
use tasty_agent::task::workflow::run::{JobState, StartWhen};
use tasty_agent::task::{JobView, RunView, WaitingOn};
use tasty_agent::{OnFailure, SkipReason, Task, TaskCommand, TaskState, WorkflowSummary};
use tasty_ui_widgets::GraphData as _;

use super::super::*;

fn task(id: &str, state: TaskState) -> Task {
    Task {
        id: id.to_string(),
        workspace_id: 1,
        name: id.to_string(),
        command: TaskCommand::Run {
            command: vec!["true".to_string()],
            workspace_id: 1,
            cwd: None,
        },
        depends_on: Vec::new(),
        state,
        created_at: 0,
        started_at: None,
        finished_at: None,
        result: None,
        on_failure: OnFailure::Abort,
        metadata: serde_json::Value::Null,
        reserved_for_fallback: false,
        created_by_surface: None,
        contract: None,
        typed_result: None,
        graph_id: None,
        input_snapshot: None,
        accepted: None,
        report_token: None,
        attempt: None,
        route: None,
        skip: None,
    }
}

fn summary() -> WorkflowSummary {
    WorkflowSummary {
        created_by_surfaces: Vec::new(),
        id: "w:r1".to_string(),
        workspace_id: 1,
        name: "release".to_string(),
        kind: "run",
        task_count: 0,
        state_counts: Default::default(),
        attention: vec![],
        activity_counts: Default::default(),
        rollup_state: "running",
        created_at: 0,
        updated_at: 0,
        root_task_ids: Vec::new(),
        has_cycle: false,
        task_ids: Vec::new(),
    }
}

fn job(id: &str, state: JobState, needs: &[&str], tasks: &[&str]) -> JobView {
    JobView {
        id: id.to_string(),
        needs: needs.iter().map(|s| s.to_string()).collect(),
        start_when: StartWhen::AllSucceeded,
        graph_id: format!("g-{id}"),
        state,
        opened_at: None,
        finished_at: None,
        not_started: None,
        result: None,
        task_ids: tasks.iter().map(|s| s.to_string()).collect(),
        waiting_on: Vec::new(),
        judgment_pending: false,
    }
}

fn run_view(jobs: Vec<JobView>) -> RunView {
    RunView {
        timing: Default::default(),
        attention: vec![],
        parent: None,
        children: Default::default(),
        run_id: "r1".to_string(),
        name: Some("release".to_string()),
        state: RunState::Open,
        created_at: 0,
        finished_at: None,
        durability: Default::default(),
        request_key: None,
        inputs: Default::default(),
        job_state_counts: Default::default(),
        jobs,
    }
}

/// build(성공) → docs(실패) → site(모두 성공 조건이라 미시작), notify(모두 종결 조건이라 활성).
/// notify 의 task 는 docs 의 결과를 읽는다.
fn sample() -> WorkflowGraphData {
    crate::i18n::init("en");
    let mut report = task("n_report", TaskState::Ready);
    report.contract = Some(
        serde_json::from_value(json!({"contract_version": 2,
            "input_schema": {"type": "object", "fields": {"v": {"type": "json"}}},
            "bindings": {"v": {"from_job": "docs"}}}))
        .expect("contract"),
    );
    let mut deploy = task("s_deploy", TaskState::Skipped);
    deploy.skip = Some(SkipReason::JobNotStarted);
    let tasks = [
        task("b_compile", TaskState::Succeeded),
        task(
            "d_build",
            TaskState::Failed {
                error: "exit 1".into(),
            },
        ),
        deploy,
        report,
        task("p_upload", TaskState::Waiting),
    ];
    let mut site = job("site", JobState::NotStarted, &["docs"], &["s_deploy"]);
    site.not_started = Some(vec![Blocking {
        job: "docs".into(),
        state: JobState::Failed,
    }]);
    let mut notify = job("notify", JobState::Active, &["docs"], &["n_report"]);
    notify.start_when = StartWhen::AllFinished;
    notify.waiting_on = vec![WaitingOn {
        task: "n_report".into(),
        state: "ready".into(),
    }];
    let view = run_view(vec![
        job("build", JobState::Succeeded, &[], &["b_compile"]),
        job("docs", JobState::Failed, &["build"], &["d_build"]),
        site,
        notify,
        job("publish", JobState::Pending, &["notify"], &["p_upload"]),
    ]);
    build_graph(&summary(), &tasks, Some(&view))
}

#[test]
fn a_run_carries_its_jobs_frames_and_job_result_edges() {
    let g = sample();
    let run = g.run.as_ref().expect("job layer");
    assert_eq!(
        g.frame_keys(),
        [
            "job:build",
            "job:docs",
            "job:site",
            "job:notify",
            "job:publish"
        ]
    );
    assert_eq!(g.frame_index_of("job:site"), Some(2));
    assert_eq!(
        g.frame_index_of("b_compile"),
        None,
        "노드 식별자는 틀이 아니다"
    );
    let shape = g.run_shape().expect("shape");
    assert_eq!(shape.jobs[2].needs, vec![1]);
    assert_eq!(shape.jobs[3].nodes, vec![3]);
    assert_eq!(
        shape.from_job,
        vec![(1, 3)],
        "docs 의 결과를 n_report 가 읽는다"
    );
    assert_eq!(
        g.nodes[2].job,
        Some(NodeJob {
            index: 2,
            name: "site".into(),
            status: JobStatus::NotStarted
        })
    );
    assert_eq!(
        run.counts(),
        (3, 1),
        "종결 셋(build, docs, site) 중 미시작 하나"
    );
    assert_eq!(
        run.header_count(),
        "3 / 5 jobs done \u{b7} 1 not started \u{b7} open"
    );
    assert_eq!(run_count_suffix(0, false), " \u{b7} closed");
}

/// needs 선은 그 선으로 뒤 job 이 열릴 수 없을 때만 흐리다. 모두 종결 조건은 실패한 job 뒤에서도 열린다.
#[test]
fn a_needs_edge_recedes_only_when_it_blocks_the_start_condition() {
    let g = sample();
    let run = g.run.as_ref().unwrap();
    assert!(run.needs_blocked(1, 2), "docs 실패 → site(모두 성공)");
    assert!(!run.needs_blocked(1, 3), "docs 실패 → notify(모두 종결)");
    assert!(!run.needs_blocked(0, 1), "build 성공 → docs");
}

#[test]
fn job_and_task_hover_lines_name_the_job_reason() {
    let g = sample();
    let run = g.run.as_ref().unwrap();
    assert_eq!(
        run.hover_text(2),
        "site \u{2014} Not started\nWhy: A prerequisite job finished without meeting the start condition"
    );
    assert_eq!(
        run.hover_text(3),
        "notify \u{2014} Active\nWhy: Unfinished tasks \u{b7} 1"
    );
    assert_eq!(
        run.hover_text(4),
        "publish \u{2014} Pending\nWhy: Waiting for notify"
    );
    assert_eq!(g.nodes[2].status_label(0), "JOB NOT STARTED");
    assert_eq!(
        g.nodes[2].hover_text(0),
        "s_deploy \u{2014} Job not started\nWhy: Job site did not start"
    );
    assert_eq!(
        g.nodes[4].hover_text(0),
        "p_upload \u{2014} Waiting\nWhy: Waiting for job publish to start"
    );
    assert!(g.nodes[4].waits_for_its_job());
}

#[test]
fn a_deferred_result_rides_after_the_job_label() {
    crate::i18n::init("en");
    let mut done = job("test", JobState::Active, &[], &["t"]);
    done.judgment_pending = true;
    let g = build_graph(
        &summary(),
        &[task("t", TaskState::Succeeded)],
        Some(&run_view(vec![done])),
    );
    let run = g.run.as_ref().unwrap();
    assert_eq!(run.jobs[0].status_label(), "Active \u{b7} Result pending");
    assert_eq!(
        run.hover_text(0),
        "test \u{2014} Active \u{b7} Result pending\nWhy: The runner stopped before determining the result"
    );
    assert_eq!((run.jobs[0].tasks_final, run.jobs[0].tasks_total), (1, 1));
}

fn waiting(id: &str, command: TaskCommand, wait: serde_json::Value) -> Task {
    let mut t = task(id, TaskState::Running);
    t.command = command;
    t.contract = Some(serde_json::from_value(json!({ "contract_version": 2 })).unwrap());
    t.attempt = Some(
        serde_json::from_value(json!({
            "id": format!("{id}#1"), "number": 1, "started_at": 1_000, "input_wait": wait,
        }))
        .expect("attempt"),
    );
    t
}

/// human_input task 와 선언한 대기는 입력 대기 카드로 보이고, 호버가 출처를 적는다.
#[test]
fn input_waits_of_every_source_take_the_needs_input_look() {
    crate::i18n::init("en");
    let node = waiting(
        "approve",
        TaskCommand::HumanInput {
            prompt: "Ship it?".into(),
            choices: None,
            timeout_ms: None,
        },
        json!({"wait_id": "1.1", "source": "node", "prompt": "Ship it?", "opened_at": 5_000,
            "choices": [{"key": "ship", "label": "Ship to stable"}, {"key": "hold"}]}),
    );
    let declared = waiting(
        "deploy",
        TaskCommand::Run {
            command: vec!["./deploy.sh".into()],
            workspace_id: 1,
            cwd: None,
        },
        json!({"wait_id": "1.1", "source": "declared", "prompt": "Deploy?", "opened_at": 5_000,
            "deadline_ms": 60_000}),
    );
    let g = build_graph(&summary(), &[node, declared], None);
    let waited = format_duration_ms(5_000);

    let n = &g.nodes[0];
    assert_eq!(n.command_kind, "human_input");
    assert!(n.needs_input() && n.awaiting().is_none());
    assert_eq!(
        (n.glyph(), n.status_label(10_000).as_str()),
        ("!", "NEEDS INPUT")
    );
    assert_eq!(
        n.hover_text(10_000),
        format!("approve \u{2014} Needs input\nWaiting for your answer \u{b7} {waited}")
    );
    assert_eq!(node_duration(n, 10_000).as_deref(), Some(waited.as_str()));
    let wait = n.wait.as_ref().unwrap();
    assert_eq!(wait.from, WaitFrom::Node);
    assert_eq!(
        wait.choices,
        vec![
            ("ship".to_string(), Some("Ship to stable".to_string())),
            ("hold".to_string(), None)
        ]
    );
    assert_eq!(
        wait.answer_command,
        "tasty agent task-answer --workspace 1 --id approve --wait-id 1.1 --choice <ship|hold>"
    );

    let d = &g.nodes[1];
    assert_eq!(d.wait.as_ref().unwrap().from, WaitFrom::DeclaredRun);
    assert_eq!(
        d.hover_text(10_000),
        format!("deploy \u{2014} Needs input\nThe command requested an answer \u{b7} {waited}")
    );
    // 기한이 지났는데 아무 쓰기도 닫지 않은 대기는 카드 모양을 유지하고 라벨만 바뀐다.
    assert_eq!(
        (d.glyph(), d.status_label(60_000).as_str()),
        ("!", "DEADLINE PASSED")
    );
    assert_eq!(
        d.hover_text(60_000),
        format!(
            "deploy \u{2014} Deadline passed\nThe answer deadline passed at {}",
            format_clock(60_000)
        )
    );
}

/// 답 없이 닫힌 대기는 실패·취소한 task 의 호버에 이유로 남는다. 답으로 닫힌 대기는 남지 않는다.
#[test]
fn a_wait_that_closed_without_an_answer_leaves_its_reason() {
    crate::i18n::init("en");
    let closed = |id: &str, state: TaskState, why: &str| {
        let mut t = task(id, state);
        t.attempt = Some(
            serde_json::from_value(json!({
                "id": format!("{id}#1"), "number": 1, "started_at": 1_000,
                "input_waits_closed": [{"wait_id": "1.1", "closed": why, "closed_at": 2_000}],
            }))
            .expect("attempt"),
        );
        t
    };
    let failed = TaskState::Failed {
        error: "input_timeout".into(),
    };
    let g = build_graph(
        &summary(),
        &[
            closed("timeout", failed.clone(), "input_timeout"),
            closed("cancel", TaskState::Cancelled, "cancelled"),
            closed("answered", failed, "answered"),
            closed("ok", TaskState::Succeeded, "input_timeout"),
        ],
        None,
    );
    assert_eq!(g.nodes[0].wait_closed, Some(WaitClosedWhy::InputTimeout));
    assert_eq!(
        g.nodes[0].hover_text(0),
        "timeout \u{2014} Failed\nWhy: No answer received before the deadline"
    );
    assert_eq!(g.nodes[1].wait_closed, Some(WaitClosedWhy::Cancelled));
    assert_eq!(g.nodes[2].wait_closed, None);
    assert_eq!(g.nodes[3].wait_closed, None, "성공한 task 에는 적지 않는다");
}

/// 예산 게이트가 미룬 task 는 Ready 그대로이고 라벨과 이유 줄만 바뀐다. 이유가 여럿이면 모두 적는다. 그 사이 Ready 를 떠난 task 에는
/// 붙이지 않는다.
#[test]
fn a_budget_wait_relabels_a_ready_task_and_explains_itself() {
    use tasty_agent::budget::{HeldFor, TaskWait, TaskWaitWhy};
    let mut g = build_graph(
        &summary(),
        &[
            task("held", TaskState::Ready),
            task("started", TaskState::Running),
            task("plain", TaskState::Ready),
        ],
        None,
    );
    let wait = |id: &str, whys: &[TaskWaitWhy], held_for| TaskWait {
        task_id: id.to_string(),
        whys: whys.to_vec(),
        held_for,
    };
    apply_budget_waits(
        &mut g,
        &[
            wait(
                "held",
                &[TaskWaitWhy::MemoryPressure, TaskWaitWhy::ProtectedFor],
                Some(HeldFor::Task("plain".into())),
            ),
            wait("started", &[TaskWaitWhy::InsufficientCpu], None),
        ],
    );
    let held = &g.nodes[0];
    assert_eq!(held.status, WorkflowStatus::Ready);
    assert_eq!(held.glyph(), WorkflowStatus::Ready.glyph());
    assert_eq!(held.status_label(0), "BUDGET WAIT");
    assert_eq!(
        held.hover_text(0),
        "held \u{2014} Waiting for room in the budget\nWhy: Free system memory below the admission threshold\nWhy: Reserved for a request that has waited longer"
    );
    assert_eq!(
        held.budget.as_ref().and_then(|b| b.held_for.clone()),
        Some(HeldFor::Task("plain".into()))
    );
    assert!(g.nodes[1].budget.is_none(), "Ready 를 떠난 task");
    assert!(g.nodes[2].budget.is_none());
    assert_eq!(g.nodes[2].status_label(0), WorkflowStatus::Ready.label());
}
