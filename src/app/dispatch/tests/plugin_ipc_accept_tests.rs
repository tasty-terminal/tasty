//! GUI 플러그인 진입의 즉시 접수: 회신을 큐에 넣은 뒤에만 실어 둔 설정 변경을 그 요청을 처리한 문맥에서
//! 적용한다. 창이 없는 App 에 parked engine 하나를 두어 지정 parked·첫 parked 갈래를 잰다(창 갈래는 GPU 가
//! 필요하다). `App`을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`는 프로세스에 하나뿐이라 새
//! 프로세스에서 혼자 돈다.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use tasty_host_plugin::manager::CallerStub;
use tasty_host_plugin::start_phase::PluginStartPhase;

use crate::app::settings::settings_change::test_support::capture_logs;

const CALLER: &str = "com.test.gui-accept-caller";
const METHOD: &str = "settings.initialize_input_rule";

fn app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> crate::app::App {
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    // 창 없는 engine 하나. 없으면 plugin 호출이 입장 검사에서 거절된다. surface 101·102·201 이 있다.
    let (state, session) = crate::state::tests::two_pane_fixture();
    app.engines.park_for_test(state, session);
    app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    ));
    app
}

fn manager(app: &mut crate::app::App) -> &mut crate::plugin::PluginManager {
    app.plugin_manager.as_mut().expect("manager")
}

/// 호출 하나를 진입부부터 처리하고 게이트에 선 호출을 끝까지 진행한다.
fn call(app: &mut crate::app::App, call_id: u64, params: Value, phase: PluginStartPhase) {
    manager(app).queue_plugin_call_in_phase_for_test(CALLER, call_id, METHOD, params, phase);
    app.process_plugin_ipc_calls();
    drive_gates(app);
}

fn drive_gates(app: &mut crate::app::App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut started = false;
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |last| {
            if app.gate_queue.is_empty() {
                return true;
            }
            if !last
                && (std::mem::replace(&mut started, true) || std::time::Instant::now() < deadline)
            {
                tasty_utils::time::sleep(std::time::Duration::from_millis(1));
                app.advance_request_gates(&mut crate::app::requests_in::ipc::StepTally::default());
            }
            app.gate_queue.is_empty()
        }),
        "a gated plugin call never finished"
    );
}

fn initialized(app: &crate::app::App) -> bool {
    app.engines().parked().all(|engine| {
        engine
            .runtime
            .settings
            .terminal_input
            .initialized_defaults
            .contains(&format!("{CALLER}/claude"))
    })
}

/// 끝난 저장 수. 저장은 별도 writer 가 하므로 결과가 나올 때까지 거둔다.
fn saves_after_settling(app: &mut crate::app::App, expected: u64) -> u64 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let done = |app: &mut crate::app::App| {
        app.settle_settings_saves();
        app.services
            .file_writer_stats()
            .map_or(0, |(_, s)| s.replaced + s.failed)
    };
    let _settled = tasty_utils::test_wait::holds_by(deadline, || done(app) >= expected);
    done(app)
}

/// (call_id, result, error_code) 회신 목록.
fn replies(caller: &CallerStub) -> Vec<(Value, Value, Value)> {
    caller
        .drain_requests()
        .into_iter()
        .map(|(_, p)| {
            (
                p["call_id"].clone(),
                p["result"].clone(),
                p["error_code"].clone(),
            )
        })
        .collect()
}

/// 설정 변경을 실행 설정에 적용하기 직전에 그때까지 큐에 들어간 회신을 꺼내 둔다.
/// (call_id, result, error_code) 회신 하나.
type Reply = (Value, Value, Value);
/// 적용 직전마다 꺼낸 회신 목록.
type SeenAtApply = Rc<RefCell<Vec<Vec<Reply>>>>;

fn watch_replies_at_apply(
    caller: &Rc<CallerStub>,
) -> (
    crate::app::settings::settings_change::apply_probe::Guard,
    SeenAtApply,
) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (caller, sink) = (caller.clone(), seen.clone());
    let guard = crate::app::settings::settings_change::apply_probe::set(move || {
        sink.borrow_mut().push(replies(&caller));
    });
    (guard, seen)
}

