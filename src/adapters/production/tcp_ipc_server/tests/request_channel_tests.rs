//! 요청 채널 처리기: 허용 목록, 봉투 필드, 주 스레드 응답 전달, 큐 거절·종료, 응답 기한.
//! handshake 위의 수락과 광고는 `handshake_tests.rs`, 연결 슬롯 반환은 `first_request_tests.rs`가 본다.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::admission::{CommandAdmission, QueueLimits};
use tasty_ipc::dispatch::DispatchStats;
use tasty_ipc::server::Claim;
use tasty_telemetry::slow_requests::HostOutcome;

use super::request_channel::{NOT_ON_THIS_CHANNEL, RemoteRequests};
use super::*;

/// 시험이 한 결과를 기다리는 상한. 처리기의 응답 기한과는 다른 값이다.
const WAIT: Duration = Duration::from_secs(10);
/// 처리기의 응답 기한. 기한을 보지 않는 시험은 주 스레드가 그 안에 답한다.
const LONG: Duration = Duration::from_secs(30);
/// 요청을 보낸 기기.
const DEVICE: &str = "device-a";

fn queue(limits: QueueLimits) -> (CommandQueue, mpsc::Receiver<IpcCommand>) {
    let (tx, rx) = mpsc::channel();
    (
        CommandQueue {
            tx,
            admission: CommandAdmission::new(limits),
        },
        rx,
    )
}

fn code(error: &Value) -> Option<i64> {
    error.get("code").and_then(Value::as_i64)
}

/// 가짜 주 스레드: 명령 하나를 꺼내 `answer`로 답하고 그 요청을 돌려준다.
fn answer_one(
    rx: &mpsc::Receiver<IpcCommand>,
    answer: impl FnOnce(&JsonRpcRequest) -> JsonRpcResponse,
) -> JsonRpcRequest {
    let mut cmd = rx.recv_timeout(WAIT).expect("a command reached the queue");
    cmd.mark_dequeued();
    let response = answer(&cmd.request);
    cmd.response_tx.send(response).expect("the waiter is there");
    cmd.request
}

fn overview(request: &JsonRpcRequest) -> JsonRpcResponse {
    JsonRpcResponse::success(
        request.id.clone().unwrap_or_default(),
        json!({ "workspaces": [], "capabilities": [] }),
    )
}

/// Given 허용 목록 밖의 메서드(로컬 IPC에는 있는 이름, 한 프레임에 가까운 긴 이름 포함) When 부르면
/// Then 고정 문구의 정수 −32601이고 큐에 아무것도 들어가지 않는다. 대조: 같은 처리기의 overview는
/// 큐에 들어간다.
#[test]
fn methods_outside_the_allow_list_get_method_not_found_and_never_reach_the_queue() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    let long = "x".repeat(1024 * 1024 - 64);
    for method in [
        "workspace.list",
        "system.info",
        "surface.send",
        // 노드 사이의 요청(구성 요청, 구성 적용, 해제, 한 칸 넘기기)은 연결 스레드가 답하고, 그 밖의
        // network 메서드는 이 채널에 없다. 어느 쪽도 이 길로는 주 스레드의 큐에 들어가지 않는다.
        "network.configure",
        "network.apply",
        "network.release",
        "network.relay",
        "network.role_set",
        long.as_str(),
    ] {
        let error = handler
            .call(DEVICE, method, json!({}))
            .expect_err("a method outside the allow list");
        assert_eq!(code(&error), Some(-32601), "{:.40}", method);
        assert_eq!(error["message"], NOT_ON_THIS_CHANNEL, "{:.40}", method);
        assert!(rx.try_recv().is_err(), "{:.40} reached the queue", method);
    }
    std::thread::scope(|scope| {
        let main = scope.spawn(move || answer_one(&rx, overview));
        assert_eq!(
            handler.call(DEVICE, "workspace.overview", json!({})),
            Ok(json!({ "workspaces": [], "capabilities": [] }))
        );
        assert_eq!(main.join().expect("main").method, "workspace.overview");
    });
}

