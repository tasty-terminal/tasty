//! 구조 저널이 중단되기 전에 접수했거나 보류한 요청을 기다리는 쪽이 중단 뒤에 답을 받는지 잰다.
//! App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{
    PLUGIN, app, drain_results, finish_gates, park_external, park_external_request,
    park_plugin_call,
};
use super::halt_round_tests::{reached, round, settle};
use super::halt_tests::halt_reply;
use crate::app::App;
use crate::app::event::{AppEvent, IpcCompletion, WindowRequestOrigin};
use crate::ipc::protocol::{JsonRpcError, JsonRpcResponse};
use crate::runtime::engine::engine_session::EngineId;
use serde_json::json;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tasty_ipc::stream::{ForwardOrigin, StreamControl, StructuralOp};
use tasty_ipc::stream_hub::SinkReceiver;
use winit::event_loop::{ActiveEventLoop, EventLoop};

const LIMIT: Duration = Duration::from_secs(30);

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

pub(super) fn engine_of(app: &App) -> EngineId {
    app.engines.session_ids().next().expect("parked engine")
}

/// 저널이 제품 경로로 중단될 때까지 회차를 돈다.
fn halt_in_the_window_loop(events: &mut EventLoop<AppEvent>, app: &mut App) {
    app.journal.queue_unowned_completion_for_test();
    let deadline = Instant::now() + LIMIT;
    while !app.journal.is_halted() {
        assert!(Instant::now() < deadline, "the journal never halted");
        tasty_utils::time::sleep(Duration::from_millis(1));
        round(events, app);
    }
}

/// 창 스레드가 멈춘 동안 세션 스레드가 중단을 발견하게 한다. 접수한 외부 요청의 답이 그 신호다.
fn halt_on_the_session_thread(app: &mut App) {
    app.journal.queue_unowned_completion_for_test();
    let external = park_external_request(
        app,
        json!({"jsonrpc":"2.0","id":8,"method":"workspace.create","params":{}}),
    );
    finish_gates(app, "workspace.create");
    let answered = app.with_native_resources(|_, _| external.recv_timeout(LIMIT).is_ok());
    assert!(answered, "the session thread never found the halt");
    assert!(app.journal.is_halted());
}

/// 첫 workspace를 점유한 원격 client가 새 탭을 요청해 저널이 접수한다.
pub(super) fn admit_a_remote_tab(app: &mut App) -> (u32, SinkReceiver) {
    let hub = app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    let engine = engine_of(app);
    let session = app.engines.session_mut(engine).expect("session");
    let workspace = session.core_state.local_workspaces()[0].id;
    let surfaces = session.core_state.local_workspaces()[0].all_surface_ids();
    let lock = session
        .live
        .occupancy
        .acquire_workspace(workspace, &surfaces, &surfaces, client)
        .expect("the workspace is free");
    session
        .live
        .occupancy
        .set_attachment_ready(client, lock.granted_seq, true);
    let admitted = app.journal.admit_remote(
        engine,
        &session.live,
        1,
        &hub,
        crate::app::journal::commands::inbound::InboundOp {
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
    );
    let (ticket, workspace) = admitted.expect("the journal accepts the operation");
    session
        .remote
        .host
        .pending_structure_replies
        .insert(ticket, workspace);
    (client, frames)
}

/// 지금까지 받은 구조 변경 결과의 (op_id, 성공 여부, 사유).
pub(super) fn structural_results(frames: &SinkReceiver) -> Vec<(u64, bool, Option<String>)> {
    let mut results = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        if let Ok(StreamControl::StructuralResult {
            op_id, ok, reason, ..
        }) = serde_json::from_slice(&frame.payload)
        {
            results.push((op_id, ok, reason));
        }
    }
    results
}

fn assert_refused_once(app: &mut App, events: &mut EventLoop<AppEvent>, frames: &SinkReceiver) {
    let results = structural_results(frames);
    assert_eq!(results.len(), 1, "{results:?}");
    let (op_id, ok, reason) = &results[0];
    assert_eq!((*op_id, *ok), (5, false));
    assert!(reason.is_some(), "the refusal names its cause");
    let engine = engine_of(app);
    let session = app.engines.session_mut(engine).expect("session");
    assert!(session.remote.host.pending_structure_replies.is_empty());
    round(events, app);
    assert!(structural_results(frames).is_empty(), "answered once");
}

