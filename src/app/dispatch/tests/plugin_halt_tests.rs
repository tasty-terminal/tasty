//! 구조 저널이 중단될 때 게이트 대기열과 저널 접수 목록에 있던 플러그인 호출이 받는 회신.
//! App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::app_level::{
    PLUGIN, app, audit_records, drain_results, finish_gates, park_external, park_external_request,
    park_plugin_call,
};
use crate::app::App;
use serde_json::{Value, json};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use tasty_memory::writer::{MemoryRequest, MemoryTicket, settle};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by_every;

const LIMIT: Duration = Duration::from_secs(30);

/// 저널에 접수하지 않는 조회·저장·선언·창 호출과 저널에 접수하는 구조 호출.
fn calls() -> Vec<(&'static str, Value)> {
    vec![
        ("workspace.list", json!({})),
        ("surface.list", json!({})),
        ("pane.list", json!({})),
        ("tree", json!({})),
        (
            "surface.meta.get",
            json!({"surface_id": 101, "key": "missing"}),
        ),
        ("surface.meta.list", json!({"surface_id": 101})),
        (
            "popup.declare",
            json!({"popup_id": "note", "decl": {"scope_kind": "surface", "size": {"width": 10, "height": 10}}}),
        ),
        (
            "banner.declare",
            json!({"banner_id": "note", "decl": {"scope_kind": "pane"}}),
        ),
        ("workspace.overview", json!({})),
        ("tab.list", json!({})),
        ("surface.screen_text", json!({"surface_id": 101})),
        ("memory.list", json!({"scope": "global"})),
        (
            "memory.put",
            json!({"scope": "global", "key": "probe", "value": "v"}),
        ),
        ("popup.show", json!({})),
        ("banner.open", json!({})),
        ("window.declare", json!({})),
        ("window.open", json!({})),
        ("settings.initialize_input_rule", json!({})),
        ("workspace.create", json!({})),
        ("tab.create", json!({"pane_id": 10, "type": "empty"})),
    ]
}

/// 중단된 저널에서는 외부 IPC가 받는 오류를 플러그인 호출도 두 스레드에서 한 번 받는다.
/// 게이트 판정 전에 거절하므로 사용량을 소비하지 않고 선언도 남기지 않는다.
#[test]
fn a_halted_journal_refuses_every_queued_plugin_call_on_either_thread() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halted_journal_refuses_every_queued_plugin_call_on_either_thread",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    app.journal.halt_for_test("injected publication failure");
    let mut wrong = Vec::new();
    for (index, (method, params)) in calls().into_iter().enumerate() {
        let call_id = index as u64 + 1;
        let external = park_external(&mut app, method);
        finish_gates(&mut app, method);
        let external = external
            .try_recv()
            .expect("the window thread answers the external request")
            .error
            .expect("halted refusal");
        assert_eq!(external.code, -32000, "{method}");
        let expected = vec![json!({
            "call_id": call_id,
            "result": null,
            "error": external.message,
            "error_code": external.code,
        })];

        park_plugin_call(&mut app, call_id, method, params.clone());
        finish_gates(&mut app, method);
        app.poll_journal_application();
        let window = drain_results(&stub);
        if window != expected {
            wrong.push(format!("window thread, {method}: {window:?}"));
        }

        park_plugin_call(&mut app, call_id, method, params);
        let behind = park_external(&mut app, method);
        let (answered, session) = app.with_native_resources(|_, _| {
            let answered = behind.recv_timeout(Duration::from_secs(10)).is_ok();
            (answered, drain_results(&stub))
        });
        if !answered || session != expected {
            wrong.push(format!(
                "session thread, {method}: external behind answered={answered}, {session:?}"
            ));
            // 막힌 호출이 다음 메서드의 결과에 섞이지 않게 한다.
            app.gate_queue = Default::default();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(app.services.gate().snapshot().judged, 0);
    let (view, _) = app.engines_mut().first_parked_session().unwrap();
    assert!(
        !view
            .tool_registry
            .is_surface_popup(&format!("{PLUGIN}/note"))
    );
}

/// 저널이 플러그인과 외부 호출자의 구조 호출을 접수한 뒤 다음 poll에서 중단되게 한다.
fn accept_before_the_halt(
    app: &mut App,
    stub: &tasty_host_plugin::manager::CallerStub,
) -> mpsc::Receiver<crate::ipc::protocol::JsonRpcResponse> {
    app.journal.queue_unowned_completion_for_test();
    park_plugin_call(app, 7, "workspace.create", json!({}));
    let external = park_external_request(
        app,
        json!({"jsonrpc":"2.0","id":8,"method":"workspace.create","params":{}}),
    );
    finish_gates(app, "workspace.create");
    assert_eq!(drain_results(stub), Vec::<Value>::new());
    assert!(external.try_recv().is_err(), "the journal accepted it");
    external
}

/// 외부 호출자가 받은 오류와 같은 플러그인 회신.
pub(super) fn halt_reply(external: crate::ipc::protocol::JsonRpcResponse) -> Value {
    let error = external.error.expect("halt error");
    json!({
        "call_id": 7,
        "result": null,
        "error": error.message,
        "error_code": error.code,
    })
}

/// 중단 전에 저널이 접수한 플러그인의 구조 호출은 중단을 발견한 스레드에서 오류를 한 번 받는다.
/// 중단된 App 루프는 접수 목록을 다시 보지 않으므로 세션 스레드가 남겨 두면 회신이 없다.
#[test]
fn a_structural_plugin_call_accepted_before_the_halt_is_answered_by_the_session_thread() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_structural_plugin_call_accepted_before_the_halt_is_answered_by_the_session_thread",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let external = accept_before_the_halt(&mut app, &stub);
    let (external, replies) = app.with_native_resources(|_, _| {
        let external = external
            .recv_timeout(LIMIT)
            .expect("the external caller learns about the halt");
        let mut replies = Vec::new();
        holds_by_every(
            Instant::now() + Duration::from_secs(5),
            Duration::from_millis(5),
            |_| {
                replies.extend(drain_results(&stub));
                !replies.is_empty()
            },
        );
        (external, replies)
    });
    assert!(app.journal.is_halted());
    assert_eq!(replies, vec![halt_reply(external)]);
    app.poll_journal_application();
    assert_eq!(drain_results(&stub), Vec::<Value>::new(), "answered once");
}

