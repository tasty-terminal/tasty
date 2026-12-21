//! Global input rules use the same settings update/save path as the settings UI.
use serde_json::{Value, json};

use crate::ipc::caller::CallerContext;
use crate::ipc::protocol::JsonRpcResponse;
use crate::ipc::window_port::IntentOutbox;
use crate::runtime::engine::engine_read::EngineRead;

/// 플러그인의 입력 기본값 초기화를 on_start 밖에서 부르면 돌려주는 도메인 오류 코드.
pub const OUTSIDE_PLUGIN_START: i32 = -32024;

/// 플러그인의 `settings.initialize_input_rule`은 호출이 실린 단계가 `Starting`(on_start 안)일 때만
/// 받는다. 그 밖(`Finished`, 끝 이벤트를 알리지 않은 `Unknown`)이면 Intent를 만들기 전에 돌려줄 거절
/// 응답이다. 다른 메서드와 플러그인이 아닌 호출자는 `None`이다. gui·headless 플러그인 진입이 게이트를
/// 지난 직후 같은 이 함수로 판정한다.
pub fn refuse_outside_plugin_start(
    method: &str,
    phase: tasty_host_plugin::start_phase::PluginStartPhase,
    caller: &CallerContext,
    id: Value,
) -> Option<JsonRpcResponse> {
    use tasty_host_plugin::start_phase::PluginStartPhase;
    if method != "settings.initialize_input_rule"
        || !matches!(caller, CallerContext::Plugin { .. })
        || phase == PluginStartPhase::Starting
    {
        return None;
    }
    Some(JsonRpcResponse::error(
        id,
        OUTSIDE_PLUGIN_START,
        "settings.initialize_input_rule is accepted from a plugin only inside on_start",
    ))
}

pub fn get(engine: &EngineRead<'_>, id: Value) -> JsonRpcResponse {
    JsonRpcResponse::success(id, json!({ "rules": engine.settings.terminal_input.rules }))
}

/// 규칙 변경을 실행 시점의 설정에 적용하고 적용·저장 뒤에 응답한다. `changed`는 실행 시점에 정한다
/// (이미 기본값을 넣은 `initialize`는 `changed:false`이며 저장하지 않는다).
///
/// 플러그인의 `initialize`는 기다리지 않고 접수한다([`accept_plugin_initialize`]). `engine`은 라우팅이
/// 고른 엔진이다.
pub fn handle_input_rule_update(
    core: &crate::app::services::AppServices,
    out: &mut IntentOutbox,
    engine: &EngineRead<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
    method: &str,
) -> JsonRpcResponse {
    use crate::app::settings::settings_change::{InputRuleOp, SettingsChange};
    let Some(app) = params.get("app").and_then(Value::as_str) else {
        return JsonRpcResponse::invalid_params(id, "'app' must be a string");
    };
    let (op, newline) = if method == "settings.remove_input_rule" {
        (InputRuleOp::Remove, false)
    } else {
        let Some(newline) = params.get("shift_enter_newline").and_then(Value::as_bool) else {
            return JsonRpcResponse::invalid_params(id, "'shift_enter_newline' must be a boolean");
        };
        let op = if method == "settings.initialize_input_rule" {
            InputRuleOp::Initialize
        } else {
            InputRuleOp::Set
        };
        // 잘못된 이름은 접수하지 않고 바로 인자 오류로 답한다.
        if let Err(error) =
            tasty_settings::terminal_input::TerminalInputSettings::default().set_rule(app, newline)
        {
            return JsonRpcResponse::invalid_params(id, error);
        }
        (op, newline)
    };
    let change = SettingsChange::InputRule {
        op,
        owner: caller.owner().to_string(),
        app: app.to_string(),
        newline,
    };
    if op == InputRuleOp::Initialize && matches!(caller, CallerContext::Plugin { .. }) {
        return accept_plugin_initialize(core, engine, id, change);
    }
    core.request_settings_change(
        id,
        change,
        |intent| out.push(intent),
        |id, changed, _settings| JsonRpcResponse::success(id, json!({ "changed": changed })),
    )
}

