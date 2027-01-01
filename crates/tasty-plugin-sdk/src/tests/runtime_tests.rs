//! `runtime_tests` 단위 테스트.
// 테스트 fixture 의 hook 캡처 타입이 깊게 중첩되지만 테스트 한정
// 가독성 문제라 alias 도입 가치가 낮다 — 파일 단위 허용
// (`docs/dev-guide/clippy-policy.md` 참고).
#![allow(clippy::type_complexity)]

use super::*;
use crate::error::PluginError;
use crate::plugin::{IpcMethodCtx, IpcMethodError, SurfaceResult};
use serde_json::json;
use std::io::Write;
use std::sync::{Arc, Mutex};

struct StubPlugin {
    last_ctx: Arc<Mutex<Option<IpcMethodCtx>>>,
    behavior: Behavior,
}

#[derive(Clone)]
enum Behavior {
    Ok(Value),
    Err(IpcMethodError),
}

impl Plugin for StubPlugin {
    fn id(&self) -> &str {
        "test.plugin"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn handle_ipc_method(&mut self, ctx: IpcMethodCtx) -> Result<Value, IpcMethodError> {
        *self.last_ctx.lock().unwrap() = Some(ctx);
        match self.behavior.clone() {
            Behavior::Ok(v) => Ok(v),
            Behavior::Err(e) => Err(e),
        }
    }
}

struct DefaultPlugin;
impl Plugin for DefaultPlugin {
    fn id(&self) -> &str {
        "test.default"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
}

/// 테스트 전용 dummy HostHandle — 실제 호출하지 않고 ctx에 끼우기만 한다.
fn dummy_host() -> HostHandle {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind localhost");
    let port = listener.local_addr().unwrap().port();
    let accept = std::thread::spawn(move || {
        // 호출자(stream)와 대응하는 server 측 accept — 결과는 즉시 drop.
        let _accepted = listener.accept();
    });
    let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    accept.join().unwrap();
    let pending: PendingCalls = Arc::new(Mutex::new(HashMap::new()));
    HostHandle::new(Arc::new(Mutex::new(stream)), pending)
}

fn invoke_params(method: &str, params: Value, caller: Option<&str>) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("method".into(), Value::String(method.into()));
    obj.insert("params".into(), params);
    if let Some(c) = caller {
        obj.insert("caller_plugin_id".into(), Value::String(c.into()));
    }
    Value::Object(obj)
}

#[test]
fn ipc_invoke_ok_serializes_result() {
    let last = Arc::new(Mutex::new(None));
    let mut plugin = StubPlugin {
        last_ctx: last.clone(),
        behavior: Behavior::Ok(json!({"ok": true, "n": 42})),
    };
    let host = dummy_host();
    let params = invoke_params("codex.spawn", json!({"cwd": "/tmp"}), None);
    let resp = build_response(7, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params, &host));
    assert_eq!(resp.id, 7);
    assert!(resp.error.is_none());
    assert_eq!(resp.result, Some(json!({"ok": true, "n": 42})));

    let ctx = last.lock().unwrap().clone().unwrap();
    assert_eq!(ctx.method, "codex.spawn");
    assert_eq!(ctx.params, json!({"cwd": "/tmp"}));
    assert_eq!(ctx.caller_plugin_id, None);
}

#[test]
fn ipc_invoke_not_found_carries_error_code() {
    let last = Arc::new(Mutex::new(None));
    let mut plugin = StubPlugin {
        last_ctx: last.clone(),
        behavior: Behavior::Err(IpcMethodError::not_found("codex.bogus")),
    };
    let host = dummy_host();
    let params = invoke_params("codex.bogus", json!({}), None);
    let resp = build_response(11, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params, &host));
    assert_eq!(resp.id, 11);
    assert!(resp.result.is_none());
    assert_eq!(resp.error_code, Some(-32601));
}

#[test]
fn ipc_invoke_passes_caller_plugin_id() {
    let last = Arc::new(Mutex::new(None));
    let mut plugin = StubPlugin {
        last_ctx: last.clone(),
        behavior: Behavior::Ok(Value::Null),
    };
    let host = dummy_host();
    let params = invoke_params("codex.spawn", json!({}), Some("com.other.plugin"));
    build_response(1, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params, &host));
    let ctx = last.lock().unwrap().clone().unwrap();
    assert_eq!(ctx.caller_plugin_id.as_deref(), Some("com.other.plugin"));

    let params2 = invoke_params("codex.spawn", json!({}), None);
    build_response(2, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params2, &host));
    let ctx2 = last.lock().unwrap().clone().unwrap();
    assert_eq!(ctx2.caller_plugin_id, None);
}

#[test]
fn ipc_invoke_default_impl_returns_not_implemented() {
    let mut plugin = DefaultPlugin;
    let host = dummy_host();
    let params = invoke_params("codex.spawn", json!({}), None);
    let resp = build_response(3, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params, &host));
    assert_eq!(resp.error_code, Some(-32601));
    assert!(resp.error.unwrap().contains("not implemented"));
}

#[test]
fn ipc_invoke_invalid_params_returns_minus_32602() {
    let mut plugin = DefaultPlugin;
    let host = dummy_host();
    let params = json!({"params": {}});
    let resp = build_response(4, dispatch(&mut plugin, METHOD_IPC_INVOKE, &params, &host));
    assert_eq!(resp.error_code, Some(-32602));
}

#[test]
fn unknown_method_returns_minus_32601() {
    let mut plugin = DefaultPlugin;
    let host = dummy_host();
    let resp = build_response(5, dispatch(&mut plugin, "nonsense", &Value::Null, &host));
    assert_eq!(resp.error_code, Some(-32601));
}

