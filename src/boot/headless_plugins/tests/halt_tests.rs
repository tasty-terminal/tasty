//! 구조 저널이 중단된 뒤 게이트 대기열에 남은 플러그인 호출은 외부 IPC와 같은 오류를 받는다.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_memory::writer::MemoryRequest;
use tasty_utils::test_wait::holds_by_every;

use crate::ipc::protocol::JsonRpcResponse;

const CALLER: &str = "com.test.headless-halt-caller";

const LIMIT: Duration = Duration::from_secs(30);

struct Rig {
    app: crate::app::App,
    state: crate::state::RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    stub: tasty_host_plugin::manager::CallerStub,
    events: mpsc::Receiver<crate::AppEvent>,
    waker: crate::adapters::production::headless_waker::HeadlessWaker,
    /// 관리자가 받은 factory. 세션의 factory와 다르다.
    plugin_factory: crate::waker::SharedWakerFactory,
}

impl Rig {
    fn new() -> Self {
        let (events_tx, events) = mpsc::channel();
        let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
        let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
            .expect("headless app");
        let plugin_factory = waker.waker_factory();
        let mut manager = crate::plugin::PluginManager::with_registries(
            plugin_factory.clone(),
            Arc::new(crate::file::format::FileFormatRegistry::new()),
            Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let stub = manager.attach_caller_stub_for_test(CALLER);
        app.plugin_manager = Some(manager);
        let session =
            crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
                .expect("engine");
        let mut state = crate::state::RequestContext::new(
            &session.as_ref().read(),
            app.services.preset_store.clone(),
        );
        state.engine_id = Some(session.id);
        Self {
            app,
            state,
            session,
            stub,
            events,
            waker,
            plugin_factory,
        }
    }

    fn dispatch(&mut self, event: crate::AppEvent) -> std::ops::ControlFlow<()> {
        crate::boot::dispatch_headless_event(
            &mut self.app,
            &mut self.state,
            &mut self.session,
            &self.waker,
            event,
        )
    }

    /// 자원 정리의 관측 보류 중에 저널을 중단시키고 중단 알림을 처리한다.
    fn halt_while_paused(&mut self, deferred: Vec<crate::AppEvent>) -> std::ops::ControlFlow<()> {
        self.app.journal.pause_observation_for_test(self.session.id);
        for event in deferred {
            assert!(self.dispatch(event).is_continue(), "held while paused");
        }
        self.app
            .journal
            .halt_for_test("injected publication failure");
        self.dispatch(crate::AppEvent::JournalReady)
    }

    /// 메인 루프가 회차마다 거치는 저장 완료 확인과 게이트 재개. 확인하기 전의 완료 알림은 하나로 합쳐진다.
    fn resume(&mut self) {
        self.app.services.poll_memory_writer();
        if crate::boot::gates_may_resume(&self.app) {
            let flow = crate::boot::headless_dispatch::advance_request_gates(
                &mut self.app,
                &mut self.state,
                &mut self.session,
            );
            assert!(flow.is_continue());
        }
    }

    fn finish(&mut self) {
        assert!(
            holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
                self.resume();
                self.app.gate_queue.is_empty()
            }),
            "a gated request never finished"
        );
    }

    fn park_external(&mut self, method: &str, params: &Value) -> mpsc::Receiver<JsonRpcResponse> {
        let (tx, external) = mpsc::sync_channel(1);
        let request = serde_json::from_value(
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
        )
        .expect("request");
        self.app.gate_queue.park(
            crate::app::requests_in::request_gate::Gated::Ipc {
                cmd: crate::ipc::server::IpcCommand::new(request, tx),
                progress: Default::default(),
            },
            false,
        );
        external
    }

    fn park_plugin(&mut self, call_id: u64, method: &str, params: Value) {
        let manager = self.app.plugin_manager.as_mut().expect("manager");
        manager.queue_plugin_call_for_test(CALLER, call_id, method, params);
        for call in manager.take_pending_plugin_calls() {
            let request = super::plugin_call_request(&call);
            self.app.gate_queue.park(
                crate::app::requests_in::request_gate::Gated::Plugin {
                    call,
                    request,
                    progress: Default::default(),
                },
                false,
            );
        }
    }

    fn replies(&self) -> Vec<Value> {
        self.stub
            .drain_requests()
            .into_iter()
            .filter(|(name, _)| name == tasty_plugin_protocol::METHOD_IPC_RESULT)
            .map(|(_, params)| params)
            .collect()
    }

    /// writer를 멈춘다. 놓을 때 쓸 쪽과 writer가 실제로 멈췄음을 받을 쪽을 돌려준다.
    fn hold_writer(&self) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
        let (release, held) = mpsc::channel::<()>();
        let (entered_tx, entered) = mpsc::channel();
        let held = Mutex::new(held);
        self.app.services.memory_access().submit_detached(
            MemoryRequest::read(0, move |_| {
                entered_tx.send(()).expect("the test waits for the hold");
                if let Err(mpsc::RecvTimeoutError::Timeout) =
                    held.lock().expect("hold").recv_timeout(LIMIT)
                {
                    panic!("the test hold was never released");
                }
                Ok(())
            }),
            "test hold",
            None,
        );
        (release, entered)
    }

    fn judged(&self) -> u64 {
        self.app.services.gate().snapshot().judged
    }
}

