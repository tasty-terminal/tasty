//! `agent.task_create`·`agent.task_graph_submit` 이 요청의 `caller_surface_id` 를 만든 surface 로
//! 남기고, `agent.workflow_list` 가 그 값을 workflow 요약에 싣고 `created_by_surface` 로 고르는지 IPC 로 본다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;

use super::super::cli_entry_tests::test_core_builder;

fn core() -> crate::app::services::AppServices {
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    test_core_builder()
        .with_memory(memory)
        .build()
        .expect("core")
}

fn call(
    core: &mut crate::app::services::AppServices,
    method: &str,
    params: Value,
) -> tasty_ipc::protocol::JsonRpcResponse {
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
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

fn ok(resp: tasty_ipc::protocol::JsonRpcResponse) -> Value {
    resp.result
        .unwrap_or_else(|| panic!("expected success: {:?}", resp.error))
}

fn create(
    core: &mut crate::app::services::AppServices,
    workflow: &str,
    caller: Option<u32>,
) -> Value {
    let mut params = json!({"workspace_id": 1, "name": workflow,
        "command": {"kind": "run", "workspace_id": 1, "command": ["true"]},
        "metadata": {"workflow": workflow}});
    if let Some(c) = caller {
        params["caller_surface_id"] = json!(c);
    }
    ok(call(core, "agent.task_create", params))
}

/// `(workflow id, created_by_surfaces)` 목록.
fn workflow_creators(
    core: &mut crate::app::services::AppServices,
    filter: Option<u32>,
) -> Vec<(String, Value)> {
    let mut params = json!({"workspace_id": 1});
    if let Some(f) = filter {
        params["created_by_surface"] = json!(f);
    }
    ok(call(core, "agent.workflow_list", params))["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|d| {
            (
                d["id"].as_str().expect("id").to_string(),
                d["created_by_surfaces"].clone(),
            )
        })
        .collect()
}

#[test]
fn task_create_records_the_caller_surface_and_workflow_list_reports_it() {
    let mut core = core();
    let made = create(&mut core, "mine", Some(7));
    assert_eq!(made["created_by_surface"], json!(7));
    let anonymous = create(&mut core, "anon", None);
    assert!(anonymous.get("created_by_surface").is_none());

    assert_eq!(
        workflow_creators(&mut core, None),
        vec![
            ("m:anon".to_string(), json!([])),
            ("m:mine".to_string(), json!([7]))
        ]
    );
    assert_eq!(
        workflow_creators(&mut core, Some(7)),
        vec![("m:mine".to_string(), json!([7]))]
    );
    assert!(workflow_creators(&mut core, Some(8)).is_empty());

    let workflow = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"workspace_id": 1, "id": "m:mine"}),
    ));
    assert_eq!(workflow["workflow"]["created_by_surfaces"], json!([7]));
}

#[test]
fn task_graph_submit_records_the_caller_surface_on_every_task() {
    let mut core = core();
    let graph = json!({"contract_version": 2, "durability": "best_effort", "tasks": [
        {"id": "g.a", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]},
         "metadata": {"workflow": "graph"}},
        {"id": "g.b", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]},
         "depends_on": ["g.a"], "metadata": {"workflow": "graph"}}]});
    let submitted = ok(call(
        &mut core,
        "agent.task_graph_submit",
        json!({"workspace_id": 1, "graph": graph, "caller_surface_id": 4}),
    ));
    for t in submitted["tasks"].as_array().expect("tasks") {
        assert_eq!(t["created_by_surface"], json!(4), "{t}");
    }
    assert_eq!(
        workflow_creators(&mut core, Some(4)),
        vec![("m:graph".to_string(), json!([4]))]
    );
}

// 기록 쪽은 틀린 값을 무시한다. 생성자는 부가 정보라 그 때문에 작업 생성을 거절하지 않는다.
// 아래 필터 쪽은 반대로 거절한다(요청자가 고른 조건이라 무시하면 다른 목록을 돌려준다).
#[test]
fn task_create_ignores_a_malformed_caller_surface_while_the_workflow_list_filter_rejects_it() {
    let mut core = core();
    for (workflow, bad) in [("word", json!("seven")), ("over", json!(4_294_967_296u64))] {
        let mut params = json!({"workspace_id": 1, "name": workflow,
            "command": {"kind": "run", "workspace_id": 1, "command": ["true"]},
            "metadata": {"workflow": workflow}});
        params["caller_surface_id"] = bad;
        let made = ok(call(&mut core, "agent.task_create", params));
        assert!(made.get("created_by_surface").is_none(), "{made}");
    }
    assert_eq!(
        workflow_creators(&mut core, None),
        vec![
            ("m:over".to_string(), json!([])),
            ("m:word".to_string(), json!([]))
        ]
    );
}

#[test]
fn workflow_list_rejects_a_malformed_creator_filter() {
    let mut core = core();
    let resp = call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1, "created_by_surface": "seven"}),
    );
    assert_eq!(resp.error.expect("error").code, -32602);
}

/// 옛 `agent.dag_*` 는 별칭 없이 실제 호출에서 method not found 로 거절되고,
/// 새 응답에는 옛 필드 이름(`dags`·`dag`)이 없다.
#[test]
fn old_dag_methods_are_rejected_and_new_responses_carry_workflow_fields() {
    let mut core = core();
    create(&mut core, "w", None);
    for old in ["agent.dag_list", "agent.dag_get", "agent.dag_report"] {
        let resp = call(&mut core, old, json!({"workspace_id": 1, "id": "m:w"}));
        let err = resp
            .error
            .unwrap_or_else(|| panic!("{old} must be rejected"));
        assert_eq!(err.code, -32601, "{old}: {}", err.message);
    }
    let list = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1}),
    ));
    assert!(list["workflows"].is_array(), "{list}");
    assert!(list.get("dags").is_none(), "{list}");
    for format in ["json", "dot"] {
        let get = ok(call(
            &mut core,
            "agent.workflow_get",
            json!({"workspace_id": 1, "id": "m:w", "format": format}),
        ));
        assert_eq!(get["workflow"]["id"], json!("m:w"), "{get}");
        assert!(get.get("dag").is_none(), "{get}");
    }
    let report = ok(call(
        &mut core,
        "agent.workflow_report",
        json!({"workspace_id": 1, "id": "m:w"}),
    ));
    assert_eq!(report["workflow"], json!("m:w"), "{report}");
    assert!(report.get("dag").is_none(), "{report}");
}