struct OnStartRecorder {
    called: Arc<Mutex<u32>>,
}
impl Plugin for OnStartRecorder {
    fn id(&self) -> &str {
        "test.on_start"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn on_start(&mut self, _host: HostHandle, _bus: crate::bus::BusHandle) {
        *self.called.lock().unwrap() += 1;
    }
}

struct ExtensionStubPlugin {
    last_ctx: Arc<
        Mutex<
            Option<(
                tasty_plugin_protocol::ExtensionHookKind,
                tasty_plugin_protocol::ExtensionHookPhase,
                tasty_plugin_protocol::ExtensionHookMode,
                String,
                Value,
            )>,
        >,
    >,
    outcome: crate::plugin::ExtensionHookOutcome,
}
impl Plugin for ExtensionStubPlugin {
    fn id(&self) -> &str {
        "test.extension"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn handle_extension_hook(
        &mut self,
        ctx: crate::plugin::ExtensionHookCtx,
    ) -> crate::plugin::ExtensionHookOutcome {
        *self.last_ctx.lock().unwrap() =
            Some((ctx.kind, ctx.phase, ctx.mode, ctx.target, ctx.payload));
        self.outcome.clone()
    }
}

#[test]
fn extension_invoke_hook_transform_returns_modified_payload() {
    let last = Arc::new(Mutex::new(None));
    let mut plugin = ExtensionStubPlugin {
        last_ctx: last.clone(),
        outcome: crate::plugin::ExtensionHookOutcome::transformed(json!({"x": 99})),
    };
    let host = dummy_host();
    let params = json!({
        "kind": "ipc",
        "phase": "pre",
        "mode": "transform",
        "target": "com.target/method.foo",
        "payload": {"x": 1},
    });
    let resp = build_response(
        21,
        dispatch(
            &mut plugin,
            tasty_plugin_protocol::METHOD_EXTENSION_INVOKE_HOOK,
            &params,
            &host,
        ),
    );
    assert_eq!(resp.id, 21);
    assert!(resp.error.is_none());
    let result = resp.result.expect("result present");
    assert_eq!(result.get("modified_payload"), Some(&json!({"x": 99})));
    assert!(result.get("pass").is_none() || result.get("pass") == Some(&Value::Null));

    let (kind, phase, mode, target, payload) = last.lock().unwrap().clone().unwrap();
    assert_eq!(kind, tasty_plugin_protocol::ExtensionHookKind::Ipc);
    assert_eq!(phase, tasty_plugin_protocol::ExtensionHookPhase::Pre);
    assert_eq!(mode, tasty_plugin_protocol::ExtensionHookMode::Transform);
    assert_eq!(target, "com.target/method.foo");
    assert_eq!(payload, json!({"x": 1}));
}

#[test]
fn extension_invoke_hook_filter_block_returns_pass_false() {
    let last = Arc::new(Mutex::new(None));
    let mut plugin = ExtensionStubPlugin {
        last_ctx: last.clone(),
        outcome: crate::plugin::ExtensionHookOutcome::block(),
    };
    let host = dummy_host();
    let params = json!({
        "kind": "event",
        "phase": "pre",
        "mode": "filter",
        "target": "com.target/event.bar",
        "payload": {},
    });
    let resp = build_response(
        22,
        dispatch(
            &mut plugin,
            tasty_plugin_protocol::METHOD_EXTENSION_INVOKE_HOOK,
            &params,
            &host,
        ),
    );
    let result = resp.result.expect("result present");
    assert_eq!(result.get("pass"), Some(&Value::Bool(false)));
}

#[test]
fn extension_invoke_hook_default_impl_returns_pass() {
    let mut plugin = DefaultPlugin;
    let host = dummy_host();
    let params = json!({
        "kind": "ipc",
        "phase": "post",
        "mode": "observe",
        "target": "com.target/method.foo",
        "payload": {},
    });
    let resp = build_response(
        23,
        dispatch(
            &mut plugin,
            tasty_plugin_protocol::METHOD_EXTENSION_INVOKE_HOOK,
            &params,
            &host,
        ),
    );
    assert!(resp.error.is_none());
    let result = resp.result.expect("result present");
    // pass() = default Outcome → both fields skipped from serialization.
    assert!(result.as_object().unwrap().is_empty());
}

#[test]
fn extension_invoke_hook_invalid_params_returns_minus_32602() {
    let mut plugin = DefaultPlugin;
    let host = dummy_host();
    let params = json!({"kind": "ipc"}); // missing required fields
    let resp = build_response(
        24,
        dispatch(
            &mut plugin,
            tasty_plugin_protocol::METHOD_EXTENSION_INVOKE_HOOK,
            &params,
            &host,
        ),
    );
    assert_eq!(resp.error_code, Some(-32602));
}

/// worker_loop이 dispatch 전에 on_start를 정확히 1회 호출해야 한다.
/// req_rx를 닫아 worker가 즉시 종료하면 on_start만 실행되고 끝.
#[test]
fn worker_loop_invokes_on_start_once_before_dispatch() {
    let called = Arc::new(Mutex::new(0u32));
    let plugin = OnStartRecorder {
        called: called.clone(),
    };
    let host = dummy_host();
    // dummy writer: 어디로도 안 가는 TcpStream 페어
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = std::thread::spawn(move || listener.accept().map(|(s, _)| s));
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // 끝 이벤트를 쓸 상대를 살려 둔다 — 끊긴 소켓이면 그 송신이 실패해 worker 가 멈춘다.
    let _peer = accept.join().unwrap().expect("accept");
    let writer = Arc::new(Mutex::new(stream));

    let (tx, rx) = mpsc::channel::<WorkerItem>();
    drop(tx); // queue 즉시 닫기 — worker_loop은 on_start 후 iter()로 빠져나간다.
    let join = std::thread::spawn(move || {
        worker_loop(plugin, rx, writer, host, send_start_finished);
    });
    join.join().unwrap();
    assert_eq!(*called.lock().unwrap(), 1);
}

/// self-invoke가 호스트를 거치지 않고 handle_ipc_method에 전달되는지 확인한다.
/// caller_plugin_id에는 플러그인 자신의 ID가 들어간다.
#[test]
fn worker_loop_self_invoke_routes_to_handle_ipc_method_directly() {
    let last = Arc::new(Mutex::new(None));
    let plugin = StubPlugin {
        last_ctx: last.clone(),
        behavior: Behavior::Ok(json!({"ok": true})),
    };
    let host = dummy_host();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = std::thread::spawn(move || listener.accept().map(|(s, _)| s));
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // 끝 이벤트를 쓸 상대를 살려 둔다 — 끊긴 소켓이면 그 송신이 실패해 worker 가 멈춘다.
    let _peer = accept.join().unwrap().expect("accept");
    let writer = Arc::new(Mutex::new(stream));

    let (tx, rx) = mpsc::channel::<WorkerItem>();
    tx.send(WorkerItem::SelfInvoke {
        method: "markdown.reload".to_string(),
        params: json!({ "surface": 11 }),
    })
    .unwrap();
    drop(tx); // queue 닫기 — worker_loop 이 처리 후 iter()로 빠져나온다.

    let join = std::thread::spawn(move || {
        worker_loop(plugin, rx, writer, host, send_start_finished);
    });
    join.join().unwrap();

    let ctx = last
        .lock()
        .unwrap()
        .take()
        .expect("handle_ipc_method should have been invoked by the self-invoke item");
    assert_eq!(ctx.method, "markdown.reload");
    assert_eq!(ctx.params, json!({ "surface": 11 }));
    assert_eq!(ctx.caller_plugin_id.as_deref(), Some("test.plugin"));
}

/// popup.open / popup.closed 라우팅과 콜백 호출 검증.
struct PopupStubPlugin {
    opened: Arc<Mutex<Vec<(String, u64, Value)>>>,
    closed: Arc<Mutex<Vec<(u64, tasty_plugin_protocol::PopupCloseReason)>>>,
}

impl Plugin for PopupStubPlugin {
    fn id(&self) -> &str {
        "test.popup"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn open_popup(
        &mut self,
        ctx: crate::plugin::PopupOpenCtx,
    ) -> tasty_plugin_protocol::PopupOpenResult {
        self.opened
            .lock()
            .unwrap()
            .push((ctx.popup_id, ctx.instance_id, ctx.context));
        tasty_plugin_protocol::PopupOpenResult::default()
    }
    fn on_popup_closed(&mut self, ctx: crate::plugin::PopupClosedCtx) {
        self.closed
            .lock()
            .unwrap()
            .push((ctx.instance_id, ctx.reason));
    }
}

fn make_popup_plugin() -> PopupStubPlugin {
    PopupStubPlugin {
        opened: Arc::new(Mutex::new(Vec::new())),
        closed: Arc::new(Mutex::new(Vec::new())),
    }
}

#[test]
fn popup_open_calls_plugin_with_ctx() {
    let mut plugin = make_popup_plugin();
    let opened = plugin.opened.clone();
    let host = dummy_host();
    let params = json!({
        "popup_id": "search",
        "instance_id": 7,
        "context": {"q": "abc"},
    });
    let resp = build_response(1, dispatch(&mut plugin, METHOD_POPUP_OPEN, &params, &host));
    assert!(resp.error.is_none(), "got error: {:?}", resp.error);

    let opened = opened.lock().unwrap();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].0, "search");
    assert_eq!(opened[0].1, 7);
    assert_eq!(opened[0].2["q"], "abc");
}

#[test]
fn popup_closed_dispatch_invokes_callback() {
    let mut plugin = make_popup_plugin();
    let closed = plugin.closed.clone();
    let host = dummy_host();
    let params = json!({"instance_id": 5, "reason": "outside_click"});
    let resp = build_response(
        3,
        dispatch(&mut plugin, METHOD_POPUP_CLOSED, &params, &host),
    );
    assert!(resp.error.is_none(), "got error: {:?}", resp.error);
    assert_eq!(resp.result, Some(Value::Null));

    let c = closed.lock().unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].0, 5);
    assert_eq!(
        c[0].1,
        tasty_plugin_protocol::PopupCloseReason::OutsideClick
    );
}