/// 외부 호출자가 받은 중단 오류와 같은 플러그인 회신.
fn halt_reply(call_id: u64, external: JsonRpcResponse) -> Value {
    let error = external.error.expect("halted refusal");
    assert_eq!(error.code, -32000);
    json!({
        "call_id": call_id,
        "result": null,
        "error": error.message,
        "error_code": error.code,
    })
}

/// 자원 정리의 관측 보류는 중단된 뒤에 풀리지 않는다. 보류만 있을 때는 메인 루프가 대기열을 그대로 두고,
/// 중단되면 호출마다 한 번 거절한다.
#[test]
fn a_halt_during_a_paused_observation_refuses_the_gate_queue() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.journal.pause_observation_for_test(rig.session.id);
    // 저장소를 기다리지 않는 외부 요청을 앞에 세워, 판정을 시작하면 그 회차에 답이 나오게 한다.
    let external = rig.park_external("surface.list", &json!({}));
    rig.park_plugin(7, "surface.list", json!({}));
    rig.resume();
    assert!(external.try_recv().is_err(), "answered while only paused");
    assert_eq!(rig.replies(), Vec::<Value>::new());
    assert!(!rig.app.gate_queue.is_empty(), "the calls stay queued");

    rig.app
        .journal
        .halt_for_test("injected publication failure");
    assert!(rig.app.journal.pauses_observation());
    rig.resume();
    let refused = external.try_recv().expect("the loop refuses the queue");
    assert_eq!(rig.replies(), [halt_reply(7, refused)]);
    assert!(rig.app.gate_queue.is_empty());
    rig.resume();
    assert_eq!(rig.replies(), Vec::<Value>::new(), "answered once");
    assert_eq!(rig.judged(), 0);
}

