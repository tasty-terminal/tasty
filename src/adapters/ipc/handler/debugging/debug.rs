//! 입력 재현과 UI 상태 조회를 위한 디버그 IPC. release에서는 모듈을 컴파일하지 않는다.

#![cfg(debug_assertions)]

use super::super::pipeline::params::{self, p_try};
use crate::runtime::engine::engine_access::EngineMut;
use serde_json::json;

use crate::state::RequestContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::require_surface_id;

pub(in super::super) fn require_input_simulation(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    id: &serde_json::Value,
) -> Result<(), JsonRpcResponse> {
    if !engine.runtime.input_simulation_enabled {
        Err(JsonRpcResponse::error(
            id.clone(),
            -32001,
            "input simulation not enabled. Launch tasty with --enable-input-simulation",
        ))
    } else {
        Ok(())
    }
}

/// Inject a mouse event into a surface's PTY as if the terminal received it.
/// Encodes as SGR mouse (mode 1006) bytes: ESC [ < Cb ; Cx ; Cy M/m
#[cfg(debug_assertions)]
pub(in super::super) fn handle_debug_inject_mouse(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if let Err(e) = require_input_simulation(&engine.as_ref(), &id) {
        return e;
    }
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    // 입력 좌표는 0부터 시작한다. SGR로 보낼 때 1을 더한다.
    let col = match p_try!(params::opt_int::<u64>(params, "col", &id)) {
        Some(c) => c,
        None => return JsonRpcResponse::invalid_params(id, "Missing 'col' parameter"),
    };
    let row = match p_try!(params::opt_int::<u64>(params, "row", &id)) {
        Some(r) => r,
        None => return JsonRpcResponse::invalid_params(id, "Missing 'row' parameter"),
    };
    // 버튼 번호: 왼쪽 0, 가운데 1, 오른쪽 2.
    let button = p_try!(params::opt_int::<u64>(params, "button", &id)).unwrap_or(0);
    let event_type = params
        .get("event_type")
        .and_then(|v| v.as_str())
        .unwrap_or("press");

    let cb = match event_type {
        "press" | "release" => button as u8,
        "move" => 32 + button as u8,
        _ => return JsonRpcResponse::invalid_params(id, "event_type must be press/release/move"),
    };
    let bytes = tasty_terminal::encode_mouse_report(
        true,
        cb,
        (col + 1) as usize,
        (row + 1) as usize,
        event_type == "release",
    );

    if let Some(terminal) = engine.find_terminal_by_id_mut(surface_id) {
        terminal.send_bytes(&bytes);
        JsonRpcResponse::success(id, json!({"sent": true}))
    } else {
        JsonRpcResponse::invalid_params(id, format!("Surface {} not found", surface_id))
    }
}

/// 호스트에 정의된 팝업 목록. 플러그인 팝업은 debug.popup.list로 조회한다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_host_popup_list(
    state: &RequestContext,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let items: Vec<_> = crate::adapters::ui::popup::defs::all_defs()
        .iter()
        .map(|def| {
            // z_seq는 플러그인 팝업과 공유하므로 두 목록의 겹침 순서를 비교할 수 있다.
            let geom = state.popups.debug_geometry(def.id);
            json!({
                "id": def.id,
                "title_key": def.title_key,
                "headless": def.decl.is_headless(),
                "close_on_outside_click": def.decl.closes_on_outside_click(),
                "decl": def.decl,
                "open_scope_kind": state
                    .popups
                    .open_scope(def.id)
                    .map(crate::adapters::ui::popup::scope_kind),
                // 범위 대상 ID. 창 범위와 닫힌 팝업은 null이다.
                "open_scope_target": state.popups.open_scope(def.id).and_then(|scope| {
                    use crate::adapters::ui::popup::PopupScope;
                    match scope {
                        PopupScope::Window => None,
                        PopupScope::Workspace(id)
                        | PopupScope::Pane(id)
                        | PopupScope::Tab(id)
                        | PopupScope::Surface(id) => Some(id),
                    }
                }),
                "open": geom.is_some(),
                // 위 범위·z·사각형은 맨 위 인스턴스 값이다. 인스턴스마다의 값은 여기에 있다.
                "instances": state.popups.debug_instances(def.id),
                "z_seq": geom.map(|(z, _)| z),
                "rect": geom.map(|(_, r)| {
                    json!({ "x": r.min.x, "y": r.min.y, "w": r.width(), "h": r.height() })
                }),
            })
        })
        .collect();
    JsonRpcResponse::success(id, json!({ "popups": items }))
}