/// host 가 포화로 버린 요청 수를 받아 두는 plugin.
struct DropRecorder {
    seen: Arc<Mutex<Vec<u64>>>,
}

impl Plugin for DropRecorder {
    fn id(&self) -> &str {
        "test.drops"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn on_host_dropped_requests(&mut self, dropped: u64) {
        self.seen.lock().unwrap().push(dropped);
    }
}

/// 호스트가 보고한 누적 드롭 수를 첫 dispatch 직전에 한 번만 전달하는지 확인한다.
#[test]
fn worker_loop_reports_host_drops_once_before_dispatch() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = DropRecorder { seen: seen.clone() };
    let host = dummy_host();
    host.record_dropped_by_host(3);

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = std::thread::spawn(move || listener.accept().map(|(s, _)| s));
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // 응답을 쓸 상대를 살려 둔다 — 끊긴 소켓이면 dispatch 의 write 가 먼저 죽는다.
    let _peer = accept.join().unwrap().expect("accept");
    let writer = Arc::new(Mutex::new(stream));

    let (tx, rx) = mpsc::channel::<WorkerItem>();
    for id in 1..=2 {
        tx.send(WorkerItem::Host(PluginRequest::new(
            "test.unknown",
            json!({}),
            id,
        )))
        .unwrap();
    }
    drop(tx);

    let join = std::thread::spawn(move || {
        worker_loop(plugin, rx, writer, host, send_start_finished);
    });
    join.join().unwrap();

    assert_eq!(
        *seen.lock().unwrap(),
        vec![3],
        "버린 수는 첫 dispatch 직전에 한 번만 보고돼야 한다"
    );
}

/// `on_start` 로 받은 `HostHandle` 을 쥐고 있는 plugin — 번들 plugin 들이 백그라운드
/// 스레드에 host 를 넘겨 두는 형태를 흉내 낸다. 그 클론이 self-invoke sender 를 함께 쥔다.
struct HostKeeper {
    kept: Option<HostHandle>,
}

impl Plugin for HostKeeper {
    fn id(&self) -> &str {
        "test.keeper"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn on_start(&mut self, host: HostHandle, _bus: crate::bus::BusHandle) {
        self.kept = Some(host);
    }
}

/// 인증까지 받아 준 가짜 호스트 쪽 소켓과, 그 호스트에 붙은 `run_with_env` 의 종료 통지.
fn run_against_fake_host() -> (
    TcpStream,
    std::io::BufReader<TcpStream>,
    mpsc::Receiver<std::result::Result<(), String>>,
) {
    run_plugin_against_fake_host(HostKeeper { kept: None })
}

/// [`run_against_fake_host`] 의 본체 — 붙일 plugin 을 받는다. 초기화 끝 이벤트까지 읽어 둔다.
fn run_plugin_against_fake_host<P: Plugin + Send + 'static>(
    plugin: P,
) -> (
    TcpStream,
    std::io::BufReader<TcpStream>,
    mpsc::Receiver<std::result::Result<(), String>>,
) {
    let (stream, mut reader, done_rx) = run_until_hello(plugin, send_start_finished);
    expect_start_finished(&mut reader);
    (stream, reader, done_rx)
}