/// 자원 정리가 관측을 보류하는 동안 중단돼도 원격 client는 접수된 구조 변경의 실패를 받는다.
#[test]
fn a_remote_operation_is_refused_when_the_halt_interrupts_a_pause() {
    alone!("a_remote_operation_is_refused_when_the_halt_interrupts_a_pause");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (_, frames) = admit_a_remote_tab(&mut app);
    let engine = engine_of(&app);
    app.journal.pause_observation_for_test(engine);
    halt_in_the_window_loop(&mut events, &mut app);
    assert_refused_once(&mut app, &mut events, &frames);
}

#[test]
fn a_remote_operation_is_refused_after_the_session_thread_finds_the_halt() {
    alone!("a_remote_operation_is_refused_after_the_session_thread_finds_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (_, frames) = admit_a_remote_tab(&mut app);
    halt_on_the_session_thread(&mut app);
    round(&mut events, &mut app);
    assert_refused_once(&mut app, &mut events, &frames);
}

/// 터미널이 준비되기를 기다리던 attach는 세션 스레드가 중단을 먼저 발견해도 다음 창 회차에 거절된다.
#[test]
fn a_waiting_attach_is_cancelled_after_the_session_thread_finds_the_halt() {
    alone!("a_waiting_attach_is_cancelled_after_the_session_thread_finds_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let hub = app.stream_hub.clone();
    let client = hub.alloc_id();
    let frames = hub.register(client);
    let engine = engine_of(&app);
    let session = app.engines.session_mut(engine).expect("session");
    let workspace = session.core_state.local_workspaces()[0].id;
    crate::app::attach::attach_activation::begin(
        &mut app.pending_server_attaches,
        &app.journal,
        engine,
        &mut session.borrow_mut(),
        crate::app::attach::attach_activation::Target::Workspace(workspace),
        crate::app::attach::attach_activation::Requester {
            client,
            options: Default::default(),
        },
        &hub,
    );
    assert_eq!(app.pending_server_attaches.len(), 1);
    halt_on_the_session_thread(&mut app);
    round(&mut events, &mut app);

    assert!(app.pending_server_attaches.is_empty());
    let mut reasons = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        // 거절 뒤에는 본문이 빈 종료 프레임이 온다.
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&frame.payload)
            && value["event"] == "attach_error"
        {
            reasons.push(value["reason"].clone());
        }
    }
    assert_eq!(reasons, [json!("engine_closed")]);
    let session = app.engines.session_mut(engine).expect("session");
    assert_eq!(session.live.occupancy.workspace_holder(workspace), None);
}

fn completion(id: u64) -> (IpcCompletion, mpsc::Receiver<JsonRpcResponse>) {
    let (tx, rx) = mpsc::sync_channel(1);
    (IpcCompletion::new(tx, json!(id)), rx)
}

/// 창을 만드는 두 요청과 각각의 답을 받을 쪽.
fn window_requests() -> Vec<(AppEvent, mpsc::Receiver<JsonRpcResponse>)> {
    let (create, created) = completion(1);
    let (display, displayed) = completion(2);
    vec![
        (
            AppEvent::CreateWindow(WindowRequestOrigin::Agent, Some(create)),
            created,
        ),
        (
            AppEvent::Display(crate::app::display::Request::New, Some(display)),
            displayed,
        ),
    ]
}

/// 중단 뒤 새로 온 요청이 받는 오류.
fn new_request_refusal(app: &mut App) -> JsonRpcError {
    let external = park_external(app, "surface.list");
    finish_gates(app, "surface.list");
    let refusal = external.try_recv().expect("answered").error;
    refusal.expect("halted refusal")
}

fn assert_refused_like(expected: &JsonRpcError, answer: &mpsc::Receiver<JsonRpcResponse>) {
    let error = answer
        .try_recv()
        .expect("the waiting request is answered")
        .error
        .expect("refusal");
    assert_eq!(
        (error.code, &error.message),
        (expected.code, &expected.message)
    );
}

/// 관측이 보류된 동안 미뤄 둔 창 생성 요청은 실행되지 않고 새 요청과 같은 중단 오류를 받는다.
#[test]
fn window_requests_held_by_a_pause_are_refused_after_the_halt() {
    alone!("window_requests_held_by_a_pause_are_refused_after_the_halt");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let engine = engine_of(&app);
    app.journal.pause_observation_for_test(engine);
    let mut answers = Vec::new();
    for (event, answer) in window_requests() {
        assert!(app.should_defer_app_event(&event), "held while paused");
        app.defer_publication_event(crate::app::publication_input::DeferredEvent::App(event));
        answers.push(answer);
    }
    halt_in_the_window_loop(&mut events, &mut app);
    let expected = new_request_refusal(&mut app);
    for answer in &answers {
        assert_refused_like(&expected, answer);
    }
    assert!(app.pending_window.is_none());
}