/// Given `params`에 봉투 필드 이름의 키를 넣은 overview When 부르면 Then 큐에 든 요청의 봉투 필드는
/// 비어 있고(응답 기한만 연결 기한) 그 키들은 `params`에만 남는다. id는 있다(알림이 아니다).
#[test]
fn envelope_keys_in_params_stay_in_params() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    let params = json!({
        "session_token": "a".repeat(64),
        "caller_agent_id": "agent",
        "idempotency_key": "key",
        "response_timeout_ms": 1,
    });
    std::thread::scope(|scope| {
        let main = scope.spawn(move || answer_one(&rx, overview));
        handler
            .call(DEVICE, "workspace.overview", params.clone())
            .expect("answered");
        let request = main.join().expect("main");
        assert_eq!(request.session_token, None);
        assert_eq!(request.caller_agent_id, None);
        assert_eq!(request.idempotency_key, None);
        assert_eq!(request.response_timeout_ms, Some(30_000));
        assert!(
            request.id.is_some(),
            "a request without an id is a notification"
        );
        assert_eq!(request.params, params);
    });
}

/// `params`로 만들기를 부르고 큐에 든 요청을 돌려준다.
fn queued_create(device: &str, params: Value) -> JsonRpcRequest {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    std::thread::scope(|scope| {
        let main = scope.spawn(move || answer_one(&rx, overview));
        handler
            .call(device, "workspace.create", params)
            .expect("answered");
        main.join().expect("main")
    })
}

/// Given `params`에 멱등 키를 넣은 만들기 When 부르면 Then 봉투의 키는 보낸 기기의 접두가 붙은 그 키이고
/// `params`에는 남지 않는다. 다른 기기의 같은 키는 다른 키가 된다. 키가 없으면 봉투의 키도 없다.
#[test]
fn a_create_key_moves_to_the_envelope_under_its_device() {
    let keyed = || json!({ "name": "build", "idempotency_key": "k1" });
    let request = queued_create(DEVICE, keyed());
    assert_eq!(
        request.idempotency_key.as_deref(),
        Some("request-channel:device-a:k1")
    );
    assert_eq!(request.params, json!({ "name": "build" }));
    assert_eq!(
        queued_create("device-b", keyed())
            .idempotency_key
            .as_deref(),
        Some("request-channel:device-b:k1")
    );

    let plain = queued_create(DEVICE, json!({ "name": "build" }));
    assert_eq!(plain.idempotency_key, None);
    assert_eq!(plain.params, json!({ "name": "build" }));
}

/// Given 문자열이 아니거나 빈 멱등 키 When 만들기 Then −32602이고 큐에 아무것도 들어가지 않는다.
#[test]
fn a_create_key_that_is_not_a_non_empty_string_is_refused_before_the_queue() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    for key in [json!(1), json!(null), json!({}), json!("")] {
        let error = handler
            .call(
                DEVICE,
                "workspace.create",
                json!({ "idempotency_key": key }),
            )
            .expect_err("a bad key");
        assert_eq!(code(&error), Some(-32602), "{key}");
        assert!(rx.try_recv().is_err(), "{key} reached the queue");
    }
}

/// Given 주 스레드가 JSON-RPC 오류로 답함 When overview Then 같은 정수 코드와 문구가 오류로 간다.
#[test]
fn a_host_error_reaches_the_caller_with_its_code() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            answer_one(&rx, |request| {
                JsonRpcResponse::error(request.id.clone().unwrap_or_default(), -32001, "denied")
            })
        });
        let error = handler
            .call(DEVICE, "workspace.overview", json!({}))
            .expect_err("the host error");
        assert_eq!(code(&error), Some(-32001));
        assert_eq!(error["message"], "denied");
    });
}

/// Given 첫 overview 명령이 큐에 남아 입장 몫을 쥔 채 바이트 상한이 1 When 둘째 요청 Then −32065이고 큐에
/// 둘째 명령은 없다. 대조: 첫 명령을 꺼내 몫을 돌려준 뒤 같은 요청은 들어간다.
#[test]
fn a_full_queue_refuses_without_queueing() {
    let (queue, rx) = queue(QueueLimits {
        queued_bytes: 1,
        ..QueueLimits::DEFAULT
    });
    let handler = RemoteRequests::new(&queue, &None, LONG);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| handler.call(DEVICE, "workspace.overview", json!({})));
        let mut held = rx.recv_timeout(WAIT).expect("the first command is queued");
        let error = handler
            .call(DEVICE, "workspace.overview", json!({}))
            .expect_err("the queue is full");
        assert_eq!(
            code(&error),
            Some(i64::from(crate::ipc::protocol::ERR_COMMAND_QUEUE_FULL))
        );
        assert!(rx.try_recv().is_err(), "the refused request was queued");

        held.mark_dequeued();
        let id = held.request.id.clone().unwrap_or_default();
        held.response_tx
            .send(JsonRpcResponse::success(id, json!("first")))
            .expect("the first waiter");
        assert_eq!(first.join().expect("first"), Ok(json!("first")));

        let again = scope.spawn(|| handler.call(DEVICE, "workspace.overview", json!({})));
        answer_one(&rx, overview);
        assert!(again.join().expect("again").is_ok());
    });
}