/// 가짜 호스트에 plugin 을 붙이고 hello 줄까지 읽는다. 끝 이벤트 송신 함수를 받는다.
fn run_until_hello<P: Plugin + Send + 'static>(
    plugin: P,
    start_finished: StartFinishedSender,
) -> (
    TcpStream,
    std::io::BufReader<TcpStream>,
    mpsc::Receiver<std::result::Result<(), String>>,
) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let env = PluginEnv {
        plugin_id: "test.keeper".into(),
        host_port: port,
        token: "t".into(),
        host_api_version: "1".into(),
        plugin_dir: None,
        data_dir: None,
        config_path: None,
        log_path: None,
        locale: "en".into(),
        locale_font: None,
        locale_font_face: 0,
        handle_endpoint: None,
    };
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = run_with_env(plugin, &env, start_finished).map_err(|e| e.to_string());
        if done_tx.send(r).is_err() {
            tracing::debug!("test already gave up waiting for run_with_env");
        }
    });
    let (mut stream, _) = listener.accept().unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap(); // AuthMessage
    writeln!(stream, "{{\"auth_ack\":{{\"ok\":true}}}}").unwrap();
    stream.flush().unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap(); // hello event
    assert!(line.contains("hello"), "expected hello, got {line}");
    assert!(
        line.contains(tasty_plugin_protocol::CAPABILITY_START_FINISHED),
        "hello should announce the start-finished event, got {line}"
    );
    (stream, reader, done_rx)
}

/// 다음 줄이 초기화 끝 이벤트인지 단언한다.
fn expect_start_finished(reader: &mut std::io::BufReader<TcpStream>) {
    let mut line = String::new();
    reader.read_line(&mut line).expect("no line after hello");
    let v: Value = serde_json::from_str(line.trim()).expect("event line is JSON");
    assert_eq!(
        v,
        json!({ "event": { "kind": "start_finished" } }),
        "expected the start-finished event, got {line}"
    );
}

/// HostHandle이 sender 복사본을 가진 상태에서도 shutdown으로 run이 종료되는지 확인한다.
#[test]
fn run_returns_after_shutdown_even_when_plugin_keeps_host_handle() {
    let (mut stream, mut reader, done_rx) = run_against_fake_host();
    let req = PluginRequest::new(METHOD_SHUTDOWN, json!({}), 99);
    writeln!(stream, "{}", serde_json::to_string(&req).unwrap()).unwrap();
    stream.flush().unwrap();
    let mut ack = String::new();
    reader.read_line(&mut ack).unwrap();
    assert!(
        ack.contains("\"id\":99"),
        "shutdown ack expected, got {ack}"
    );
    // 호스트는 소켓을 쥔 채 프로세스 종료를 기다린다 — 연결을 닫아 주지 않는다.
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("run did not return within 1 s of the shutdown request");
    assert_eq!(outcome, Ok(()));
    drop(stream);
}

/// 호스트가 연결을 닫아도 같은 이유로 `run` 이 돌아와야 한다.
#[test]
fn run_returns_after_host_closes_even_when_plugin_keeps_host_handle() {
    let (stream, reader, done_rx) = run_against_fake_host();
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    drop(reader);
    drop(stream);
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("run did not return within 1 s of the host closing the connection");
    assert_eq!(outcome, Ok(()));
}

/// ipc 메서드를 받으면 host 를 한 번 부르고, 그 결과(에러 표시)를 시험에 넘기는 plugin.
struct HostCaller {
    outcomes: mpsc::Sender<std::result::Result<Value, String>>,
}

