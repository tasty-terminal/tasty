//! workflow 실행의 접수와 판정 — 원자 접수, 시작 조건 둘, Unknown 대기, 한 번만 열기, 판정 실패 뒤
//! 다시 판정.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::{MemoryConfig, MemoryStore, Scope};

use super::workflow::record::{self, RunState};
use super::workflow::run::{JobState, WorkflowSpec};
use super::*;

const WS: u32 = 1;

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

/// 이슈 job 둘과 병합 job 하나. 병합 job 의 시작 조건은 `start_when`.
fn spec(start_when: &str) -> WorkflowSpec {
    serde_json::from_value(json!({"contract_version": 2, "name": "batch",
    "jobs": [
        {"id": "issue_a", "graph": {"tasks": [{"id": "a_review", "command": custom()}]}},
        {"id": "issue_b", "graph": {"tasks": [
            {"id": "b_review", "command": custom()},
            {"id": "b_check", "command": custom()}]}},
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": start_when,
         "graph": {"tasks": [{"id": "merge_decide", "command": custom()}]}}
    ]}))
    .expect("spec")
}

fn submit(store: &mut TaskStore, spec: WorkflowSpec) -> String {
    let plan = store.plan_workflow(WS, spec, 1).expect("plan");
    store.submit_workflow(&plan).expect("submit");
    plan.run_id
}

/// 정의가 적은 task id 의 저장 id. 실행에 속한 task 는 id 앞에 실행 id 가 붙는다.
fn sid(store: &TaskStore, short: &str) -> TaskId {
    let suffix = format!(".{short}");
    store
        .list(WS)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .find(|id| id == short || id.ends_with(&suffix))
        .unwrap_or_else(|| short.to_string())
}

fn state(store: &TaskStore, id: &str) -> TaskState {
    store.get(WS, &sid(store, id)).unwrap().expect("task").state
}

fn job(store: &TaskStore, run: &str, job: &str) -> record::JobRecord {
    record::read_job(store.memory(), WS, run, job)
        .unwrap()
        .expect("job record")
}

fn run_to(store: &mut TaskStore, id: &str, end: TaskState) {
    let id = sid(store, id);
    store.set_state(WS, &id, TaskState::Running, 2).unwrap();
    if end == TaskState::Succeeded {
        store
            .set_result(
                WS,
                &id,
                TaskResult {
                    exit_code: None,
                    output: Some(json!({})),
                    error: None,
                },
            )
            .unwrap();
    }
    store.set_state(WS, &id, end, 3).unwrap();
}

fn failed() -> TaskState {
    TaskState::Failed {
        error: "boom".into(),
    }
}

fn finish_issues(store: &mut TaskStore, b_review: TaskState) {
    run_to(store, "a_review", TaskState::Succeeded);
    run_to(store, "b_review", b_review);
    run_to(store, "b_check", TaskState::Succeeded);
}

#[test]
fn submission_stores_every_job_pending_and_judgment_opens_only_root_jobs() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_succeeded"));
    for id in ["a_review", "b_review", "b_check", "merge_decide"] {
        assert_eq!(state(&store, id), TaskState::Waiting, "{id}");
    }
    let head = record::read_head(store.memory(), WS, &run)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, RunState::Open);
    assert_eq!(job(&store, &run, "merge").state, JobState::Pending);

    let report = store.judge_workflow_run(WS, &run, 10).unwrap();
    assert_eq!(report.opened, vec!["issue_a", "issue_b"]);
    assert_eq!(state(&store, "a_review"), TaskState::Ready);
    assert_eq!(state(&store, "merge_decide"), TaskState::Waiting);
    assert_eq!(job(&store, &run, "issue_a").state, JobState::Active);
    assert_eq!(job(&store, &run, "issue_a").opened_at, Some(10));
    assert_eq!(job(&store, &run, "merge").state, JobState::Pending);
    // 같은 상태에서 다시 판정해도 아무것도 쓰지 않는다.
    let again = store.judge_workflow_run(WS, &run, 11).unwrap();
    assert_eq!(again.written, 0);
}