/// 처리 함수가 이 호출자의 initialize 로 만드는 것과 같은 접수 결과.
fn accepted_initialization(call_id: u64) -> crate::ipc::handler::Accepted {
    use crate::app::settings::settings_change::{InputRuleOp, SettingsChange, SettingsDone};
    crate::ipc::handler::Accepted::new(
        crate::ipc::protocol::JsonRpcResponse::success(json!(call_id), json!({ "changed": true })),
        vec![crate::app::command::DomainIntent::ChangeSettings {
            change: SettingsChange::InputRule {
                op: InputRuleOp::Initialize,
                owner: CALLER.to_string(),
                app: "claude".to_string(),
                newline: true,
            },
            done: SettingsDone::detached("accepted plugin input default"),
        }],
    )
}

/// 경고는 회신 실패 한 줄뿐이고, 버린 변경의 "적용되지 않고 버려짐" 경고는 없다.
fn assert_one_reply_failure_warning(logs: &str, reply_failure: &str) {
    let warnings: Vec<&str> = logs
        .lines()
        .filter(|line| line.contains(" WARN "))
        .collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(warnings[0].contains(reply_failure), "{logs}");
    assert!(!logs.contains("dropped without being applied"), "{logs}");
}

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
    };
}

/// 대상 없는 호출(첫 parked 갈래)과 surface 를 지정한 호출(지정 parked 갈래) 모두, 회신은 설정을 적용하기
/// 전에 call id 마다 한 번 큐에 들어가고 그 뒤 적용·저장된다.
#[test]
fn the_reply_is_queued_once_before_the_change_is_applied_in_each_parked_branch() {
    alone!("the_reply_is_queued_once_before_the_change_is_applied_in_each_parked_branch");
    // winit EventLoop 은 프로세스에 하나뿐이라 반복 밖에서 한 번 만든다.
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    for (call_id, params) in [
        (1, json!({ "app": "claude", "shift_enter_newline": true })),
        (
            2,
            json!({ "app": "claude", "shift_enter_newline": true, "surface_id": 101 }),
        ),
    ] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut app = app(&events);
        let caller = Rc::new(manager(&mut app).attach_caller_stub_for_test(CALLER));
        let (_probe, seen) = watch_replies_at_apply(&caller);
        call(&mut app, call_id, params, PluginStartPhase::Starting);
        assert_eq!(
            *seen.borrow(),
            vec![vec![(
                json!(call_id),
                json!({ "changed": true }),
                Value::Null
            )]],
            "call {call_id}: exactly one success reply must be queued when the change starts to apply"
        );
        assert!(replies(&caller).is_empty(), "no second reply");
        assert!(initialized(&app), "call {call_id}");
        assert_eq!(saves_after_settling(&mut app, 1), 1);
    }
}

/// 회신 큐가 차 있거나 수신단이 끊겼으면 그 변경만 버린다. 같은 문맥에 대기 중이던 다른 Intent 는 실행된다.
#[test]
fn a_reply_that_cannot_be_queued_drops_only_its_change() {
    alone!("a_reply_that_cannot_be_queued_drops_only_its_change");
    // winit EventLoop 은 프로세스에 하나뿐이라 반복 밖에서 한 번 만든다.
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    for disconnect in [false, true] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut app = app(&events);
        let caller = manager(&mut app).attach_caller_stub_with_capacity_for_test(CALLER, 1);
        manager(&mut app).send_ipc_result(CALLER, 99, Some(json!({})), None, None);
        let caller = (!disconnect).then_some(caller);
        let mut other = crate::ipc::window_port::IntentOutbox::default();
        other.push(crate::app::command::DomainIntent::ChangeSettings {
            change: crate::app::settings::settings_change::SettingsChange::RemoteTransfer {
                dir: None,
                max_mb: Some(4242),
            },
            done: crate::app::settings::settings_change::SettingsDone::detached("other change"),
        });
        let (_, state, _) = app
            .engines_mut()
            .parked_sessions_with_ids()
            .next()
            .expect("parked");
        for intent in other.into_intents() {
            state.dispatch_intent(intent);
        }
        let logs = capture_logs(|| {
            call(
                &mut app,
                5,
                json!({ "app": "claude", "shift_enter_newline": true }),
                PluginStartPhase::Starting,
            )
        });
        // 회신 실패 경고 한 줄로 끝난다. 버린 변경의 "적용되지 않고 버려짐" 경고는 남지 않는다.
        assert_one_reply_failure_warning(&logs, "failed to send ipc.result");
        if let Some(caller) = &caller {
            let queued = replies(caller);
            assert_eq!(queued.len(), 1, "{queued:?}");
            assert_eq!(queued[0].0, json!(99), "only the earlier reply is queued");
        }
        assert!(!initialized(&app), "disconnect={disconnect}");
        assert!(app.engines().parked().all(|engine| {
            engine.runtime.settings.terminal_input.rules.is_empty()
                && engine.runtime.settings.remote_transfer.max_mb == 4242
        }));
        assert_eq!(saves_after_settling(&mut app, 1), 1);
    }
}

