//! 실행의 job 층과 입력 대기가 화면 데이터로 옮겨지는지.

use serde_json::json;
use tasty_ui_widgets::GraphData as _;
use tasty_workflow::{Blocking, JobState, NotStarted, SlotState, StartWhen};
use tasty_workflow_runtime::view::{EdgeView, JobView};

use super::super::*;
use crate::runtime::workflow_query::fixtures::{card, cards, job, run, run_of, slot, slot_in};

/// build(성공) → docs(실패) → site(모두 성공 조건이라 미시작), notify(모두 종결 조건이라 활성).
/// notify 의 task 는 docs 의 결과를 읽는다.
fn sample() -> WorkflowGraphData {
    crate::i18n::init("en");
    let deploy = SlotView {
        skip: Some(SkipReason::JobNotStarted),
        ..slot_in("s_deploy", SlotState::Skipped)
    };
    let site = JobView {
        not_started: Some(NotStarted {
            blocking: vec![Blocking {
                job: "docs".into(),
                state: JobState::Failed,
            }],
        }),
        ..job("site", JobState::NotStarted, &["docs"], vec![deploy])
    };
    let notify = JobView {
        start_when: StartWhen::AllFinished,
        ..job(
            "notify",
            JobState::Active,
            &["docs"],
            vec![slot("n_report", Some("tr-report"))],
        )
    };
    let compile = slot_in("b_compile", SlotState::Succeeded);
    let docs = slot_in("d_build", SlotState::Failed);
    let mut run = run_of(
        "r1",
        vec![
            job("build", JobState::Succeeded, &[], vec![compile]),
            job("docs", JobState::Failed, &["build"], vec![docs]),
            site,
            notify,
            job(
                "publish",
                JobState::Pending,
                &["notify"],
                vec![slot("p_upload", None)],
            ),
        ],
    );
    let from_job = EdgeView {
        from: EdgeFrom::Job("docs".into()),
        to: "n_report".into(),
        kind: EdgeKind::FromJob,
        selection: None,
    };
    run.edges = vec![from_job.clone(), from_job];
    build_graph(
        &run,
        &cards(vec![card("tr-report", TaskState::Ready)]),
        &TaskDefs::new(),
    )
}

#[test]
fn a_run_carries_its_jobs_frames_and_job_result_edges() {
    let g = sample();
    let run = &g.run;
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
        NodeJob {
            index: 2,
            name: "site".into(),
            status: JobStatus::NotStarted
        }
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
    let run = &g.run;
    assert!(run.needs_blocked(1, 2), "docs 실패 → site(모두 성공)");
    assert!(!run.needs_blocked(1, 3), "docs 실패 → notify(모두 종결)");
    assert!(!run.needs_blocked(0, 1), "build 성공 → docs");
}

#[test]
fn job_and_task_hover_lines_name_the_job_reason() {
    let g = sample();
    let run = &g.run;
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
    let done = slot_in("t", SlotState::Succeeded);
    let g = build_graph(
        &run("r1", vec![("test", vec![done])]),
        &Cards::new(),
        &TaskDefs::new(),
    );
    let run = &g.run;
    assert_eq!(run.jobs[0].status_label(), "Active \u{b7} Result pending");
    assert_eq!(
        run.hover_text(0),
        "test \u{2014} Active \u{b7} Result pending\nWhy: The runner stopped before determining the result"
    );
    assert_eq!((run.jobs[0].tasks_final, run.jobs[0].tasks_total), (1, 1));
}

fn waiting(id: &str, kind: &str, wait: serde_json::Value) -> TaskRunCard {
    TaskRunCard {
        command_kind: kind.into(),
        input_wait: Some(serde_json::from_value(wait).expect("wait")),
        answer_command: Some(format!("answer {id}")),
        ..card(id, TaskState::Running)
    }
}

/// 자리와 task 실행의 id 가 같은 한 job 짜리 그래프.
fn graph_of(state: SlotState, task_runs: Vec<TaskRunCard>) -> WorkflowGraphData {
    let slots = task_runs
        .iter()
        .map(|c| SlotView {
            state,
            ..slot(&c.run_id, Some(&c.run_id))
        })
        .collect();
    build_graph(
        &run("r1", vec![("build", slots)]),
        &cards(task_runs),
        &TaskDefs::new(),
    )
}