/// 기록 결과를 기다리던 호출은 결과가 온 뒤 거절된다. 저장이 끝나면 이벤트가 메인 루프를 깨운다.
#[test]
fn a_halt_during_a_paused_observation_refuses_a_recorded_call_after_its_record() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    let (first, _first_entered) = rig.hold_writer();
    rig.park_plugin(7, "surface.list", json!({}));
    rig.resume();
    let (second, entered) = rig.hold_writer();
    drop(first);
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            rig.resume();
            rig.judged() == 1
        }),
        "the call never reached the record step"
    );
    let external = rig.park_external("surface.list", &json!({}));
    rig.app.journal.pause_observation_for_test(rig.session.id);
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    // writer는 앞 묶음의 완료를 알린 뒤 다음 묶음을 실행한다. 멈춘 것을 확인하고 이벤트를 비우면 그 뒤의
    // 깨우기는 저장 완료에서만 온다.
    entered.recv_timeout(LIMIT).expect("the writer is held");
    rig.resume();
    while rig.events.try_recv().is_ok() {}
    assert!(external.try_recv().is_err(), "the record is still missing");
    drop(second);
    while !rig.app.gate_queue.is_empty() {
        rig.events
            .recv_timeout(LIMIT)
            .expect("the stored record wakes the loop");
        rig.resume();
    }
    let refused = external.try_recv().expect("refused");
    assert_eq!(rig.replies(), [halt_reply(7, refused)]);
    assert_eq!(rig.judged(), 1, "the external request was not judged");
}

#[test]
fn a_halted_journal_refuses_every_queued_plugin_call() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    let mut wrong = Vec::new();
    for (index, (method, params)) in [
        ("workspace.list", json!({})),
        ("surface.list", json!({})),
        ("pane.list", json!({})),
        ("tree", json!({})),
        ("surface.meta.list", json!({"surface_id": 1})),
        ("workspace.overview", json!({})),
        ("tab.list", json!({})),
        ("memory.list", json!({"scope": "global"})),
        ("popup.declare", json!({})),
        ("webview.post_message", json!({})),
        ("settings.initialize_input_rule", json!({})),
        ("preset.capture", json!({})),
        ("workspace.create", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        let call_id = index as u64 + 1;
        let external = rig.park_external(method, &params);
        rig.finish();
        let expected = halt_reply(call_id, external.try_recv().expect("answered"));

        rig.park_plugin(call_id, method, params);
        rig.finish();
        rig.app
            .journal
            .deliver_plugin_replies(rig.app.plugin_manager.as_mut());
        let replies = rig.replies();
        if replies != [expected] {
            wrong.push(format!("{method}: {replies:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(rig.judged(), 0);
}

/// 보류 중 받은 `IpcReady`는 중단 뒤에도 처리된다. 처리될 때까지 다음 알림이 합쳐지므로, 그대로 두면 뒤의
/// 외부 요청이 루프를 깨우지 못한다.
#[test]
fn an_ipc_wake_held_by_a_pause_is_served_after_the_halt() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    let server = crate::adapters::test::mock_ipc_server::MockIpcServer::new();
    let commands = server.tx_clone();
    rig.app.hub.ipc_server = Some(Box::new(server));
    let wake = rig.waker.ipc_waker();
    let send = |id: u64| {
        let (tx, rx) = mpsc::sync_channel(1);
        let request = serde_json::from_value(
            json!({"jsonrpc": "2.0", "id": id, "method": "surface.list", "params": {}}),
        )
        .expect("request");
        commands
            .send(crate::ipc::server::IpcCommand::new(request, tx))
            .expect("server queue");
        wake();
        rx
    };
    while rig.events.try_recv().is_ok() {}

    let first = send(1);
    let held = rig.events.try_recv().expect("the request wakes the loop");
    assert!(matches!(held, crate::AppEvent::IpcReady));
    assert!(rig.halt_while_paused(vec![held]).is_continue());
    let refused = first.try_recv().expect("the held wake is served");
    assert_eq!(refused.error.expect("refusal").code, -32000);

    while rig.events.try_recv().is_ok() {}
    let second = send(2);
    let event = rig
        .events
        .try_recv()
        .expect("a later request wakes the halted loop");
    assert!(rig.dispatch(event).is_continue());
    let refused = second.try_recv().expect("answered");
    assert_eq!(refused.error.expect("refusal").code, -32000);
}

/// 보류 중 받은 종료 요청은 중단 뒤에 루프를 끝낸다.
#[test]
fn a_shutdown_held_by_a_pause_ends_the_loop_after_the_halt() {
    for event in [crate::AppEvent::Shutdown, crate::AppEvent::QuitRequested] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut rig = Rig::new();
        let name = format!("{event:?}");
        assert!(rig.halt_while_paused(vec![event]).is_break(), "{name}");
        assert!(rig.app.state.stopping, "{name}");
    }
}

/// 중단된 저널은 정리를 진행하지 않으므로 정리 기한으로 루프를 깨우지 않는다.
#[test]
fn a_halt_during_a_cleanup_leaves_no_cleanup_deadline() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.journal.pause_observation_for_test(rig.session.id);
    assert!(rig.app.journal.cleanup_poll_deadline().is_some());
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    assert_eq!(rig.app.journal.cleanup_poll_deadline(), None);
}

/// 중단 뒤 플러그인이 보낸 호출도 루프가 채널에서 꺼내 외부 IPC와 같은 오류로 답한다.
/// 터미널 출력은 중단 뒤 읽지 않으므로 surface마다 한 번만 루프를 깨운다. 관리자와 세션의 factory가
/// 달라도 호출마다 깨워야 한다.
#[test]
fn a_plugin_call_sent_after_the_halt_is_refused() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    let factory = rig.waker.waker_factory();
    rig.session.runtime.waker_factory = Some(factory.clone());
    let manager = rig.app.plugin_manager.as_mut().expect("manager");
    let (stub, feed) = manager.attach_calling_stub_for_test(CALLER);
    rig.stub = stub;
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    while rig.events.try_recv().is_ok() {}
    let plugin_wake = rig.plugin_factory.make_default_waker();
    let output_wake = factory.make_targeted_waker(1);
    output_wake();
    for call_id in [7, 8] {
        let external = rig.park_external("surface.list", &json!({}));
        rig.finish();
        let expected = halt_reply(call_id, external.try_recv().expect("answered"));
        feed.call(call_id, "surface.list", json!({}));
        plugin_wake();
        let mut woken = 0;
        while let Ok(event) = rig.events.try_recv() {
            woken += 1;
            assert!(rig.dispatch(event).is_continue());
            output_wake();
        }
        assert!(woken > 0, "call {call_id} never woke the loop");
        assert!(woken < 10, "terminal output keeps waking the halted loop");
        assert_eq!(rig.replies(), [expected], "call {call_id}");
    }
    assert_eq!(rig.judged(), 0);
}