/// 사용자 클릭 없이 호스트 팝업을 연다. 디버그 빌드에서만 허용한다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_host_popup_open(
    state: &mut RequestContext,
    engine: &crate::core::CoreState,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(popup_id) = params.get("popup_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'popup_id' parameter");
    };
    let Some(def) = crate::adapters::ui::popup::defs::find(popup_id) else {
        return JsonRpcResponse::error(id, -32602, format!("host popup '{popup_id}' not found"));
    };
    // 기본 창 범위 대신 workspace 범위를 지정해 가시성 조건을 시험한다.
    let workspace_scope = params
        .get("workspace_scope")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // surface 범위의 scrim과 여백을 시험한다. 포커스된 surface가 없으면 다른 범위로 바꾸지 않고 열지 않는다.
    let surface_scope = params
        .get("surface_scope")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let bound_surface = surface_scope
        .then(|| state.focused_surface_id(engine))
        .flatten();
    if surface_scope && bound_surface.is_none() {
        return JsonRpcResponse::error(
            id,
            -32602,
            "surface_scope requested but no surface is focused",
        );
    }
    let scope = match (workspace_scope, bound_surface) {
        (_, Some(sid)) => crate::adapters::ui::popup::PopupScope::Surface(sid),
        (true, None) => {
            crate::adapters::ui::popup::PopupScope::Workspace(state.active_workspace(engine).id)
        }
        (false, None) => tasty_model::popup_kind::PopupScope::Window,
    };
    // 인스턴스 데이터가 필요한 팝업은 정의가 debug 열기의 데이터를 정한다.
    let payload = def
        .debug_payload
        .map_or(crate::adapters::ui::popup::PopupPayload::None, |make| {
            make(state, engine, bound_surface)
        });
    let request = crate::intent::OpenRequest::new(def.id, scope)
        .centered()
        .focused()
        .with_payload(payload);
    // 사용자 조작 재현이므로 사용자 출처로 열어 포커스를 준다.
    state.dispatch_intent(
        crate::intent::UiIntent::OpenPopup(request).from_user_menu("debug.popup.open"),
    );
    JsonRpcResponse::success(
        id,
        json!({
            "opened": def.id,
            "workspace_scope": workspace_scope,
            "surface_scope": bound_surface,
        }),
    )
}

#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_host_popup_close(
    state: &mut RequestContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(popup_id) = params.get("popup_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'popup_id' parameter");
    };
    let Some(def) = crate::adapters::ui::popup::defs::find(popup_id) else {
        return JsonRpcResponse::error(id, -32602, format!("host popup '{popup_id}' not found"));
    };
    // `instance` 를 주면 그 인스턴스만 닫는다. 같은 선언의 다른 인스턴스는 그대로다.
    let Some(instance) = p_try!(params::opt_int::<u64>(params, "instance", &id)) else {
        state.dispatch_intent(crate::intent::UiIntent::ClosePopup { id: def.id }.from_agent_ipc());
        return JsonRpcResponse::success(id, json!({ "closed": def.id }));
    };
    let instance = crate::adapters::ui::popup::PopupInstanceId(instance);
    if state
        .popups
        .instance(instance)
        .is_none_or(|p| p.id != def.id)
    {
        return JsonRpcResponse::error(
            id,
            -32602,
            format!("no open instance {} of host popup '{popup_id}'", instance.0),
        );
    }
    state.dispatch_intent(
        crate::intent::UiIntent::CloseInstance {
            instance,
            reason: crate::adapters::ui::popup::PopupCloseReason::Command,
        }
        .from_agent_ipc(),
    );
    JsonRpcResponse::success(id, json!({ "closed": def.id, "instance": instance.0 }))
}

