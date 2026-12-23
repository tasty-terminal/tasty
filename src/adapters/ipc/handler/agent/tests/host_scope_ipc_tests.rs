//! task 와 workflow 는 workspace 밖에 저장된다. 지정한 workspace 가 지금 없어도 목록에 나오고, id 로
//! 대상을 정하는 명령은 `workspace_id` 없이 동작한다. 이전 버전이 workspace 저장 범위에 남긴 끝나지
//! 않은 기록은 응답의 한 줄로 알린다.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::super::cli_entry_tests::test_core_builder;

/// 시험 상태에 없는 workspace. 이 workspace 를 지정한 기록은 닫힌 workspace 의 기록과 같다.
const CLOSED: u32 = 4_000_000_009;

type Memory = Arc<Mutex<dyn MemoryStorage>>;

fn core() -> (crate::app::services::AppServices, Memory) {
    let memory: Memory = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().expect("store"),
    ));
    let core = test_core_builder()
        .with_memory(memory.clone())
        .build()
        .expect("core");
    (core, memory)
}

fn call(
    core: &mut crate::app::services::AppServices,
    method: &str,
    params: Value,
) -> JsonRpcResponse {
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    assert!(
        !engine.workspaces().iter().any(|ws| ws.id == CLOSED),
        "the closed workspace must not exist in the test state"
    );
    let req = tasty_ipc::protocol::JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
        session_token: None,
        jsonrpc: "2.0".into(),
        id: Some(json!(1)),
        method: method.into(),
        params,
    };
    super::super::handle_with_caller(core, &mut state, &mut engine, &req, &CallerContext::local())
}

fn ok(resp: JsonRpcResponse) -> Value {
    resp.result
        .unwrap_or_else(|| panic!("expected success: {:?}", resp.error))
}

fn workflow() -> Value {
    json!({"contract_version": 2, "name": "left-behind", "jobs": [
        {"id": "only", "graph": {"tasks": [
            {"id": "step", "command": {"kind": "custom", "ipc_method": "system.ping"}}]}}
    ]})
}

/// 닫힌 workspace 를 지정한 실행 하나를 저장 단위로 넣고 그 실행 id 를 돌려준다.
fn run_in_closed_workspace(core: &crate::app::services::AppServices, memory: &Memory) -> String {
    let scope = core.tasks.host_scope();
    let mut guard = memory.lock().unwrap();
    let mut store =
        tasty_agent::TaskStore::new(&mut *guard, HOST_OWNER, scope.agent_seq().as_ref());
    let spec = serde_json::from_value(workflow()).expect("workflow spec");
    let plan = store.plan_workflow(CLOSED, spec, 1000).expect("plan");
    store.submit_workflow(&plan).expect("submit");
    // 첫 job 을 연다. 제출 IPC 가 접수 뒤에 하는 판정과 같다.
    store
        .judge_workflow_run(CLOSED, &plan.run_id, 1000)
        .expect("judge");
    plan.run_id
}

fn listed_ids(list: &Value) -> Vec<String> {
    list["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|w| w["id"].as_str().expect("id").to_string())
        .collect()
}

#[test]
fn a_run_of_a_closed_workspace_is_listed_and_read_without_naming_the_workspace() {
    let (mut core, memory) = core();
    let run_id = run_in_closed_workspace(&core, &memory);
    let workflow_id = format!("w:{run_id}");

    let all = ok(call(&mut core, "agent.workflow_list", json!({})));
    assert_eq!(all["scope"], json!("host"));
    assert_eq!(listed_ids(&all), std::slice::from_ref(&workflow_id));
    // 살아 있는 workspace 로 좁히면 그 실행은 나오지 않는다.
    let live = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1}),
    ));
    assert_eq!(listed_ids(&live), Vec::<String>::new());

    let got = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"id": workflow_id}),
    ));
    assert_eq!(got["workflow"]["name"], json!("left-behind"));
    let tasks = ok(call(&mut core, "agent.task_list", json!({})));
    let ids: Vec<&str> = tasks["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .map(|t| t["id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, [format!("{run_id}.step")]);
}