/// 중단된 저널을 여러 번 확인해도 같은 오류를 로그에 한 번만 남긴다.
#[test]
fn the_headless_loop_logs_the_halt_once() {
    if crate::test_support::rerun_alone(module_path!(), "the_headless_loop_logs_the_halt_once") {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    let logs = crate::app::journal::test_logs::captured_errors(|| {
        for _ in 0..3 {
            assert!(rig.dispatch(crate::AppEvent::JournalReady).is_continue());
        }
    });
    let found = logs.matches("structure publication halted").count();
    assert_eq!(found, 1, "{logs}");
}

/// 중단 전에 접수한 원격 client의 구조 변경은 중단을 처리한 회차에 실패로 답한다.
#[test]
fn a_remote_operation_accepted_before_the_halt_is_refused() {
    use crate::app::journal::commands::inbound::InboundOp;
    use tasty_ipc::stream::{ForwardOrigin, StreamControl, StructuralOp};
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    let (_, session) = crate::state::tests::test_state();
    rig.session = session;
    let hub = rig.app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    let workspace = rig.session.core_state.local_workspaces()[0].id;
    let surfaces = rig.session.core_state.local_workspaces()[0].all_surface_ids();
    let occupancy = &mut rig.session.live.occupancy;
    let lock = occupancy
        .acquire_workspace(workspace, &surfaces, &surfaces, client)
        .expect("the workspace is free");
    occupancy.set_attachment_ready(client, lock.granted_seq, true);
    rig.app
        .journal
        .admit_remote(
            rig.session.id,
            &rig.session.live,
            1,
            &hub,
            InboundOp {
                client,
                op_id: 5,
                op: StructuralOp::NewTab {
                    anchor_surface_id: surfaces[0],
                    surface_kind: "terminal".into(),
                    params: json!({}),
                    inherit_cwd: None,
                },
                origin: ForwardOrigin::User,
            },
        )
        .expect("the journal accepts the operation");
    rig.app.journal.queue_unowned_completion_for_test();
    let mut results = Vec::new();
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            assert!(rig.dispatch(crate::AppEvent::JournalReady).is_continue());
            while let Ok(frame) = frames.try_recv() {
                if let Ok(StreamControl::StructuralResult { op_id, ok, .. }) =
                    serde_json::from_slice(&frame.payload)
                {
                    results.push((op_id, ok));
                }
            }
            rig.app.journal.is_halted()
        }),
        "the journal never halted"
    );
    assert_eq!(results, [(5, false)]);
}