/// human_input task 와 선언한 대기는 입력 대기 카드로 보이고, 호버가 출처를 적는다.
#[test]
fn input_waits_of_every_source_take_the_needs_input_look() {
    crate::i18n::init("en");
    let node = waiting(
        "approve",
        "human_input",
        json!({"wait_id": "1.1", "source": "node", "prompt": "Ship it?", "opened_at": 5_000,
            "choices": [{"key": "ship", "label": "Ship to stable"}, {"key": "hold"}]}),
    );
    let declared = waiting(
        "deploy",
        "run",
        json!({"wait_id": "1.1", "source": "declared", "prompt": "Deploy?", "opened_at": 5_000,
            "deadline_ms": 60_000}),
    );
    let g = graph_of(SlotState::Requested, vec![node, declared]);
    let waited = format_duration_ms(5_000);

    let n = &g.nodes[0];
    assert_eq!(n.command_kind.as_deref(), Some("human_input"));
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
    assert_eq!(wait.answer_command, "answer approve");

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
    use tasty_agent::task::input_wait::WaitClosed;
    let closed = |id: &str, state: TaskState, why| TaskRunCard {
        wait_closed: Some(why),
        ..card(id, state)
    };
    let failed = TaskState::Failed {
        error: "input_timeout".into(),
    };
    let g = graph_of(
        SlotState::Failed,
        vec![
            closed("timeout", failed.clone(), WaitClosed::InputTimeout),
            closed("cancel", TaskState::Cancelled, WaitClosed::Cancelled),
            closed("answered", failed, WaitClosed::Answered),
            closed("ok", TaskState::Succeeded, WaitClosed::InputTimeout),
        ],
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
    let budgeted = |id: &str, state: TaskState, whys: &[TaskWaitWhy], held_for| TaskRunCard {
        budget_wait: Some(TaskWait {
            task_id: id.to_string(),
            whys: whys.to_vec(),
            held_for,
        }),
        ..card(id, state)
    };
    let g = graph_of(
        SlotState::Requested,
        vec![
            budgeted(
                "held",
                TaskState::Ready,
                &[TaskWaitWhy::MemoryPressure, TaskWaitWhy::ProtectedFor],
                Some(HeldFor::Task("plain".into())),
            ),
            budgeted(
                "started",
                TaskState::Running,
                &[TaskWaitWhy::InsufficientCpu],
                None,
            ),
            card("plain", TaskState::Ready),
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

#[test]
fn placed_slots_show_only_their_own_questions() {
    let mut c = card("tr-one", TaskState::Running);
    c.activity = crate::runtime::workflow_query::fixtures::activity("awaiting_input");
    c.together = serde_json::from_value(json!({
        "a":{"command_kind":"run","command_text":"make","input_wait":{
            "wait_id":"1:a/1.1","opened_at":10,"source":"declared","prompt":"ship?"
        },"answer_command":"answer a"},
        "b":{"command_kind":"agent","command_text":"test","provider":"claude","awaiting_input_since":20},
        "c":{"command_kind":"run","command_text":"check"}
    })).unwrap();
    let slots = ["a", "b", "c"].map(|id| slot(id, Some("tr-one"))).to_vec();
    let graph = build_graph(
        &run("r1", vec![("main", slots)]),
        &cards(vec![c]),
        &TaskDefs::new(),
    );
    let a = graph.nodes[0].wait.as_ref().unwrap();
    assert_eq!(a.wait_id, "1:a/1.1");
    assert_eq!(a.answer_command, "answer a");
    assert_eq!(graph.nodes[1].awaiting(), Some(("claude", None, 20)));
    assert!(!graph.nodes[2].needs_input());
}

#[test]
fn self_placed_questions_open_the_session_of_each_slot() {
    let mut c = card("tr-one", TaskState::Running);
    c.activity = crate::runtime::workflow_query::fixtures::activity("awaiting_input");
    c.together = serde_json::from_value(json!({
        "a":{"command_kind":"agent","command_text":"review","provider":"claude","surface_id":7,
            "awaiting_input_since":20},
        "b":{"command_kind":"agent","command_text":"test","provider":"claude","surface_id":8,
            "input_wait":{"wait_id":"1:b/1.1","opened_at":10,"source":"declared","prompt":"ship?"}}
    }))
    .unwrap();
    let slots = ["a", "b"].map(|id| slot(id, Some("tr-one"))).to_vec();
    let graph = build_graph(
        &run("r1", vec![("main", slots)]),
        &cards(vec![c]),
        &TaskDefs::new(),
    );
    assert_eq!(graph.nodes[0].awaiting(), Some(("claude", Some(7), 20)));
    assert_eq!(
        graph.nodes[1].wait.as_ref().unwrap().from,
        WaitFrom::DeclaredAgent {
            provider: "claude".into(),
            surface_id: Some(8),
        }
    );
}
