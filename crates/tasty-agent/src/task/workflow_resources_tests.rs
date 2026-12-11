//! job 반환 리소스 — 선언 검사, 정상 종료 경로에서의 예상, 종결 때 실제로 돌려주는 항목.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tempfile::TempDir;

use super::agent::AgentLink;
use super::workflow::record;
use super::workflow::resources::{Expected, SessionProbe, SessionState};
use super::workflow::run::{JobState, WorkflowSpec};
use super::*;
use crate::AgentError;

const WS: u32 = 1;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    tasty_test_support::namespace_owners::publish_fixture();
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn agent(session: Value) -> Value {
    json!({"kind": "agent", "provider": "claude", "workspace_id": 1,
           "session": session, "instruction": "work"})
}

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

/// work 가 세션을 열고, review 가 pass 면 cleanup, revise 면 같은 세션의 fix 로 보낸다.
fn review_job(resources: Value) -> Value {
    json!({"contract_version": 2, "jobs": [{"id": "issue", "resources": resources,
    "graph": {"tasks": [
        {"id": "work", "command": agent(json!({"kind": "new", "parent_surface": 3}))},
        {"id": "review", "depends_on": ["work"], "command": custom(),
         "output_schema": {"type": "enum", "values": ["pass", "revise"]},
         "transitions": {"cases": [
            {"when": {"compare": {"op": "eq", "value": "pass"}}, "to": ["cleanup"]}],
            "otherwise": ["fix"]}},
        {"id": "cleanup", "command": custom()},
        {"id": "fix", "command": agent(json!({"kind": "from_task", "task": "work"}))}
    ]}}]})
}

fn worker(closed_by: Value) -> Value {
    json!({"worker": {"opened_by": "work", "closed_by": closed_by}})
}

fn plan(store: &TaskStore, v: Value) -> Result<WorkflowPlan, AgentError> {
    let spec: WorkflowSpec = serde_json::from_value(v).expect("spec");
    store.plan_workflow(WS, spec, 1)
}

fn failure(e: AgentError) -> contract::TaskFailure {
    match e {
        AgentError::TypeContract(f) => *f,
        other => panic!("expected a contract error, got {other:?}"),
    }
}

/// 미리 잰 세션 상태. `at` 보다 늦게 끝난 task 가 있으면 답하지 않는다.
struct Measured {
    at: u64,
    states: HashMap<u32, SessionState>,
}

impl SessionProbe for Measured {
    fn state(&self, surface: u32, since_ms: u64) -> Option<SessionState> {
        (self.at >= since_ms)
            .then(|| self.states.get(&surface).copied())
            .flatten()
    }
}

fn measured(at: u64, state: SessionState) -> Measured {
    Measured {
        at,
        states: HashMap::from([(42, state)]),
    }
}

/// 접수하고 첫 판정으로 job 을 연다.
fn submit(store: &mut TaskStore, resources: Value) -> String {
    let plan = plan(store, review_job(resources)).expect("plan");
    store.submit_workflow(&plan).expect("submit");
    store
        .judge_workflow_run(WS, &plan.run_id, 2)
        .expect("judge");
    plan.run_id
}

/// work 를 surface 42 에서 돌려 끝낸다.
fn run_work(store: &mut TaskStore) {
    let id = "work".to_string();
    store.set_state(WS, &id, TaskState::Running, 3).unwrap();
    let attempt = store.get(WS, &id).unwrap().unwrap().attempt.unwrap().id;
    let link = AgentLink {
        provider: "claude".into(),
        surface_id: 42,
        awaiting_input_since: None,
    };
    assert!(store.set_agent_link(WS, &id, &attempt, link).unwrap());
    finish(store, "work", answer(), 4);
}

/// agent task 의 실행 보고.
fn answer() -> Value {
    json!({"final_answer": "done", "provider": "claude", "surface_id": 42})
}

