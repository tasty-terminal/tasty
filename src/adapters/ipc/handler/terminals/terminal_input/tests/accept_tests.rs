//! 플러그인 `initialize`의 즉시 접수 — 회신(접수 시점 `changed`)과 적용(실어 둔 Intent)을 나눠 잰다.
//! 접수 경로에는 미룬 응답이 없으므로 `settle`을 쓰지 않는다.

use super::*;
use crate::app::command::DomainIntent;
use crate::app::settings::settings_change::test_support::{ProbeStorage, capture_logs, core_with};
use crate::intent::Intent;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const METHOD: &str = "settings.initialize_input_rule";

fn plugin() -> CallerContext {
    CallerContext::Plugin {
        plugin_id: "com.tasty.claude".into(),
    }
}

fn params() -> Value {
    json!({ "app": "claude", "shift_enter_newline": true })
}

/// 처리 함수를 플러그인 호출자로 부르고 (응답, 요청 outbox 의 Intent 수, 접수 결과)를 돌려준다.
fn accept(
    core: &crate::app::services::AppServices,
    engine: &EngineRead<'_>,
    params: Value,
) -> (JsonRpcResponse, usize, crate::ipc::handler::Accepted) {
    let mut out = IntentOutbox::default();
    let response =
        handle_input_rule_update(core, &mut out, engine, &plugin(), json!(1), &params, METHOD);
    let accepted = core
        .memory_replies()
        .take_accepted()
        .expect("a plugin initialization is accepted");
    (response, out.into_vec().len(), accepted)
}

fn apply(
    core: &mut crate::app::services::AppServices,
    state: &mut crate::state::RequestContext,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    accepted: crate::ipc::handler::Accepted,
) {
    for intent in accepted.into_intents() {
        crate::intent::headless::apply_one_for_test(core, state, engine, intent);
    }
}

fn changed(response: &JsonRpcResponse) -> Value {
    response.result.as_ref().expect("a success reply")["changed"].clone()
}

fn initialized(engine: &crate::runtime::engine::engine_access::EngineMut<'_>) -> bool {
    engine
        .runtime
        .settings
        .terminal_input
        .initialized_defaults
        .contains("com.tasty.claude/claude")
}

/// 회신은 실행 전에 나오고 `changed`는 접수 시점 설정의 표지로 정한다. Intent는 접수 결과에만 있다.
#[test]
fn the_reply_comes_before_the_change_runs_and_holds_the_intent_aside() {
    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();

    let (response, outbox, accepted) = accept(&core, &engine.read(), params());
    assert_eq!(changed(&response), true);
    assert_eq!(outbox, 0, "the request outbox must not carry the change");
    assert!(state.pending_intents.is_empty());
    assert_eq!(accepted.response.result, response.result);
    let intents = accepted.into_intents();
    assert_eq!(intents.len(), 1);
    assert!(matches!(
        intents[0].body,
        Intent::Domain(DomainIntent::ChangeSettings { .. })
    ));
    assert!(!initialized(&engine), "nothing is applied at the reply");
    assert_eq!(storage.saves.load(Ordering::SeqCst), 0);

    for intent in intents {
        crate::intent::headless::apply_one_for_test(&mut core, &mut state, &mut engine, intent);
    }
    assert!(initialized(&engine));
    assert!(
        engine
            .runtime
            .settings
            .terminal_input
            .shift_enter_newline(Some("claude"))
    );
    assert_eq!(storage.saves.load(Ordering::SeqCst), 1);
    core.expect_no_parked_reply();
}