/// 자원 정리가 관측을 보류하는 동안 중단돼도 창 스레드는 접수한 호출에 답한다.
#[test]
fn a_structural_plugin_call_is_answered_when_the_halt_interrupts_a_paused_observation() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_structural_plugin_call_is_answered_when_the_halt_interrupts_a_paused_observation",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let external = accept_before_the_halt(&mut app, &stub);
    let engine = app.engines.session_ids().next().expect("parked engine");
    app.journal.pause_observation_for_test(engine);
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            app.poll_journal_application();
            app.journal.is_halted()
        }),
        "the journal never halted"
    );
    assert!(app.journal.pauses_observation());
    let external = external
        .try_recv()
        .expect("the external caller is answered");
    assert_eq!(drain_results(&stub), vec![halt_reply(external)]);
}

/// writer를 멈추는 읽기. 뒤에 넣은 게이트 요청은 놓을 때까지 실행되지 않는다.
pub(super) struct Hold {
    release: mpsc::SyncSender<()>,
    ticket: MemoryTicket,
}

impl Hold {
    pub(super) fn new(app: &App) -> Self {
        let (release, held) = mpsc::sync_channel::<()>(1);
        let held = Mutex::new(held);
        let ticket = app
            .services
            .memory_access()
            .submit(MemoryRequest::read(0, move |_| {
                if let Err(mpsc::RecvTimeoutError::Timeout) =
                    held.lock().expect("hold").recv_timeout(LIMIT)
                {
                    panic!("the test hold was never released");
                }
                Ok(())
            }))
            .expect("hold accepted");
        Self { release, ticket }
    }

    pub(super) fn release(mut self) {
        drop(self.release);
        settle(self.ticket.wait_timeout(LIMIT).expect("hold finished")).expect("hold settled");
    }
}

/// 대기열의 요청 하나를 기록 단계까지 보낸다. 돌려준 `Hold`를 놓을 때까지 기록 결과가 나오지 않는다.
pub(super) fn record_behind_a_hold(app: &mut App, park: impl FnOnce(&mut App)) -> Hold {
    let judged = app.services.gate().snapshot().judged;
    let first = Hold::new(app);
    park(app);
    app.advance_request_gates(&mut crate::app::requests_in::ipc::StepTally::default());
    let second = Hold::new(app);
    first.release();
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            app.advance_request_gates(&mut crate::app::requests_in::ipc::StepTally::default());
            app.services.gate().snapshot().judged == judged + 1
        }),
        "the request never reached the record step"
    );
    assert!(
        !app.gate_queue.is_empty(),
        "the request waits for its record"
    );
    second
}