fn finish(store: &mut TaskStore, id: &str, output: Value, at: u64) {
    let id = id.to_string();
    if store.get(WS, &id).unwrap().unwrap().state != TaskState::Running {
        store.set_state(WS, &id, TaskState::Running, at).unwrap();
    }
    let result = TaskResult {
        exit_code: None,
        output: Some(output),
        error: None,
    };
    store
        .complete(WS, &id, Completion::succeeded(None, result), at)
        .unwrap();
}

/// 종결한 job 의 결과 문서 `resources`.
fn returned(store: &TaskStore, run: &str) -> Value {
    let rec = record::read_job(store.memory(), WS, run, "issue")
        .unwrap()
        .expect("job record");
    assert!(rec.state.is_terminal(), "issue is {:?}", rec.state);
    rec.result.expect("result document")["resources"].clone()
}

fn job_state(store: &TaskStore, run: &str) -> JobState {
    record::read_job(store.memory(), WS, run, "issue")
        .unwrap()
        .expect("job record")
        .state
}

/// 예상은 전이 분기를 따라 정한다: 닫는 task 가 없으면 항상, 한 분기에만 있으면 그 밖의 경로에서,
/// 모든 분기에 있으면 남지 않는다.
#[test]
fn the_expectation_follows_every_normal_path_of_the_job() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let predicted = |closed_by: Value| {
        plan(&store, review_job(worker(closed_by)))
            .expect("plan")
            .jobs[0]
            .resources["worker"]
            .clone()
    };
    assert_eq!(predicted(json!([])).expected, Expected::Always);
    let some = predicted(json!(["cleanup"]));
    assert_eq!(some.expected, Expected::OnPaths);
    assert_eq!(some.path_count, Some(1));
    assert_eq!(
        serde_json::to_value(&some.paths).unwrap(),
        json!([[{"task": "review", "to": ["fix"]}]]),
        "cleanup 을 지나지 않는 경로에서만 남는다"
    );
    assert_eq!(
        predicted(json!(["cleanup", "fix"])).expected,
        Expected::None
    );
}

#[test]
fn a_resource_names_a_task_of_its_job_that_opens_a_session() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    for (resources, expected, location) in [
        (
            json!({"worker": {"opened_by": "gone"}}),
            "task gone is not in this job",
            "/jobs/0/resources/worker/opened_by",
        ),
        (
            json!({"worker": {"opened_by": "fix"}}),
            "must be an agent task that opens a new session",
            "/jobs/0/resources/worker/opened_by",
        ),
        (
            json!({"worker": {"opened_by": "review"}}),
            "must be an agent task that opens a new session",
            "/jobs/0/resources/worker/opened_by",
        ),
        (
            worker(json!(["gone"])),
            "task gone is not in this job",
            "/jobs/0/resources/worker/closed_by/0",
        ),
        (
            worker(json!(["cleanup", "cleanup"])),
            "twice",
            "/jobs/0/resources/worker/closed_by/1",
        ),
        (
            worker(json!(["work"])),
            "names the opening task",
            "/jobs/0/resources/worker/closed_by/0",
        ),
    ] {
        let f = failure(plan(&store, review_job(resources)).unwrap_err());
        assert!(f.message.contains(expected), "{expected}: {}", f.message);
        assert_eq!(f.location.as_deref(), Some(location));
    }
}

/// 설계 표의 첫 줄과 셋째 줄: 남을 예정이고 열려 있으면 그 id, 닫을 예정이었는데 열려 있으면
/// id 와 `info`.
#[test]
fn an_open_session_is_returned_by_id_with_info_only_when_it_was_not_expected() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    // revise 경로: cleanup 을 지나지 않아 세션이 남을 예정이다.
    let run = submit(&mut store, worker(json!(["cleanup"])));
    run_work(&mut store);
    finish(&mut store, "review", json!("revise"), 5);
    finish(&mut store, "fix", answer(), 6);
    store
        .judge_workflow_run_with(WS, &run, 7, &measured(7, SessionState::Open))
        .unwrap();
    assert_eq!(
        returned(&store, &run),
        json!({"worker": {"kind": "session", "provider": "claude", "surface_id": 42,
                          "expected": true}})
    );

    // pass 경로: cleanup 이 돌았는데 세션이 아직 열려 있다.
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, worker(json!(["cleanup"])));
    run_work(&mut store);
    finish(&mut store, "review", json!("pass"), 5);
    finish(&mut store, "cleanup", json!({}), 6);
    store
        .judge_workflow_run_with(WS, &run, 7, &measured(7, SessionState::Open))
        .unwrap();
    let got = returned(&store, &run);
    assert_eq!(got["worker"]["surface_id"], 42);
    assert_eq!(got["worker"]["expected"], false);
    assert!(
        got["worker"]["info"]
            .as_str()
            .is_some_and(|i| i.contains("not expected")),
        "{got}"
    );
    assert_eq!(
        job_state(&store, &run),
        JobState::Succeeded,
        "info 는 job 의 성공을 바꾸지 않는다"
    );
}