/// 사용자 `claude` 규칙이 이미 있어도 표지가 처음이면 `changed:true`이고 규칙은 그대로다. 표지가 있으면
/// `false`이고, 접수와 실행 사이에 표지가 유지되므로 저장하지 않는다.
#[test]
fn changed_follows_the_marker_at_acceptance() {
    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    engine
        .runtime
        .settings
        .terminal_input
        .set_rule("claude", false)
        .unwrap();

    let (response, _, accepted) = accept(&core, &engine.read(), params());
    assert_eq!(changed(&response), true);
    apply(&mut core, &mut state, &mut engine, accepted);
    assert!(initialized(&engine));
    assert!(
        !engine
            .runtime
            .settings
            .terminal_input
            .shift_enter_newline(Some("claude")),
        "the user's own rule is kept"
    );
    assert_eq!(storage.saves.load(Ordering::SeqCst), 1);

    let (response, _, accepted) = accept(&core, &engine.read(), params());
    assert_eq!(changed(&response), false);
    apply(&mut core, &mut state, &mut engine, accepted);
    assert_eq!(storage.saves.load(Ordering::SeqCst), 1);
}

/// 앞 접수가 아직 적용되지 않았으면 둘 다 `changed:true`를 받는다. 실제 적용·저장은 한 번이다.
#[test]
fn two_acceptances_before_either_runs_both_report_changed_but_save_once() {
    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let (first, _, first_accepted) = accept(&core, &engine.read(), params());
    let (second, _, second_accepted) = accept(&core, &engine.read(), params());
    assert_eq!(
        (changed(&first), changed(&second)),
        (json!(true), json!(true))
    );
    apply(&mut core, &mut state, &mut engine, first_accepted);
    apply(&mut core, &mut state, &mut engine, second_accepted);
    assert!(initialized(&engine));
    assert_eq!(storage.saves.load(Ordering::SeqCst), 1);
}

/// 요청의 `owner`는 무시하고 인증된 플러그인으로 표지를 남긴다. 사용자가 규칙을 지운 뒤 다시 접수해도
/// 규칙을 되살리지 않고 저장도 더 하지 않는다.
#[test]
fn plugin_initialization_uses_authenticated_owner_and_does_not_reapply() {
    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let spoofed = json!({"app":"claude", "shift_enter_newline":true, "owner":"spoof"});
    let (response, _, accepted) = accept(&core, &engine.read(), spoofed.clone());
    assert_eq!(changed(&response), true);
    apply(&mut core, &mut state, &mut engine, accepted);
    assert!(initialized(&engine));
    assert!(
        !engine
            .runtime
            .settings
            .terminal_input
            .initialized_defaults
            .iter()
            .any(|key| key.starts_with("spoof/"))
    );
    engine.runtime.settings.terminal_input.remove_rule("claude");
    let (response, _, accepted) = accept(&core, &engine.read(), spoofed);
    assert_eq!(changed(&response), false);
    apply(&mut core, &mut state, &mut engine, accepted);
    assert!(
        !engine
            .runtime
            .settings
            .terminal_input
            .shift_enter_newline(Some("claude")),
        "a removed rule is not restored"
    );
    assert_eq!(
        storage.saves.load(Ordering::SeqCst),
        1,
        "an unchanged initialization is not saved"
    );
}

/// 실행 설정 검사의 거절은 이미 보낸 회신을 바꾸지 않고 경고 한 줄로 남는다. 설정·저장은 그대로다.
#[test]
fn a_rejection_when_the_change_runs_leaves_one_warning() {
    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let (response, _, accepted) = accept(&core, &engine.read(), params());
    assert_eq!(changed(&response), true);
    // 접수 뒤 실행 전에 다른 경로가 실행 설정을 검사에 걸리는 값으로 바꿨다.
    engine.runtime.settings.task_pipeline.report_append_bytes = 0;
    let logs = capture_logs(|| apply(&mut core, &mut state, &mut engine, accepted));
    assert_eq!(
        logs.matches("accepted plugin input default was not applied")
            .count(),
        1,
        "{logs}"
    );
    assert!(!initialized(&engine));
    assert_eq!(storage.saves.load(Ordering::SeqCst), 0);
}