/// 처리 전에 호출한 process 가 바뀌면 그 호출은 버려진다: 새 process 에도 회신이 없고 적용하지 않는다.
#[test]
fn a_call_from_a_replaced_process_is_neither_answered_nor_applied() {
    alone!("a_call_from_a_replaced_process_is_neither_answered_nor_applied");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = app(&events);
    let _old = manager(&mut app).attach_caller_stub_for_test(CALLER);
    manager(&mut app).queue_plugin_call_in_phase_for_test(
        CALLER,
        6,
        METHOD,
        json!({ "app": "claude", "shift_enter_newline": true }),
        PluginStartPhase::Starting,
    );
    let fresh = manager(&mut app).attach_caller_stub_for_test(CALLER);
    app.process_plugin_ipc_calls();
    drive_gates(&mut app);
    assert!(replies(&fresh).is_empty());
    assert!(!initialized(&app));
    assert_eq!(saves_after_settling(&mut app, 0), 0);
}

/// 접수한 호출의 process 가 회신 전에 바뀌었으면 회신을 보내지 못하고 그 변경을 실행하지 않는다.
/// 경고는 바인딩이 바뀌었다는 한 줄뿐이다. 진입은 게이트 재개에서 바뀐 process 의 호출을 먼저 버리므로
/// 접수 결과를 처리하는 함수를 직접 부른다.
#[test]
fn a_reply_to_a_replaced_process_drops_its_change_with_one_warning() {
    alone!("a_reply_to_a_replaced_process_drops_its_change_with_one_warning");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = app(&events);
    let _old = manager(&mut app).attach_caller_stub_for_test(CALLER);
    manager(&mut app).queue_plugin_call_in_phase_for_test(
        CALLER,
        51,
        METHOD,
        json!({ "app": "claude", "shift_enter_newline": true }),
        PluginStartPhase::Starting,
    );
    let call = manager(&mut app)
        .take_pending_plugin_calls()
        .pop()
        .expect("queued call");
    let fresh = manager(&mut app).attach_caller_stub_for_test(CALLER);
    let (engine, _, _) = app
        .engines_mut()
        .parked_sessions_with_ids()
        .next()
        .expect("parked");
    let root = Some(crate::app::engine_registry::RootId::Parked(engine));
    let accepted = accepted_initialization(51);
    let logs = capture_logs(|| app.finish_accepted(&call, accepted, root));
    assert_one_reply_failure_warning(&logs, "the plugin process changed");
    assert!(replies(&fresh).is_empty());
    assert!(!initialized(&app));
    assert_eq!(saves_after_settling(&mut app, 0), 0);
}