/// modifier 홀드 상태와 경과 시간을 지정한다. 생략한 키는 false이며 모두 false면 해제한다.
/// 사용자 입력을 재현하는 디버그 기능이고, 응답은 state 조회와 같은 형식이다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_modhint_hold(
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let axis = |k: &str| params.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    state.modifier_hint.update_hold(
        axis("ctrl"),
        axis("alt"),
        axis("extra"),
        axis("shift"),
        std::time::Instant::now(),
    );
    if let Some(ms) = p_try!(params::opt_int::<u64>(params, "elapsed_ms", &id)) {
        state
            .modifier_hint
            .debug_backdate(std::time::Duration::from_millis(ms));
    }
    let theme = crate::theme::theme();
    let reduced_motion = engine.runtime.settings.accessibility.reduced_motion;
    let dump = crate::adapters::ui::overlays::modifier_hint_overlay::debug_state_json(
        &state.modifier_hint,
        &engine.runtime.settings,
        &theme,
        reduced_motion,
    );
    JsonRpcResponse::success(id, dump)
}

/// draw와 같은 함수로 오버레이 상태를 계산해 반환한다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_modhint_state(
    state: &RequestContext,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let theme = crate::theme::theme();
    let reduced_motion = engine.runtime.settings.accessibility.reduced_motion;
    let dump = crate::adapters::ui::overlays::modifier_hint_overlay::debug_state_json(
        &state.modifier_hint,
        &engine.runtime.settings,
        &theme,
        reduced_motion,
    );
    JsonRpcResponse::success(id, dump)
}

/// 빌트인 배너 정의와 표시·대기 중인 배너의 상태를 반환한다.
/// rect는 egui 논리 좌표이고 content_rect는 플러그인 콘텐츠의 물리 픽셀 영역이다.
/// 호스트 배너의 content_rect는 null이다. 카드 rect는 직전 프레임 값이며 첫 프레임에는 null이다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_banner_list(
    state: &RequestContext,
    id: serde_json::Value,
) -> JsonRpcResponse {
    let defs: Vec<_> = crate::adapters::ui::notices::banner::defs::all_defs()
        .iter()
        .map(|def| {
            json!({
                "id": def.id,
                "ttl_seconds": def.decl.ttl_seconds,
                "scope_kind":def.decl.scope_kind,
            })
        })
        .collect();
    let shown: Vec<_> = state
        .banners
        .shown_banners()
        .map(|b| {
            let identity = |entry:&crate::adapters::ui::notices::banner::BannerInstance| {
                let instance_id=entry.instance_id.0;
                match &entry.content{
                    crate::adapters::ui::notices::banner::BannerContentSource::PluginMesh {plugin_id,banner_id,..}=>json!({"kind":"plugin","banner_id":banner_id,"plugin_id":plugin_id,"instance_id":instance_id}),
                    _=>json!({"kind":"host","banner_id":entry.id,"instance_id":instance_id}),
                }
            };
            let queued_instances: Vec<_> = state
                .banners
                .queued_banners(&b.scope)
                .map(identity)
                .collect();
            let queued: Vec<&str> = state
                .banners
                .queued_banners(&b.scope)
                .map(|q| q.id)
                .collect();
            let rect = state
                .banners
                .card_rect(&b.scope, &b.key())
                .map(|r| json!({ "x": r.min.x, "y": r.min.y, "w": r.width(), "h": r.height() }));
            let content_rect = match &b.content {
                crate::adapters::ui::notices::banner::BannerContentSource::PluginMesh {..} => state
                    .plugin_mesh_banner_regions
                    .iter()
                    .find(|(inst, _)| *inst == b.instance_id.0)
                    .map(|(_, r)| {
                        json!({
                            "x": r.x.value(),
                            "y": r.y.value(),
                            "w": r.width.value(),
                            "h": r.height.value(),
                        })
                    }),
                crate::adapters::ui::notices::banner::BannerContentSource::Host
                | crate::adapters::ui::notices::banner::BannerContentSource::AttachSizeSync { .. } => None,
            };
            json!({
                "id": b.id,
                "instance":identity(b),
                "queued_instances":queued_instances,
                "window_id":state.banners.owner_window,
                "scope": b.scope.to_token(),
                "remaining_seconds": b.remaining_seconds(),
                "queued": queued,
                "rect": rect,
                "content_rect": content_rect,
            })
        })
        .collect();
    JsonRpcResponse::success(
        id,
        json!({
            "defs": defs,
            "shown": shown,
            "last_closed":state.banners.last_closed.as_ref().map(|(id,scope,reason)|json!({"instance_id":id.0,"scope":scope.to_token(),"reason":reason})),
            "total_queued": state.banners.total_queued(),
            "coords": { "rect": "logical", "content_rect": "physical" },
        }),
    )
}