#[test]
fn all_succeeded_does_not_start_merge_when_an_issue_job_fails_and_records_why() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_succeeded"));
    store.judge_workflow_run(WS, &run, 10).unwrap();
    finish_issues(&mut store, failed());

    let report = store.judge_workflow_run(WS, &run, 20).unwrap();
    assert!(report.opened.is_empty(), "{:?}", report.opened);
    assert_eq!(job(&store, &run, "issue_a").state, JobState::Succeeded);
    assert_eq!(job(&store, &run, "issue_b").state, JobState::Failed);
    let merge = job(&store, &run, "merge");
    assert_eq!(merge.state, JobState::NotStarted);
    let blocking = merge.not_started.expect("reason").blocking;
    assert_eq!(blocking.len(), 1);
    assert_eq!(
        (blocking[0].job.as_str(), blocking[0].state),
        ("issue_b", JobState::Failed)
    );
    let decide = store
        .get(WS, &sid(&store, "merge_decide"))
        .unwrap()
        .unwrap();
    assert_eq!(decide.state, TaskState::Skipped);
    assert_eq!(decide.skip, Some(SkipReason::JobNotStarted));
    let head = record::read_head(store.memory(), WS, &run)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, RunState::Finished);
    assert!(report.run_finished);
}

#[test]
fn all_finished_starts_merge_even_when_an_issue_job_fails() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_finished"));
    store.judge_workflow_run(WS, &run, 10).unwrap();
    finish_issues(&mut store, failed());

    let report = store.judge_workflow_run(WS, &run, 20).unwrap();
    assert_eq!(report.opened, vec!["merge"]);
    assert_eq!(job(&store, &run, "issue_b").state, JobState::Failed);
    assert_eq!(job(&store, &run, "merge").state, JobState::Active);
    assert_eq!(state(&store, "merge_decide"), TaskState::Ready);
}

#[test]
fn a_job_with_an_unknown_task_stays_open_even_beside_an_unrecovered_failure() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_finished"));
    store.judge_workflow_run(WS, &run, 10).unwrap();
    run_to(&mut store, "a_review", TaskState::Succeeded);
    run_to(&mut store, "b_review", failed());
    let id = sid(&store, "b_check");
    store.set_state(WS, &id, TaskState::Running, 2).unwrap();
    store
        .set_state(WS, &id, TaskState::Unknown { reason: None }, 3)
        .unwrap();

    let report = store.judge_workflow_run(WS, &run, 20).unwrap();
    assert!(report.opened.is_empty());
    assert_eq!(job(&store, &run, "issue_b").state, JobState::Active);
    assert_eq!(job(&store, &run, "merge").state, JobState::Pending);
    assert_eq!(state(&store, "merge_decide"), TaskState::Waiting);
}

#[test]
fn the_successor_opens_once_across_a_restart_after_the_results_were_stored() {
    let td = tempfile::tempdir().unwrap();
    let path = td.path().join_local("mem.db");
    let seq = AtomicU64::new(0);
    let run = {
        let mut mem = MemoryStore::open(&path).unwrap();
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        let run = submit(&mut store, spec("all_finished"));
        store.judge_workflow_run(WS, &run, 10).unwrap();
        finish_issues(&mut store, failed());
        // 결과를 저장한 직후 멈춘다(종결 알림은 남았고 판정은 아직 없다).
        run
    };
    let opened_at = {
        let mut mem = MemoryStore::open(&path).unwrap();
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        let reports = store.judge_open_workflow_runs(WS, 30).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].1.as_ref().unwrap().opened, vec!["merge"]);
        store
            .set_state(WS, &sid(&store, "merge_decide"), TaskState::Running, 31)
            .unwrap();
        // 판정은 확정했지만 알림 ack 전에 다시 멈춘다.
        job(&store, &run, "merge").opened_at
    };
    let mut mem = MemoryStore::open(&path).unwrap();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    // 복원과 남은 알림 소비가 각각 판정해도 다시 열지 않는다.
    for now in [40, 41] {
        let reports = store.judge_open_workflow_runs(WS, now).unwrap();
        for (_, r) in reports {
            assert!(r.unwrap().opened.is_empty());
        }
        assert_eq!(store.judge_workflow_run(WS, &run, now).unwrap().written, 0);
    }
    assert_eq!(job(&store, &run, "merge").opened_at, opened_at);
    assert_eq!(state(&store, "merge_decide"), TaskState::Running);
}

