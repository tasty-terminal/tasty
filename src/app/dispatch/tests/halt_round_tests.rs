//! 구조 저널이 중단된 창 루프와 세션 스레드의 회차: 무엇이 깨우고 그 회차에 누가 답을 받는지 잰다.
//! App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{
    PLUGIN, app, drain_results, finish_gates, manager_waking, park_external, park_plugin_call,
};
use super::halt_tests::{halt_reply, record_behind_a_hold};
use crate::app::App;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tasty_utils::test_wait::holds_by_every;
use winit::event_loop::EventLoop;
use winit::platform::pump_events::EventLoopExtPumpEvents;

const LIMIT: Duration = Duration::from_secs(30);

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 이벤트를 한 번 기다려 창 루프처럼 처리한다. 이벤트가 왔을 때만 회차를 돌고 그 여부를 돌려준다.
/// 제한 시간이 지난 깨움은 제품 루프에 없으므로 회차를 돌지 않는다.
pub(super) fn turn(events: &mut EventLoop<crate::AppEvent>, app: &mut App, wait: Duration) -> bool {
    use winit::application::ApplicationHandler;
    let mut woken = false;
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 회차씩 돌린다
    events.pump_events(Some(wait), |event, active| match event {
        winit::event::Event::UserEvent(event) => {
            woken = true;
            app.user_event(active, event);
        }
        winit::event::Event::AboutToWait if woken => app.about_to_wait(active),
        _ => {}
    });
    woken
}

/// 이벤트 없이 `about_to_wait` 한 번만 돈다.
pub(super) fn round(events: &mut EventLoop<crate::AppEvent>, app: &mut App) {
    use winit::application::ApplicationHandler;
    let mut ran = false;
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 회차씩 돌린다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if matches!(event, winit::event::Event::AboutToWait) && !ran {
            ran = true;
            app.about_to_wait(active);
        }
    });
    assert!(ran, "the loop never reached about_to_wait");
}

/// 남은 이벤트를 모두 처리한다.
pub(super) fn settle(events: &mut EventLoop<crate::AppEvent>, app: &mut App) {
    let mut quiet = 0;
    while quiet < 3 {
        quiet = if turn(events, app, Duration::from_millis(20)) {
            0
        } else {
            quiet + 1
        };
    }
}

/// 이벤트가 올 때만 회차를 돌며 조건을 기다린다.
pub(super) fn reached(
    events: &mut EventLoop<crate::AppEvent>,
    app: &mut App,
    limit: Duration,
    mut done: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        turn(events, app, Duration::from_millis(20));
    }
    true
}

/// 기록 결과를 기다리던 요청은 저장이 끝나면 다른 이벤트 없이 거절된다.
#[test]
fn a_stored_record_wakes_the_halted_window_loop() {
    alone!("a_stored_record_wakes_the_halted_window_loop");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let hold = record_behind_a_hold(&mut app, |app| {
        park_plugin_call(app, 7, "surface.list", json!({}));
    });
    let external = park_external(&mut app, "surface.list");
    app.journal.halt_for_test("injected publication failure");
    settle(&mut events, &mut app);
    assert!(external.try_recv().is_err(), "the record is still missing");

    hold.release();
    let mut refused = None;
    assert!(
        reached(&mut events, &mut app, Duration::from_secs(5), || {
            refused = external.try_recv().ok();
            refused.is_some()
        }),
        "the stored record never woke the halted loop"
    );
    assert_eq!(drain_results(&stub), [halt_reply(refused.unwrap())]);
}

/// 중단을 발견한 회차가 그때까지 보류한 게이트 대기열과 서버 큐의 요청을 바로 거절한다.
#[test]
fn the_round_that_finds_the_halt_refuses_the_waiting_requests() {
    alone!("the_round_that_finds_the_halt_refuses_the_waiting_requests");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let server = crate::adapters::test::mock_ipc_server::MockIpcServer::new();
    let commands = server.tx_clone();
    app.hub.ipc_server = Some(Box::new(server));
    let engine = app.engines.session_ids().next().expect("parked engine");
    app.journal.pause_observation_for_test(engine);
    park_plugin_call(&mut app, 7, "surface.list", json!({}));
    let parked = park_external(&mut app, "surface.list");
    let (tx, queued) = std::sync::mpsc::sync_channel(1);
    let request = serde_json::from_value(
        json!({"jsonrpc": "2.0", "id": 9, "method": "surface.list", "params": {}}),
    )
    .unwrap();
    commands
        .send(crate::ipc::server::IpcCommand::new(request, tx))
        .unwrap();
    round(&mut events, &mut app);
    assert!(!app.journal.is_halted());
    assert!(parked.try_recv().is_err(), "answered while only paused");

    app.journal.queue_unowned_completion_for_test();
    let deadline = Instant::now() + LIMIT;
    while !app.journal.is_halted() {
        assert!(Instant::now() < deadline, "the journal never halted");
        tasty_utils::time::sleep(Duration::from_millis(1));
        round(&mut events, &mut app);
    }
    let refused = parked
        .try_recv()
        .expect("the round that found the halt refuses the queue");
    assert_eq!(refused.error.as_ref().expect("refusal").code, -32000);
    assert_eq!(drain_results(&stub), [halt_reply(refused)]);
    let queued = queued.try_recv().expect("the server queue is refused too");
    assert_eq!(queued.error.expect("refusal").code, -32000);
}