/// 대기열의 요청 하나를 기록 단계에 세우고 `between`을 실행한 뒤 끝낸다.
fn finish_after_recording(
    app: &mut App,
    park: impl FnOnce(&mut App),
    between: impl FnOnce(&mut App),
) {
    let hold = record_behind_a_hold(app, park);
    between(app);
    hold.release();
    finish_gates(app, "recorded request");
}

/// 자원 정리의 관측 보류는 중단된 뒤에 풀리지 않는다. 보류만 있을 때는 대기열을 그대로 두고, 중단되면
/// 창 스레드가 멈춘 동안에도 세션 스레드가 대기열의 호출을 한 번씩 거절한다.
#[test]
fn a_halt_during_a_paused_observation_refuses_the_gate_queue_on_the_session_thread() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_during_a_paused_observation_refuses_the_gate_queue_on_the_session_thread",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let engine = app.engines.session_ids().next().expect("parked engine");
    app.journal.pause_observation_for_test(engine);
    park_plugin_call(&mut app, 7, "surface.list", json!({}));
    let external = park_external(&mut app, "surface.list");

    // 정리 기한이 10ms마다 세션 스레드를 깨우므로 이 동안 여러 회차가 지난다.
    let early = app.with_native_resources(|_, _| external.recv_timeout(Duration::from_millis(300)));
    assert!(early.is_err(), "answered while only paused: {early:?}");
    assert_eq!(drain_results(&stub), Vec::<Value>::new());
    assert!(!app.gate_queue.is_empty(), "the calls stay queued");
    assert_eq!(app.services.gate().snapshot().judged, 0);

    app.journal.halt_for_test("injected publication failure");
    assert!(app.journal.pauses_observation());
    let refused = app
        .with_native_resources(|_, _| external.recv_timeout(Duration::from_secs(10)))
        .expect("the session thread refuses the queue");
    assert_eq!(refused.error.as_ref().expect("refusal").code, -32000);
    assert_eq!(drain_results(&stub), vec![halt_reply(refused)]);
    finish_gates(&mut app, "refused calls");
    assert_eq!(drain_results(&stub), Vec::<Value>::new(), "answered once");
    assert!(external.try_recv().is_err(), "answered once");
    assert_eq!(app.services.gate().snapshot().judged, 0);
}

/// 중단 뒤에도 기록 결과를 기다리는 호출이 있으면 세션 스레드는 10ms 안에 다시 확인하고, 대기열이 비면
/// 깨어나지 않는다. 자원 정리의 기한이 없는 상태에서 게이트의 기한만 잰다.
#[test]
fn a_halted_session_thread_rechecks_a_recorded_call_and_then_rests() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halted_session_thread_rechecks_a_recorded_call_and_then_rests",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let hold = record_behind_a_hold(&mut app, |app| {
        park_plugin_call(app, 7, "surface.list", json!({}));
    });
    app.journal.halt_for_test("injected publication failure");
    assert!(app.journal.cleanup_poll_deadline().is_none());
    let deadline = app.session_deadline_for_test();
    assert!(!app.gate_queue.is_empty(), "the record is still missing");
    let deadline = deadline.expect("the waiting call sets a deadline");
    assert!(deadline <= Instant::now() + Duration::from_millis(10));

    hold.release();
    finish_gates(&mut app, "recorded call");
    assert_eq!(drain_results(&stub).len(), 1);
    assert_eq!(app.session_deadline_for_test(), None, "nothing to recheck");
}

/// 관측 보류 중에 중단돼도 기록 결과를 기다리던 호출은 결과가 온 뒤 거절된다.
#[test]
fn a_halt_during_a_paused_observation_refuses_a_recorded_call_after_its_record() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_during_a_paused_observation_refuses_a_recorded_call_after_its_record",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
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
    let engine = app.engines.session_ids().next().expect("parked engine");
    app.journal.pause_observation_for_test(engine);
    app.journal.halt_for_test("injected publication failure");
    let (early, refused) = app.with_native_resources(|_, _| {
        let early = external.recv_timeout(Duration::from_millis(100));
        hold.release();
        (early, external.recv_timeout(Duration::from_secs(10)))
    });
    assert!(early.is_err(), "the record is still missing: {early:?}");
    let refused = refused.expect("the session thread refuses the queue");
    assert_eq!(refused.error.as_ref().expect("refusal").code, -32000);
    assert_eq!(drain_results(&stub), vec![halt_reply(refused)]);
    assert!(app.gate_queue.is_empty());
}

