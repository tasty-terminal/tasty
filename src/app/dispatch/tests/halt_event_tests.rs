//! 구조 저널이 중단된 창 루프가 처리하지 않는 이벤트 가운데 답이나 run을 기다리는 쪽이 있는 것과 트레이의 종료
//! 메뉴를 잰다. App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{PLUGIN, app, drain_results};
use super::halt_round_tests::{reached, round, settle, turn};
use super::halt_waiter_tests::{admit_a_remote_tab, engine_of, structural_results};
use crate::app::App;
use crate::app::attach::attach_client::pending::PendingMirrorInstall;
use crate::app::event::AppEvent;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag, StructuralOp};
use tasty_ipc::stream_hub::{PushResult, StreamInbound};

const LIMIT: Duration = Duration::from_secs(30);

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

fn halt(app: &mut App) -> String {
    app.journal.halt_for_test("injected publication failure");
    app.journal.halted_refusal().expect("halted")
}

fn state_of(run: u64) -> (String, String) {
    let run = crate::request_runs::lookup(run, None).expect("the run is kept");
    let text = |key: &str| run[key].as_str().expect("text").to_owned();
    (text("state"), text("result"))
}

fn failed(refusal: &str) -> (String, String) {
    ("failed".to_owned(), refusal.to_owned())
}

/// 제품과 같은 항목 셋을 가진 GTK 메뉴. 항목을 누르면 트레이 메뉴와 같은 자리로 이벤트가 간다.
struct TrayMenu {
    _menu: tray_icon::menu::Menu,
    widgets: Vec<gtk::Widget>,
}

impl TrayMenu {
    fn install(app: &mut App) -> Self {
        use gtk::prelude::ContainerExt as _;
        use tray_icon::menu::{ContextMenu as _, Menu, MenuItem};
        tasty_platform::gtk_init::ensure().expect("GTK");
        let items = ["show", "new", "quit"].map(|text| MenuItem::new(text, true, None));
        let menu = Menu::new();
        for item in &items {
            menu.append(item).expect("menu item");
        }
        let [show_window, new_window, quit] = items.map(|item| item.id().0.clone());
        app.tray_menu_ids = Some(crate::system_tray::TrayMenuIds {
            show_window,
            new_window,
            quit,
        });
        let widgets = menu.gtk_context_menu().children();
        assert_eq!(widgets.len(), 3);
        Self {
            _menu: menu,
            widgets,
        }
    }

    /// `show`, `new`, `quit` 차례의 항목을 누른다.
    fn click(&self, index: usize) {
        use gtk::prelude::WidgetExt as _;
        assert!(self.widgets[index].activate(), "the item is activated");
    }
}