/// 설계 표의 넷째 줄: 닫을 예정이었고 실제로 닫혔으면 항목이 없다.
#[test]
fn a_session_closed_as_expected_returns_no_entry() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, worker(json!(["cleanup"])));
    run_work(&mut store);
    finish(&mut store, "review", json!("pass"), 5);
    finish(&mut store, "cleanup", json!({}), 6);
    store
        .judge_workflow_run_with(WS, &run, 7, &measured(7, SessionState::Closed))
        .unwrap();
    assert_eq!(returned(&store, &run), json!({}));
}

/// 설계 표의 둘째 줄: 남을 예정이었는데 세션을 만들지 못했으면 그 이름에 오류 개체와 `info` 를 싣는다.
/// 세션이 없으니 잰 값 없이도 종결한다.
#[test]
fn a_session_that_was_never_created_returns_an_error_in_its_place() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, worker(json!([])));
    let id = "work".to_string();
    store.set_state(WS, &id, TaskState::Running, 3).unwrap();
    let error = "agent_unavailable: claude.spawn: no answer".to_string();
    store
        .complete(WS, &id, Completion::failed(None, error.clone()), 4)
        .unwrap();
    store.judge_workflow_run(WS, &run, 5).unwrap();
    let got = returned(&store, &run);
    assert_eq!(got["worker"]["error"]["message"], json!(error));
    assert_eq!(got["worker"]["expected"], true);
    assert!(got["worker"]["info"].is_string(), "{got}");
    assert!(got["worker"].get("surface_id").is_none(), "{got}");
    assert_eq!(job_state(&store, &run), JobState::Failed);
}

/// 세션을 연 job 은 마지막 task 가 끝난 뒤에 잰 값이 있어야 종결한다. 잰 값이 없거나 그 전에 잰
/// 값이면 미루고, provider 가 답하지 못한 세션은 id 와 `state: unknown` 으로 돌려준다.
#[test]
fn a_job_with_a_session_waits_for_a_measurement_taken_after_its_last_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let run = submit(&mut store, worker(json!([])));
    run_work(&mut store);
    finish(&mut store, "review", json!("revise"), 5);
    finish(&mut store, "fix", answer(), 6);
    store.judge_workflow_run(WS, &run, 7).unwrap();
    assert_eq!(job_state(&store, &run), JobState::Active, "잰 값이 없다");
    store
        .judge_workflow_run_with(WS, &run, 7, &measured(5, SessionState::Closed))
        .unwrap();
    assert_eq!(
        job_state(&store, &run),
        JobState::Active,
        "fix 가 끝나기 전에 잰 값이다"
    );
    assert_eq!(
        store.workflow_sessions_to_measure(WS).unwrap(),
        vec![("claude".to_string(), 42)]
    );
    store
        .judge_workflow_run_with(WS, &run, 8, &measured(6, SessionState::Unknown))
        .unwrap();
    let got = returned(&store, &run);
    assert_eq!(got["worker"]["surface_id"], 42);
    assert_eq!(got["worker"]["state"], "unknown");
    assert!(
        store.workflow_sessions_to_measure(WS).unwrap().is_empty(),
        "종결한 job 의 세션은 다시 재지 않는다"
    );
}