/// Given 주 스레드가 큐를 놓음 When overview를 두 번 Then 두 번 모두 −32000이다(채널은 닫지 않는다).
#[test]
fn a_gone_main_thread_answers_shutting_down_each_time() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    drop(rx);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    for _ in 0..2 {
        let error = handler
            .call(DEVICE, "workspace.overview", json!({}))
            .expect_err("no main thread");
        assert_eq!(code(&error), Some(-32000));
        assert_eq!(error["data"]["outcome"], "not_run");
    }
}

/// Given 주 스레드가 명령을 꺼낸 뒤 답 없이 놓음 When overview Then −32000이고, 실행하지 않았다는 표시는
/// 없다(꺼낸 뒤 실행했을 수 있다).
#[test]
fn a_command_dropped_without_an_answer_answers_shutting_down() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, LONG);
    std::thread::scope(|scope| {
        scope.spawn(move || drop(rx.recv_timeout(WAIT).expect("queued")));
        let error = handler
            .call(DEVICE, "workspace.overview", json!({}))
            .expect_err("dropped");
        assert_eq!(code(&error), Some(-32000));
        assert!(error.get("data").is_none(), "{error}");
    });
}

/// Given 주 스레드가 명령을 꺼내지 않음 When 기한이 지남 Then −32067(실행 안 됨)이고, 그 뒤 꺼낸 쪽의
/// claim은 Withdrawn이며 느린 요청 기록은 −32067이다. 운영 기한은 연결 읽기 제한(기본 30초)이라 앱의
/// 호출 제한(10초)보다 길 수 있다. 앱이 먼저 포기해도 호스트는 이 기한까지 기다린다.
#[test]
fn a_command_never_taken_expires_as_not_run() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, Duration::from_millis(200));
    let error = handler
        .call(DEVICE, "workspace.overview", json!({}))
        .expect_err("expired");
    assert_eq!(
        code(&error),
        Some(i64::from(crate::ipc::protocol::ERR_EXPIRED_BEFORE_RUN))
    );
    let cmd = rx.try_recv().expect("the command stayed queued");
    assert_eq!(
        cmd.claim(&Arc::new(DispatchStats::default())),
        Claim::Withdrawn
    );
    assert_eq!(
        cmd.outcome_cell().get(),
        Some(HostOutcome::Error {
            code: crate::ipc::protocol::ERR_EXPIRED_BEFORE_RUN
        })
    );
}

/// Given 주 스레드가 명령을 꺼내 claim(Run)한 뒤 답하지 않고 쥠 When 기한이 지남 Then −32061(결과 불명)이고
/// 느린 요청 기록도 −32061이다. 꺼내기만 하고 claim하지 않으면 시작된 것이 아니다.
#[test]
fn a_started_command_past_the_bound_answers_unknown_outcome() {
    let (queue, rx) = queue(QueueLimits::DEFAULT);
    let handler = RemoteRequests::new(&queue, &None, Duration::from_millis(300));
    let (held_tx, held_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let cmd = rx.recv_timeout(WAIT).expect("queued");
            assert_eq!(cmd.claim(&Arc::new(DispatchStats::default())), Claim::Run);
            held_tx.send(cmd).expect("hand the command back");
        });
        let error = handler
            .call(DEVICE, "workspace.overview", json!({}))
            .expect_err("expired");
        assert_eq!(
            code(&error),
            Some(i64::from(
                crate::ipc::protocol::ERR_RESPONSE_TIMEOUT_OUTCOME_UNKNOWN
            ))
        );
    });
    let cmd = held_rx.recv_timeout(WAIT).expect("the held command");
    assert_eq!(
        cmd.outcome_cell().get(),
        Some(HostOutcome::Error {
            code: crate::ipc::protocol::ERR_RESPONSE_TIMEOUT_OUTCOME_UNKNOWN
        })
    );
}