#[test]
fn a_rejected_submission_leaves_no_row() {
    let probe = {
        let mut mem = MemoryStore::open_in_memory().unwrap();
        let seq = AtomicU64::new(0);
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        submit(&mut store, spec("all_finished"));
        mem.stats(None).unwrap().bytes
    };
    // 마지막 몇 행이 들어갈 자리가 없는 quota. 묶음 하나라 앞 행도 남지 않는다.
    let config = MemoryConfig {
        regular_quota_total_bytes: probe - 64,
        ..MemoryConfig::default()
    };
    let mut mem = MemoryStore::open_in_memory_with_config(config).unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let plan = store.plan_workflow(WS, spec("all_finished"), 1).unwrap();
    store.submit_workflow(&plan).expect_err("over quota");
    assert!(store.list(WS).unwrap().is_empty());
    let heads = record::list_heads(store.memory(), WS).unwrap();
    assert!(heads.heads.is_empty() && heads.broken.is_empty());
    let rows = store
        .memory()
        .list(&Scope::Workspace(WS), &Default::default())
        .unwrap();
    assert!(
        rows.is_empty(),
        "{:?}",
        rows.iter().map(|r| &r.key).collect::<Vec<_>>()
    );
}

#[test]
fn a_failed_judgment_writes_nothing_and_the_next_judgment_opens_the_jobs() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_finished"));
    super::store::FAIL_ACTIVATION_PUT.with(|f| f.set(true));
    store
        .judge_workflow_run(WS, &run, 10)
        .expect_err("injected readiness failure");
    // 활성화 레코드도 readiness 도 job 레코드도 남지 않는다. task 정의는 그대로다.
    assert_eq!(job(&store, &run, "issue_a").state, JobState::Pending);
    assert_eq!(state(&store, "a_review"), TaskState::Waiting);
    let graphs = store
        .memory()
        .list(
            &Scope::Workspace(WS),
            &tasty_memory::ListOpts {
                prefix: Some(TASK_GRAPH_KEY_PREFIX.into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(graphs.is_empty());

    let report = store.judge_open_workflow_runs(WS, 20).unwrap();
    assert_eq!(
        report[0].1.as_ref().unwrap().opened,
        vec!["issue_a", "issue_b"]
    );
    assert_eq!(state(&store, "a_review"), TaskState::Ready);
}

#[test]
fn a_job_that_ends_as_it_opens_settles_its_successors_in_the_same_judgment() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let spec: WorkflowSpec = serde_json::from_value(json!({"contract_version": 2, "jobs": [
        {"id": "first", "graph": {"tasks": [{"id": "f", "command": custom()}]}},
        {"id": "second", "needs": ["first"], "start_when": "all_finished",
         "graph": {"tasks": [{"id": "s", "command": custom()}]}},
        {"id": "third", "needs": ["second"],
         "graph": {"tasks": [{"id": "t", "command": custom()}]}}]}))
    .unwrap();
    let run = submit(&mut store, spec);
    // 두 번째 job 의 task 가 열리기 전에 이미 끝나 있다(옛 기록을 흉내 낸다).
    let mut s = store.get(WS, &sid(&store, "s")).unwrap().unwrap();
    s.state = TaskState::Cancelled;
    store.put(&s).unwrap();
    store.judge_workflow_run(WS, &run, 10).unwrap();
    run_to(&mut store, "f", TaskState::Succeeded);

    let report = store.judge_workflow_run(WS, &run, 20).unwrap();
    assert_eq!(report.opened, vec!["second"]);
    assert_eq!(job(&store, &run, "second").state, JobState::Cancelled);
    assert_eq!(job(&store, &run, "third").state, JobState::NotStarted);
    assert_eq!(state(&store, "t"), TaskState::Skipped);
    assert!(report.run_finished);
}

#[test]
fn a_cancelled_task_ends_its_job_and_lets_an_all_finished_successor_open() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_finished"));
    store.judge_workflow_run(WS, &run, 10).unwrap();
    run_to(&mut store, "a_review", TaskState::Succeeded);
    run_to(&mut store, "b_check", TaskState::Succeeded);
    store.cancel(WS, &sid(&store, "b_review"), 12).unwrap();

    let report = store.judge_workflow_run(WS, &run, 20).unwrap();
    assert_eq!(report.opened, vec!["merge"]);
    assert_eq!(job(&store, &run, "issue_b").state, JobState::Cancelled);
}

