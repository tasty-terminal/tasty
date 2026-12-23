//! job 과 실행의 판정.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

/// 이슈 job 둘과 병합 job 하나.
fn batch(start_when: &str) -> Value {
    json!({"contract_version": 2, "name": "batch", "jobs": [
        {"id": "issue_a", "graph": {"tasks": [plain("a_review")]}},
        {"id": "issue_b", "graph": {"tasks": [plain("b_review"), plain("b_check")]}},
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": start_when,
         "graph": {"tasks": [plain("merge_decide")]}}]})
}

#[test]
fn submission_opens_only_root_jobs_and_a_second_judgment_writes_nothing() {
    let mut w = World::new();
    let submitted = w
        .engine()
        .submit(&batch("all_succeeded"), &Value::Null, None)
        .expect("submit");
    let run = submitted.run_id;
    let opened: Vec<&str> = submitted
        .report
        .opened
        .iter()
        .map(|(_, job)| job.as_str())
        .collect();
    assert_eq!(opened, ["issue_a", "issue_b"]);
    assert_eq!(w.job(&run, "issue_a").state, JobState::Active);
    assert!(w.job(&run, "issue_a").opened_at.is_some());
    assert_eq!(w.job(&run, "merge").state, JobState::Pending);
    assert_eq!(w.state(&run, "merge_decide"), SlotState::Pending);
    assert_eq!(w.view(&run).run.state, RunState::Open);

    let commits = w.disk.commits;
    let again = w.reconcile();
    assert_eq!((again.written, w.disk.commits), (0, commits));
}

#[test]
fn all_succeeded_does_not_start_merge_when_an_issue_job_fails_and_records_why() {
    let mut w = World::new();
    let run = w.submit(batch("all_succeeded"));
    w.done(&run, "a_review", json!({}));
    w.fail(&run, "b_review");
    let report = w.done(&run, "b_check", json!({}));
    assert_eq!(report.opened, []);
    assert_eq!(w.job(&run, "issue_a").state, JobState::Succeeded);
    assert_eq!(w.job(&run, "issue_b").state, JobState::Failed);
    let merge = w.job(&run, "merge");
    assert_eq!(merge.state, JobState::NotStarted);
    assert_eq!(
        merge.not_started.expect("reason").blocking,
        [Blocking {
            job: "issue_b".into(),
            state: JobState::Failed
        }]
    );
    let decide = w.slot(&run, "merge_decide");
    assert_eq!(decide.skip, Some(SkipReason::JobNotStarted));
    assert_eq!(report.finished_runs, std::slice::from_ref(&run));
    assert_eq!(w.view(&run).run.state, RunState::Finished);
}

#[test]
fn all_finished_starts_merge_even_when_an_issue_job_fails() {
    let mut w = World::new();
    let run = w.submit(batch("all_finished"));
    w.done(&run, "a_review", json!({}));
    w.fail(&run, "b_review");
    let report = w.done(&run, "b_check", json!({}));
    assert_eq!(report.opened, [(run.clone(), "merge".to_string())]);
    assert_eq!(w.job(&run, "issue_b").state, JobState::Failed);
    assert_eq!(w.state(&run, "merge_decide"), SlotState::Requested);
}

#[test]
fn a_job_with_an_unknown_slot_stays_open_even_beside_an_unrecovered_failure() {
    let mut w = World::new();
    let run = w.submit(batch("all_finished"));
    w.done(&run, "a_review", json!({}));
    w.fail(&run, "b_review");
    let id = w.task_run(&run, "b_check");
    w.tasks.end(&id, TaskRunState::Unknown, None);
    w.notify(&id);
    assert_eq!(w.state(&run, "b_check"), SlotState::Unknown);
    assert_eq!(w.job(&run, "issue_b").state, JobState::Active);
    assert_eq!(w.job(&run, "merge").state, JobState::Pending);
    // 결과를 알게 되면 이어서 판정한다.
    w.tasks.end(&id, TaskRunState::Succeeded, Some(json!({})));
    w.reconcile();
    assert_eq!(w.state(&run, "merge_decide"), SlotState::Requested);
}

#[test]
fn a_job_that_ends_as_it_opens_settles_its_successors_in_the_same_judgment() {
    // second 의 자리는 열리면서 입력 단계에서 실패한다.
    let bad = takes(
        "s",
        "n",
        json!({"type": "int64"}),
        json!({"from_job": "first", "pointer": "/outputs/any", "convert": "assert"}),
    );
    let mut w = World::new();
    let run = w.submit(json!({"contract_version": 2, "jobs": [
        {"id": "first", "graph": {"tasks": [plain("f")]}, "result": {"any": {"from_task": "f"}}},
        {"id": "second", "needs": ["first"], "graph": {"tasks": [bad]}},
        {"id": "third", "needs": ["second"], "graph": {"tasks": [plain("t")]}}]}));
    let commits = w.disk.commits;
    let report = w.done(&run, "f", json!("text"));
    assert_eq!(report.opened, [(run.clone(), "second".to_string())]);
    assert_eq!(w.job(&run, "second").state, JobState::Failed);
    assert_eq!(w.job(&run, "third").state, JobState::NotStarted);
    assert_eq!(w.state(&run, "t"), SlotState::Skipped);
    assert_eq!(report.finished_runs, [run]);
    assert_eq!(w.disk.commits, commits + 1);
}

#[test]
fn a_cancelled_slot_ends_its_job_and_lets_an_all_finished_successor_open() {
    let mut w = World::new();
    let run = w.submit(batch("all_finished"));
    w.done(&run, "a_review", json!({}));
    w.done(&run, "b_check", json!({}));
    let report = w.engine().cancel_slot(&run, "b_review").expect("cancel");
    assert_eq!(report.opened, [(run.clone(), "merge".to_string())]);
    assert_eq!(w.job(&run, "issue_b").state, JobState::Cancelled);
}

/// 해석하지 못하는 실행 기록 하나가 다른 실행을 막지 않는다.
#[test]
fn a_broken_run_record_does_not_block_the_other_runs() {
    let mut w = World::new();
    let one = w.graph(vec![plain("one")]);
    let two = w.graph(vec![plain("two"), after("next", &["two"])]);
    let key = |run: &str| format!("tasty.workflow.run.{run}");
    w.disk
        .entries
        .insert(key(&one), json!({"record_format": "something/else"}));
    let id = w.task_run(&two, "two");
    w.tasks.end(&id, TaskRunState::Succeeded, Some(json!({})));
    let report = w.reconcile();
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(report.errors[0].run_id, one);
    assert!(
        report.errors[0].error.to_string().contains("record_format"),
        "{}",
        report.errors[0].error
    );
    assert_eq!(w.state(&two, "next"), SlotState::Requested);
    let found = w.engine().find_by_request_key("any").expect("find");
    assert_eq!(found.unreadable, [one]);
}

/// task 쪽에 가는 요청에는 요청한 쪽을 가리키는 값이 없다.
#[test]
fn a_request_names_nothing_of_the_workflow() {
    let mut w = World::new();
    let run = w.submit(batch("all_succeeded"));
    let runs = w.tasks.runs.borrow().clone();
    assert_eq!(runs.len(), 3);
    for request in runs.values().map(|r| &r.request) {
        let mut keys: Vec<&String> = request.as_object().expect("object").keys().collect();
        keys.sort();
        assert_eq!(keys, ["elements", "here", "input", "keep", "key", "task"]);
        let text = request.to_string();
        for name in [
            run.as_str(),
            "issue_a",
            "issue_b",
            "review",
            "check",
            "batch",
        ] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }
}
