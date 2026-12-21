//! 헤드리스 플러그인 진입의 즉시 접수: 회신을 큐에 넣은 뒤에만 실어 둔 설정 변경을 적용한다.
//! 운영처럼 상태에 engine 주인을 붙여 Domain Intent 가 실제로 적용되는 fixture 를 쓴다.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use serde_json::{Value, json};
use tasty_host_plugin::manager::CallerStub;
use tasty_host_plugin::start_phase::PluginStartPhase;

use super::dispatch_plugin_ipc_calls_headless;
use crate::app::settings::settings_change::test_support::capture_logs;

const CALLER: &str = "com.test.headless-accept-caller";
const METHOD: &str = "settings.initialize_input_rule";

struct Fixture {
    app: crate::app::App,
    session: crate::runtime::engine::engine_session::EngineSession,
    state: crate::state::RequestContext,
    _home: crate::test_support::IsolatedHome,
}

fn fixture() -> Fixture {
    let home = crate::test_support::IsolatedHome::new();
    let (events_tx, _events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
    let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
        .expect("headless app");
    app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    ));
    let session =
        crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
            .expect("engine");
    let mut state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    // 운영 부팅(`boot.rs`)처럼 engine 주인을 붙인다. 없으면 Domain Intent 가 적용되지 않는다.
    state.engine_id = Some(session.id);
    Fixture {
        app,
        session,
        state,
        _home: home,
    }
}

impl Fixture {
    fn dispatch(&mut self) {
        dispatch_plugin_ipc_calls_headless(
            &mut self.app,
            &mut self.state,
            &mut self.session.borrow_mut(),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut started = false;
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |last| {
                if self.app.gate_queue.is_empty() {
                    return true;
                }
                if !last
                    && (std::mem::replace(&mut started, true)
                        || std::time::Instant::now() < deadline)
                {
                    tasty_utils::time::sleep(std::time::Duration::from_millis(1));
                    let flow = crate::boot::headless_dispatch::advance_request_gates(
                        &mut self.app,
                        &mut self.state,
                        &mut self.session,
                    );
                    assert!(flow.is_continue());
                }
                self.app.gate_queue.is_empty()
            }),
            "a gated plugin call never finished"
        );
    }

    fn manager(&mut self) -> &mut crate::plugin::PluginManager {
        self.app.plugin_manager.as_mut().expect("fixture manager")
    }

    fn call(&mut self, call_id: u64, params: Value) {
        self.manager().queue_plugin_call_in_phase_for_test(
            CALLER,
            call_id,
            METHOD,
            params,
            PluginStartPhase::Starting,
        );
        self.dispatch();
    }

    fn initialized(&self) -> bool {
        self.session
            .as_ref()
            .runtime
            .settings
            .terminal_input
            .initialized_defaults
            .contains(&format!("{CALLER}/claude"))
    }

    /// 끝난 저장 수. 저장은 별도 writer 가 하므로 결과가 나올 때까지 거둔다.
    fn saves_after_settling(&mut self, expected: u64) -> u64 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let done = |core: &mut crate::app::services::AppServices| {
            crate::intent::headless::settle_settings_saves(core);
            core.file_writer_stats()
                .map_or(0, |(_, s)| s.replaced + s.failed)
        };
        let _settled =
            tasty_utils::test_wait::holds_by(deadline, || done(&mut self.app.services) >= expected);
        done(&mut self.app.services)
    }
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

