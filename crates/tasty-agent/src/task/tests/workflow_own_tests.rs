//! 실행에 속한 task 에 대한 기존 명령 — job 상태별 허용·거절, 개별 삭제 거절, 실행 단위 purge·삭제.

use std::collections::HashSet;
use std::sync::atomic::AtomicU64;

use serde_json::{Value, json};
use tasty_memory::{ListOpts, MemoryStore, Scope};

use super::workflow::record::{self, RunState};
use super::workflow::run::{JobState, META_RUN, WorkflowSpec, scoped_task_id};
use super::*;
use crate::{AgentError, WorkflowRefusal};

const WS: u32 = 1;

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

fn spec() -> WorkflowSpec {
    serde_json::from_value(json!({"contract_version": 2, "name": "batch",
    "jobs": [
        {"id": "issue", "graph": {"tasks": [
            {"id": "review", "command": custom()},
            {"id": "check", "command": custom()}]}},
        {"id": "merge", "needs": ["issue"], "start_when": "all_finished",
         "graph": {"tasks": [{"id": "decide", "command": custom()}]}}
    ]}))
    .expect("spec")
}

thread_local! {
    /// [`submit`] 이 접수한 실행의 id. [`id`] 가 그 실행의 저장 task id 를 만드는 데 쓴다.
    static RUN: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn submit(store: &mut TaskStore) -> String {
    let plan = store.plan_workflow(WS, spec(), 1).expect("plan");
    store.submit_workflow(&plan).expect("submit");
    let run = plan.run_id;
    store.judge_workflow_run(WS, &run, 2).expect("judge");
    RUN.with(|r| r.replace(run.clone()));
    run
}

/// [`submit`] 한 실행에서 정의가 `s` 로 적은 task 의 저장 id.
fn id(s: &str) -> TaskId {
    RUN.with(|r| scoped_task_id(&r.borrow(), s))
}

fn state(store: &TaskStore, s: &str) -> TaskState {
    store.get(WS, &id(s)).unwrap().expect("task").state
}

fn run_to(store: &mut TaskStore, s: &str, end: TaskState) {
    store.set_state(WS, &id(s), TaskState::Running, 3).unwrap();
    if end == TaskState::Succeeded {
        store
            .set_result(
                WS,
                &id(s),
                TaskResult {
                    exit_code: None,
                    output: Some(json!({"n": 1})),
                    error: None,
                },
            )
            .unwrap();
    }
    store.set_state(WS, &id(s), end, 4).unwrap();
}

fn reason(e: AgentError) -> WorkflowRefusal {
    match e {
        AgentError::WorkflowRefused { reason, .. } => reason,
        other => panic!("expected a workflow refusal, got {other:?}"),
    }
}

fn finish_run(store: &mut TaskStore, run: &str) {
    run_to(store, "review", TaskState::Succeeded);
    run_to(store, "check", TaskState::Succeeded);
    store.judge_workflow_run(WS, run, 5).unwrap();
    run_to(store, "decide", TaskState::Succeeded);
    store.judge_workflow_run(WS, run, 6).unwrap();
    let head = record::read_head(store.memory(), WS, run).unwrap().unwrap();
    assert_eq!(head.state, RunState::Finished);
}

fn workflow_keys(store: &TaskStore) -> Vec<String> {
    let mut keys: Vec<String> = store
        .memory()
        .list(&Scope::Workspace(WS), &ListOpts::default())
        .unwrap()
        .into_iter()
        .map(|e| e.key)
        .filter(|k| {
            k.starts_with("tasty.agent.workflow_")
                || k.starts_with("tasty.agent.task_graph.")
                || k.starts_with("tasty.agent.typed_task.")
        })
        .collect();
    keys.sort();
    keys
}

fn plain_task(store: &mut TaskStore, name: &str, depends_on: Vec<TaskId>) -> TaskId {
    store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: WS,
            name: name.to_string(),
            command: TaskCommand::Run {
                command: vec!["true".to_string()],
                workspace_id: WS,
                cwd: None,
            },
            depends_on,
            on_failure: OnFailure::Abort,
            metadata: Value::Null,
            now_ms: 1,
        })
        .expect("create")
        .id
}

#[test]
fn a_task_of_a_job_not_yet_open_refuses_cancel_retry_state_change_and_delete() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store);
    assert_eq!(state(&store, "decide"), TaskState::Waiting);

    let e = store.cancel(WS, &id("decide"), 3).unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::JobNotOpen);
    let e = store.retry(WS, &id("decide"), false, 3).unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::JobNotOpen);
    let e = store
        .set_state(WS, &id("decide"), TaskState::Cancelled, 3)
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::JobNotOpen);
    let e = store
        .delete_checked(
            WS,
            &id("decide"),
            TaskDeleteOpts {
                cascade: false,
                force: true,
            },
        )
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::WorkflowOwned);
    assert_eq!(state(&store, "decide"), TaskState::Waiting);
}

