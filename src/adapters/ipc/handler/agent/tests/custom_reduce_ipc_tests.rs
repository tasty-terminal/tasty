//! custom 전략의 셸이 도는 동안에도 메인 루프는 다른 요청에 답한다.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by_every;

use super::super::ReplyTo;
use super::super::cli_entry_tests::test_core_builder;
use super::super::pipeline::deferred::MemoryReplies;
use crate::app::services::AppServices;

fn call(core: &mut AppServices, method: &str, params: Value) -> JsonRpcResponse {
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let request = JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
        session_token: None,
        jsonrpc: "2.0".into(),
        id: Some(json!(1)),
        method: method.into(),
        params,
    };
    let caller = CallerContext::local();
    super::super::handle_with_caller(core, &mut state, &mut engine, &request, &caller)
}

/// reduce 를 요청하고, 미룬 답을 원 호출자의 통로에 붙인다.
fn start_reduce(core: &AppServices, params: &Value) -> mpsc::Receiver<JsonRpcResponse> {
    let (_, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let caller = CallerContext::local();
    super::handle_task_reduce(core, &mut engine, &caller, json!(1), params);
    let pending = core.memory_replies().take_parked().expect("a parked reply");
    let (tx, rx) = mpsc::sync_channel(2);
    core.defer_reply(pending, ReplyTo::Ipc(tx));
    rx
}

fn answered(core: &AppServices, rx: &mpsc::Receiver<JsonRpcResponse>) -> JsonRpcResponse {
    let mut answer = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    holds_by_every(deadline, Duration::from_millis(5), |_| {
        assert!(MemoryReplies::poll(core).is_empty());
        answer = rx.try_recv().ok();
        answer.is_some()
    });
    answer.expect("an answer to the reduce")
}

fn ended_task(core: &mut AppServices) -> String {
    let created = call(
        core,
        "agent.task_create",
        json!({"name": "t", "command": {"kind": "run", "command": ["true"]}}),
    );
    let id = created.result.expect("create")["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        call(core, "agent.task_cancel", json!({"id": id}))
            .result
            .is_some()
    );
    id
}

#[cfg(unix)]
#[test]
fn other_requests_are_answered_while_a_custom_reduce_runs() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join_local("gate");
    let mut core = test_core_builder().build().expect("core");
    let task = ended_task(&mut core);
    // 문이 열릴 때까지 끝나지 않는다. 상한은 시험이 실패했을 때 셸을 남기지 않기 위한 것이다.
    let command = format!(
        "i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done; echo 7",
        gate.display()
    );
    let params = json!({"inputs": [task], "strategy": {"kind": "custom", "command": command}});
    let reduce = start_reduce(&core, &params);

    let listed = call(&mut core, "agent.task_list", json!({}));
    let tasks = listed.result.expect("an answer during the reduce");
    assert_eq!(tasks["tasks"].as_array().map(Vec::len), Some(1));
    assert!(MemoryReplies::poll(&core).is_empty());
    assert!(reduce.try_recv().is_err(), "the reduce has not ended");

    std::fs::write(&gate, "").unwrap();
    let value = answered(&core, &reduce).result.expect("the reduced value");
    assert_eq!(value["value"], 7);
}

#[test]
fn a_custom_reduce_reports_what_went_wrong() {
    let mut core = test_core_builder().build().expect("core");
    let task = ended_task(&mut core);
    let fails = |inputs: Value, command: &str| {
        let params = json!({"inputs": inputs, "strategy": {"kind": "custom", "command": command}});
        let reduce = start_reduce(&core, &params);
        answered(&core, &reduce).error.expect("an error")
    };
    let failed = fails(json!([task]), "exit 3");
    assert!(failed.message.contains("exit_code=3"), "{failed:?}");
    let missing = fails(json!(["missing"]), "exit 0");
    assert_eq!(missing.code, -32004, "{missing:?}");
}