const CAP: &str = "cap_halt_probe";

fn store_cap(app: &App, agent: &str, threshold: f64) {
    let cap = tasty_telemetry::CostCap {
        id: CAP.into(),
        agent: agent.into(),
        metric: "ipc_calls".into(),
        threshold,
        window: tasty_telemetry::CapWindow::Total,
        action: tasty_telemetry::CapAction::RequireApproval,
        created_at: 0,
        triggered: None,
    };
    app.services
        .memory_access()
        .run_blocking(0, move |mem| {
            mem.put(
                tasty_memory::HOST_OWNER,
                &tasty_memory::Scope::Global,
                &tasty_telemetry::cap_key(&cap.id),
                &tasty_memory::MemoryValue::Json(serde_json::to_value(&cap).expect("cap")),
                &tasty_memory::PutOpts::default(),
            )
        })
        .expect("writer")
        .expect("cap stored");
}

/// 요청 하나가 남기는 것. 앞의 셋은 기록 단계가 저장하고, 뒤의 둘은 기록 결과를 거둔 뒤 실행한다.
#[derive(Debug, PartialEq)]
struct Kept {
    calls: usize,
    cap_triggered: bool,
    throttled: u64,
    approvals: usize,
    denials: usize,
}

fn kept(app: &App, agent: &str) -> Kept {
    let agent = agent.to_owned();
    let (calls, cap_triggered, throttled) = app
        .services
        .memory_access()
        .run_blocking(0, move |mem| {
            let mut calls = 0;
            for scope in mem.scopes().expect("scopes") {
                let scope = tasty_memory::Scope::parse(&scope).expect("scope");
                calls += mem
                    .list(
                        &scope,
                        &tasty_memory::ListOpts {
                            prefix: Some("tasty.telemetry.event.".into()),
                            limit: None,
                            since: None,
                            until: None,
                            offset: None,
                        },
                    )
                    .expect("events")
                    .into_iter()
                    .filter(|entry| {
                        matches!(&entry.value, tasty_memory::MemoryValue::Json(value)
                            if value["metric"] == "ipc_calls" && value["agent"] == agent.as_str())
                    })
                    .count();
            }
            let cap = mem
                .get(&tasty_memory::Scope::Global, &tasty_telemetry::cap_key(CAP))
                .expect("cap read");
            let triggered = cap.is_some_and(|entry| {
                matches!(entry.value, tasty_memory::MemoryValue::Json(value)
                    if !value["triggered"].is_null())
            });
            let throttled = crate::app::services::ratelimit::status(mem, 0)
                .expect("limits")
                .into_iter()
                .filter(|limit| limit.agent == agent)
                .map(|limit| limit.throttled_count)
                .sum();
            (calls, triggered, throttled)
        })
        .expect("writer");
    Kept {
        calls,
        cap_triggered,
        throttled,
        approvals: app.services.approval_store.list().len(),
        denials: audit_records(app).len(),
    }
}