/// 받는 쪽 없는 결과: 버려지거나 밀리면 경고 한 줄. 적용·저장 결과와, admission 실패처럼 그 자리에서
/// 이미 로그를 남긴 거절은 다시 남기지 않는다.
#[test]
fn a_detached_result_warns_only_where_nothing_else_logs() {
    use crate::app::settings::settings_change::{SettingsDone, SettingsOutcome};
    let what = "accepted plugin input default";
    let logs = capture_logs(|| drop(SettingsDone::detached(what)));
    assert_eq!(
        logs.matches("was dropped without being applied").count(),
        1,
        "{logs}"
    );
    let logs = capture_logs(|| SettingsDone::detached(what).finish(SettingsOutcome::Superseded));
    assert_eq!(logs.matches("was superseded").count(), 1, "{logs}");
    let logs = capture_logs(|| {
        let done = SettingsDone::detached(what);
        let copy = done.clone();
        done.finish(SettingsOutcome::Rejected("admission failed".into()));
        drop(copy);
        SettingsDone::detached(what).finish(SettingsOutcome::unchanged(Default::default()));
        SettingsDone::detached(what).finish(SettingsOutcome::Applied {
            changed: true,
            saved: Err("config.toml is not writable".into()),
            settings: Default::default(),
        });
    });
    assert!(!logs.contains(what), "{logs}");
}

/// 운영 file writer 의 저장 실패는 writer 가 기록하고(실패 수), 접수 경로는 새 경고를 더하지 않는다.
/// 메모리에는 적용된다.
#[test]
fn a_save_failure_is_left_to_the_file_writer() {
    let storage = Arc::new(ProbeStorage {
        fail: true,
        ..Default::default()
    });
    let writer = crate::app::files::file_writer::start(
        storage.clone(),
        tasty_utils::batch_writer::Limits::default(),
        Arc::new(tasty_utils::batch_writer::SystemClock),
        Arc::new(|| {}),
    )
    .expect("file writer");
    let mut core = crate::ipc::handler::cli_entry_tests::test_core_builder()
        .with_file_writer(writer)
        .with_settings_storage(storage.clone())
        .build()
        .expect("test AppServices");
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let (response, _, accepted) = accept(&core, &engine.read(), params());
    assert_eq!(changed(&response), true);
    let logs = capture_logs(|| {
        apply(&mut core, &mut state, &mut engine, accepted);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                crate::intent::headless::settle_settings_saves(&mut core);
                core.file_writer_stats().unwrap().1.failed != 0
            }),
            "the writer did not record the failed save"
        );
        crate::intent::headless::settle_settings_saves(&mut core);
    });
    assert_eq!(core.file_writer_stats().unwrap().1.failed, 1);
    assert_eq!(storage.saves.load(Ordering::SeqCst), 1);
    assert!(!logs.contains("accepted plugin input default"), "{logs}");
    assert!(initialized(&engine), "applied to memory although not saved");
}

/// Local·Agent 호출자의 `initialize`는 접수하지 않는다 — 지금처럼 결과를 기다리는 자리표시 응답이다.
#[test]
fn other_callers_still_wait_for_the_result() {
    let core = core_with(Arc::new(ProbeStorage::default()));
    let (_state, mut engine_session) = crate::state::tests::test_state();
    let engine = engine_session.borrow_mut();
    for caller in [
        CallerContext::local(),
        CallerContext::Agent {
            agent_id: "a".into(),
            permissions: Arc::new(std::collections::HashSet::new()),
        },
    ] {
        let mut out = IntentOutbox::default();
        let response = handle_input_rule_update(
            &core,
            &mut out,
            &engine.read(),
            &caller,
            json!(1),
            &params(),
            METHOD,
        );
        assert!(
            response.error.is_some(),
            "a placeholder waits for the result"
        );
        assert_eq!(out.into_vec().len(), 1);
        assert!(core.memory_replies().take_accepted().is_none());
        assert!(core.memory_replies().take_parked().is_some());
    }
}