impl Plugin for HostCaller {
    fn id(&self) -> &str {
        "test.caller"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn handle_ipc_method(&mut self, ctx: IpcMethodCtx) -> Result<Value, IpcMethodError> {
        let outcome = ctx
            .host
            .call("host.anything", json!({}))
            .map_err(|e| e.to_string());
        if self.outcomes.send(outcome).is_err() {
            tracing::debug!("test stopped listening for host call outcomes");
        }
        Ok(Value::Null)
    }
}

fn send_line(stream: &mut TcpStream, req: &PluginRequest) {
    writeln!(stream, "{}", serde_json::to_string(req).unwrap()).unwrap();
    stream.flush().unwrap();
}

/// 수신 루프 종료 전에 기다리던 호출과 종료 뒤 시작한 호출이 모두
/// 응답 timeout을 기다리지 않고 HostClosed로 끝나는지 확인한다.
#[test]
fn host_calls_left_at_shutdown_fail_fast_instead_of_timing_out() {
    let (outcome_tx, outcome_rx) = mpsc::channel();
    let (mut stream, mut reader, done_rx) = run_plugin_against_fake_host(HostCaller {
        outcomes: outcome_tx,
    });
    send_line(
        &mut stream,
        &PluginRequest::new(
            METHOD_IPC_INVOKE,
            invoke_params("test.caller.first", json!({}), None),
            1,
        ),
    );
    // worker 가 host 를 불렀다(IpcCall 이 나왔다) — 이 call 은 이제 결과를 기다린다.
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(
        line.contains("ipc_call"),
        "expected the host call, got {line}"
    );
    send_line(
        &mut stream,
        &PluginRequest::new(
            METHOD_IPC_INVOKE,
            invoke_params("test.caller.second", json!({}), None),
            2,
        ),
    );
    send_line(
        &mut stream,
        &PluginRequest::new(METHOD_SHUTDOWN, json!({}), 3),
    );

    let wait = std::time::Duration::from_secs(1);
    for which in [
        "first (waiting at shutdown)",
        "second (started after shutdown)",
    ] {
        let outcome = outcome_rx
            .recv_timeout(wait)
            .unwrap_or_else(|_| panic!("the {which} host call did not return within 1 s"));
        assert_eq!(
            outcome,
            Err(PluginError::HostClosed.to_string()),
            "the {which} host call should report that the host left"
        );
    }
    let outcome = done_rx
        .recv_timeout(wait)
        .expect("run did not return within 1 s of the shutdown request");
    assert_eq!(outcome, Ok(()));
    drop(stream);
}

/// 요청 한 줄이 read timeout(50 ms)보다 긴 간격으로 조각나 도착해도 처리돼야 한다.
/// 자르는 자리는 멀티바이트 문자 한가운데 — `read_line` 이라면 앞 조각이 UTF-8 검사로
/// 지워지는 갈래다. 줄이 깨지면 요청이 버려져 응답이 오지 않는다.
#[test]
fn run_handles_a_request_line_split_across_read_timeouts() {
    let (mut stream, mut reader, done_rx) = run_against_fake_host();
    let req = PluginRequest::new(METHOD_PING, json!({ "note": "한글 조각" }), 77);
    let bytes = format!("{}\n", serde_json::to_string(&req).unwrap()).into_bytes();
    let cut = bytes
        .iter()
        .position(|b| *b >= 0x80)
        .expect("the line carries a multibyte character")
        + 1;
    stream.write_all(&bytes[..cut]).unwrap();
    stream.flush().unwrap();
    tasty_utils::time::sleep(std::time::Duration::from_millis(150));
    stream.write_all(&bytes[cut..]).unwrap();
    stream.flush().unwrap();

    reader
        .get_ref()
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut resp = String::new();
    reader
        .read_line(&mut resp)
        .expect("no response to the split request within 2 s");
    assert!(
        resp.contains("\"id\":77"),
        "response to the split request expected, got {resp}"
    );

    send_line(
        &mut stream,
        &PluginRequest::new(METHOD_SHUTDOWN, json!({}), 78),
    );
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("run did not return after shutdown");
    assert_eq!(outcome, Ok(()));
}

/// 답을 미루는 plugin — `x.slow` 는 미루고 답할 권리를 밖으로 내보낸다.
struct DeferPlugin {
    parked: Arc<Mutex<Vec<crate::DeferredReply>>>,
    self_invoke_deferred: Arc<Mutex<Option<bool>>>,
}

impl Plugin for DeferPlugin {
    fn id(&self) -> &str {
        "test.defer"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn handle_ipc_method(&mut self, ctx: IpcMethodCtx) -> Result<Value, IpcMethodError> {
        match ctx.method.as_str() {
            "x.slow" => {
                let r = ctx.defer().expect("호스트 호출은 미룰 수 있어야 한다");
                assert!(ctx.defer().is_none(), "같은 호출을 두 번 가져갔다");
                self.parked.lock().unwrap().push(r);
                // 미뤘으면 이 값은 버려진다 — 호스트에 가면 안 된다.
                Ok(json!("must not be sent"))
            }
            "x.self" => {
                *self.self_invoke_deferred.lock().unwrap() = Some(ctx.defer().is_some());
                Ok(Value::Null)
            }
            _ => Ok(json!({ "fast": true })),
        }
    }
}

/// worker 의 송신 끝과, 그 맞은편에서 줄을 읽는 끝.
fn writer_pair() -> (Arc<Mutex<TcpStream>>, std::io::BufReader<TcpStream>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = std::thread::spawn(move || listener.accept().unwrap().0);
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let server = accept.join().unwrap();
    server
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    (
        Arc::new(Mutex::new(stream)),
        std::io::BufReader::new(server),
    )
}

fn read_resp(r: &mut std::io::BufReader<TcpStream>) -> PluginResponse {
    let mut line = String::new();
    r.read_line(&mut line).expect("응답 줄이 안 왔다");
    serde_json::from_str(line.trim()).expect("응답이 JSON 이 아니다")
}

fn invoke(id: u64, method: &str) -> WorkerItem {
    WorkerItem::Host(tasty_plugin_protocol::PluginRequest::new(
        METHOD_IPC_INVOKE,
        invoke_params(method, json!({}), None),
        id,
    ))
}

/// 미룬 호출은 worker 를 막지 않는다 — 뒤 요청이 먼저 답을 받고, 미룬 답은 나중에 **같은 id** 로 간다.
#[test]
fn a_deferred_call_lets_the_next_request_through_and_answers_later() {
    let parked = Arc::new(Mutex::new(Vec::new()));
    let plugin = DeferPlugin {
        parked: parked.clone(),
        self_invoke_deferred: Arc::default(),
    };
    let (writer, mut server) = writer_pair();
    let host = HostHandle::new(writer.clone(), Arc::new(Mutex::new(HashMap::new())));
    let (tx, rx) = mpsc::channel::<WorkerItem>();
    tx.send(invoke(1, "x.slow")).unwrap();
    tx.send(invoke(2, "x.fast")).unwrap();
    drop(tx);
    std::thread::spawn(move || worker_loop(plugin, rx, writer, host, send_start_finished))
        .join()
        .unwrap();

    expect_start_finished(&mut server);
    let first = read_resp(&mut server);
    assert_eq!(
        first.id, 2,
        "미룬 호출이 뒤 요청을 막았거나 버릴 값을 보냈다"
    );
    assert_eq!(first.result, Some(json!({ "fast": true })));

    let reply = parked.lock().unwrap().pop().expect("답할 권리가 없다");
    assert_eq!(reply.id(), 1);
    assert!(reply.send(Ok(json!({ "late": true }))));
    let late = read_resp(&mut server);
    assert_eq!(late.id, 1);
    assert_eq!(late.result, Some(json!({ "late": true })));
}

/// 답하지 않고 버리면 오류로 답한다 — 호출자가 상한까지 기다리지 않게.
#[test]
fn a_dropped_deferred_reply_answers_with_an_error() {
    let parked = Arc::new(Mutex::new(Vec::new()));
    let plugin = DeferPlugin {
        parked: parked.clone(),
        self_invoke_deferred: Arc::default(),
    };
    let (writer, mut server) = writer_pair();
    let host = HostHandle::new(writer.clone(), Arc::new(Mutex::new(HashMap::new())));
    let (tx, rx) = mpsc::channel::<WorkerItem>();
    tx.send(invoke(9, "x.slow")).unwrap();
    drop(tx);
    std::thread::spawn(move || worker_loop(plugin, rx, writer, host, send_start_finished))
        .join()
        .unwrap();
    drop(parked.lock().unwrap().pop());
    expect_start_finished(&mut server);
    let resp = read_resp(&mut server);
    assert_eq!(resp.id, 9);
    assert!(resp.result.is_none() && resp.error.is_some(), "{resp:?}");
}

/// 자기 호출에는 답할 상대가 없다 — 미룰 수 없다.
#[test]
fn a_self_invoke_cannot_be_deferred() {
    let seen = Arc::new(Mutex::new(None));
    let plugin = DeferPlugin {
        parked: Arc::default(),
        self_invoke_deferred: seen.clone(),
    };
    let (writer, _server) = writer_pair();
    let host = HostHandle::new(writer.clone(), Arc::new(Mutex::new(HashMap::new())));
    let (tx, rx) = mpsc::channel::<WorkerItem>();
    tx.send(WorkerItem::SelfInvoke {
        method: "x.self".into(),
        params: json!({}),
    })
    .unwrap();
    drop(tx);
    std::thread::spawn(move || worker_loop(plugin, rx, writer, host, send_start_finished))
        .join()
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), Some(false));
}