#[test]
fn the_run_view_marks_jobs_awaiting_judgment_and_writes_nothing() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_succeeded"));
    // 접수만 하고 판정하지 않았다: 뿌리 job 둘이 판정을 기다린다.
    let (summary, tasks, view) = store.workflow_run_view(WS, &run, 5).unwrap().expect("run");
    assert_eq!(summary.id, format!("w:{run}"));
    assert_eq!(summary.kind, "run");
    assert_eq!(tasks.len(), 4);
    let pending: Vec<(&str, bool)> = view
        .jobs
        .iter()
        .map(|j| (j.id.as_str(), j.judgment_pending))
        .collect();
    assert_eq!(
        pending,
        vec![("issue_a", true), ("issue_b", true), ("merge", false)]
    );
    assert_eq!(job(&store, &run, "issue_a").state, JobState::Pending);

    store.judge_workflow_run(WS, &run, 10).unwrap();
    run_to(&mut store, "b_review", TaskState::Succeeded);
    let (_, _, view) = store.workflow_run_view(WS, &run, 11).unwrap().unwrap();
    let issue_b = &view.jobs[1];
    assert_eq!(issue_b.state, JobState::Active);
    assert!(!issue_b.judgment_pending);
    let waiting: Vec<(&str, &str)> = issue_b
        .waiting_on
        .iter()
        .map(|w| (w.task.as_str(), w.state.as_str()))
        .collect();
    assert_eq!(waiting, vec![(sid(&store, "b_check").as_str(), "ready")]);
    // 실행 집계는 job 상태 수다(상태 여섯을 모두 싣는다).
    assert_eq!(view.job_state_counts.len(), 6);
    assert_eq!(view.job_state_counts["active"], 2);
    assert_eq!(view.job_state_counts["pending"], 1);
    // task 조회가 싣는 소속과 job 상태.
    let all = store.list(WS).unwrap();
    let runs = store.run_memberships(WS, &all).unwrap();
    assert_eq!(runs.len(), 4);
    assert_eq!(runs[&sid(&store, "merge_decide")].job_id, "merge");
    assert_eq!(
        runs[&sid(&store, "merge_decide")].job_state,
        Some(JobState::Pending)
    );
    assert_eq!(
        runs[&sid(&store, "b_check")].job_state,
        Some(JobState::Active)
    );
    assert_eq!(runs[&sid(&store, "b_check")].run_id, run);
    assert!(
        store
            .workflow_run_view(WS, "w-1-000999", 11)
            .unwrap()
            .is_none()
    );
}