#[test]
fn window_requests_that_arrive_after_the_halt_are_refused() {
    alone!("window_requests_that_arrive_after_the_halt_are_refused");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    app.journal.halt_for_test("injected publication failure");
    let expected = new_request_refusal(&mut app);
    let mut answers = Vec::new();
    for (event, answer) in window_requests() {
        app.view.proxy.send_event(event).expect("live event loop");
        answers.push(answer);
    }
    settle(&mut events, &mut app);
    for answer in &answers {
        assert_refused_like(&expected, answer);
    }
}

/// 회차 없이 이벤트 루프 안에서 `body`를 한 번 부른다.
fn inside(
    events: &mut EventLoop<AppEvent>,
    app: &mut App,
    body: impl FnOnce(&mut App, &ActiveEventLoop),
) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let mut body = Some(body);
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 번만 부른다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if matches!(event, winit::event::Event::AboutToWait)
            && let Some(body) = body.take()
        {
            body(app, active);
        }
    });
    assert!(body.is_none(), "the loop never reached about_to_wait");
}

/// 만들던 창이 있을 때 관측 보류 중에 중단되면 그 창을 기다리던 요청도 오류를 받는다.
#[test]
fn a_window_being_opened_is_failed_when_the_halt_interrupts_a_pause() {
    use winit::application::ApplicationHandler;
    alone!("a_window_being_opened_is_failed_when_the_halt_interrupts_a_pause");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let running = engine_of(&app);
    let (create, created) = completion(1);
    inside(&mut events, &mut app, |app, active| {
        // 내려 둔 엔진이 있으면 새 창이 그 엔진을 바로 쓴다. 먼저 창에 붙여 다음 창이 새 엔진을 기다리게 한다.
        crate::app::attach::auto_attach::test_rig::restore_hidden_window(app, active);
        let event = AppEvent::CreateWindow(WindowRequestOrigin::Agent, Some(create));
        app.user_event(active, event);
    });
    assert!(app.pending_window.is_some(), "the window waits to open");
    assert!(created.try_recv().is_err());
    app.journal.pause_observation_for_test(running);
    halt_in_the_window_loop(&mut events, &mut app);
    let answer = created.try_recv().expect("the waiting request is answered");
    assert_eq!(answer.error.expect("failure").code, -32000);
    assert!(app.pending_window.is_none());
}

/// View 저장 번호가 바닥나 중단돼도 접수한 구조 요청은 오류를 한 번씩 받는다.
#[test]
fn accepted_requests_are_answered_when_the_view_sequence_runs_out() {
    use crate::runtime::journaling::journal_product::{EngineBinding, view_record::StoredView};
    alone!("accepted_requests_are_answered_when_the_view_sequence_runs_out");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    park_plugin_call(&mut app, 7, "workspace.create", json!({}));
    let external = park_external_request(
        &mut app,
        json!({"jsonrpc":"2.0","id":8,"method":"workspace.create","params":{}}),
    );
    finish_gates(&mut app, "workspace.create");
    assert!(external.try_recv().is_err(), "the journal accepted it");

    let engine = engine_of(&app);
    let session = app.engines.session_mut(engine).expect("session");
    let view = StoredView::capture(
        EngineBinding {
            journal_id: "journal".into(),
            stream: "structure:slot-1".into(),
            incarnation: 1,
            runtime_epoch: 1,
            published_cut: Some(1),
            revision: Some(1),
        },
        &session.core_state,
        None,
        &tasty_model::StructurePresentationSnapshot::default(),
    );
    app.journal.exhaust_view_sequence_for_test();
    app.journal.queue_view(view);
    assert!(app.journal.is_halted());

    let mut replies = Vec::new();
    assert!(
        reached(&mut events, &mut app, Duration::from_secs(5), || {
            replies.extend(drain_results(&stub));
            !replies.is_empty()
        }),
        "the accepted plugin call is never answered"
    );
    let refused = external
        .try_recv()
        .expect("the external caller is answered too");
    assert_eq!(refused.error.as_ref().expect("error").code, -32603);
    assert_eq!(replies, [halt_reply(refused)]);
    settle(&mut events, &mut app);
    assert!(drain_results(&stub).is_empty(), "answered once");
}
