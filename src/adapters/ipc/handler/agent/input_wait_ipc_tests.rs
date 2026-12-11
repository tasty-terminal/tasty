//! `agent.task_answer` — 답이 human_input task 를 끝내고, 받지 않은 답은 사유와 함께 `-32025` 다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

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

fn call_as(
    core: &mut crate::app::services::AppServices,
    caller: &CallerContext,
    method: &str,
    params: Value,
) -> JsonRpcResponse {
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
    super::super::handle_with_caller(core, &mut state, &mut engine, &req, caller)
}

fn call(
    core: &mut crate::app::services::AppServices,
    method: &str,
    params: Value,
) -> JsonRpcResponse {
    call_as(core, &CallerContext::local(), method, params)
}

fn ok(resp: JsonRpcResponse) -> Value {
    resp.result
        .unwrap_or_else(|| panic!("expected success: {:?}", resp.error))
}

/// 오류 코드와 `data`.
fn refused(resp: JsonRpcResponse) -> (i64, Value) {
    let e = resp.error.expect("expected an error");
    (e.code.into(), e.data.unwrap_or(Value::Null))
}

/// human_input task `ask` 를 제출하고 runner 의 Running 전이를 저장소로 만든다.
fn waiting(core: &mut crate::app::services::AppServices, memory: &Memory, command: Value) {
    ok(call(
        core,
        "agent.task_graph_submit",
        json!({"workspace_id": 1, "graph": {"contract_version": 2, "durability": "best_effort",
            "tasks": [{"id": "ask", "command": command}]}}),
    ));
    let mut mem = memory.lock().expect("memory");
    let seq = std::sync::atomic::AtomicU64::new(5000);
    tasty_agent::TaskStore::new(&mut *mem, tasty_memory::HOST_OWNER, &seq)
        .set_state(1, &"ask".to_string(), tasty_agent::TaskState::Running, 1)
        .expect("running");
}

fn choices() -> Value {
    json!({"kind": "human_input", "prompt": "Ship it?",
        "choices": [{"key": "pass"}, {"key": "revise"}]})
}

#[test]
fn an_answer_ends_the_task_and_a_second_answer_is_refused_with_the_recorded_one() {
    let (mut core, memory) = core();
    waiting(&mut core, &memory, choices());

    let answered = ok(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1", "choice": "pass", "comment": "ok"}),
    ));
    assert_eq!(
        answered["answer"],
        json!({"choice": "pass", "comment": "ok"})
    );
    assert_eq!(answered["wait_id"], json!("1.1"));
    assert_eq!(answered["task"]["state"]["kind"], json!("succeeded"));

    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    assert_eq!(got["state"]["kind"], json!("succeeded"), "{got}");

    let (code, data) = refused(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1", "choice": "revise"}),
    ));
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], json!("already_answered"));
    assert_eq!(data["answer"], json!({"choice": "pass", "comment": "ok"}));
    assert_eq!(data["by"], json!({"kind": "user"}));
}

#[test]
fn every_read_shows_what_the_wait_asks_and_the_command_that_answers_it() {
    let (mut core, memory) = core();
    waiting(&mut core, &memory, choices());
    let expected = json!({
        "source": "node", "prompt": "Ship it?", "since": 1, "wait_id": "1.1",
        "choices": [{"key": "pass"}, {"key": "revise"}],
        "answer_command":
            "tasty agent task-answer --workspace 1 --id ask --wait-id 1.1 --choice <pass|revise>",
    });

    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    assert_eq!(got["phase"], json!("awaiting_input"));
    assert_eq!(got["awaiting_input"], expected);

    let listed = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    assert_eq!(listed["tasks"][0]["awaiting_input"], expected);

    let workflows = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1}),
    ));
    let summary = &workflows["workflows"][0];
    assert_eq!(
        summary["state_counts"]["awaiting_input"],
        json!(1),
        "{summary}"
    );
    let graph = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"workspace_id": 1, "id": summary["id"], "format": "json"}),
    ));
    assert_eq!(graph["nodes"][0]["awaiting_input"], expected, "{graph}");

    // 답한 뒤에는 표시가 사라진다.
    ok(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1", "choice": "pass"}),
    ));
    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    assert_eq!(got.get("awaiting_input"), None);
    assert_eq!(got.get("phase"), None);
}

#[test]
fn refused_answers_carry_the_reason_and_write_nothing() {
    let (mut core, memory) = core();
    waiting(&mut core, &memory, choices());
    let answer = |core: &mut crate::app::services::AppServices, extra: Value| {
        let mut params = json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1"});
        if let (Some(p), Value::Object(e)) = (params.as_object_mut(), extra) {
            p.extend(e);
        }
        call(core, "agent.task_answer", params)
    };

    // 인자 모양: 둘 중 정확히 하나.
    for extra in [json!({}), json!({"answer": "x", "choice": "pass"})] {
        let e = answer(&mut core, extra).error.expect("invalid params");
        assert_eq!(e.code, -32602);
    }
    let (code, data) = refused(answer(&mut core, json!({"choice": "maybe"})));
    assert_eq!((code, &data["reason"]), (-32025, &json!("invalid_answer")));
    let (_, data) = refused(answer(&mut core, json!({"answer": "pass"})));
    assert_eq!(data["reason"], json!("invalid_answer"));
    let (_, data) = refused(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "9.9", "choice": "pass"}),
    ));
    assert_eq!(data["reason"], json!("not_waiting"));

    ok(call(
        &mut core,
        "agent.task_cancel",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    let (code, data) = refused(answer(&mut core, json!({"choice": "pass"})));
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], json!("wait_closed"));
    assert_eq!(data["closed"], json!("cancelled"));
}

#[test]
fn an_answer_past_the_deadline_fails_the_task_and_says_so() {
    let (mut core, memory) = core();
    let mut command = choices();
    // Running 전이를 시각 1 로 썼으므로 기한은 2 다. 지금 시각은 그보다 늦다.
    command["timeout_ms"] = json!(1);
    waiting(&mut core, &memory, command);

    let (code, data) = refused(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1", "choice": "pass"}),
    ));
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], json!("wait_closed"));
    assert_eq!(data["closed"], json!("input_timeout"));

    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    assert_eq!(got["state"]["kind"], json!("failed"), "{got}");
    assert_eq!(got["typed_result"]["error"]["code"], json!("input_timeout"));
}

#[test]
fn the_answerer_is_recorded_from_the_caller() {
    let (mut core, memory) = core();
    waiting(
        &mut core,
        &memory,
        json!({"kind": "human_input", "prompt": "Anything to add?"}),
    );
    let plugin = CallerContext::Plugin {
        plugin_id: "reviewer".into(),
    };
    ok(call_as(
        &mut core,
        &plugin,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "ask", "wait_id": "1.1", "answer": {"note": "none"}}),
    ));
    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "ask"}),
    ));
    let closed = &got["attempt"]["input_waits_closed"][0];
    assert_eq!(closed["closed"], json!("answered"));
    assert_eq!(
        closed["by"],
        json!({"kind": "agent", "id": "plugin:reviewer"})
    );
    assert_eq!(closed["answer"], json!({"note": "none"}));
}