/// 지정 범위에 배너를 표시한다. scope는 view/workspace/pane/tab/surface 토큰이며
/// 배너 정의의 TTL을 적용한다. 사용자 동작을 재현하므로 디버그 빌드에서만 허용한다.
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_banner_show(
    state: &mut RequestContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(banner_id) = params.get("banner_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'banner_id' parameter");
    };
    let Some(scope_token) = params.get("scope").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'scope' parameter");
    };
    let Some(def) = crate::adapters::ui::notices::banner::defs::find(banner_id) else {
        return JsonRpcResponse::error(id, -32602, format!("banner '{banner_id}' not found"));
    };
    let Some(scope) = crate::adapters::ui::BannerScope::from_token(scope_token) else {
        return JsonRpcResponse::error(id, -32602, format!("invalid scope '{scope_token}'"));
    };
    let banner = crate::adapters::ui::BannerState::from_def(def, scope);
    use tasty_model::banner_kind::BannerOrigin;
    let origin = match params.get("origin").map(serde_json::Value::as_str) {
        None | Some(Some("user")) => BannerOrigin::User,
        Some(Some("agent")) => BannerOrigin::Agent,
        Some(Some("system")) => BannerOrigin::System,
        _ => return JsonRpcResponse::invalid_params(id, "origin must be user, agent or system"),
    };
    let outcome = state.banners.push_from(origin, banner);
    JsonRpcResponse::success(id, json!({ "outcome": format!("{outcome:?}") }))
}

/// `debug.banner.close` — `{ banner_id }` 로 배너를 닫는다 (표시 중이면 큐 head 승격).
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_banner_close(
    state: &mut RequestContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(banner_id) = params.get("banner_id").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'banner_id' parameter");
    };
    let Some(def) = crate::adapters::ui::notices::banner::defs::find(banner_id) else {
        return JsonRpcResponse::error(id, -32602, format!("banner '{banner_id}' not found"));
    };
    let closed = state.banners.close_by_id(def.id);
    JsonRpcResponse::success(id, json!({ "closed": closed }))
}

/// `debug.banner.set_countdown` — `{ scope, seconds }` 로 표시 중 TTL 배너의
/// 남은 시간을 강제 설정한다 (만료 직전 상태 등 시각 검증용).
#[cfg(all(debug_assertions, feature = "gui"))]
pub(in super::super) fn handle_debug_banner_set_countdown(
    state: &mut RequestContext,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(scope_token) = params.get("scope").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'scope' parameter");
    };
    let Some(seconds) = p_try!(params::opt_int::<u64>(params, "seconds", &id)) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'seconds' parameter");
    };
    let Some(scope) = crate::adapters::ui::BannerScope::from_token(scope_token) else {
        return JsonRpcResponse::error(id, -32602, format!("invalid scope '{scope_token}'"));
    };
    let applied = state.banners.set_countdown(&scope, seconds as u32);
    JsonRpcResponse::success(id, json!({ "applied": applied }))
}

/// Inject a key event into a surface's PTY.
#[cfg(debug_assertions)]
pub(in super::super) fn handle_debug_inject_key(
    engine: &mut EngineMut<'_>,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    if let Err(e) = require_input_simulation(&engine.as_ref(), &id) {
        return e;
    }
    let surface_id = match require_surface_id(params, &id) {
        Ok(sid) => sid,
        Err(e) => return e,
    };
    let bytes = match params.get("bytes").and_then(|v| v.as_str()) {
        Some(hex) => {
            let hex = hex.trim();
            let mut result = Vec::new();
            for i in (0..hex.len()).step_by(2) {
                match u8::from_str_radix(&hex[i..i.min(hex.len()).max(i + 2)], 16) {
                    Ok(b) => result.push(b),
                    Err(_) => return JsonRpcResponse::invalid_params(id, "Invalid hex in 'bytes'"),
                }
            }
            result
        }
        None => match params.get("text").and_then(|v| v.as_str()) {
            Some(t) => t.as_bytes().to_vec(),
            None => {
                return JsonRpcResponse::invalid_params(id, "Missing 'bytes' or 'text' parameter");
            }
        },
    };

    if let Some(terminal) = engine.find_terminal_by_id_mut(surface_id) {
        terminal.send_key(&String::from_utf8_lossy(&bytes));
        JsonRpcResponse::success(id, json!({"sent": true}))
    } else {
        JsonRpcResponse::invalid_params(id, format!("Surface {} not found", surface_id))
    }
}