/// 잘못된 인자와 없는 자원 지정은 지금처럼 바로 인자 오류로 답하고 접수·적용·저장하지 않는다.
#[test]
fn invalid_arguments_and_missing_targets_are_answered_with_an_error() {
    alone!("invalid_arguments_and_missing_targets_are_answered_with_an_error");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = app(&events);
    let caller = manager(&mut app).attach_caller_stub_for_test(CALLER);
    for (id, bad) in [
        (11, json!({ "shift_enter_newline": true })),
        (12, json!({ "app": "", "shift_enter_newline": true })),
        (13, json!({ "app": "claude", "shift_enter_newline": "yes" })),
        (
            14,
            json!({ "app": "claude", "shift_enter_newline": true, "surface_id": 987654 }),
        ),
        (
            15,
            json!({ "app": "claude", "shift_enter_newline": true, "workspace_id": 987654 }),
        ),
    ] {
        call(&mut app, id, bad, PluginStartPhase::Starting);
        let got = replies(&caller);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0, json!(id));
        assert_eq!(got[0].2, json!(-32602), "{got:?}");
    }
    assert!(!initialized(&app));
    assert_eq!(saves_after_settling(&mut app, 0), 0);
}

/// 시작 단계가 끝났거나(`Finished`) 끝 이벤트를 알리지 않은(`Unknown`) 플러그인의 호출은 Intent 를 만들지
/// 않고 `-32024`로 거절한다: 규칙·표지 그대로, 저장 0.
#[test]
fn calls_outside_the_start_phase_are_refused_before_any_change() {
    alone!("calls_outside_the_start_phase_are_refused_before_any_change");
    // winit EventLoop 은 프로세스에 하나뿐이라 반복 밖에서 한 번 만든다.
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    for (call_id, phase) in [
        (31, PluginStartPhase::Finished),
        (32, PluginStartPhase::Unknown),
    ] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut app = app(&events);
        let caller = manager(&mut app).attach_caller_stub_for_test(CALLER);
        call(&mut app, call_id, params_ok(), phase);
        assert_eq!(
            replies(&caller),
            vec![(json!(call_id), Value::Null, json!(-32024))],
            "{phase:?}"
        );
        let (_, state, _) = app
            .engines_mut()
            .parked_sessions_with_ids()
            .next()
            .expect("parked");
        assert!(state.take_pending_intents().is_empty(), "{phase:?}");
        assert!(!initialized(&app), "{phase:?}");
        assert_eq!(saves_after_settling(&mut app, 0), 0, "{phase:?}");
    }
}

/// 판정은 호출에 실린 단계로 한다: 시작 중에 받은 호출이 게이트에서 기다리는 사이 끝 이벤트가 와도
/// 접수한다. 끝 이벤트 뒤에 받은 호출은 거절한다.
#[test]
fn a_call_parked_while_starting_is_accepted_after_the_start_finishes() {
    alone!("a_call_parked_while_starting_is_accepted_after_the_start_finishes");
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = app(&events);
    let caller = manager(&mut app).attach_caller_stub_for_test(CALLER);
    manager(&mut app).receive_hello_for_test(CALLER, true);
    manager(&mut app).queue_plugin_call_for_test(CALLER, 41, METHOD, params_ok());
    for call in manager(&mut app).take_pending_plugin_calls() {
        let request = crate::app::App::plugin_call_request(&call);
        app.gate_queue.park(
            crate::app::requests_in::request_gate::Gated::Plugin {
                call,
                request,
                progress: Default::default(),
            },
            false,
        );
    }
    manager(&mut app).receive_start_finished_for_test(CALLER);
    drive_gates(&mut app);
    assert_eq!(
        replies(&caller),
        vec![(json!(41), json!({ "changed": true }), Value::Null)]
    );
    assert!(initialized(&app));
    assert_eq!(saves_after_settling(&mut app, 1), 1);

    manager(&mut app).queue_plugin_call_for_test(CALLER, 42, METHOD, params_ok());
    app.process_plugin_ipc_calls();
    drive_gates(&mut app);
    assert_eq!(
        replies(&caller),
        vec![(json!(42), Value::Null, json!(-32024))]
    );
    assert_eq!(saves_after_settling(&mut app, 1), 1);
}

fn params_ok() -> Value {
    json!({ "app": "claude", "shift_enter_newline": true })
}