/// 앞 호출의 ctx 를 보관해 두는 plugin — `x.keep` 이 보관하고, `x.other` 가 그 복사본으로
/// `defer()` 를 부른다.
struct StashPlugin {
    stash: Option<IpcMethodCtx>,
    stale_deferred: Arc<Mutex<Option<bool>>>,
}

impl Plugin for StashPlugin {
    fn id(&self) -> &str {
        "test.stash"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn handle_ipc_method(&mut self, ctx: IpcMethodCtx) -> Result<Value, IpcMethodError> {
        match ctx.method.as_str() {
            "x.keep" => {
                self.stash = Some(ctx);
                Ok(json!("kept"))
            }
            _ => {
                let stale = self.stash.as_ref().and_then(IpcMethodCtx::defer);
                *self.stale_deferred.lock().unwrap() = Some(stale.is_some());
                Ok(json!("own answer"))
            }
        }
    }
}

/// 끝난 호출의 ctx 복사본은 지금 처리 중인 다른 호출의 답을 가져가지 못한다.
#[test]
fn a_stale_ctx_copy_cannot_defer_another_call() {
    let stale_deferred = Arc::new(Mutex::new(None));
    let plugin = StashPlugin {
        stash: None,
        stale_deferred: stale_deferred.clone(),
    };
    let (writer, mut server) = writer_pair();
    let host = HostHandle::new(writer.clone(), Arc::new(Mutex::new(HashMap::new())));
    let (tx, rx) = mpsc::channel::<WorkerItem>();
    tx.send(invoke(1, "x.keep")).unwrap();
    tx.send(invoke(2, "x.other")).unwrap();
    drop(tx);
    std::thread::spawn(move || worker_loop(plugin, rx, writer, host, send_start_finished))
        .join()
        .unwrap();

    assert_eq!(
        *stale_deferred.lock().unwrap(),
        Some(false),
        "앞 호출의 ctx 복사본이 다른 호출의 답을 가져갔다"
    );
    expect_start_finished(&mut server);
    let first = read_resp(&mut server);
    assert_eq!((first.id, first.result), (1, Some(json!("kept"))));
    let second = read_resp(&mut server);
    assert_eq!(second.id, 2);
    assert_eq!(second.result, Some(json!("own answer")), "{second:?}");
}

struct EditOutcomePlugin;
impl Plugin for EditOutcomePlugin {
    fn id(&self) -> &str {
        "test.edit"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn reports_edit_outcomes(&self) -> bool {
        true
    }
}

/// hello 는 회신을 약속한 플러그인만 `edit_outcome` 기능을 알린다. 기본 플러그인은 알리지 않아 호스트가
/// 편집 요청을 보내지 않는다. 초기화 끝 이벤트 기능은 런타임이 늘 알린다.
#[test]
fn hello_lists_edit_outcome_only_for_plugins_that_opt_in() {
    let start = tasty_plugin_protocol::CAPABILITY_START_FINISHED.to_string();
    let edit = tasty_plugin_protocol::CAPABILITY_EDIT_OUTCOME.to_string();
    assert_eq!(hello_capabilities(&DefaultPlugin), vec![start.clone()]);
    assert_eq!(hello_capabilities(&EditOutcomePlugin), vec![start, edit]);
}

/// 아는 키(`surface.focused`)만 처리하고 받은 키를 남기는 플러그인. 지금 배포된 플러그인의 `on_event` 꼴이다.
struct KnownKeysPlugin {
    seen: Arc<Mutex<Vec<String>>>,
    focused: Arc<Mutex<Vec<u32>>>,
}
impl Plugin for KnownKeysPlugin {
    fn id(&self) -> &str {
        "test.known_keys"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn on_event(&mut self, ctx: crate::plugin::EventDispatchCtx) {
        self.seen.lock().unwrap().push(ctx.envelope.key.clone());
        if ctx.envelope.key == "surface.focused"
            && let Ok(p) = serde_json::from_value::<
                tasty_plugin_protocol::events::payloads::SurfaceFocused,
            >(ctx.envelope.payload)
        {
            self.focused.lock().unwrap().push(p.surface_id);
        }
    }
}

/// host가 보내는 `event.dispatch` params. 키와 payload는 SDK가 모르는 것이어도 그대로 실린다.
fn event_dispatch_params(key: &str, payload: Value) -> Value {
    json!({
        "sub_id": 3,
        "envelope": {
            "key": key,
            "payload": payload,
            "meta": { "trace_id": "h1", "hop": 0, "origin": { "kind": "host" }, "scope": "surface" }
        }
    })
}

/// 플러그인이 모르는 이벤트 키(새로 더한 host 이벤트, `surface.*` 구독이 받는다)가 와도 SDK는 오류 없이 `on_event`에
/// 넘기고 응답한다. 아는 키만 처리하는 플러그인은 그 이벤트를 무시하고, 뒤이은 아는 이벤트는 그대로 처리한다.
/// 기본 `on_event`(구현하지 않은 플러그인)도 같은 응답을 낸다.
#[test]
fn an_event_key_the_plugin_does_not_know_is_handed_over_and_answered() {
    let host = dummy_host();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let focused = Arc::new(Mutex::new(Vec::new()));
    let mut plugin = KnownKeysPlugin {
        seen: seen.clone(),
        focused: focused.clone(),
    };
    // host가 보내는 그대로의 payload(`surface_id`·`next_surface_id`).
    let unknown = event_dispatch_params(
        "surface.unfocused",
        json!({ "surface_id": 7, "next_surface_id": null }),
    );
    let resp = build_response(
        1,
        dispatch(&mut plugin, METHOD_EVENT_DISPATCH, &unknown, &host),
    );
    assert_eq!(
        (resp.result, resp.error, resp.error_code),
        (Some(Value::Null), None, None)
    );
    // 뒤에 필드가 더해진 payload도 같다.
    let extended = event_dispatch_params(
        "surface.unfocused",
        json!({ "surface_id": 7, "next_surface_id": 9, "extra": [1, 2] }),
    );
    let resp = build_response(
        4,
        dispatch(&mut plugin, METHOD_EVENT_DISPATCH, &extended, &host),
    );
    assert_eq!(
        (resp.result, resp.error, resp.error_code),
        (Some(Value::Null), None, None)
    );
    let known = event_dispatch_params(
        "surface.focused",
        json!({ "surface_id": 8, "prev_surface_id": null }),
    );
    let resp = build_response(
        2,
        dispatch(&mut plugin, METHOD_EVENT_DISPATCH, &known, &host),
    );
    assert_eq!(resp.error, None);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "surface.unfocused".to_string(),
            "surface.unfocused".to_string(),
            "surface.focused".to_string()
        ]
    );
    assert_eq!(*focused.lock().unwrap(), vec![8]);

