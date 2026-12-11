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

/// run task `job` 을 제출하고 러너의 dispatch(회차 토큰)와 Running 전이를 저장소로 만든다.
fn running_run(core: &mut crate::app::services::AppServices, memory: &Memory) {
    ok(call(
        core,
        "agent.task_graph_submit",
        json!({"workspace_id": 1, "graph": {"contract_version": 2, "durability": "best_effort",
            "tasks": [{"id": "job", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]}}]}}),
    ));
    let mut mem = memory.lock().expect("memory");
    let seq = std::sync::atomic::AtomicU64::new(5000);
    let mut store = tasty_agent::TaskStore::new(&mut *mem, tasty_memory::HOST_OWNER, &seq);
    let id = "job".to_string();
    store
        .issue_report_token(
            1,
            &id,
            tasty_agent::task::report::ReportToken {
                attempt: 1,
                token: "t0k".into(),
            },
        )
        .expect("token");
    store
        .set_state(1, &id, tasty_agent::TaskState::Running, 1)
        .expect("running");
}

#[test]
fn a_run_task_opens_a_wait_with_its_address_and_reads_the_answer_from_the_wait_state() {
    let (mut core, memory) = core();
    running_run(&mut core, &memory);
    let state = |core: &mut crate::app::services::AppServices| {
        ok(call(
            core,
            "agent.task_input_state",
            json!({"workspace_id": 1, "id": "job", "wait_id": "1.1"}),
        ))
    };

    let opened = ok(call(
        &mut core,
        "agent.task_await_input",
        json!({"address": "1/1/t0k/job", "prompt": "Deploy?",
               "choices": [{"key": "yes"}, {"key": "no", "label": "Not now"}]}),
    ));
    assert_eq!(
        opened,
        json!({"workspace_id": 1, "id": "job", "wait_id": "1.1", "opened": true})
    );
    assert_eq!(state(&mut core)["status"], json!("open"));

    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "job"}),
    ));
    assert_eq!(got["awaiting_input"]["source"], json!("declared"));
    assert_eq!(
        got["awaiting_input"]["answer_command"],
        json!("tasty agent task-answer --workspace 1 --id job --wait-id 1.1 --choice <yes|no>")
    );

    let answered = ok(call(
        &mut core,
        "agent.task_answer",
        json!({"workspace_id": 1, "id": "job", "wait_id": "1.1", "choice": "no"}),
    ));
    assert_eq!(answered["task"]["state"]["kind"], json!("running"));
    let closed = state(&mut core);
    assert_eq!(closed["status"], json!("closed"));
    assert_eq!(closed["closed"], json!("answered"));
    assert_eq!(closed["answer"], json!({"choice": "no"}));
    assert_eq!(closed["by"], json!({"kind": "user"}));

    // 취소로 닫힌 다음 대기와, 없는 대기.
    ok(call(
        &mut core,
        "agent.task_await_input",
        json!({"address": "1/1/t0k/job", "prompt": "Again?"}),
    ));
    ok(call(
        &mut core,
        "agent.task_cancel",
        json!({"workspace_id": 1, "id": "job"}),
    ));
    let cancelled = ok(call(
        &mut core,
        "agent.task_input_state",
        json!({"workspace_id": 1, "id": "job", "wait_id": "1.2"}),
    ));
    assert_eq!(
        (&cancelled["status"], &cancelled["closed"]),
        (&json!("closed"), &json!("cancelled"))
    );
    let missing = ok(call(
        &mut core,
        "agent.task_input_state",
        json!({"workspace_id": 1, "id": "job", "wait_id": "9.9"}),
    ));
    assert_eq!(missing["status"], json!("superseded"));
}

#[test]
fn a_declaration_with_a_wrong_address_or_content_is_refused_with_the_reason() {
    let (mut core, memory) = core();
    running_run(&mut core, &memory);
    let declare = |core: &mut crate::app::services::AppServices, params: Value| {
        call(core, "agent.task_await_input", params)
    };

    for params in [
        json!({"prompt": "?"}),
        json!({"address": "not-an-address", "prompt": "?"}),
        json!({"address": "1/1/t0k/job"}),
        json!({"address": "1/1/t0k/job", "prompt": "?", "choices": "yes"}),
    ] {
        let e = declare(&mut core, params).error.expect("invalid params");
        assert_eq!(e.code, -32602);
    }
    let (code, data) = refused(declare(
        &mut core,
        json!({"address": "1/1/other/job", "prompt": "?"}),
    ));
    assert_eq!((code, &data["reason"]), (-32025, &json!("stale_attempt")));
    // report 주소를 넣으면 토큰 자리가 달라 같은 이유로 거절된다.
    let (_, data) = refused(declare(
        &mut core,
        json!({"address": "1/1/run/t0k/job", "prompt": "?"}),
    ));
    assert!(
        data["reason"] == json!("stale_attempt") || data["reason"].is_null(),
        "{data}"
    );
    let (_, data) = refused(declare(
        &mut core,
        json!({"address": "1/1/t0k/job", "prompt": "?", "choices": []}),
    ));
    assert_eq!(data["reason"], json!("invalid_wait"));

    ok(declare(
        &mut core,
        json!({"address": "1/1/t0k/job", "prompt": "First?"}),
    ));
    let again = ok(declare(
        &mut core,
        json!({"address": "1/1/t0k/job", "prompt": "First?"}),
    ));
    assert_eq!(again["opened"], json!(false));
    let (code, data) = refused(declare(
        &mut core,
        json!({"address": "1/1/t0k/job", "prompt": "Second?"}),
    ));
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], json!("input_wait_open"));
    assert_eq!(data["wait_id"], json!("1.1"));
}