#[test]
fn a_task_of_an_open_job_accepts_cancel_retry_and_state_change_but_not_delete() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    run_to(
        &mut store,
        "review",
        TaskState::Failed {
            error: "boom".into(),
        },
    );
    // job 의 task 가 아직 다 끝나지 않아 job 은 열린 채다: 재시도를 받는다.
    store.judge_workflow_run(WS, &run, 5).unwrap();
    store.retry(WS, &id("review"), false, 6).expect("retry");
    assert_eq!(state(&store, "review"), TaskState::Ready);
    store
        .set_state(WS, &id("review"), TaskState::Running, 7)
        .expect("state change");
    let e = store
        .delete_checked(WS, &id("check"), TaskDeleteOpts::default())
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::WorkflowOwned);
    store.cancel(WS, &id("check"), 8).expect("cancel");
    assert_eq!(state(&store, "check"), TaskState::Cancelled);
}

#[test]
fn a_task_of_a_finished_job_refuses_retry_and_state_change_and_the_result_stays() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    run_to(&mut store, "review", TaskState::Succeeded);
    run_to(
        &mut store,
        "check",
        TaskState::Failed {
            error: "boom".into(),
        },
    );
    store.judge_workflow_run(WS, &run, 5).unwrap();
    let before = record::read_job(store.memory(), WS, &run, "issue")
        .unwrap()
        .unwrap();
    assert_eq!(before.state, JobState::Failed);

    let e = store.retry(WS, &id("check"), false, 6).unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::JobResultFrozen);
    let e = store
        .set_state(WS, &id("check"), TaskState::Running, 6)
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::JobResultFrozen);
    assert!(matches!(
        store.cancel(WS, &id("check"), 6).unwrap_err(),
        AgentError::AlreadyTerminal(_)
    ));
    let after = record::read_job(store.memory(), WS, &run, "issue")
        .unwrap()
        .unwrap();
    assert_eq!(after.result, before.result);
    assert_eq!(after.state, JobState::Failed);
}

#[test]
fn a_cascade_that_reaches_a_run_task_is_refused_as_a_whole() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    let root = plain_task(&mut store, "root", Vec::new());
    let child = plain_task(&mut store, "child", vec![root.clone()]);
    // 실행 task 가 실행 밖 task 를 참조하는 행은 공개 경로로는 만들 수 없다. 저장 층 보호만 본다.
    let mut owned = store.get(WS, &child).unwrap().unwrap();
    let mut meta = serde_json::Map::new();
    meta.insert(META_RUN.to_string(), Value::String(run.clone()));
    owned.metadata = Value::Object(meta);
    store.put(&owned).unwrap();

    let e = store
        .delete_checked(
            WS,
            &root,
            TaskDeleteOpts {
                cascade: true,
                force: false,
            },
        )
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::WorkflowOwned);
    assert!(store.get(WS, &root).unwrap().is_some());
    assert!(store.get(WS, &child).unwrap().is_some());
}

#[test]
fn purge_takes_a_run_only_as_a_whole_once_it_has_finished() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    let plain = plain_task(&mut store, "plain", Vec::new());
    store.cancel(WS, &plain, 2).unwrap();
    run_to(&mut store, "review", TaskState::Succeeded);
    run_to(&mut store, "check", TaskState::Succeeded);
    store.judge_workflow_run(WS, &run, 5).unwrap();
    let filter = TaskPurgeFilter {
        states: None,
        older_than_ms: None,
        now_ms: 10,
    };
    let none = HashSet::new();

    // 실행이 아직 열려 있다: 끝난 job 의 task 도 남긴다.
    let open = store.plan_sweep(WS, &filter, &none).unwrap();
    assert_eq!(open.deleted, vec![plain.clone()]);
    assert_eq!(open.retained, vec![id("check"), id("decide"), id("review")]);
    assert!(open.runs.is_empty());

    run_to(&mut store, "decide", TaskState::Succeeded);
    store.judge_workflow_run(WS, &run, 6).unwrap();
    // 정리 중 handle 이 실행 task 하나에 있으면 실행 전체를 건너뛴다.
    let keep: HashSet<TaskId> = [id("decide")].into_iter().collect();
    let kept = store.plan_sweep(WS, &filter, &keep).unwrap();
    assert_eq!(kept.skipped, vec![id("check"), id("decide"), id("review")]);
    assert!(kept.runs.is_empty());

    let plan = store.plan_sweep(WS, &filter, &none).unwrap();
    let mut want = vec![id("check"), id("decide"), id("review"), plain.clone()];
    want.sort();
    assert_eq!(plan.deleted, want);
    assert_eq!(plan.runs, vec![run.clone()]);
    store.apply_sweep_plan(WS, &plan).unwrap();
    assert!(
        workflow_keys(&store).is_empty(),
        "{:?}",
        workflow_keys(&store)
    );
}