    let resp = build_response(
        3,
        dispatch(&mut DefaultPlugin, METHOD_EVENT_DISPATCH, &unknown, &host),
    );
    assert_eq!((resp.result, resp.error), (Some(Value::Null), None));
}

/// `on_start` 안에서 입력 기본값 호출을 보내고 응답을 기다리는 plugin. 요청 처리 여부를 남긴다.
struct InitCaller {
    outcomes: mpsc::Sender<std::result::Result<Value, String>>,
    handled: Arc<std::sync::atomic::AtomicBool>,
}

impl Plugin for InitCaller {
    fn id(&self) -> &str {
        "test.init_caller"
    }
    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }
    fn on_start(&mut self, host: HostHandle, _bus: crate::bus::BusHandle) {
        let outcome = host
            .call(
                "settings.initialize_input_rule",
                json!({ "app": "claude", "shift_enter_newline": true }),
            )
            .map_err(|e| e.to_string());
        if self.outcomes.send(outcome).is_err() {
            tracing::debug!("test stopped listening for the on_start call outcome");
        }
    }
    fn handle_ipc_method(&mut self, _ctx: IpcMethodCtx) -> Result<Value, IpcMethodError> {
        self.handled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(Value::Null)
    }
}

/// 시험용 끝 이벤트 송신 — 연결은 그대로 두고 이 송신만 실패한다.
fn failing_start_finished(writer: &Arc<Mutex<TcpStream>>) -> Result<()> {
    // 이 송신기는 연결을 건드리지 않고 실패만 돌려준다(연결은 SDK 가 스스로 닫는다).
    let _ = writer;
    Err(anyhow::anyhow!("injected start-finished send failure"))
}

/// 다음 줄이 on_start 의 호스트 호출인지 단언하고 그 call id 를 돌려준다.
fn expect_init_call(reader: &mut std::io::BufReader<TcpStream>) -> u64 {
    let mut line = String::new();
    reader.read_line(&mut line).expect("no on_start call line");
    let v: Value = serde_json::from_str(line.trim()).expect("event line is JSON");
    assert_eq!(
        v["event"]["kind"], "ipc_call",
        "expected the host call, got {line}"
    );
    assert_eq!(v["event"]["method"], "settings.initialize_input_rule");
    v["event"]["call_id"].as_u64().expect("call id")
}

/// 호출 결과를 보내는 `ipc.result` 요청 번호. SDK 는 이 요청에 ack 응답을 보낸다.
const RESULT_REQUEST_ID: u64 = 1000;

fn answer_call(stream: &mut TcpStream, call_id: u64) {
    send_line(
        stream,
        &PluginRequest::new(
            METHOD_IPC_RESULT,
            json!({ "call_id": call_id, "result": { "changed": true } }),
            RESULT_REQUEST_ID,
        ),
    );
}

/// `ipc.result` 의 ack 응답을 건너뛰고 다음 줄을 읽는다. ack 는 메인 스레드가 보내므로 끝 이벤트와의
/// 순서가 정해지지 않는다. 연결이 끝났으면 `None`이다.
fn next_line_skipping_result_ack(reader: &mut std::io::BufReader<TcpStream>) -> Option<String> {
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        let is_ack = serde_json::from_str::<PluginResponse>(line.trim())
            .is_ok_and(|r| r.id == RESULT_REQUEST_ID);
        if !is_ack {
            return Some(line);
        }
    }
}

/// on_start 안에서 응답을 기다려 보낸 호출 줄이 끝 이벤트보다 앞에 나가고, 끝 이벤트는 첫 요청의 응답
/// 앞에 한 번만 나간다.
#[test]
fn start_finished_follows_the_awaited_on_start_call_and_precedes_the_first_request() {
    let (outcome_tx, outcome_rx) = mpsc::channel();
    let handled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (mut stream, mut reader, done_rx) = run_until_hello(
        InitCaller {
            outcomes: outcome_tx,
            handled,
        },
        send_start_finished,
    );
    reader
        .get_ref()
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let call_id = expect_init_call(&mut reader);
    answer_call(&mut stream, call_id);
    let line = next_line_skipping_result_ack(&mut reader).expect("a line after the call result");
    assert_eq!(
        serde_json::from_str::<Value>(line.trim()).expect("event line is JSON"),
        json!({ "event": { "kind": "start_finished" } }),
        "the start-finished event should follow the awaited on_start call, got {line}"
    );
    assert_eq!(
        outcome_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("on_start call outcome"),
        Ok(json!({ "changed": true }))
    );

    send_line(&mut stream, &PluginRequest::new(METHOD_PING, json!({}), 5));
    let resp = next_line_skipping_result_ack(&mut reader).expect("ping response");
    assert!(
        resp.contains("\"id\":5"),
        "the first request's response should follow the single start-finished event, got {resp}"
    );
    send_line(
        &mut stream,
        &PluginRequest::new(METHOD_SHUTDOWN, json!({}), 6),
    );
    let mut ack = String::new();
    reader.read_line(&mut ack).unwrap();
    assert!(ack.contains("\"id\":6"), "shutdown ack expected, got {ack}");
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("run did not return after shutdown");
    assert_eq!(outcome, Ok(()));
}