/// 플러그인 초기화 중 호출을 즉시 접수한다. 응답은 지금 돌려주고 설정 변경 Intent는 접수 결과에 실어
/// 둔다 — 플러그인 진입이 회신을 큐에 넣은 뒤에만 그 Intent를 실행한다. `changed`는 고른 엔진의 지금
/// 설정에 같은 적용 함수를 써서 정한다(접수 시점 판정, 반영·저장 확인이 아니다).
fn accept_plugin_initialize(
    core: &crate::app::services::AppServices,
    engine: &EngineRead<'_>,
    id: Value,
    change: crate::app::settings::settings_change::SettingsChange,
) -> JsonRpcResponse {
    use crate::app::settings::settings_change::SettingsDone;
    let mut probe = engine.settings.clone();
    let changed = match change.apply(&mut probe) {
        Ok(changed) => changed,
        Err(error) => return JsonRpcResponse::invalid_params(id, error),
    };
    let intent = crate::app::command::DomainIntent::ChangeSettings {
        change,
        done: SettingsDone::detached("accepted plugin input default"),
    };
    let response = JsonRpcResponse::success(id, json!({ "changed": changed }));
    core.memory_replies()
        .accept(crate::ipc::handler::Accepted::new(
            response.clone(),
            vec![intent],
        ));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::command::DomainIntent;
    use crate::intent::Intent;

    #[test]
    fn plugins_can_only_seed_defaults() {
        let caller = CallerContext::Plugin {
            plugin_id: "com.tasty.claude".into(),
        };
        assert!(
            caller
                .ensure_allowed("settings.initialize_input_rule")
                .is_ok()
        );
        for method in [
            "settings.set_input_rule",
            "settings.remove_input_rule",
            "settings.get_input_rules",
        ] {
            assert!(caller.ensure_allowed(method).is_err());
        }
    }

    use crate::app::settings::settings_change::test_support::{ProbeStorage, core_with, settle};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    fn update(
        core: &crate::app::services::AppServices,
        engine: &EngineRead<'_>,
        caller: &CallerContext,
        params: Value,
        method: &str,
    ) -> (JsonRpcResponse, Vec<crate::intent::DispatchedIntent>) {
        let mut out = IntentOutbox::default();
        let response =
            handle_input_rule_update(core, &mut out, engine, caller, json!(1), &params, method);
        (response, out.into_vec())
    }

    #[test]
    fn rule_updates_answer_after_the_rule_is_applied_and_saved() {
        let storage = Arc::new(ProbeStorage::default());
        let mut core = core_with(storage.clone());
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let (placeholder, intents) = update(
            &core,
            &engine.read(),
            &CallerContext::local(),
            json!({ "app": "claude", "shift_enter_newline": true }),
            "settings.set_input_rule",
        );
        assert!(
            placeholder.error.is_some(),
            "the answer waits for the result"
        );
        assert!(matches!(
            intents[0].body,
            Intent::Domain(DomainIntent::ChangeSettings { .. })
        ));
        assert!(engine.runtime.settings.terminal_input.rules.is_empty());

        let response = settle(&mut core, &mut state, &mut engine, intents);
        assert_eq!(response.result.unwrap()["changed"], true);
        assert!(
            engine
                .runtime
                .settings
                .terminal_input
                .shift_enter_newline(Some("claude.exe"))
        );
        assert_eq!(storage.saves.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn invalid_rule_values_are_answered_at_once_without_a_request() {
        let core = core_with(Arc::new(ProbeStorage::default()));
        let (_state, mut engine_session) = crate::state::tests::test_state();
        let engine = engine_session.borrow_mut();
        for params in [
            json!({}),
            json!({"app":"claude", "shift_enter_newline":"yes"}),
            json!({"app":"", "shift_enter_newline":true}),
        ] {
            let (response, intents) = update(
                &core,
                &engine.read(),
                &CallerContext::local(),
                params,
                "settings.set_input_rule",
            );
            assert_eq!(response.error.unwrap().code, -32602);
            assert!(intents.is_empty());
        }
        core.expect_no_parked_reply();
    }

    #[test]
    fn a_failed_save_is_an_error_even_though_the_rule_is_in_effect() {
        let storage = Arc::new(ProbeStorage {
            fail: true,
            ..Default::default()
        });
        let mut core = core_with(storage);
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let (_, intents) = update(
            &core,
            &engine.read(),
            &CallerContext::local(),
            json!({ "app": "claude", "shift_enter_newline": true }),
            "settings.set_input_rule",
        );
        let error = settle(&mut core, &mut state, &mut engine, intents)
            .error
            .expect("a failed save is not a success");
        assert!(error.message.contains("not saved"), "{}", error.message);
        assert_eq!(
            error.data.unwrap(),
            json!({ "applied": true, "saved": false })
        );
        assert!(
            engine
                .runtime
                .settings
                .terminal_input
                .shift_enter_newline(Some("claude"))
        );
    }

    /// 핸들러와 실행 사이에 바뀐 다른 설정을 덮지 않는다(실행 시점의 최신 설정에 적용한다).
    #[test]
    fn the_rule_lands_on_the_settings_current_when_it_runs() {
        let mut core = core_with(Arc::new(ProbeStorage::default()));
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let (_, intents) = update(
            &core,
            &engine.read(),
            &CallerContext::local(),
            json!({ "app": "claude", "shift_enter_newline": true }),
            "settings.set_input_rule",
        );
        engine.runtime.settings.general.startup_command = "changed-meanwhile".into();
        assert!(
            settle(&mut core, &mut state, &mut engine, intents)
                .error
                .is_none()
        );
        assert_eq!(
            engine.runtime.settings.general.startup_command,
            "changed-meanwhile"
        );
    }
}

#[cfg(test)]
#[path = "terminal_input/tests/accept_tests.rs"]
mod accept_tests;