/// 게이트가 기록 결과를 기다리는 동안 저널이 중단되면 요청은 거절되지만 기록은 남고, 기록 뒤의
/// 승인 요청과 초과 거절의 감사 기록은 만들어지지 않는다. 대조로 중단 없는 같은 요청을 먼저 잰다.
fn halt_while_recording(
    app: &mut App,
    agent: &str,
    park: impl Fn(&mut App),
    refused: impl Fn(&mut App) -> Option<(i64, String)>,
    throttle: bool,
) {
    let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap() as u64;
    if throttle {
        // 한 건만 허용하고 시험 동안에는 보충되지 않는다.
        app.services
            .rate_limit_set(
                agent.into(),
                "ipc_calls".into(),
                1,
                86_400_000,
                Some(1),
                now,
            )
            .expect("limit");
        park(app);
        finish_gates(app, "allowed request");
        assert_eq!(refused(app), None);
        finish_after_recording(app, &park, |_| {});
        assert_eq!(refused(app).expect("throttled").0, -32010);
    } else {
        store_cap(app, agent, 1.0);
        finish_after_recording(app, &park, |_| {});
        assert_eq!(refused(app), None);
    }
    let before = kept(app, agent);
    let control = if throttle {
        Kept {
            calls: 1,
            cap_triggered: false,
            throttled: 1,
            approvals: 0,
            denials: 1,
        }
    } else {
        Kept {
            calls: 1,
            cap_triggered: true,
            throttled: 0,
            approvals: 1,
            denials: 0,
        }
    };
    assert_eq!(before, control, "without a halt");

    if !throttle {
        store_cap(app, agent, 2.0);
    }
    finish_after_recording(app, &park, |app| {
        app.journal.halt_for_test("halted while recording");
    });
    let (code, message) = refused(app).expect("refused");
    assert_eq!(code, -32000);
    assert!(message.contains("halted while recording"), "{message}");
    let halted = if throttle {
        Kept {
            throttled: 2,
            ..control
        }
    } else {
        Kept {
            calls: 2,
            ..control
        }
    };
    assert_eq!(kept(app, agent), halted, "halted while recording");
}

fn plugin_halts_while_recording(throttle: bool) {
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let agent = crate::ipc::caller::CallerContext::Plugin {
        plugin_id: PLUGIN.into(),
    }
    .agent_id()
    .as_str()
    .to_string();
    halt_while_recording(
        &mut app,
        &agent,
        |app| park_plugin_call(app, 1, "surface.list", json!({})),
        |_| {
            let replies = drain_results(&stub);
            assert_eq!(replies.len(), 1, "{replies:?}");
            let error = replies[0]["error"].as_str()?.to_owned();
            Some((replies[0]["error_code"].as_i64().expect("code"), error))
        },
        throttle,
    );
}

fn external_halts_while_recording(throttle: bool) {
    // 사용량 이벤트의 agent ID는 콜론을 받지 않는다.
    const AGENT: &str = "child-halt";
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let token = app
        .services
        .memory_access()
        .run_blocking(0, |mem| {
            tasty_ipc::session::SessionStore::new(mem, tasty_memory::HOST_OWNER)
                .issue(
                    AGENT,
                    None,
                    [tasty_plugin_manifest::Permission::SurfaceRead],
                    None,
                    1,
                )
                .map(|(token, _)| token.to_string())
        })
        .expect("writer")
        .expect("session");
    let reply = std::cell::RefCell::new(None);
    halt_while_recording(
        &mut app,
        AGENT,
        |app| {
            let rx = park_external_request(
                app,
                json!({"jsonrpc":"2.0","id":1,"method":"surface.list","params":{},"session_token":token}),
            );
            *reply.borrow_mut() = Some(rx);
        },
        |_| {
            let rx = reply.borrow_mut().take().expect("one request");
            let response = rx.try_recv().expect("answered");
            assert!(rx.try_recv().is_err(), "answered once");
            response
                .error
                .map(|error| (i64::from(error.code), error.message))
        },
        throttle,
    );
}

#[test]
fn a_halt_while_recording_a_plugin_call_keeps_usage_and_skips_the_cap_approval() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_while_recording_a_plugin_call_keeps_usage_and_skips_the_cap_approval",
    ) {
        return;
    }
    plugin_halts_while_recording(false);
}

#[test]
fn a_halt_while_recording_an_external_request_keeps_usage_and_skips_the_cap_approval() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_while_recording_an_external_request_keeps_usage_and_skips_the_cap_approval",
    ) {
        return;
    }
    external_halts_while_recording(false);
}

#[test]
fn a_halt_while_recording_a_throttled_plugin_call_skips_its_audit_record() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_while_recording_a_throttled_plugin_call_skips_its_audit_record",
    ) {
        return;
    }
    plugin_halts_while_recording(true);
}

#[test]
fn a_halt_while_recording_a_throttled_external_request_skips_its_audit_record() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halt_while_recording_a_throttled_external_request_skips_its_audit_record",
    ) {
        return;
    }
    external_halts_while_recording(true);
}