fn params() -> Value {
    json!({ "app": "claude", "shift_enter_newline": true })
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

/// 회신은 설정을 적용하기 전에 call id 마다 정확히 한 번 큐에 들어가고, 그 뒤 적용·저장된다.
#[test]
fn the_reply_is_queued_once_before_the_change_is_applied() {
    let mut fx = fixture();
    let caller = Rc::new(fx.manager().attach_caller_stub_for_test(CALLER));
    let (_probe, seen) = watch_replies_at_apply(&caller);
    fx.call(4, params());
    assert_eq!(
        *seen.borrow(),
        vec![vec![(json!(4), json!({ "changed": true }), Value::Null)]],
        "exactly one success reply must be queued when the change starts to apply"
    );
    assert!(replies(&caller).is_empty(), "no second reply");
    assert!(fx.initialized());
    assert_eq!(fx.saves_after_settling(1), 1);
}

/// 회신 큐가 차 있거나 수신단이 끊겼으면 그 변경만 버린다: 회신 없음, 규칙·표지 그대로, 저장 0.
/// 같은 문맥에 이미 대기 중이던 다른 Intent 는 지금처럼 적용된다.
#[test]
fn a_reply_that_cannot_be_queued_drops_only_its_change() {
    for disconnect in [false, true] {
        let mut fx = fixture();
        let caller = fx
            .manager()
            .attach_caller_stub_with_capacity_for_test(CALLER, 1);
        // 큐의 한 자리를 먼저 채운다.
        fx.manager()
            .send_ipc_result(CALLER, 99, Some(json!({})), None, None);
        let caller = if disconnect {
            drop(caller);
            None
        } else {
            Some(caller)
        };
        let mut other = crate::ipc::window_port::IntentOutbox::default();
        other.push(crate::app::command::DomainIntent::ChangeSettings {
            change: crate::app::settings::settings_change::SettingsChange::RemoteTransfer {
                dir: None,
                max_mb: Some(4242),
            },
            done: crate::app::settings::settings_change::SettingsDone::detached("other change"),
        });
        for intent in other.into_intents() {
            fx.state.dispatch_intent(intent);
        }
        let logs = capture_logs(|| fx.call(5, params()));
        // 회신 실패 경고 한 줄로 끝난다. 버린 변경의 "적용되지 않고 버려짐" 경고는 남지 않는다.
        assert_one_reply_failure_warning(&logs, "failed to send ipc.result");
        if let Some(caller) = &caller {
            let queued = replies(caller);
            assert_eq!(queued.len(), 1, "{queued:?}");
            assert_eq!(queued[0].0, json!(99), "only the earlier reply is queued");
        }
        assert!(!fx.initialized(), "disconnect={disconnect}");
        assert!(
            fx.session
                .as_ref()
                .runtime
                .settings
                .terminal_input
                .rules
                .is_empty()
        );
        assert_eq!(
            fx.session.as_ref().runtime.settings.remote_transfer.max_mb,
            4242,
            "the intent already waiting in the same context still runs"
        );
        // 대기 중이던 다른 변경의 저장 한 번뿐이다.
        assert_eq!(fx.saves_after_settling(1), 1);
    }
}

/// 처리 전에 호출한 process 가 바뀌면 그 호출은 버려진다: 새 process 에도 회신이 없고 적용하지 않는다.
#[test]
fn a_call_from_a_replaced_process_is_neither_answered_nor_applied() {
    let mut fx = fixture();
    let _old = fx.manager().attach_caller_stub_for_test(CALLER);
    fx.manager().queue_plugin_call_in_phase_for_test(
        CALLER,
        6,
        METHOD,
        params(),
        PluginStartPhase::Starting,
    );
    let fresh = fx.manager().attach_caller_stub_for_test(CALLER);
    fx.dispatch();
    assert!(replies(&fresh).is_empty());
    assert!(!fx.initialized());
    assert_eq!(fx.saves_after_settling(0), 0);
}

/// 접수한 호출의 process 가 회신 전에 바뀌었으면 회신을 보내지 못하고 그 변경을 실행하지 않는다.
/// 경고는 바인딩이 바뀌었다는 한 줄뿐이다. 진입은 게이트 재개에서 바뀐 process 의 호출을 먼저 버리므로
/// 접수 결과를 처리하는 함수를 직접 부른다.
#[test]
fn a_reply_to_a_replaced_process_drops_its_change_with_one_warning() {
    let mut fx = fixture();
    let _old = fx.manager().attach_caller_stub_for_test(CALLER);
    fx.manager().queue_plugin_call_in_phase_for_test(
        CALLER,
        51,
        METHOD,
        params(),
        PluginStartPhase::Starting,
    );
    let call = fx
        .manager()
        .take_pending_plugin_calls()
        .pop()
        .expect("queued call");
    let fresh = fx.manager().attach_caller_stub_for_test(CALLER);
    let accepted = accepted_initialization(51);
    let logs = capture_logs(|| {
        super::run_accepted(
            &mut fx.app,
            &mut fx.state,
            &mut fx.session.borrow_mut(),
            &call,
            accepted,
        )
    });
    assert_one_reply_failure_warning(&logs, "the plugin process changed");
    assert!(replies(&fresh).is_empty());
    assert!(!fx.initialized());
    assert_eq!(fx.saves_after_settling(0), 0);
}

/// 잘못된 인자는 지금처럼 바로 인자 오류로 답하고 접수·적용·저장하지 않는다.
#[test]
fn invalid_arguments_are_answered_with_an_error_and_not_accepted() {
    let mut fx = fixture();
    let caller = fx.manager().attach_caller_stub_for_test(CALLER);
    for (id, bad) in [
        (11, json!({ "shift_enter_newline": true })),
        (12, json!({ "app": "", "shift_enter_newline": true })),
        (13, json!({ "app": "claude", "shift_enter_newline": "yes" })),
    ] {
        fx.call(id, bad);
        let got = replies(&caller);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0, json!(id));
        assert_eq!(got[0].2, json!(-32602), "{got:?}");
    }
    assert!(!fx.initialized());
    assert_eq!(fx.saves_after_settling(0), 0);
}