/// 머리 하나가 깨져도 같은 workspace 의 다른 실행은 판정·조회·목록에서 그대로 처리된다.
#[test]
fn a_broken_run_head_does_not_block_the_other_runs() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    // 형식 표지가 틀린 머리 하나(읽으면 단건 조회와 같은 오류가 난다).
    let broken = "w-1-000999";
    mem.put(
        "_host",
        &Scope::Workspace(WS),
        &record::run_key(broken).unwrap(),
        &tasty_memory::MemoryValue::Json(json!({"record_format": "something/else"})),
        &Default::default(),
    )
    .unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let single = |p: &str| -> WorkflowSpec {
        serde_json::from_value(json!({"contract_version": 2, "jobs": [
            {"id": "only", "graph": {"tasks": [{"id": format!("{p}_t"), "command": custom()}]}}]}))
        .unwrap()
    };
    let mut first = single("one");
    first.request_key = Some("key-one".into());
    let run_one = submit(&mut store, first);
    let run_two = submit(&mut store, single("two"));
    // 실행 밖 일반 그룹.
    let graph: TaskGraphSpec = serde_json::from_value(
        json!({"contract_version": 2, "tasks": [{"id": "plain", "command": custom()}]}),
    )
    .unwrap();
    store.submit_graph(WS, graph, 1).unwrap();

    // tick 재판정: 깨진 실행만 오류이고 정상 실행 둘은 열린다.
    let reports = store.judge_open_workflow_runs(WS, 5).unwrap();
    assert_eq!(reports.len(), 3);
    for (run, report) in &reports {
        if run == broken {
            let e = report.as_ref().unwrap_err();
            assert!(e.to_string().contains("record_format"), "{e}");
            let single = record::read_head(store.memory(), WS, broken).unwrap_err();
            assert_eq!(e.to_string(), single.to_string());
        } else {
            assert_eq!(report.as_ref().unwrap().opened, vec!["only"], "{run}");
        }
    }
    assert_eq!(job(&store, &run_one, "only").state, JobState::Active);
    assert_eq!(job(&store, &run_two, "only").state, JobState::Active);

    // request_key 조회.
    assert_eq!(
        store.workflow_runs_by_request_key(WS, "key-one").unwrap(),
        vec![run_one.clone()]
    );
    // 목록: 정상 실행과 일반 그룹이 모두 보인다.
    let all = store.list(WS).unwrap();
    let summaries = group_tasks_into_workflows(&all);
    let roots: Vec<&str> = summaries
        .iter()
        .flat_map(|s| s.root_task_ids.iter().map(String::as_str))
        .collect();
    for id in ["one_t", "two_t", "plain"] {
        assert!(
            roots
                .iter()
                .any(|r| *r == id || r.ends_with(&format!(".{id}"))),
            "{id} missing from {roots:?}"
        );
    }
    assert!(store.workflow_run_view(WS, &run_two, 6).unwrap().is_some());
    // 묶음 목록: 실행 둘이 한 번씩 나오고(이름이 없어 실행 id), 그 task 는 연결성 그룹에 없다.
    let (tasks, groups) = store.workflow_groups(WS).unwrap();
    let seen: Vec<(&str, Vec<&str>, String)> = groups
        .iter()
        .map(|g| {
            (
                g.kind,
                g.task_ids.iter().map(String::as_str).collect(),
                g.name.clone(),
            )
        })
        .collect();
    let (one_t, two_t) = (format!("{run_one}.one_t"), format!("{run_two}.two_t"));
    // 그래프 제출은 그래프 id 를 묶음 키로 넣으므로 일반 그룹은 keyed 다.
    let graph_id = groups[0].id.trim_start_matches("m:").to_string();
    assert_eq!(
        seen,
        vec![
            ("keyed", vec!["plain"], graph_id),
            ("run", vec![one_t.as_str()], run_one.clone()),
            ("run", vec![two_t.as_str()], run_two.clone()),
        ]
    );
    assert_eq!(
        groups.iter().map(|g| g.task_count).sum::<usize>(),
        tasks.len()
    );
}

/// 묶음 목록의 실행은 실행 머리의 이름을 쓰고, 요약은 단건 조회의 요약과 같다.
#[test]
fn the_group_list_names_a_run_from_its_head_and_matches_the_run_view() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, spec("all_succeeded"));
    store.judge_workflow_run(WS, &run, 10).unwrap();

    let (_, groups) = store.workflow_groups(WS).unwrap();
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0].name, "batch");
    let (summary, _, _) = store.workflow_run_view(WS, &run, 11).unwrap().unwrap();
    assert_eq!(groups[0], summary);
}