/// agent task `review` 를 Running 으로 만들고, 러너가 지시를 보낸 뒤처럼 세션 7 을 회차에 묶는다.
fn running_agent(core: &mut crate::app::services::AppServices, memory: &Memory) {
    tasty_test_support::namespace_owners::publish_fixture();
    ok(call(
        core,
        "agent.task_graph_submit",
        json!({"workspace_id": 1, "graph": {"contract_version": 2, "durability": "best_effort",
            "tasks": [{"id": "review", "command": {"kind": "agent", "provider": "claude",
                "workspace_id": 1, "session": {"kind": "existing", "surface_id": 7},
                "instruction": "review"},
                "output_schema": {"type": "enum", "values": ["approve", "revise"]}}]}}),
    ));
    {
        let mut mem = memory.lock().expect("memory");
        let seq = std::sync::atomic::AtomicU64::new(5000);
        tasty_agent::TaskStore::new(&mut *mem, tasty_memory::HOST_OWNER, &seq)
            .set_state(1, &"review".to_string(), tasty_agent::TaskState::Running, 1)
            .expect("running");
    }
    let binding = tasty_task_runtime::agent_turns::TurnBinding::new(
        1,
        "review".into(),
        "review#1".into(),
        "claude".into(),
        "tok".into(),
        true,
    );
    core.tasks.agent_turns().bind(7, binding).expect("bind");
}

#[test]
fn an_agent_task_opens_a_wait_with_its_attempt_token_and_cannot_submit_while_it_is_open() {
    let (mut core, memory) = core();
    running_agent(&mut core, &memory);
    let declare = |core: &mut crate::app::services::AppServices, token: &str| {
        call(
            core,
            "agent.task_await_input",
            json!({"workspace_id": 1, "id": "review", "attempt_id": "review#1", "token": token,
                   "prompt": "Approve the rename?"}),
        )
    };

    // 회차·토큰 검사는 제출과 같고 같은 코드로 거절한다.
    let (code, data) = refused(declare(&mut core, "nope"));
    assert_eq!((code, &data["reason"]), (-32018, &json!("wrong_token")));
    let stale = call(
        &mut core,
        "agent.task_await_input",
        json!({"workspace_id": 1, "id": "review", "attempt_id": "review#2", "token": "tok", "prompt": "?"}),
    );
    assert_eq!(refused(stale).1["reason"], json!("stale_attempt"));
    // 그 세션이 아닌 agent 의 선언.
    let other = CallerContext::Agent {
        agent_id: "claude_s8".into(),
        permissions: std::sync::Arc::new(
            [tasty_plugin_manifest::Permission::AgentManage]
                .into_iter()
                .collect(),
        ),
    };
    let resp = call_as(
        &mut core,
        &other,
        "agent.task_await_input",
        json!({"workspace_id": 1, "id": "review", "attempt_id": "review#1", "token": "tok", "prompt": "?"}),
    );
    assert_eq!(refused(resp).1["reason"], json!("not_the_session"));
    assert!(core.tasks.agent_turns().get(7).unwrap().input.is_none());

    let opened = ok(declare(&mut core, "tok"));
    assert_eq!(opened["wait_id"], json!("1.1"));
    let input = core
        .tasks
        .agent_turns()
        .get(7)
        .unwrap()
        .input
        .expect("noted on the turn");
    assert_eq!(input.wait_id, "1.1");
    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": "review"}),
    ));
    assert_eq!(got["awaiting_input"]["source"], json!("declared"));

    // 대기가 열려 있는 동안의 제출은 거절된다.
    let submit = call(
        &mut core,
        "agent.task_submit_result",
        json!({"workspace_id": 1, "id": "review", "attempt_id": "review#1", "token": "tok",
               "output": "approve"}),
    );
    let (code, data) = refused(submit);
    assert_eq!((code, &data["reason"]), (-32018, &json!("input_wait_open")));

    // 선언한 세션은 자기 대기에 답하지 못한다. 다른 호출자는 답한다.
    let own = CallerContext::Agent {
        agent_id: "claude_s7".into(),
        permissions: std::sync::Arc::new(
            [tasty_plugin_manifest::Permission::AgentManage]
                .into_iter()
                .collect(),
        ),
    };
    let answer = json!({"workspace_id": 1, "id": "review", "wait_id": "1.1", "answer": "yes"});
    // 세션 연결은 러너가 poll 에서 기록한다. 여기서는 저장소에 직접 둔다.
    {
        let mut mem = memory.lock().expect("memory");
        let seq = std::sync::atomic::AtomicU64::new(5000);
        tasty_agent::TaskStore::new(&mut *mem, tasty_memory::HOST_OWNER, &seq)
            .set_agent_link(
                1,
                &"review".to_string(),
                "review#1",
                tasty_agent::task::AgentLink {
                    provider: "claude".into(),
                    surface_id: 7,
                    awaiting_input_since: None,
                },
            )
            .expect("link");
    }
    let (code, data) = refused(call_as(
        &mut core,
        &own,
        "agent.task_answer",
        answer.clone(),
    ));
    assert_eq!((code, &data["reason"]), (-32025, &json!("self_answer")));
    let answered = ok(call(&mut core, "agent.task_answer", answer));
    assert_eq!(answered["task"]["state"]["kind"], json!("running"));
}