/// 중단 뒤 처음 온 원격 구조 변경과 attach도 거절한다. 나머지 메시지는 적용하지 않는다.
#[test]
fn remote_requests_sent_after_the_halt_are_refused() {
    use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag, StructuralOp};
    use tasty_ipc::stream_hub::StreamInbound;
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.stream_wake.connect(rig.waker.stream_waker());
    let hub = rig.app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    let op = StreamControl::StructuralOp {
        op_id: 5,
        op: StructuralOp::CloseSurface { surface_id: 1 },
        origin: None,
    };
    let frame = StreamFrame::new(
        StreamTag::Control,
        serde_json::to_vec(&op).expect("control frame"),
    );
    for message in [
        StreamInbound::Frame {
            client_id: client,
            frame,
        },
        StreamInbound::AttachWorkspaceRequest {
            client_id: client,
            target_workspace_id: 1,
            options: Default::default(),
        },
    ] {
        rig.app.stream_inbound_tx.send(message).expect("the host");
        rig.app.stream_wake.notify();
    }
    while let Ok(event) = rig.events.try_recv() {
        assert!(rig.dispatch(event).is_continue());
    }
    let mut answers = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        // 거절 뒤에는 본문이 빈 종료 프레임이 온다.
        if let Ok(value) = serde_json::from_slice::<Value>(&frame.payload) {
            answers.push((value["event"].clone(), value["reason"].clone()));
        }
    }
    let refusal = rig.app.journal.halted_refusal().expect("halted");
    assert_eq!(
        answers,
        [
            (json!("structural_result"), json!(refusal)),
            (json!("attach_error"), json!("engine_closed")),
        ]
    );
    assert!(!rig.app.stream_wake.is_pending(), "the next one must wake");
}

impl Rig {
    fn drain_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            assert!(self.dispatch(event).is_continue());
        }
    }
}

/// 업로드 확정, 접수 회신 붙여넣기, HTML 문서·HTTP 요청, 그래프 조회도 GUI와 같이 거절한다.
#[test]
fn remote_transfers_sent_after_the_halt_are_refused() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.stream_wake.connect(rig.waker.stream_waker());
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    let queries = crate::app::requests_in::halted_requests::samples::Queries::send(&rig.app);
    rig.drain_events();
    let refusal = rig.app.journal.halted_refusal().expect("halted");
    queries.assert_refused(&refusal);
}

/// 중단 전에 접수한 HTTP 요청과 열어 둔 파일 문서는 실패를 한 번씩만 받는다. 뒤따르는 명령은 답을 더 만들지 않는다.
#[test]
fn pages_opened_before_the_halt_end_once() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.stream_wake.connect(rig.waker.stream_waker());
    let hub = rig.app.stream_hub.clone();
    let viewer = crate::app::requests_in::halted_requests::samples::Viewer::open(
        &mut rig.session.borrow_mut(),
        &hub,
    );
    assert!(rig.halt_while_paused(Vec::new()).is_continue());
    let refusal = rig.app.journal.halted_refusal().expect("halted");
    viewer.assert_http_ended(&refusal);
    viewer.continue_after_halt(&rig.app);
    rig.drain_events();
    viewer.assert_read_ended(&refusal);
}