/// 저장소를 거쳐 늦게 답하는 외부 요청 하나를 끝까지 처리하고 결과를 돌려준다.
fn local_result(app: &mut App, method: &str, params: Value) -> Value {
    let rx = park_external_request(
        app,
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
    );
    finish_gates(app, method);
    let mut reply = None;
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            app.services
                .poll_memory_replies(app.plugin_manager.as_mut());
            reply = rx.try_recv().ok();
            reply.is_some()
        }),
        "{method}: no answer"
    );
    let reply = reply.expect("answered");
    assert!(reply.error.is_none(), "{method}: {:?}", reply.error);
    reply.result.expect("result")
}

/// `app_level::app`과 같되 부팅처럼 홈의 memory.db를 연다. 앞 App을 버린 뒤 다시 부르면 저장된 값을 이어받는다.
fn app_on_disk(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    memory: &std::path::Path,
) -> App {
    let store = tasty_memory::MemoryStore::open(memory).expect("memory.db");
    let mut app = App::new(
        event_loop.create_proxy(),
        None,
        Some(std::sync::Arc::new(std::sync::Mutex::new(store))),
        None,
        #[cfg(debug_assertions)]
        false,
    )
    .expect("app");
    let (state, session) = crate::state::tests::two_pane_fixture();
    app.engines.park_for_test(state, session);
    app.plugin_manager = Some(super::app_level::manager());
    app
}

/// Given 기록 뒤 중단으로 승인 요청 없이 발동만 남은 cap, When 같은 홈으로 다시 시작한다, Then 플러그인 호출은
/// cap ID가 든 -32007로 막히고 승인 요청은 없다. Local은 `cap.status`로 발동을 보고 `cap.reset`으로 푼다. 합계가 아직
/// 상한 이상이면 푼 뒤 첫 호출은 통과하면서 다시 발동하고, 이번에는 승인 요청이 생긴다.
#[test]
fn a_cap_triggered_during_a_halt_is_seen_and_reset_after_a_restart() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_cap_triggered_during_a_halt_is_seen_and_reset_after_a_restart",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let memory = tasty_utils::path::tasty_home()
        .expect("home")
        .join_local("memory.db");
    let events = crate::x11_test_loop::x11_event_loop();
    let agent = crate::ipc::caller::CallerContext::Plugin {
        plugin_id: PLUGIN.into(),
    }
    .agent_id()
    .as_str()
    .to_string();
    let call = |app: &mut App, stub: &tasty_host_plugin::manager::CallerStub, id| {
        park_plugin_call(app, id, "surface.list", json!({}));
        finish_gates(app, "surface.list");
        let replies = drain_results(stub);
        assert_eq!(replies.len(), 1, "{replies:?}");
        replies[0].clone()
    };

    let mut halted = app_on_disk(&events, &memory);
    let stub = halted
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    store_cap(&halted, &agent, 1.0);
    finish_after_recording(
        &mut halted,
        |app| park_plugin_call(app, 1, "surface.list", json!({})),
        |app| app.journal.halt_for_test("halted while recording"),
    );
    assert_eq!(drain_results(&stub)[0]["error_code"], -32000);
    let left = kept(&halted, &agent);
    assert!(left.cap_triggered);
    assert_eq!(left.approvals, 0);
    drop(stub);
    drop(halted);

    let mut app = app_on_disk(&events, &memory);
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let blocked = call(&mut app, &stub, 2);
    assert_eq!(blocked["error_code"], -32007, "{blocked}");
    assert!(blocked["error"].as_str().unwrap().contains(CAP));
    let after = kept(&app, &agent);
    assert!(after.cap_triggered);
    assert_eq!((after.approvals, after.denials), (0, 1));

    let status = local_result(&mut app, "telemetry.cap.status", json!({"agent": agent}));
    assert_eq!(status["count"], 1);
    assert_eq!(status["entries"][0]["id"], CAP);
    assert!(!status["entries"][0]["triggered"].is_null());
    let reset = local_result(&mut app, "telemetry.cap.reset", json!({"id": CAP}));
    assert_eq!(reset["reset_ids"], json!([CAP]));

    let passed = call(&mut app, &stub, 3);
    assert!(passed["error"].is_null(), "{passed}");
    let again = local_result(&mut app, "telemetry.cap.status", json!({"agent": agent}));
    assert!(!again["entries"][0]["triggered"].is_null());
    assert_eq!(app.services.approval_store.list().len(), 1);
    assert_eq!(call(&mut app, &stub, 4)["error_code"], -32007);
}