/// 끝 이벤트를 보내지 못하면 호스트가 연결을 열어 둔 채 아무 요청도 보내지 않아도 `run` 이 돌아온다.
#[test]
fn run_returns_when_the_start_finished_event_cannot_be_sent() {
    let (stream, _reader, done_rx) =
        run_until_hello(HostKeeper { kept: None }, failing_start_finished);
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("run did not return within 2 s of failing to send the start-finished event");
    assert_eq!(outcome, Ok(()));
    drop(stream);
}

/// 끝 이벤트를 보내지 못하면 이미 받아 둔 요청도 처리하지 않는다.
#[test]
fn a_request_queued_before_a_failed_start_finished_event_is_not_handled() {
    let (outcome_tx, outcome_rx) = mpsc::channel();
    let handled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (mut stream, mut reader, done_rx) = run_until_hello(
        InitCaller {
            outcomes: outcome_tx,
            handled: handled.clone(),
        },
        failing_start_finished,
    );
    reader
        .get_ref()
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let call_id = expect_init_call(&mut reader);
    // 요청 줄을 먼저 보내고 호출 결과를 뒤에 보낸다 — on_start 가 돌아올 때 요청은 이미 worker 큐에 있다.
    send_line(
        &mut stream,
        &PluginRequest::new(
            METHOD_IPC_INVOKE,
            invoke_params("test.init_caller.after", json!({}), None),
            7,
        ),
    );
    answer_call(&mut stream, call_id);
    assert_eq!(
        outcome_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("on_start call outcome"),
        Ok(json!({ "changed": true }))
    );
    let outcome = done_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("run did not return after the failed start-finished event");
    assert_eq!(outcome, Ok(()));
    assert!(
        !handled.load(std::sync::atomic::Ordering::SeqCst),
        "a request was handled although the start-finished event was not sent"
    );
    let rest = next_line_skipping_result_ack(&mut reader);
    assert_eq!(
        rest, None,
        "only the call result ack may follow the on_start call"
    );
}

#[test]
fn focus_is_optional_and_never_read_from_plugin_snapshot_data() {
    #[derive(Default)]
    struct Focus(Vec<Option<bool>>);
    impl Plugin for Focus {
        fn id(&self) -> &str {
            "focus"
        }
        fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
            panic!("override skipped")
        }
        fn create_surface_with_focus(
            &mut self,
            _ctx: SurfaceCreateCtx,
            focused: Option<bool>,
        ) -> SurfaceResult {
            self.0.push(focused);
            SurfaceResult::default()
        }
        fn restore_surface_with_focus(
            &mut self,
            _ctx: SurfaceRestoreCtx,
            focused: Option<bool>,
        ) -> SurfaceResult {
            self.0.push(focused);
            SurfaceResult::default()
        }
    }
    let host = dummy_host();
    let mut plugin = Focus::default();
    for (method, params) in [
        (
            METHOD_SURFACE_CREATE,
            json!({"surface_id":1,"kind":"doc","focused":false}),
        ),
        (
            METHOD_SURFACE_RESTORE,
            json!({"surface_id":2,"kind":"doc","focused":true}),
        ),
        (
            METHOD_SURFACE_RESTORE,
            json!({"surface_id":3,"kind":"doc","data":{"focused":true}}),
        ),
    ] {
        let response = build_response(7, dispatch(&mut plugin, method, &params, &host));
        assert!(response.error.is_none());
    }
    assert_eq!(plugin.0, [Some(false), Some(true), None]);
}

#[test]
fn webview_set_script_sends_null_for_removal_and_preserves_host_errors() {
    struct ScriptCaller(mpsc::Sender<HostHandle>);
    impl Plugin for ScriptCaller {
        fn id(&self) -> &str {
            "test.keeper"
        }
        fn create_surface(&mut self, _: SurfaceCreateCtx) -> SurfaceResult {
            SurfaceResult::default()
        }
        fn on_start(&mut self, host: HostHandle, _: crate::BusHandle) {
            self.0.send(host).unwrap();
        }
    }
    let (tx, rx) = mpsc::channel();
    let (mut stream, mut reader, done) = run_plugin_against_fake_host(ScriptCaller(tx));
    reader
        .get_ref()
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let host = rx.recv().unwrap();
    let mut exchange = |source: Option<&'static str>, mut reply: Value| {
        let handle = host.clone();
        let call = std::thread::spawn(move || handle.set_webview_script(9, "a.js", source));
        let line = next_line_skipping_result_ack(&mut reader).unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        let event = &value["event"];
        assert_eq!(event["method"], "webview.set_script");
        assert_eq!(
            event["params"],
            json!({"surface_id":9,"name":"a.js","source":source})
        );
        reply["call_id"] = event["call_id"].clone();
        send_line(
            &mut stream,
            &PluginRequest::new(METHOD_IPC_RESULT, reply, RESULT_REQUEST_ID),
        );
        call.join().unwrap()
    };
    let result = exchange(Some("문서"), json!({"result":{"url":"opaque","bytes":6}}))
        .unwrap()
        .unwrap();
    assert_eq!(result.url, "opaque");
    assert_eq!(result.bytes, 6);
    for removed in [true, false] {
        assert_eq!(
            exchange(None, json!({"result":{"removed":removed}})).unwrap(),
            None
        );
    }
    assert!(
        matches!(exchange(Some("x"),json!({"error":"unsupported","error_code":-32000})),
        Err(PluginError::HostCall {code:Some(-32000),message,..}) if message=="unsupported")
    );
    assert!(exchange(Some("x"), json!({"result":{}})).is_err());
    assert!(exchange(None, json!({"result":{}})).is_err());
    send_line(
        &mut stream,
        &PluginRequest::new(METHOD_SHUTDOWN, json!({}), 99),
    );
    assert_eq!(
        done.recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
        Ok(())
    );
}
