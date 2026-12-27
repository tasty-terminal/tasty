//! 창 스레드가 멈춘 동안 세션 스레드가 끝내는 플러그인 호출과, 창을 기다리는 호출을 앞지르는 외부 요청.
//! App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{
    PLUGIN, app, call, drain_results, finish_gates, park_external, park_plugin_call,
};
use crate::app::App;
use crate::app::requests_in::request_gate::Gated;
use serde_json::{Value, json};
use std::time::Duration;
use tasty_host_plugin::manager::CallerStub;
use tasty_host_plugin::start_phase::PluginStartPhase;

const INPUT_RULE: &str = "settings.initialize_input_rule";

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
    };
}

/// `viewer` 종류를 가진 플러그인을 설치하고 그 process 자리를 만든다.
fn install_viewer(app: &mut App) -> CallerStub {
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Viewer\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n\
         [[surface_kinds]]\nkind = \"viewer\"\ndisplay_name_i18n_key = \"surface.kind.viewer\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    let manager = app.plugin_manager.as_mut().expect("manager");
    manager.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/viewer"),
        manifest,
    }]);
    manager.attach_caller_stub_for_test(PLUGIN)
}

/// 창 스레드가 멈춘 동안 뒤에 선 외부 요청의 답과 플러그인이 받은 회신을 함께 받는다.
fn while_lent(app: &mut App, stub: &CallerStub) -> Vec<Value> {
    let behind = park_external(app, "surface.list");
    app.with_native_resources(|_, _| {
        let answer = behind
            .recv_timeout(Duration::from_secs(10))
            .expect("the external request stayed behind the plugin call");
        assert!(answer.error.is_none(), "{answer:?}");
        drain_results(stub)
    })
}

fn park_in_phase(app: &mut App, call_id: u64, params: Value, phase: PluginStartPhase) {
    let manager = app.plugin_manager.as_mut().expect("manager");
    manager.queue_plugin_call_in_phase_for_test(PLUGIN, call_id, INPUT_RULE, params, phase);
    for call in manager.take_pending_plugin_calls() {
        let request = App::plugin_call_request(&call);
        app.gate_queue.park(
            Gated::Plugin {
                call,
                request,
                progress: Default::default(),
            },
            false,
        );
    }
}

fn initialized(app: &App) -> bool {
    app.engines().parked().all(|engine| {
        engine
            .runtime
            .settings
            .terminal_input
            .initialized_defaults
            .contains(&format!("{PLUGIN}/claude"))
    })
}

#[test]
fn a_window_declaration_does_not_hold_external_ipc_while_the_window_is_stalled() {
    alone!("a_window_declaration_does_not_hold_external_ipc_while_the_window_is_stalled");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);
    let declaration = json!({
        "id": "document", "kind": "viewer", "title_i18n_key": "viewer.document",
    });

    park_plugin_call(&mut app, 1, "window.declare", declaration);
    let replies = while_lent(&mut app, &stub);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["call_id"], 1);
    assert_eq!(replies[0]["result"], json!({}), "{replies:?}");
    assert!(app.gate_queue.is_empty());

    // 선언되지 않은 창이면 바로 오류로 답한다. 선언된 창은 이벤트 루프가 열 때까지 답을 미룬다.
    park_plugin_call(&mut app, 2, "window.open", json!({"id": "document"}));
    finish_gates(&mut app, "window.open");
    assert_eq!(drain_results(&stub), Vec::<Value>::new());
    park_plugin_call(&mut app, 3, "window.open", json!({"id": "other"}));
    finish_gates(&mut app, "window.open");
    let refused = drain_results(&stub);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["error"], "window not declared");
}