/// 중단 뒤 트레이의 종료를 누르면 앞뒤에 다른 항목을 눌렀어도 종료한다.
#[test]
fn the_tray_quit_item_quits_after_the_halt() {
    alone!("the_tray_quit_item_quits_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let menu = TrayMenu::install(&mut app);
    // 첫 회차는 한 번에 두 번 돌아, 그 안에서 보낸 이벤트를 시험이 받지 못한다.
    round(&mut events, &mut app);
    halt(&mut app);
    for item in [0, 2, 1] {
        menu.click(item);
    }
    round(&mut events, &mut app);
    turn(&mut events, &mut app, Duration::from_millis(200));
    assert!(app.state.shutdown.is_some(), "the quit item is not handled");
}

/// 중단 뒤 다른 트레이 항목은 실행되지 않고, 이벤트도 남지 않는다.
#[test]
fn other_tray_items_are_dropped_after_the_halt() {
    alone!("other_tray_items_are_dropped_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let menu = TrayMenu::install(&mut app);
    // 첫 회차는 한 번에 두 번 돌아, 그 안에서 보낸 이벤트를 시험이 받지 못한다.
    round(&mut events, &mut app);
    halt(&mut app);
    for item in [0, 1, 1] {
        menu.click(item);
    }
    round(&mut events, &mut app);
    assert_eq!(crate::system_tray::poll_menu_event(), None, "left behind");
    // 다른 작업의 완료 알림은 늦게 올 수 있으므로 항목이 보내는 이벤트만 본다.
    use winit::platform::pump_events::EventLoopExtPumpEvents as _;
    let mut sent = Vec::new();
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 회차씩 돌린다
    events.pump_events(Some(Duration::from_millis(100)), |event, _| {
        if let winit::event::Event::UserEvent(
            event @ (AppEvent::TrayShowWindow | AppEvent::CreateWindow(..) | AppEvent::Shutdown),
        ) = event
        {
            sent.push(event);
        }
    });
    assert!(sent.is_empty(), "a dropped item still sends {sent:?}");
    assert!(app.state.shutdown.is_none());
    assert!(app.pending_window.is_none() && app.view.views.is_empty());
    // Linux의 메뉴 이벤트는 GTK를 처리해야 들어오고 GTK는 winit을 깨우지 않는다.
    assert!(
        app.halted_wake_deadline().is_some(),
        "nothing looks at the tray again"
    );
}

fn identify_done(run: u64) -> AppEvent {
    AppEvent::IdentifyDone {
        request_id: crate::identify_worker::IdentifyRequestId(1),
        target: crate::file::format::FileTarget::new("/tmp/notes.md"),
        detector: None,
        origin_surface_id: None,
        dispatch_origin: crate::file::dispatch::FileDispatchOrigin::Agent,
        ignore_size_limit: false,
        run: Some(run),
        result_place: crate::file::dispatch::FileResultPlace::Unbound,
    }
}

/// 식별이 끝난 파일 열기는 관측 보류 중에 미뤘거나 중단 뒤에 왔어도 중단 사유로 실패한다.
#[test]
fn an_identified_file_fails_its_run_after_the_halt() {
    alone!("an_identified_file_fails_its_run_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let [held, late] =
        [(); 2].map(|()| crate::request_runs::begin("file_handler.dispatch", None, Value::Null));
    let engine = engine_of(&app);
    app.journal.pause_observation_for_test(engine);
    let event = identify_done(held);
    assert!(app.should_defer_app_event(&event), "held while paused");
    app.defer_publication_event(crate::app::publication_input::DeferredEvent::App(event));
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    app.view
        .proxy
        .send_event(identify_done(late))
        .expect("live event loop");
    settle(&mut events, &mut app);
    assert_eq!(state_of(held), failed(&refusal), "held");
    assert_eq!(state_of(late), failed(&refusal), "late");
}

/// 관측 보류 중에 식별이 끝난 파일 열기를 미뤄 둘 자리가 없으면 그 실행을 바로 실패로 끝낸다.
#[test]
fn an_identified_file_that_cannot_be_held_fails_its_run() {
    alone!("an_identified_file_that_cannot_be_held_fails_its_run");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let run = crate::request_runs::begin("file_handler.dispatch", None, Value::Null);
    let engine = engine_of(&app);
    app.journal.pause_observation_for_test(engine);
    while app.publication_inputs.rejected == 0 {
        app.defer_publication_event(crate::app::publication_input::DeferredEvent::App(
            AppEvent::OpenPlugins,
        ));
    }
    app.defer_publication_event(crate::app::publication_input::DeferredEvent::App(
        identify_done(run),
    ));
    assert_eq!(state_of(run), failed("publication input queue is full"));
}

/// 플러그인 창을 여는 호출은 창을 여는 이벤트를 기다린다. 중단되면 창을 열지 않고 오류로 답한다.
#[test]
fn a_queued_plugin_window_is_refused_after_the_halt() {
    alone!("a_queued_plugin_window_is_refused_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let manager = app.plugin_manager.as_mut().expect("manager");
    let (stub, _feed) = manager.attach_calling_stub_for_test(PLUGIN);
    manager.queue_plugin_call_for_test(PLUGIN, 7, "window.open", json!({"id": "document"}));
    let call = manager.take_pending_plugin_calls().remove(0);
    app.queue_plugin_window_for_test(call);
    let refusal = halt(&mut app);
    settle(&mut events, &mut app);
    let expected = json!({
        "call_id": 7, "result": null, "error": refusal, "error_code": -32000,
    });
    assert_eq!(drain_results(&stub), [expected]);
    settle(&mut events, &mut app);
    assert!(drain_results(&stub).is_empty(), "answered once");
    assert!(app.view.views.is_empty());
}

/// 관측 보류 중에 이벤트를 미뤄 둘 자리가 없으면 창을 열지 않고 바로 오류로 답한다. 창 요청의 자리도 돌려준다.
/// 돌려주지 않으면 동시에 둘 수 있는 요청 수(32)만큼 버려진 뒤 새 요청을 받지 못한다.
#[test]
fn a_plugin_window_that_cannot_be_held_is_refused_and_gives_its_place_back() {
    alone!("a_plugin_window_that_cannot_be_held_is_refused_and_gives_its_place_back");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    round(&mut events, &mut app);
    let manager = app.plugin_manager.as_mut().expect("manager");
    let (stub, _feed) = manager.attach_calling_stub_for_test(PLUGIN);
    let engine = engine_of(&app);
    app.journal.pause_observation_for_test(engine);
    while app.publication_inputs.rejected == 0 {
        app.defer_publication_event(crate::app::publication_input::DeferredEvent::App(
            AppEvent::OpenPlugins,
        ));
    }
    for call_id in 1..=33u64 {
        let manager = app.plugin_manager.as_mut().expect("manager");
        manager.queue_plugin_call_for_test(
            PLUGIN,
            call_id,
            "window.open",
            json!({"id": "document"}),
        );
        let call = manager.take_pending_plugin_calls().remove(0);
        app.queue_plugin_window_for_test(call);
        settle(&mut events, &mut app);
        let expected = json!({
            "call_id": call_id,
            "result": null,
            "error": "publication input queue is full",
            "error_code": crate::ipc::protocol::ERR_COMMAND_QUEUE_FULL,
        });
        assert_eq!(drain_results(&stub), [expected]);
    }
    assert!(app.view.views.is_empty());
}

fn send_frame(app: &App, client: u32, control: &StreamControl) {
    let payload = serde_json::to_vec(control).expect("control frame");
    send(
        app,
        StreamInbound::Frame {
            client_id: client,
            frame: StreamFrame::new(StreamTag::Control, payload),
        },
    );
}

fn send(app: &App, message: StreamInbound) {
    app.stream_inbound_tx.send(message).expect("the host");
    app.stream_wake.notify();
}

fn close_op(op_id: u64) -> StreamControl {
    StreamControl::StructuralOp {
        op_id,
        op: StructuralOp::CloseSurface { surface_id: 101 },
        origin: None,
    }
}

/// 중단 뒤 처음 온 원격 구조 변경은 저널에 접수하지 않고 중단 사유로 거절한다. 다음 요청도 다시 깨운다.
#[test]
fn a_remote_operation_sent_after_the_halt_is_refused() {
    alone!("a_remote_operation_sent_after_the_halt_is_refused");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    let refusal = halt(&mut app);
    for op_id in [5, 6] {
        send_frame(&app, client, &close_op(op_id));
        round(&mut events, &mut app);
        assert_eq!(
            structural_results(&frames),
            [(op_id, false, Some(refusal.clone()))]
        );
        assert!(!app.stream_wake.is_pending(), "the next one must wake us");
    }
}

/// 중단 뒤 처음 온 attach는 자리를 잡지 않고, 기다리던 attach와 같은 이유로 거절한다.
#[test]
fn an_attach_sent_after_the_halt_is_refused() {
    alone!("an_attach_sent_after_the_halt_is_refused");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let [surface, workspace] = [(); 2].map(|()| {
        let client = hub.alloc_id();
        (client, hub.register(client))
    });
    halt(&mut app);
    let engine = engine_of(&app);
    let target = app.engines.session_mut(engine).expect("session");
    let target = target.core_state.local_workspaces()[0].id;
    send(
        &app,
        StreamInbound::AttachRequest {
            client_id: surface.0,
            target_surface_id: 101,
        },
    );
    send(
        &app,
        StreamInbound::AttachWorkspaceRequest {
            client_id: workspace.0,
            target_workspace_id: target,
        },
    );
    round(&mut events, &mut app);
    for (_, frames) in [&surface, &workspace] {
        let refused = frames.try_recv().expect("the attach is answered");
        let refused: Value = serde_json::from_slice(&refused.payload).expect("json");
        assert_eq!(refused["event"], "attach_error");
        assert_eq!(refused["reason"], "engine_closed");
    }
    let session = app.engines.session_mut(engine).expect("session");
    assert_eq!(session.live.occupancy.workspace_holder(target), None);
}

/// 거절을 넣을 자리가 없으면 연결을 해제한다. 연결이 남으면 원격 client는 오지 않을 답을 기한 없이 기다린다.
#[test]
fn a_refusal_that_cannot_be_queued_ends_the_remote_connection() {
    alone!("a_refusal_that_cannot_be_queued_ends_the_remote_connection");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let (admitted, _admitted_frames) = admit_a_remote_tab(&mut app);
    let late = hub.alloc_id();
    let _late_frames = hub.register(late);
    for client in [admitted, late] {
        while hub.push(client, StreamFrame::new(StreamTag::Data, vec![0])) == PushResult::Sent {}
        assert!(hub.client_binding(client).is_some(), "still connected");
    }
    app.journal.queue_unowned_completion_for_test();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.journal.is_halted() {
        assert!(Instant::now() < deadline, "the journal never halted");
        tasty_utils::time::sleep(Duration::from_millis(1));
        round(&mut events, &mut app);
    }
    assert!(hub.client_binding(admitted).is_none(), "accepted operation");
    send_frame(&app, late, &close_op(6));
    round(&mut events, &mut app);
    assert!(hub.client_binding(late).is_none(), "new operation");
}

/// 진행 중인 연결을 기다리는 run 셋: 끝점을 찾는 중, 연결하는 중, 아직 시작하지 않은 요청.
fn connection_runs(app: &mut App) -> [u64; 3] {
    let engine = engine_of(app);
    let runs = [(); 3].map(|()| crate::request_runs::begin("remote.attach", None, Value::Null));
    let target = |run| {
        PendingMirrorInstall {
            engine,
            window: None,
            view: None,
            selection: None,
            activate: false,
            row: None,
            binding: None,
            row_token: None,
            reconnect: None,
            resync: false,
            run: None,
            user: false,
            user_connect: false,
            explicit: false,
            manual: None,
            profile: None,
            remote_workspace: None,
            resolve_attempt: None,
            endpoint_port: None,
            tutorial: None,
            graph_surface: None,
        }
        .with_run(Some(run))
    };
    let [resolving, connecting] = [target(runs[0]), target(runs[1])];
    let token = app.remote.begin_attempt(None, None).expect("attempt");
    let attempts = &mut app.state.mirror_attempts;
    attempts.register_endpoint(token, resolving);
    attempts.register_connection(
        tasty_remote::pending_connection::ConnectionTicket(9_001),
        connecting,
    );
    let session = app.engines.session_mut(engine).expect("session");
    let queued = &mut session.remote.client.pending_gui_attach;
    queued.push((1, 2, runs[2], None));
    runs
}

/// 원격 연결의 결과는 중단 뒤 적용되지 않는다. 그 연결을 기다리던 run은 중단 사유로 실패한다.
#[test]
fn runs_waiting_for_a_remote_connection_fail_after_the_halt() {
    alone!("runs_waiting_for_a_remote_connection_fail_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let runs = connection_runs(&mut app);
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    assert_eq!(runs.map(state_of), [(); 3].map(|()| failed(&refusal)));
}

/// 원격에 이미 보낸 요청은 원격이 적용했을 수 있다. 결과를 받지 않으므로 결과를 모른다고 끝낸다.
#[test]
fn requests_sent_to_a_remote_end_without_an_outcome_after_the_halt() {
    use crate::app::attach::attach_client::op_runs;
    use crate::remote::agent_children::client::{self as agents, Call, CallState};
    use crate::remote::terminal_read::client::{self as reads, Request};
    alone!("requests_sent_to_a_remote_end_without_an_outcome_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let run = crate::request_runs::begin("markdown.navigate", None, Value::Null);
    let (sender, _receiver) = tasty_remote::connection::channel();
    op_runs::watch(
        sender.epoch(),
        7,
        crate::request_runs::RunGuard::new(run, "dropped"),
    );
    let read = reads::start(4, 101, Request::Mark, Instant::now());
    let client = app.stream_hub.alloc_id();
    let _frames = app.stream_hub.register(client);
    let binding = app.stream_hub.client_binding(client).expect("connected");
    let offer = crate::request_runs::begin("remote.request_offer", None, Value::Null);
    app.services.requests.wait_for_test(offer, client, binding);
    let calls = [9_200_001, 9_200_002];
    for (call, sent) in calls.into_iter().zip([true, false]) {
        let call_record = Call {
            workspace: 4,
            plugin: PLUGIN.into(),
            namespace: PLUGIN.into(),
            parent: None,
            role: None,
            nickname: None,
            started: Instant::now(),
            sent,
            state: CallState::Waiting,
            outcome: None,
            spawned: Vec::new(),
            adopted: Vec::new(),
            unregistered: Vec::new(),
            replied: false,
            committed: false,
            late: false,
            late_sent: false,
            late_retry_at: None,
            wire: None,
        };
        agents::client().calls.insert(call, call_record);
    }
    let refusal = halt(&mut app);
    round(&mut events, &mut app);

    assert_eq!(state_of(run), ("unknown".to_owned(), refusal.clone()));
    let read = reads::reply(read, json!(1), Instant::now()).expect("the read is answered");
    let error = read.error.expect("failure");
    assert_eq!((error.code, &error.message), (-32000, &refusal));
    assert_eq!(state_of(offer), ("unknown".to_owned(), refusal.clone()));
    let [sent, unsent] = calls.map(|call| {
        agents::call_reply(call, json!(1), Instant::now(), agents::CALL_REPLY_LIMIT)
            .expect("the call is answered")
            .error
            .expect("error")
    });
    assert_eq!(sent.code, agents::ERR_OUTCOME_UNKNOWN);
    assert!(sent.message.ends_with(&refusal), "{}", sent.message);
    assert_eq!((unsent.code, &unsent.message), (-32000, &refusal));
}

/// 파일 처리기가 플러그인에 보낸 호출의 답은 중단 뒤에 와도 그대로 남긴다. 아직 보내지 않은 호출은 보내지 않고
/// 실패로 끝낸다.
#[test]
fn file_handler_calls_end_their_runs_after_the_halt() {
    use crate::app::dispatch::handler_ipc;
    use tasty_ipc::protocol::JsonRpcResponse;
    alone!("file_handler_calls_end_their_runs_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let [sent, unsent] =
        [(); 2].map(|()| crate::request_runs::begin("file_handler.dispatch", None, Value::Null));
    let (answer, waiting) = std::sync::mpsc::sync_channel(1);
    handler_ipc::wait_for_test(sent, "viewer.open", waiting);
    let target = crate::file::format::FileTarget::new("/tmp/notes.md");
    let queued = ("viewer.open".to_owned(), target, Some(unsent));
    let engines = app.engines_mut();
    let (state, _) = engines.sessions().next().expect("session");
    state.pending_handler_ipc.push(queued);
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    assert_eq!(state_of(unsent), failed(&refusal));
    assert_eq!(state_of(sent).0, "running", "the plugin has not answered");
    answer
        .send(JsonRpcResponse::success(Value::Null, json!({})))
        .expect("the run waits for the answer");
    round(&mut events, &mut app);
    assert_eq!(state_of(sent).0, "succeeded");
}

/// 원격 화면이 기한 없이 기다리는 조회도 실행하지 않고 거절한다.
#[test]
fn remote_queries_sent_after_the_halt_are_refused() {
    alone!("remote_queries_sent_after_the_halt_are_refused");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    // 중단 전에 접수한 조회가 아직 끝나지 않았다.
    let earlier = app.host_jobs.hold_queries(client);
    let refusal = halt(&mut app);
    let requests = [
        json!({"event": "list_dir_request", "request_id": 1, "dir": ""}),
        json!({"event": "git_query_request", "request_id": 2, "surface_id": 101, "kind": "snapshot"}),
        json!({"event": "capture_commit", "upload_id": 3, "file_name": "shot.png"}),
        json!({"event": "explorer_favorites", "change": {"method": "list"}}),
        json!({"event": "explorer_op_request", "op_id": 4, "op": {}}),
    ];
    for request in &requests {
        let payload = serde_json::to_vec(request).expect("control frame");
        let frame = StreamFrame::new(StreamTag::Control, payload);
        send(
            &app,
            StreamInbound::Frame {
                client_id: client,
                frame,
            },
        );
    }
    round(&mut events, &mut app);
    let parse =
        |frame: StreamFrame| -> Value { serde_json::from_slice(&frame.payload).expect("json") };
    let mut answers: Vec<Value> = std::iter::from_fn(|| frames.try_recv().ok())
        .map(parse)
        .collect();
    assert_eq!(
        answers.len(),
        3,
        "a query passed the earlier one: {answers:?}"
    );
    drop(earlier);
    for id in [1, 2] {
        let answer = parse(frames.recv_timeout(LIMIT).expect("a refusal"));
        assert_eq!(answer["request_id"], id, "{answer}");
        answers.push(answer);
    }
    let answer = |event: &str| {
        answers
            .iter()
            .find(|answer| answer["event"] == event)
            .unwrap_or_else(|| panic!("{event} is missing: {answers:?}"))
    };
    for event in ["list_dir_result", "git_query_result", "capture_result"] {
        assert_eq!(answer(event)["reason"], refusal, "{event}");
    }
    let favorites = answer("explorer_favorites_result");
    assert_eq!(favorites["result"]["Err"], refusal);
    let file_job = answer("explorer_op_result");
    assert_eq!(file_job["result"]["refused"]["reason"], "unavailable");
    assert_eq!(answers.len(), requests.len());
}

/// 업로드 확정, 접수 회신 붙여넣기, HTML 문서·HTTP 요청, 그래프 조회도 실행하지 않고 거절한다.
#[test]
fn remote_transfers_sent_after_the_halt_are_refused() {
    alone!("remote_transfers_sent_after_the_halt_are_refused");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let refusal = halt(&mut app);
    let queries = crate::app::requests_in::halted_requests::samples::Queries::send(&app);
    round(&mut events, &mut app);
    queries.assert_refused(&refusal);
}

/// 중단 전에 접수한 HTTP 요청과 열어 둔 파일 문서는 실패를 한 번씩만 받는다. 뒤따르는 명령은 답을 더 만들지 않는다.
#[test]
fn pages_opened_before_the_halt_end_once() {
    alone!("pages_opened_before_the_halt_end_once");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let engine = engine_of(&app);
    let session = app.engines.session_mut(engine).expect("session");
    let viewer = crate::app::requests_in::halted_requests::samples::Viewer::open(
        &mut session.borrow_mut(),
        &hub,
    );
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    viewer.assert_http_ended(&refusal);
    viewer.continue_after_halt(&app);
    round(&mut events, &mut app);
    viewer.assert_read_ended(&refusal);
}

/// 거절한 업로드의 버퍼와 끊긴 원격 client의 점유·버퍼는 중단 중에도 놓는다.
#[test]
fn a_remote_client_gone_after_the_halt_releases_what_it_held() {
    alone!("a_remote_client_gone_after_the_halt_releases_what_it_held");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let engine = engine_of(&app);
    let session = app.engines.session_mut(engine).expect("session");
    let uploader = crate::app::requests_in::halted_requests::samples::Uploader::attach(
        &mut session.borrow_mut(),
        &hub,
    );
    halt(&mut app);
    uploader.commit(&app);
    round(&mut events, &mut app);
    let session = app.engines.session_mut(engine).expect("session");
    uploader.assert_commits_released(&mut session.borrow_mut());
    uploader.disconnect(&app);
    round(&mut events, &mut app);
    let session = app.engines.session_mut(engine).expect("session");
    uploader.assert_released(&mut session.borrow_mut());
}

/// 중단 전에 접수한 원격 캡처는 저장을 마치면 그 결과를 보낸다. 클립보드 게시가 이벤트 루프에 남았으면 올리지 않고
/// 저장한 경로와 중단 사유를 보낸다.
#[test]
fn a_capture_accepted_before_the_halt_is_still_answered() {
    use crate::app::files::image_jobs::{ImageJobDone, capture};
    use crate::remote::{server, transfer_spool};
    alone!("a_capture_accepted_before_the_halt_is_still_answered");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let client_id = hub.alloc_id();
    let frames = hub.register(client_id);
    let binding = hub.client_binding(client_id).expect("connected");
    let dir = tempfile::tempdir().expect("tempdir");
    let (release, held) = std::sync::mpsc::channel::<()>();
    let mut held = Some(held);
    for (upload_id, published) in [(1, true), (2, false)] {
        let held = held.take();
        let dir = dir.path().to_path_buf();
        let owner = transfer_spool::TransferOwner::for_connection(binding.clone());
        let store = move || {
            if let Some(held) = held {
                held.recv().expect("released");
            }
            let bytes = transfer_spool::Spool::new().expect("spool");
            let name = format!("{upload_id}.png");
            let result = server::prepare_capture(Some(dir), &name, bytes).map(|prepared| {
                let clipboard = crate::adapters::test::mock_clipboard::MockClipboard::default();
                if published {
                    let saved = server::publish_capture(&clipboard, prepared);
                    capture::CaptureStage::Published(saved)
                } else {
                    capture::CaptureStage::Prepared(prepared)
                }
            });
            ImageJobDone::Capture(capture::StoredCapture {
                client_id,
                upload_id,
                owner,
                result,
            })
        };
        assert!(app.image_jobs.submit(0, store).is_ok());
    }
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    assert!(frames.try_recv().is_err(), "nothing is stored yet");
    release.send(()).expect("the worker waits");
    let mut answers: Vec<Value> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while answers.len() < 2 {
        assert!(Instant::now() < deadline, "unanswered: {answers:?}");
        turn(&mut events, &mut app, Duration::from_millis(10));
        while let Ok(frame) = frames.try_recv() {
            answers.push(serde_json::from_slice(&frame.payload).expect("json"));
        }
    }
    for (answer, (upload_id, ok)) in answers.iter().zip([(1, true), (2, false)]) {
        assert_eq!(answer["event"], "capture_result");
        assert_eq!(
            (&answer["upload_id"], &answer["ok"]),
            (&json!(upload_id), &json!(ok))
        );
        let path = answer["path"].as_str().expect("the saved path");
        assert!(path.ends_with(&format!("{upload_id}.png")), "{path}");
    }
    assert_eq!(answers[1]["reason"], refusal);
}

/// 중단 전에 시작한 OS 열기는 끝나면 플러그인에 답하고 run을 끝낸다. 시작하지 않은 열기는 중단 사유로 끝낸다.
#[test]
fn os_opens_end_after_the_halt() {
    use crate::app::files::os_open::WindowOpen;
    alone!("os_opens_end_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
    app.os_opens.set_opener(move |_| {
        // 놓으면 송신 쪽이 사라져 끝난다.
        assert!(wait.lock().expect("the gate").recv().is_err());
        true
    });
    let ask = |app: &mut App, run: u64| {
        let (state, _) = app.engines_mut().sessions().next().expect("session");
        state.pending_os_opens.push(WindowOpen {
            uri: "https://example.com".into(),
            failure: None,
            run: Some(run),
            picked: None,
        });
    };
    let [started, unsent] =
        [(); 2].map(|()| crate::request_runs::begin("file_handler.dispatch", None, Value::Null));
    ask(&mut app, started);
    app.poll_os_opens();
    let manager = app.plugin_manager.as_mut().expect("manager");
    let stub = manager.attach_caller_stub_for_test(PLUGIN);
    manager.queue_plugin_call_for_test(PLUGIN, 7, "webview.open_external", json!({}));
    let call = manager.take_pending_plugin_calls().remove(0);
    app.open_for_plugin("https://example.com".into(), call);
    ask(&mut app, unsent);
    let refusal = halt(&mut app);
    round(&mut events, &mut app);
    assert_eq!(state_of(unsent), failed(&refusal));
    assert_eq!(state_of(started).0, "running", "the open has not ended");

    drop(release);
    let mut answers = Vec::new();
    assert!(
        reached(&mut events, &mut app, LIMIT, || {
            answers.extend(stub.drain_requests().into_iter().map(|(_, reply)| reply));
            !answers.is_empty() && state_of(started).0 != "running"
        }),
        "an ended open was not collected"
    );
    assert_eq!(state_of(started).0, "succeeded");
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0]["call_id"], 7);
    assert_eq!(answers[0]["result"]["opened"], true);
}

/// 끊긴 원격 client의 시작하지 않은 조회는 앞 조회가 끝나기 전에 버린다. 중단 중에도 같다.
#[test]
fn a_gone_client_leaves_no_waiting_query() {
    alone!("a_gone_client_leaves_no_waiting_query");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    for halted in [false, true] {
        if halted {
            halt(&mut app);
        }
        let waiting = crate::app::requests_in::halted_requests::samples::WaitingQuery::new(&app);
        waiting.disconnect(&app);
        round(&mut events, &mut app);
        waiting.assert_dropped();
    }
}