#[test]
fn id_addressed_commands_reach_a_task_of_a_closed_workspace() {
    let (mut core, memory) = core();
    let run_id = run_in_closed_workspace(&core, &memory);
    let task_id = format!("{run_id}.step");

    let got = ok(call(&mut core, "agent.task_get", json!({"id": task_id})));
    assert_eq!(got["workspace_id"], json!(CLOSED));
    assert_eq!(got["state"]["kind"], json!("ready"));

    ok(call(&mut core, "agent.task_cancel", json!({"id": task_id})));
    let after = ok(call(&mut core, "agent.task_get", json!({"id": task_id})));
    assert_eq!(after["state"]["kind"], json!("cancelled"));

    // 실행이 끝났으므로 id 만으로 지울 수 있다.
    let deleted = ok(call(
        &mut core,
        "agent.workflow_delete",
        json!({"run_id": run_id}),
    ));
    assert_eq!(deleted["run_id"], json!(run_id));
    let all = ok(call(&mut core, "agent.workflow_list", json!({})));
    assert_eq!(listed_ids(&all), Vec::<String>::new());
}

#[test]
fn an_unknown_task_id_is_not_found_without_a_workspace() {
    let (mut core, _memory) = core();

    let missing = call(&mut core, "agent.task_get", json!({"id": "t-none"}));

    let error = missing.error.expect("not found");
    assert!(error.message.contains("t-none"), "{}", error.message);
}

#[test]
fn the_host_runner_counts_tasks_of_a_closed_workspace() {
    let (mut core, memory) = core();
    run_in_closed_workspace(&core, &memory);

    let status = ok(call(&mut core, "agent.task_run", json!({})));

    assert_eq!(status["state"], json!("stopped"));
    assert_eq!(status["ready_count"], json!(1));
}

#[test]
fn unfinished_records_of_an_earlier_version_are_announced_and_not_listed() {
    let (mut core, memory) = core();
    let before = ok(call(&mut core, "agent.workflow_list", json!({})));
    assert_eq!(before.get("legacy_notice"), None);
    for (id, kind) in [
        ("old-a", "ready"),
        ("old-b", "running"),
        ("old-c", "succeeded"),
    ] {
        memory
            .lock()
            .unwrap()
            .put(
                HOST_OWNER,
                &Scope::Workspace(1),
                &format!("tasty.agent.task.{id}"),
                &MemoryValue::Json(json!({"state": {"kind": kind}})),
                &PutOpts::default(),
            )
            .unwrap();
    }

    let scope = core.tasks.host_scope();
    core.tasks.purge_stale_agent_state_on_boot(&scope, &[1]);

    let list = ok(call(&mut core, "agent.workflow_list", json!({})));
    let notice = list["legacy_notice"].as_str().expect("notice");
    assert!(
        notice.starts_with("2 unfinished task record(s)"),
        "{notice}"
    );
    assert_eq!(listed_ids(&list), Vec::<String>::new());
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workflow": workflow()}),
    ));
    assert!(submitted["legacy_notice"].is_string());
    // 옛 기록은 그 자리에 그대로 남는다.
    let kept = tasty_agent::task::legacy::count_unfinished(&*memory.lock().unwrap(), &[1]);
    assert_eq!(kept.unwrap(), 2);
}