#[test]
fn a_window_declaration_replies_the_same_on_either_thread() {
    alone!("a_window_declaration_replies_the_same_on_either_thread");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);
    for (call_id, params, fails) in [
        (
            1,
            json!({"id": "document", "kind": "viewer", "title_i18n_key": "viewer.document"}),
            false,
        ),
        (
            2,
            json!({"kind": "viewer", "title_i18n_key": "viewer.document"}),
            true,
        ),
        (
            3,
            json!({"id": "document", "kind": "terminal", "title_i18n_key": "viewer.document"}),
            true,
        ),
    ] {
        let window = call(&mut app, &stub, call_id, "window.declare", params.clone());
        assert_eq!(window["error_code"] == json!(-32602), fails, "{window}");
        park_plugin_call(&mut app, call_id, "window.declare", params);
        assert_eq!(while_lent(&mut app, &stub), vec![window]);
    }
}

#[test]
fn a_window_undeclaration_does_not_hold_external_ipc_while_the_window_is_stalled() {
    alone!("a_window_undeclaration_does_not_hold_external_ipc_while_the_window_is_stalled");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);
    let declaration = json!({
        "id": "document", "kind": "viewer", "title_i18n_key": "viewer.document",
    });
    let declared = call(&mut app, &stub, 1, "window.declare", declaration);
    assert_eq!(declared["result"], json!({}), "{declared}");

    park_plugin_call(&mut app, 2, "window.undeclare", json!({"id": "document"}));
    let replies = while_lent(&mut app, &stub);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["call_id"], 2);
    assert_eq!(replies[0]["result"], json!({}), "{replies:?}");
    assert!(app.gate_queue.is_empty());

    let refused = call(&mut app, &stub, 3, "window.open", json!({"id": "document"}));
    assert_eq!(refused["error"], "window not declared");
}

#[test]
fn a_window_undeclaration_replies_the_same_on_either_thread() {
    alone!("a_window_undeclaration_replies_the_same_on_either_thread");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);
    for (call_id, params, fails) in [(1, json!({"id": "document"}), false), (2, json!({}), true)] {
        let window = call(&mut app, &stub, call_id, "window.undeclare", params.clone());
        assert_eq!(window["error_code"] == json!(-32602), fails, "{window}");
        park_plugin_call(&mut app, call_id, "window.undeclare", params);
        assert_eq!(while_lent(&mut app, &stub), vec![window]);
    }
}

/// 대기열 맨 앞 플러그인 호출의 ID. 맨 앞이 외부 요청이거나 비었으면 실패한다.
fn parked_plugin_front(app: &App) -> u64 {
    match app.gate_queue.front() {
        Some(Gated::Plugin { call, .. }) => call.call_id,
        Some(Gated::Ipc { .. }) => panic!("an external request is still parked"),
        None => panic!("the plugin call left the queue"),
    }
}

/// 창을 기다리는 `popup.show`는 자리를 지키고, 뒤의 외부 요청은 창이 돌아오기 전에 답을 받는다.
#[test]
fn an_external_request_passes_a_plugin_call_that_waits_for_the_window() {
    alone!("an_external_request_passes_a_plugin_call_that_waits_for_the_window");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);

    park_plugin_call(&mut app, 1, "popup.show", json!({}));
    assert_eq!(while_lent(&mut app, &stub), Vec::<Value>::new());
    assert_eq!(parked_plugin_front(&app), 1);

    finish_gates(&mut app, "popup.show");
    let replies = drain_results(&stub);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["call_id"], 1);
}

#[test]
fn external_requests_keep_their_order_and_plugin_calls_keep_theirs_behind_a_window_call() {
    alone!("external_requests_keep_their_order_and_plugin_calls_keep_theirs_behind_a_window_call");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);

    park_plugin_call(&mut app, 1, "popup.show", json!({}));
    park_plugin_call(&mut app, 2, "surface.list", json!({}));
    let first = park_external(&mut app, "surface.list");
    let second = park_external(&mut app, "system.info");
    app.with_native_resources(|_, _| {
        // 뒤의 답이 왔을 때 앞의 답은 이미 와 있어야 한다.
        let later = second
            .recv_timeout(Duration::from_secs(10))
            .expect("the second external request stayed behind the plugin calls");
        assert!(later.error.is_none(), "{later:?}");
        let earlier = first.try_recv().expect("answered in arrival order");
        assert!(earlier.error.is_none(), "{earlier:?}");
        assert_eq!(drain_results(&stub), Vec::<Value>::new());
    });
    assert_eq!(parked_plugin_front(&app), 1);

    finish_gates(&mut app, "plugin calls");
    let order: Vec<_> = drain_results(&stub)
        .iter()
        .map(|reply| reply["call_id"].clone())
        .collect();
    assert_eq!(order, [json!(1), json!(2)]);
}

