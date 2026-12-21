//! 사용자 명령으로만 바꾸는 surface 공통 표시 모드(일반·최소화)를 debug에서 재현한다. 공개 진입(메뉴·단축키·CLI)은
//! 아직 없다. 상태는 휘발이고 release에는 이 진입이 없다(`docs/dev-guide/debug-ipc.md`).

#![cfg(debug_assertions)]

use super::super::require_surface_id;
use crate::core::display_mode::SurfaceDisplayMode;
use crate::runtime::engine::engine_access::EngineMut;
use crate::state::RequestContext;
use serde_json::json;
use tasty_ipc::protocol::JsonRpcResponse;

/// `debug.surface.set_display_mode`: `surface_id`와 `mode`(`normal`·`minimized`)를 받아 표시 모드 의도를 보낸다.
/// 응답의 `previous`는 요청을 받은 시점의 값이고, 새 값은 의도를 처리한 뒤 적용된다.
pub(in super::super) fn handle_set_display_mode(
    state: &mut RequestContext,
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    let Some(mode) = params
        .get("mode")
        .and_then(|v| v.as_str())
        .and_then(SurfaceDisplayMode::parse)
    else {
        return JsonRpcResponse::invalid_params(id, "'mode' must be \"normal\" or \"minimized\"");
    };
    if !engine.has_surface(surface_id) {
        return JsonRpcResponse::invalid_params(id, format!("Surface {surface_id} not found"));
    }
    let previous = engine.live.display_modes.get(surface_id);
    state.dispatch_intent(
        crate::app::command::DomainIntent::SetSurfaceDisplayMode { surface_id, mode }
            .from_agent_ipc(),
    );
    JsonRpcResponse::success(
        id,
        json!({
            "surface_id": surface_id,
            "mode": mode.as_str(),
            "previous": previous.as_str(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::command::DomainIntent;

    fn first_surface(session: &crate::runtime::engine::engine_session::EngineSession) -> u32 {
        session
            .core_state
            .workspace_at(0)
            .expect("workspace")
            .all_surface_ids()[0]
    }

    /// 모드가 실제로 바뀐 의도가 내는 다시 그리기 결과 수. gui 창만 다시 그린다.
    const REDRAW: usize = cfg!(feature = "gui") as usize;

    /// debug 진입은 의도 하나만 보내고 그 자리에서 상태를 바꾸지 않는다. 의도를 처리하면 모드가 바뀌고, 바뀐 때만
    /// 소유 창에 다시 그리기를 알린다.
    #[test]
    fn the_debug_entry_sends_one_intent_that_sets_the_mode() {
        let mut core = crate::ipc::handler::cli_entry_tests::test_core();
        let (mut state, mut session) = crate::state::tests::test_state();
        let sid = first_surface(&session);
        let mut engine = session.borrow_mut();
        let response = handle_set_display_mode(
            &mut state,
            &mut engine,
            json!(1),
            &json!({"surface_id": sid, "mode": "minimized"}),
        );
        assert_eq!(
            response.result,
            Some(json!({"surface_id": sid, "mode": "minimized", "previous": "normal"}))
        );
        assert_eq!(
            engine.live.display_modes.get(sid),
            SurfaceDisplayMode::Normal,
            "의도를 처리하기 전에는 그대로"
        );
        let mut intents = state.take_pending_intents();
        assert_eq!(intents.len(), 1);
        let crate::intent::Intent::Domain(domain) = intents.remove(0).body else {
            panic!("도메인 의도가 아니다");
        };
        assert_eq!(core.apply_live(&mut engine, domain).unwrap().len(), REDRAW);
        assert_eq!(
            engine.live.display_modes.get(sid),
            SurfaceDisplayMode::Minimized
        );
        let mut set = |mode| {
            core.apply_live(
                &mut engine,
                DomainIntent::SetSurfaceDisplayMode {
                    surface_id: sid,
                    mode,
                },
            )
            .unwrap()
            .len()
        };
        assert_eq!(
            set(SurfaceDisplayMode::Minimized),
            0,
            "같은 값은 다시 그리지 않는다"
        );
        assert_eq!(set(SurfaceDisplayMode::Normal), REDRAW);
        assert_eq!(
            engine.live.display_modes.get(sid),
            SurfaceDisplayMode::Normal
        );
    }

    /// 모르는 값·없는 surface 는 의도를 보내지 않는다. 그 사이 닫힌 surface 에 온 의도는 기록을 남기지 않는다.
    #[test]
    fn bad_requests_send_nothing_and_a_gone_surface_keeps_no_record() {
        let mut core = crate::ipc::handler::cli_entry_tests::test_core();
        let (mut state, mut session) = crate::state::tests::test_state();
        let sid = first_surface(&session);
        let mut engine = session.borrow_mut();
        for params in [
            json!({"surface_id": sid, "mode": "off"}),
            json!({"surface_id": sid}),
            json!({"surface_id": 999_999, "mode": "minimized"}),
            json!({"mode": "minimized"}),
        ] {
            let response = handle_set_display_mode(&mut state, &mut engine, json!(1), &params);
            assert_eq!(
                response.error.as_ref().map(|e| e.code),
                Some(-32602),
                "{params}"
            );
        }
        assert!(state.take_pending_intents().is_empty());
        let events = core
            .apply_live(
                &mut engine,
                DomainIntent::SetSurfaceDisplayMode {
                    surface_id: 999_999,
                    mode: SurfaceDisplayMode::Minimized,
                },
            )
            .unwrap();
        assert!(events.is_empty(), "닫힌 surface 는 다시 그리지 않는다");
        assert_eq!(
            engine.live.display_modes.get(999_999),
            SurfaceDisplayMode::Normal
        );
    }
}