/// 중단 뒤 플러그인이 보낸 호출도 창 루프를 깨우고 외부 IPC와 같은 오류를 한 번 받는다.
/// 터미널 출력은 중단 뒤 읽지 않으므로 surface마다 한 번만 깨운다. 관리자는 첫 engine의 factory를 계속
/// 쓰므로, 그 engine이 해제된 뒤처럼 남은 세션의 factory가 관리자의 것과 달라도 호출마다 깨워야 한다.
#[test]
fn a_plugin_call_sent_after_the_halt_is_refused_by_the_window_loop() {
    alone!("a_plugin_call_sent_after_the_halt_is_refused_by_the_window_loop");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let released = app.terminal_waker();
    let mut manager = manager_waking(released.clone());
    let (stub, feed) = manager.attach_calling_stub_for_test(PLUGIN);
    app.plugin_manager = Some(manager);
    let factory = app.terminal_waker();
    {
        let engines = app.engines_mut();
        let (_, engine) = engines.first_parked_session().expect("parked engine");
        engine.runtime.waker_factory = Some(factory.clone());
    }
    app.journal.halt_for_test("injected publication failure");
    settle(&mut events, &mut app);
    let plugin_wake = released.make_default_waker();
    let output_wake = factory.make_targeted_waker(101);
    output_wake();
    for call_id in [7, 8] {
        let external = park_external(&mut app, "surface.list");
        finish_gates(&mut app, "surface.list");
        let error = external
            .try_recv()
            .expect("answered")
            .error
            .expect("halted refusal");
        let expected = json!({
            "call_id": call_id,
            "result": null,
            "error": error.message,
            "error_code": error.code,
        });
        feed.call(call_id, "surface.list", json!({}));
        plugin_wake();
        let mut replies: Vec<Value> = Vec::new();
        assert!(
            reached(&mut events, &mut app, Duration::from_secs(5), || {
                replies.extend(drain_results(&stub));
                !replies.is_empty()
            }),
            "call {call_id} is never answered"
        );
        assert_eq!(replies, [expected], "call {call_id}");
    }
    let mut wakes = 0;
    while turn(&mut events, &mut app, Duration::from_millis(50)) {
        wakes += 1;
        assert!(wakes < 10, "terminal output keeps waking the halted loop");
        output_wake();
    }
    assert_eq!(app.services.gate().snapshot().judged, 0);
}

/// 중단 전에는 기한이 있고 중단 뒤에는 세션 스레드를 깨울 기한이 없다.
fn assert_rests_after_the_halt(app: &mut App) {
    assert!(
        app.session_deadline_for_test().is_some(),
        "a deadline before the halt"
    );
    app.journal.halt_for_test("injected publication failure");
    assert_eq!(app.session_deadline_for_test(), None);
}

#[test]
fn a_halted_session_thread_drops_the_cleanup_deadline() {
    alone!("a_halted_session_thread_drops_the_cleanup_deadline");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let engine = app.engines.session_ids().next().expect("parked engine");
    app.journal.pause_observation_for_test(engine);
    assert_rests_after_the_halt(&mut app);
}

/// 본문을 쓰고 CR 제출을 기다리는 입력은 중단 뒤 제출되지 않으므로 그 기한으로 깨지 않는다.
#[test]
fn a_halted_session_thread_drops_the_submit_deadline() {
    alone!("a_halted_session_thread_drops_the_submit_deadline");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (_, mut engine) = app.engines_mut().first_parked_session().unwrap();
    engine
        .terminal_input()
        .write_then_submit(101, "body")
        .unwrap_or_else(|_| panic!("the body is written"));
    assert_rests_after_the_halt(&mut app);
}

/// 중단된 저널을 여러 번 확인해도 같은 오류를 로그에 한 번만 남긴다.
#[test]
fn the_window_loop_logs_the_halt_once() {
    alone!("the_window_loop_logs_the_halt_once");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    app.journal.halt_for_test("injected publication failure");
    let logs = crate::app::journal::test_logs::captured_errors(|| {
        for _ in 0..3 {
            app.poll_journal_application();
        }
    });
    let found = logs.matches("journal publication halted").count();
    assert_eq!(found, 1, "{logs}");
}

/// 세션 스레드가 판정을 마치고 창에 넘긴 요청 하나를 만든다.
fn hand_to_the_window(
    app: &mut App,
) -> std::sync::mpsc::Receiver<crate::ipc::protocol::JsonRpcResponse> {
    let external = park_external(app, "workspace.overview");
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            app.with_native_resources(|_, _| {
                tasty_utils::time::sleep(Duration::from_millis(20));
            });
            !app.native_calls.is_empty()
        }),
        "the session thread never handed the request over"
    );
    assert!(external.try_recv().is_err());
    external
}

/// 창에 넘긴 요청은 창이 실행하기 전에 중단되면 실행되지 않고 거절된다.
#[test]
fn a_request_handed_to_the_window_is_refused_after_the_halt() {
    alone!("a_request_handed_to_the_window_is_refused_after_the_halt");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let external = hand_to_the_window(&mut app);
    app.journal.halt_for_test("injected publication failure");
    app.process_ipc();
    let refused = external.try_recv().expect("answered");
    assert_eq!(refused.error.expect("refusal").code, -32000);
    assert!(external.try_recv().is_err(), "answered once");
}

/// 창이 돌아오지 않아도 세션 스레드가 넘겨 둔 요청과 그 뒤의 요청을 거절한다.
#[test]
fn the_session_thread_refuses_requests_waiting_for_the_window_after_the_halt() {
    alone!("the_session_thread_refuses_requests_waiting_for_the_window_after_the_halt");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let handed = hand_to_the_window(&mut app);
    let behind = park_external(&mut app, "surface.list");
    app.journal.halt_for_test("injected publication failure");
    let (handed, behind) = app.with_native_resources(|_, _| {
        let limit = Duration::from_secs(10);
        (handed.recv_timeout(limit), behind.recv_timeout(limit))
    });
    for response in [handed, behind] {
        let error = response.expect("answered").error.expect("refusal");
        assert_eq!(error.code, -32000);
    }
}