/// 창을 기다리는 호출만 있으면 세션 스레드는 쉬고, 앞지를 외부 요청이 있으면 다시 확인한다.
#[test]
fn the_session_thread_rechecks_only_while_an_external_request_can_pass() {
    alone!("the_session_thread_rechecks_only_while_an_external_request_can_pass");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let _stub = install_viewer(&mut app);
    assert!(app.journal.cleanup_poll_deadline().is_none());

    park_plugin_call(&mut app, 1, "popup.show", json!({}));
    assert_eq!(app.session_deadline_for_test(), None);
    let _answer = park_external(&mut app, "surface.list");
    let deadline = app.session_deadline_for_test().expect("a recheck");
    assert!(deadline <= std::time::Instant::now() + Duration::from_millis(10));
}

/// 창 스레드가 멈춘 동안 세션 스레드가 `claude`의 입력 기본값을 접수하고 회신한다.
fn accept_input_default(app: &mut App, stub: &CallerStub) {
    let params = json!({"app": "claude", "shift_enter_newline": true});
    park_in_phase(app, 1, params, PluginStartPhase::Starting);
    let replies = while_lent(app, stub);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["call_id"], 1);
    assert_eq!(replies[0]["result"], json!({"changed": true}));
}

/// `claude`에서 Shift+Enter를 줄바꿈으로 보내는지. 터미널 키 입력이 읽는 값이다.
fn newline_rule(engine: &crate::runtime::engine::engine_access::EngineRef<'_>) -> bool {
    let input = &engine.runtime.settings.terminal_input;
    input.shift_enter_newline(Some("claude"))
}

/// 회신한 변경은 창 스레드가 돌아온 직후, 창 이벤트나 요청을 하나도 처리하기 전에 모든 engine에 있다.
#[test]
fn an_accepted_input_default_applies_before_the_next_key_or_request() {
    alone!("an_accepted_input_default_applies_before_the_next_key_or_request");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    let stub = install_viewer(&mut app);
    assert!(!app.engines().parked().any(|engine| newline_rule(&engine)));

    accept_input_default(&mut app, &stub);

    assert_eq!(app.engines().parked().count(), 2);
    assert!(app.engines().parked().all(|engine| newline_rule(&engine)));
    assert!(initialized(&app));
    app.process_ipc();
    assert!(drain_results(&stub).is_empty(), "no second reply");
}

/// 숨긴 창 `count`개가 있는 App으로 `body`를 부른다.
fn with_windows(
    count: usize,
    body: impl FnOnce(
        &mut App,
        &std::rc::Rc<CallerStub>,
        &[winit::window::WindowId],
        &winit::event_loop::ActiveEventLoop,
    ),
) {
    use crate::app::attach::auto_attach::test_rig::restore_hidden_window;
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = std::rc::Rc::new(install_viewer(&mut app));
    let mut body = Some(body);
    // reason: the ActiveEventLoop that creates a window is only valid inside a callback.
    #[allow(deprecated)]
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else { return };
        let mut windows = vec![restore_hidden_window(&mut app, active)];
        while windows.len() < count {
            let (state, session) = crate::state::tests::test_state();
            app.engines.park_for_test(state, session);
            windows.push(restore_hidden_window(&mut app, active));
        }
        body(&mut app, &stub, &windows, active);
    });
    assert!(body.is_none(), "the window never opened");
}