/// 다음 프레임의 present 직전에 ms만큼 멈춰 GPU 응답 지연 감시를 시험한다.
/// 실제 드라이버의 멈춤을 재현하는 대신 이벤트 루프의 같은 위치를 지연시킨다.
/// `release_path`를 주면 그 파일이 생길 때 ms 전이라도 끝난다.
pub(in super::super) fn handle_debug_gpu_stall(
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let Some(ms) = params.get("ms").and_then(serde_json::Value::as_u64) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'ms' parameter (u64)");
    };
    let site = match params.get("site").and_then(|v| v.as_str()) {
        None | Some("present") => crate::stall_watchdog::StallSite::Present,
        Some("configure") => crate::stall_watchdog::StallSite::Configure,
        Some("readback") => crate::stall_watchdog::StallSite::Readback,
        Some("acquire") => crate::stall_watchdog::StallSite::Acquire,
        Some("window_wait") => crate::stall_watchdog::StallSite::WindowWait,
        Some(_) => return JsonRpcResponse::invalid_params(id, "unknown native stall site"),
    };
    let release = match params.get("release_path") {
        None => None,
        Some(path) => match path.as_str() {
            Some(path) => Some(std::path::PathBuf::from(path)),
            None => {
                return JsonRpcResponse::invalid_params(id, "'release_path' must be a string");
            }
        },
    };
    site.arm(ms, release);
    JsonRpcResponse::success(id, serde_json::json!({ "armed_ms": ms }))
}

#[cfg(all(test, debug_assertions, feature = "gui"))]
#[path = "tests/debug_host_popup_instance_tests.rs"]
mod host_popup_instance_tests;

#[cfg(all(test, debug_assertions, feature = "gui"))]
mod host_popup_open_tests {
    use super::handle_debug_host_popup_open;

    /// surface 범위를 요청했는데 포커스 surface 가 없으면 다른 범위로 바꾸지 않고 거절한다.
    #[test]
    fn surface_scope_without_a_focused_surface_is_refused() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let params = serde_json::json!({ "popup_id": "convert_surface", "surface_scope": true });
        let opened = handle_debug_host_popup_open(&mut state, &read, serde_json::json!(1), &params);
        assert!(opened.error.is_none(), "{opened:?}");
        state.take_pending_intents();
        let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
        let refused =
            handle_debug_host_popup_open(&mut state, &read, serde_json::json!(2), &params);
        let e = refused.error.as_ref().expect("refused");
        assert_eq!(
            (e.code, e.message.as_str()),
            (-32602, "surface_scope requested but no surface is focused")
        );
        assert!(state.take_pending_intents().is_empty());
    }
    /// Given 포커스된 surface, When 변환 팝업을 surface 범위로 debug 열기 하면, Then 정의가 정한 데이터
    /// (그 surface를 바꿀 대상으로)를 싣고 그 surface 범위로 연다.
    #[test]
    fn debug_open_of_convert_uses_the_declared_payload() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let sid = state.focused_surface_id(&read).expect("focused surface");
        let params = serde_json::json!({ "popup_id": "convert_surface", "surface_scope": true });
        let opened = handle_debug_host_popup_open(&mut state, &read, serde_json::json!(1), &params);
        assert!(opened.error.is_none(), "{opened:?}");
        let pending = state.take_pending_intents();
        let request = pending
            .iter()
            .find_map(|d| match &d.body {
                crate::intent::Intent::Ui(crate::intent::UiIntent::OpenPopup(r)) => Some(r),
                _ => None,
            })
            .expect("open request");
        assert_eq!(
            request.scope,
            tasty_model::popup_kind::PopupScope::Surface(sid)
        );
        let carried = request.payload.peek(|p| match p {
            crate::adapters::ui::popup::PopupPayload::Convert(c) => Some(c.clone()),
            _ => None,
        });
        assert_eq!(
            carried,
            Some(crate::adapters::ui::popup::convert::ConvertPayload {
                surface_id: sid,
                selected: None,
            })
        );
    }
}