/// 거절한 업로드의 버퍼와 끊긴 원격 client의 점유·버퍼는 중단 중에도 놓는다.
#[test]
fn a_remote_client_gone_after_the_halt_releases_what_it_held() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    let (_, session) = crate::state::tests::test_state();
    rig.session = session;
    rig.app.stream_wake.connect(rig.waker.stream_waker());
    let hub = rig.app.stream_hub.clone();
    let uploader = crate::app::requests_in::halted_requests::samples::Uploader::attach(
        &mut rig.session.borrow_mut(),
        &hub,
    );
    rig.app
        .journal
        .halt_for_test("injected publication failure");
    uploader.commit(&rig.app);
    rig.drain_events();
    uploader.assert_commits_released(&mut rig.session.borrow_mut());
    uploader.disconnect(&rig.app);
    rig.drain_events();
    uploader.assert_released(&mut rig.session.borrow_mut());
}

/// 중단 중에 끝난 플러그인 끄기는 설정과 훅 선언에 적용하지만 다른 플러그인에는 알리지 않는다. 중단되지 않았으면
/// 알린다.
#[test]
fn a_plugin_disabled_during_the_halt_is_not_announced() {
    const TARGET: &str = "com.test.halt-disabled";
    const WATCHER: &str = "com.test.halt-watcher";
    for halted in [false, true] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut rig = Rig::new();
        let manager = rig.app.plugin_manager.as_mut().expect("manager");
        let _target = manager.attach_namespace_stub_for_test(TARGET, "haltdisabled");
        let watcher = manager.attach_caller_stub_for_test(WATCHER);
        manager.subscribe_stub_for_test(CALLER, "plugin.disabled");
        manager.subscribe_stub_for_test(WATCHER, "plugin.unloaded");
        let hooks = &rig.app.services.registries.plugin_hook_events;
        hooks.register(TARGET, vec!["halt-disabled.done".into()]);
        if halted {
            rig.app
                .journal
                .halt_for_test("injected publication failure");
        }
        let applied = std::rc::Rc::new(std::cell::Cell::new(None));
        let result = applied.clone();
        let change = tasty_host_plugin::manager::file_config::ConfigChange::Enabled {
            id: TARGET.into(),
            enabled: false,
        };
        let queued = rig
            .app
            .enqueue_plugin_config(change, move |_, done| result.set(Some(done.is_ok())));
        assert!(queued.is_ok(), "the change is admitted");
        assert!(
            holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
                rig.app.services.poll_file_writer();
                rig.app.finish_plugin_files();
                applied.get().is_some()
            }),
            "the change never finished"
        );
        assert_eq!(applied.get(), Some(true));
        let told = [&rig.stub, &watcher].map(|stub| stub.drain_requests().len());
        assert_eq!(told, [usize::from(!halted); 2], "halted: {halted}");
        let manager = rig.app.plugin_manager.as_ref().expect("manager");
        assert!(manager.config.is_disabled(TARGET) && !manager.is_running(TARGET));
        let hooks = &rig.app.services.registries.plugin_hook_events;
        assert!(!hooks.contains("halt-disabled.done"));
    }
}

/// 끊긴 원격 client의 시작하지 않은 조회는 앞 조회가 끝나기 전에 버린다. 중단 중에도 같다.
#[test]
fn a_gone_client_leaves_no_waiting_query() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = Rig::new();
    rig.app.stream_wake.connect(rig.waker.stream_waker());
    for halted in [false, true] {
        if halted {
            rig.app
                .journal
                .halt_for_test("injected publication failure");
        }
        let waiting =
            crate::app::requests_in::halted_requests::samples::WaitingQuery::new(&rig.app);
        waiting.disconnect(&rig.app);
        rig.drain_events();
        waiting.assert_dropped();
    }
}