#[test]
fn workflow_delete_refuses_an_open_run_and_removes_a_finished_one_whole() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    let e = store.delete_workflow_run(WS, &run, false).unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::WorkflowNotFinished);
    let e = store
        .delete_workflow_run(WS, "w-1-000009", true)
        .unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::RunNotFound);

    finish_run(&mut store, &run);
    let keys = workflow_keys(&store);
    let dry = store.delete_workflow_run(WS, &run, true).unwrap();
    assert_eq!(dry.deleted, vec![id("check"), id("decide"), id("review")]);
    assert_eq!(dry.jobs, vec!["issue", "merge"]);
    assert_eq!(workflow_keys(&store), keys, "dry run writes nothing");

    let done = store.delete_workflow_run(WS, &run, false).unwrap();
    assert_eq!(done.deleted, dry.deleted);
    assert!(
        workflow_keys(&store).is_empty(),
        "{:?}",
        workflow_keys(&store)
    );
}

/// 방금 접수한 실행은 끝나지 않았어도 통째로 없앨 수 있다. 판정이 첫 job 을 연 뒤에도 같다. 실행 중인 task 가
/// 있으면 지우지 않는다.
#[test]
fn a_run_that_was_just_admitted_is_withdrawn_whole_unless_a_task_runs() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let e = store.withdraw_workflow_run(WS, "w-1-000009").unwrap_err();
    assert_eq!(reason(e), WorkflowRefusal::RunNotFound);

    let run = submit(&mut store);
    store.judge_workflow_run(WS, &run, 2).unwrap();
    assert!(!workflow_keys(&store).is_empty());
    let done = store.withdraw_workflow_run(WS, &run).unwrap();
    assert_eq!(done.deleted, vec![id("check"), id("decide"), id("review")]);
    assert_eq!(done.jobs, vec!["issue", "merge"]);
    assert!(
        workflow_keys(&store).is_empty(),
        "{:?}",
        workflow_keys(&store)
    );
    assert!(store.list(WS).unwrap().is_empty(), "no task is left");

    let run = submit(&mut store);
    store.judge_workflow_run(WS, &run, 3).unwrap();
    store
        .set_state(WS, &id("review"), TaskState::Running, 3)
        .unwrap();
    let keys = workflow_keys(&store);
    let e = store.withdraw_workflow_run(WS, &run).unwrap_err();
    assert!(matches!(e, AgentError::TaskRunning(_)), "{e:?}");
    assert_eq!(workflow_keys(&store), keys, "nothing was removed");
}

/// 실행을 지우는 것과 그 task 의 예산 예약을 돌려주는 것은 한 묶음이다. 예산 장부를 읽지 못하면 실행도 지우지
/// 않는다. 실행만 사라지고 실패로 끝나는 일이 없다.
#[test]
fn a_withdrawal_that_cannot_return_the_budget_removes_nothing() {
    use tasty_memory::{MemoryValue, PutOpts};

    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    // 해석할 수 없는 장부 항목.
    let key = format!("{}broken", crate::budget::ENTRY_KEY_PREFIX);
    mem.put(
        "_host",
        &Scope::Global,
        &key,
        &MemoryValue::Json(json!("not an entry")),
        &PutOpts::default(),
    )
    .unwrap();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    let keys = workflow_keys(&store);
    assert!(store.withdraw_workflow_run(WS, &run).is_err());
    assert_eq!(workflow_keys(&store), keys, "the run is still whole");
    assert!(store.has_workflow_run(WS, &run).unwrap());

    // 대조: 장부를 읽을 수 있으면 지운다.
    mem.delete("_host", &Scope::Global, &key, None).unwrap();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store.withdraw_workflow_run(WS, &run).unwrap();
    assert!(!store.has_workflow_run(WS, &run).unwrap());
}