/// 접수한 engine의 창을 닫는 이벤트가 다음 요청보다 먼저 처리돼도 남은 창에 규칙이 있다.
#[test]
fn an_accepted_input_default_survives_closing_the_window_that_accepted_it() {
    alone!("an_accepted_input_default_survives_closing_the_window_that_accepted_it");
    with_windows(2, |app, stub, windows, active| {
        use winit::application::ApplicationHandler;
        app.view.focused_view_id = Some(windows[0]);
        accept_input_default(app, stub);
        <App as ApplicationHandler<crate::AppEvent>>::window_event(
            app,
            active,
            windows[0],
            winit::event::WindowEvent::CloseRequested,
        );
        assert!(!app.view.views.contains_key(&windows[0]));
        app.process_ipc();
        let left = app.engines.window_engine(windows[1]).expect("other window");
        assert!(newline_rule(&left));
    });
}

/// 창이 닫기 미리보기의 프레임을 기다리느라 Intent 큐를 멈춘 동안에도 뒤의 설정 조회는 바뀐 값을 답한다.
#[test]
fn a_settings_read_sees_an_accepted_input_default_while_the_window_holds_its_queue() {
    alone!("a_settings_read_sees_an_accepted_input_default_while_the_window_holds_its_queue");
    with_windows(1, |app, stub, windows, _| {
        let main = app.view.views.get_mut(&windows[0]).expect("window");
        let main = main.as_main_mut().expect("main");
        main.state.close_frame_pending = true;
        let now = std::time::Instant::now();
        let repaint = &mut main.base.state.repaint;
        repaint.note_present(now + Duration::from_secs(3600));
        assert!(!repaint.admit(
            tasty_view::repaint::RepaintSource::Interactive,
            now,
            &main.base.winit
        ));
        assert!(repaint.holds_mixed_frame(now));

        let params = json!({"app": "claude", "shift_enter_newline": true});
        park_in_phase(app, 1, params, PluginStartPhase::Starting);
        let behind = park_external(app, "surface.list");
        let rules = park_external(app, "settings.get_input_rules");
        app.with_native_resources(|_, _| {
            behind
                .recv_timeout(Duration::from_secs(10))
                .expect("the external request stayed behind the plugin call");
        });
        assert_eq!(drain_results(stub)[0]["result"], json!({"changed": true}));
        app.process_ipc();
        finish_gates(app, "settings.get_input_rules");
        let answer = rules
            .recv_timeout(Duration::from_secs(10))
            .expect("the queued settings read is answered");
        let seen = answer.result.expect("rules")["rules"].to_string();
        assert!(seen.contains("claude"), "{seen}");
    });
}

/// 새 창의 GPU를 만드는 동안 접수한 변경은 그 창의 engine에도 있다.
#[test]
fn a_window_being_created_keeps_an_input_default_accepted_meanwhile() {
    alone!("a_window_being_created_keeps_an_input_default_accepted_meanwhile");
    with_windows(1, |app, stub, _, active| {
        let stub = stub.clone();
        app.during_present = Some(Box::new(move |app| {
            accept_input_default(app, &stub);
            Box::new(|| {})
        }));
        app.create_new_window(active, crate::app::event::WindowRequestOrigin::Agent)
            .expect("a new window");
        assert!(app.during_present.is_none());
        let engine = app.engines.pending().expect("the new window's engine");
        assert!(newline_rule(&engine));
    });
}

/// `on_start` 밖의 호출은 멈춘 동안에도 같은 오류로 거절하고 바꾸지 않는다.
#[test]
fn an_input_default_outside_start_is_refused_while_stalled() {
    alone!("an_input_default_outside_start_is_refused_while_stalled");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = install_viewer(&mut app);
    let params = json!({"app": "claude", "shift_enter_newline": true});
    park_in_phase(&mut app, 1, params, PluginStartPhase::Finished);
    let replies = while_lent(&mut app, &stub);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["error_code"], -32024, "{replies:?}");
    app.process_ipc();
    assert!(!initialized(&app));
}