/// S6: 권한 게이트를 지나는 진입에서 Local과 `ui.settings_page` Agent는 지금처럼 적용·저장 뒤에
/// 응답하고, 권한 없는 Agent는 지금처럼 권한 오류다.
#[test]
fn local_and_permitted_agents_are_answered_after_the_save_through_the_gate() {
    use tasty_plugin_manifest::Permission;
    let _home = crate::test_support::TastyHomeGuard::new();
    let agent = |permissions: &[Permission]| CallerContext::Agent {
        agent_id: "s6-agent".into(),
        permissions: Arc::new(permissions.iter().cloned().collect()),
    };
    for caller in [CallerContext::local(), agent(&[Permission::UiSettingsPage])] {
        let storage = Arc::new(ProbeStorage::default());
        let mut core = core_with(storage.clone());
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let req =
            crate::ipc::handler::pipeline::deferred::tests::make_request(1, METHOD, params(), None);
        let checked =
            crate::ipc::handler::check_request(&mut core, &mut state, &mut engine, &req, &caller)
                .unwrap_or_else(|r| panic!("{caller:?} passes the gate: {r:?}"));
        let handled = crate::ipc::handler::handle_checked_request(
            &mut core,
            &mut state,
            &mut engine,
            &checked,
        );
        assert!(
            matches!(handled, crate::ipc::handler::Handled::Later(_)),
            "{caller:?} waits for the result"
        );
        assert!(core.memory_replies().take_accepted().is_none());
        assert_eq!(storage.saves.load(Ordering::SeqCst), 0, "nothing saved yet");
        for intent in state.take_pending_intents() {
            crate::intent::headless::apply_one_for_test(&mut core, &mut state, &mut engine, intent);
        }
        // 적용·저장이 끝났으므로 미룬 응답이 바로 나온다.
        let response = handled.wait(&core);
        assert_eq!(changed(&response), json!(true), "{caller:?}: {response:?}");
        assert_eq!(storage.saves.load(Ordering::SeqCst), 1, "{caller:?}");
    }

    let storage = Arc::new(ProbeStorage::default());
    let mut core = core_with(storage.clone());
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let req =
        crate::ipc::handler::pipeline::deferred::tests::make_request(1, METHOD, params(), None);
    let Err(denied) =
        crate::ipc::handler::check_request(&mut core, &mut state, &mut engine, &req, &agent(&[]))
    else {
        panic!("an agent without ui.settings_page is stopped at the gate");
    };
    assert_eq!(denied.error.expect("an error").code, -32001);
    // 게이트의 승인 요청 흐름이 넣는 Intent 는 지금 동작이다. 설정 변경은 없다.
    let changes = state
        .take_pending_intents()
        .into_iter()
        .filter(|intent| {
            matches!(
                intent.body,
                Intent::Domain(DomainIntent::ChangeSettings { .. })
            )
        })
        .count();
    assert_eq!(changes, 0);
    assert_eq!(storage.saves.load(Ordering::SeqCst), 0);
}

/// 단계 판정은 플러그인의 `initialize_input_rule`에만 걸린다. Local·Agent 와 다른 메서드는 단계와 상관없다.
#[test]
fn only_plugin_initialization_outside_the_start_phase_is_refused() {
    use tasty_host_plugin::start_phase::PluginStartPhase::{Finished, Starting, Unknown};
    let agent = CallerContext::Agent {
        agent_id: "a".into(),
        permissions: Arc::new(std::collections::HashSet::new()),
    };
    for phase in [Starting, Finished, Unknown] {
        let refused = refuse_outside_plugin_start(METHOD, phase, &plugin(), json!(1));
        assert_eq!(
            refused.map(|r| r.error.expect("an error").code),
            (phase != Starting).then_some(OUTSIDE_PLUGIN_START),
            "{phase:?}"
        );
        for caller in [CallerContext::local(), agent.clone()] {
            assert!(refuse_outside_plugin_start(METHOD, phase, &caller, json!(1)).is_none());
        }
        assert!(
            refuse_outside_plugin_start("settings.set_input_rule", phase, &plugin(), json!(1))
                .is_none()
        );
    }
}