/// 헤드리스 플러그인 진입은 자원 지정 키를 읽지 않는다 — 없는 surface·workspace 를 실어도 받은 engine 에
/// 접수·적용한다(지금 동작).
#[test]
fn resource_keys_are_ignored_as_before() {
    let mut fx = fixture();
    let caller = fx.manager().attach_caller_stub_for_test(CALLER);
    fx.call(
        21,
        json!({ "app": "claude", "shift_enter_newline": true, "surface_id": 987654, "workspace_id": 987654 }),
    );
    assert_eq!(
        replies(&caller),
        vec![(json!(21), json!({ "changed": true }), Value::Null)]
    );
    assert!(fx.initialized());
    assert_eq!(fx.saves_after_settling(1), 1);
}

/// 시작 단계가 끝났거나(`Finished`) 끝 이벤트를 알리지 않은(`Unknown`) 플러그인의 호출은 Intent 를 만들지
/// 않고 `-32024`로 거절한다: 규칙·표지 그대로, 저장 0.
#[test]
fn calls_outside_the_start_phase_are_refused_before_any_change() {
    for (id, phase) in [
        (31, PluginStartPhase::Finished),
        (32, PluginStartPhase::Unknown),
    ] {
        let mut fx = fixture();
        let caller = fx.manager().attach_caller_stub_for_test(CALLER);
        fx.manager()
            .queue_plugin_call_in_phase_for_test(CALLER, id, METHOD, params(), phase);
        fx.dispatch();
        assert_eq!(
            replies(&caller),
            vec![(json!(id), Value::Null, json!(-32024))],
            "{phase:?}"
        );
        assert!(fx.state.take_pending_intents().is_empty(), "{phase:?}");
        assert!(!fx.initialized(), "{phase:?}");
        assert_eq!(fx.saves_after_settling(0), 0, "{phase:?}");
    }
}

/// 판정은 호출에 실린 단계로 한다: 시작 중에 받은 호출이 게이트에서 기다리는 사이 끝 이벤트가 와도
/// 접수한다. 끝 이벤트 뒤에 받은 호출은 거절한다.
#[test]
fn a_call_parked_while_starting_is_accepted_after_the_start_finishes() {
    let mut fx = fixture();
    let caller = fx.manager().attach_caller_stub_for_test(CALLER);
    fx.manager().receive_hello_for_test(CALLER, true);
    fx.manager()
        .queue_plugin_call_for_test(CALLER, 41, METHOD, params());
    for call in fx.manager().take_pending_plugin_calls() {
        let request = super::plugin_call_request(&call);
        fx.app.gate_queue.park(
            crate::app::requests_in::request_gate::Gated::Plugin {
                call,
                request,
                progress: Default::default(),
            },
            false,
        );
    }
    fx.manager().receive_start_finished_for_test(CALLER);
    fx.dispatch();
    assert_eq!(
        replies(&caller),
        vec![(json!(41), json!({ "changed": true }), Value::Null)]
    );
    assert!(fx.initialized());
    assert_eq!(fx.saves_after_settling(1), 1);

    fx.manager()
        .queue_plugin_call_for_test(CALLER, 42, METHOD, params());
    fx.dispatch();
    assert_eq!(
        replies(&caller),
        vec![(json!(42), Value::Null, json!(-32024))]
    );
    assert_eq!(fx.saves_after_settling(1), 1);
}