/// 제출은 workspace 를 지정하지 않는다. `workspace_id` 가 적혀 있으면 무시하지 않고 거절하며, 적지 않은
/// 제출의 task 는 이 호스트의 workflow workspace 를 기록에 갖는다.
#[test]
fn a_submission_naming_a_workspace_is_refused_and_one_without_runs_in_the_workflow_workspace() {
    let (mut core, _memory) = core();
    let command = json!({"kind": "run", "command": ["true"]});
    for (method, params) in [
        (
            "agent.task_create",
            json!({"workspace_id": 1, "name": "t", "command": command}),
        ),
        (
            "agent.workflow_submit",
            json!({"workspace_id": 1, "workflow": workflow()}),
        ),
    ] {
        let refused = call(&mut core, method, params).error.expect(method);
        assert!(
            refused.message.contains("'workspace_id' is not accepted"),
            "{method}: {}",
            refused.message
        );
    }
    let all = ok(call(&mut core, "agent.task_list", json!({})));
    assert_eq!(
        all["tasks"],
        json!([]),
        "a refused submission stored a task"
    );

    let created = ok(call(
        &mut core,
        "agent.task_create",
        json!({"name": "t", "command": command}),
    ));
    let id = created["id"].as_str().expect("task id");
    let got = ok(call(&mut core, "agent.task_get", json!({"id": id})));
    assert_eq!(Some(got["workspace_id"].clone()), workflow_workspace(&core));
}

/// 명령 안에 적은 workspace 도 거절한다. 거절한 자리의 경로를 알린다.
#[test]
fn a_command_naming_a_workspace_is_refused_with_its_place() {
    let (mut core, _memory) = core();
    let definition = json!({"contract_version": 2, "name": "placed", "jobs": [
        {"id": "only", "graph": {"tasks": [
            {"id": "step", "command": {"kind": "run", "command": ["true"], "workspace_id": 1}}]}}
    ]});

    let refused = call(
        &mut core,
        "agent.workflow_submit",
        json!({"workflow": definition}),
    )
    .error
    .expect("refused");

    assert!(
        refused.message.contains("command/workspace_id")
            && refused.message.contains("a command names no workspace"),
        "{}",
        refused.message
    );
}

/// workflow workspace 가 아직 없는 호스트는 제출을 받지 않는다.
#[test]
fn a_host_without_a_workflow_workspace_refuses_a_submission() {
    let (mut core, _memory) = core();
    // 0 은 아직 정해지지 않았다는 뜻이다.
    core.tasks.set_workflow_workspace(0);

    let refused = call(
        &mut core,
        "agent.workflow_submit",
        json!({"workflow": workflow()}),
    )
    .error
    .expect("refused");

    assert!(
        refused
            .message
            .contains("the workflow workspace of this host is not ready"),
        "{}",
        refused.message
    );
}

/// 읽을 수 없는 task 기록 하나를 넣는다.
fn unreadable_task(memory: &Memory, id: &str) {
    memory
        .lock()
        .unwrap()
        .put(
            HOST_OWNER,
            &Scope::Global,
            &format!("tasty.agent.task.{id}"),
            &MemoryValue::Json(json!({"not": "a task"})),
            &PutOpts::default(),
        )
        .expect("put");
}

/// 기록이 남아 있는데 읽지 못한 것은 없는 task 가 아니다. 읽기 오류로 답한다.
#[test]
fn a_task_record_that_cannot_be_read_is_not_reported_as_missing() {
    let (mut core, memory) = core();
    unreadable_task(&memory, "t-broken");

    for (method, params) in [
        ("agent.task_get", json!({"id": "t-broken"})),
        (
            "agent.task_input_state",
            json!({"id": "t-broken", "wait_id": "1.1"}),
        ),
    ] {
        let error = call(&mut core, method, params).error.expect("an error");
        assert!(
            !error.message.contains("task not found"),
            "{method}: {}",
            error.message
        );
    }
    // 정말 없는 task 는 그대로 not found 다.
    let missing = call(&mut core, "agent.task_get", json!({"id": "t-none"}))
        .error
        .expect("not found");
    assert_eq!(missing.code, -32004);
}

fn workflow_workspace(core: &crate::app::services::AppServices) -> Option<Value> {
    core.tasks.workflow_workspace().map(|id| json!(id))
}
