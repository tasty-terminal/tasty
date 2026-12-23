//! 없어진 표기(`metadata.lease`·`metadata.semaphore`·`metadata.holder`)와 잘못 적은 대기 정책의 거절이 IPC 로
//! 오가는지 확인한다. 이전 회차의 종료를 확인하는 중인 task 의 단계 표지와 삭제·purge 거절도 함께 본다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::super::cli_entry_tests::test_core_builder;

type Memory = std::sync::Arc<std::sync::Mutex<tasty_memory::MemoryStore>>;

fn core() -> (crate::app::services::AppServices, Memory) {
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory: Memory = std::sync::Arc::new(std::sync::Mutex::new(store));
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

fn create(
    core: &mut crate::app::services::AppServices,
    metadata: Value,
) -> tasty_ipc::protocol::JsonRpcResponse {
    call(
        core,
        "agent.task_create",
        json!({"name": "t",
               "command": {"kind": "run", "command": ["true"]},
               "metadata": metadata}),
    )
}

fn plain() -> Value {
    json!({"on_unavailable": {"wait_ms": 1000}})
}

#[test]
fn a_task_that_uses_a_removed_gate_is_rejected_with_the_reason() {
    let (mut core, _memory) = core();
    for key in ["lease", "semaphore", "holder"] {
        let resp = create(&mut core, json!({key: {"name": "db", "resource": "db"}}));
        let err = resp.error.expect("없어진 표기를 받았다");
        assert_eq!(err.code, -32602, "{err:?}");
        let gone = format!("metadata.{key} is no longer supported");
        assert!(err.message.contains(&gone), "{}", err.message);
        assert!(err.message.contains("pool_element"), "{}", err.message);
        assert!(
            err.message.contains("metadata.resources.limits"),
            "{}",
            err.message
        );
    }
    assert!(create(&mut core, plain()).result.is_some());
}

#[test]
fn a_malformed_wait_policy_is_rejected_as_invalid_params() {
    let (mut core, _memory) = core();
    for metadata in [
        json!({"on_unavailable": "later"}),
        json!({"on_unavailable": {"wait_ms": "soon"}}),
        json!({"on_unavailable": {"wait_ms": 1, "extra": 2}}),
    ] {
        let err = create(&mut core, metadata)
            .error
            .expect("잘못 적은 정책을 받았다");
        assert_eq!(err.code, -32602, "{err:?}");
        assert!(err.message.contains("on_unavailable"), "{}", err.message);
    }
    for metadata in [
        json!({"on_unavailable": "wait"}),
        json!({"on_unavailable": "fail"}),
    ] {
        assert!(create(&mut core, metadata).result.is_some());
    }
}

#[test]
fn a_task_with_a_leftover_handle_shows_its_wait_and_is_kept_from_delete_and_purge() {
    let (mut core, memory) = core();
    let task = create(&mut core, plain()).result.expect("create");
    let id = task["id"].as_str().unwrap().to_string();
    memory
        .lock()
        .unwrap()
        .put(
            HOST_OWNER,
            &Scope::Global,
            &format!("tasty.agent.handle.{id}"),
            &MemoryValue::Json(
                json!({"kind": "shell_process", "data": {"pid": 1}, "workspace_id": 1}),
            ),
            &PutOpts::default(),
        )
        .unwrap();
    let got = call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": id}),
    );
    assert_eq!(
        got.result.expect("get")["phase"],
        "waiting_previous_attempt"
    );
    let listed = call(&mut core, "agent.task_list", json!({"workspace_id": 1}));
    assert_eq!(
        listed.result.expect("list")["tasks"][0]["phase"],
        "waiting_previous_attempt"
    );
    let deleted = call(
        &mut core,
        "agent.task_delete",
        json!({"workspace_id": 1, "id": id}),
    );
    let err = deleted.error.expect("종료 확인 중인 task 를 지웠다");
    assert_eq!(err.code, -32602, "{err:?}");
    assert!(err.message.contains("exit confirmation"), "{}", err.message);
    let purged = call(
        &mut core,
        "agent.task_purge",
        json!({"workspace_id": 1, "states": ["ready"]}),
    )
    .result
    .expect("purge");
    assert_eq!(purged["skipped_count"], 1, "{purged}");
    assert_eq!(purged["skipped"], json!([id]));
    assert_eq!(purged["deleted"], json!([]));
}