/// 필터를 일부 task 만 채워 실행을 남길 때도 보고는 그 실행의 task 전체다.
#[test]
fn a_run_kept_by_a_partial_filter_is_reported_whole() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store);
    run_to(&mut store, "review", TaskState::Succeeded);
    run_to(
        &mut store,
        "check",
        TaskState::Failed {
            error: "boom".into(),
        },
    );
    store.judge_workflow_run(WS, &run, 5).unwrap();
    run_to(&mut store, "decide", TaskState::Succeeded);
    store.judge_workflow_run(WS, &run, 6).unwrap();
    let head = record::read_head(store.memory(), WS, &run)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, RunState::Finished);

    let filter = TaskPurgeFilter {
        states: Some(vec!["succeeded".to_string()]),
        older_than_ms: None,
        now_ms: 10,
    };
    let plan = store.plan_sweep(WS, &filter, &HashSet::new()).unwrap();
    assert!(plan.deleted.is_empty(), "{plan:?}");
    assert_eq!(plan.retained, vec![id("check"), id("decide"), id("review")]);
    assert!(plan.runs.is_empty());
    // 정리 중 handle 로 건너뛸 때도 실행 전체다.
    let keep: HashSet<TaskId> = [id("decide")].into_iter().collect();
    let kept = store.plan_sweep(WS, &filter, &keep).unwrap();
    assert_eq!(kept.skipped, vec![id("check"), id("decide"), id("review")]);
}

/// 실행 기록(머리·job 기록)을 읽지 못해도 purge·자동 GC 계획은 그 실행만 남기고 정상 실행과 실행
/// 밖 task 를 지운다.
#[test]
fn an_unreadable_run_record_keeps_its_run_and_the_rest_is_swept() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let seq = AtomicU64::new(0);
    let (broken, healthy, plain) = {
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        let broken = submit(&mut store);
        finish_run(&mut store, &broken);
        let other: WorkflowSpec = serde_json::from_value(json!({"contract_version": 2,
            "jobs": [{"id": "only", "graph": {"tasks": [{"id": "solo", "command": custom()}]}}]}))
        .unwrap();
        let plan = store.plan_workflow(WS, other, 7).unwrap();
        store.submit_workflow(&plan).unwrap();
        let healthy = plan.run_id;
        store.judge_workflow_run(WS, &healthy, 8).unwrap();
        // `run_to` 는 [`submit`] 한 실행의 id 를 쓰므로 이 실행의 task 는 직접 끝낸다.
        let solo = scoped_task_id(&healthy, "solo");
        store.set_state(WS, &solo, TaskState::Running, 3).unwrap();
        let done = TaskResult {
            exit_code: None,
            output: Some(json!({"n": 1})),
            error: None,
        };
        store.set_result(WS, &solo, done).unwrap();
        store.set_state(WS, &solo, TaskState::Succeeded, 4).unwrap();
        store.judge_workflow_run(WS, &healthy, 9).unwrap();
        let plain = plain_task(&mut store, "plain", Vec::new());
        store.cancel(WS, &plain, 9).unwrap();
        (broken, healthy, plain)
    };
    let bad = tasty_memory::MemoryValue::Json(json!({"record_format": "something/else"}));
    for key in [
        record::run_key(&broken).unwrap(),
        record::job_key(&broken, "issue").unwrap(),
    ] {
        mem.put(
            "_host",
            &Scope::Workspace(WS),
            &key,
            &bad,
            &Default::default(),
        )
        .unwrap();
    }
    let mut store = TaskStore::new(&mut mem, "_host", &seq);

    let mut want_deleted = vec![scoped_task_id(&healthy, "solo"), plain.clone()];
    want_deleted.sort();
    let purge = TaskPurgeFilter {
        states: None,
        older_than_ms: None,
        now_ms: 10,
    };
    // 자동 GC 와 같은 꼴의 필터(상태 없음, 보존 기간).
    let gc = TaskPurgeFilter {
        states: None,
        older_than_ms: Some(7 * 24 * 60 * 60 * 1000),
        now_ms: 30 * 24 * 60 * 60 * 1000,
    };
    for filter in [&purge, &gc] {
        let plan = store.plan_sweep(WS, filter, &HashSet::new()).unwrap();
        assert_eq!(plan.deleted, want_deleted, "{plan:?}");
        assert_eq!(plan.retained, vec![id("check"), id("decide"), id("review")]);
        assert_eq!(plan.runs, vec![healthy.clone()]);
    }
    let plan = store.plan_sweep(WS, &gc, &HashSet::new()).unwrap();
    store.apply_sweep_plan(WS, &plan).unwrap();
    assert!(
        store
            .get(WS, &scoped_task_id(&healthy, "solo"))
            .unwrap()
            .is_none()
    );
    assert!(store.get(WS, &plain).unwrap().is_none());
    assert!(store.get(WS, &id("review")).unwrap().is_some());
    assert!(
        record::read_head(store.memory(), WS, &healthy)
            .unwrap()
            .is_none()
    );
}
