//! surface 상태 변경 이벤트를 전달한다. 닫기 큐는 dispatch_pending_surface_lifecycle이 꺼낸다.

use tasty_plugin_protocol::EventScope;
use tasty_plugin_protocol::events::payloads::{
    ImeCompositionEnd, ImeCompositionStart, SurfaceClosed, SurfaceCreated, SurfaceCreatedBy,
    SurfaceFocused, SurfaceRefreshRequested, SurfaceResized, SurfaceTitleChanged, SurfaceUnfocused,
    SurfaceZoomRequested,
};

use crate::hooks::lua::AutofireCtx;
use crate::plugin::PluginManager;

pub(in crate::app) fn emit_closed(
    mgr: &mut PluginManager,
    closed: crate::state::PendingSurfaceClosed,
) -> SurfaceClosed {
    let payload = SurfaceClosed {
        surface_id: closed.surface_id,
        kind: closed.kind.unwrap_or_default(),
        reason: super::close_reason(closed.is_user_close),
    };
    mgr.emit_host_event("surface.closed", &payload, EventScope::Surface);
    payload
}

pub(super) fn emit_focused(mgr: &mut PluginManager, surface_id: u32, prev_surface_id: Option<u32>) {
    mgr.record_surface_focus(surface_id, true);
    let payload = SurfaceFocused {
        surface_id,
        prev_surface_id,
    };
    mgr.emit_host_event("surface.focused", &payload, EventScope::Surface);
}

pub(super) fn emit_unfocused(
    mgr: &mut PluginManager,
    surface_id: u32,
    next_surface_id: Option<u32>,
) {
    mgr.record_surface_focus(surface_id, false);
    let payload = SurfaceUnfocused {
        surface_id,
        next_surface_id,
    };
    mgr.emit_host_event("surface.unfocused", &payload, EventScope::Surface);
}

pub(super) fn emit_title_changed(mgr: &mut PluginManager, surface_id: u32, title: String) {
    let payload = SurfaceTitleChanged { surface_id, title };
    mgr.emit_host_event("surface.title_changed", &payload, EventScope::Surface);
}

pub(in crate::app) fn emit_ime_start(mgr: &mut PluginManager, surface_id: u32) {
    let payload = ImeCompositionStart { surface_id };
    mgr.emit_host_event("ime.composition_start", &payload, EventScope::Surface);
}

/// 확정 문자는 싣지 않는다. raw 모드 프로그램 안의 비밀번호 입력을 일반 입력과 구별할 수 없다.
pub(in crate::app) fn emit_ime_end(mgr: &mut PluginManager, surface_id: u32) {
    let payload = ImeCompositionEnd {
        surface_id,
        committed_text: String::new(),
    };
    mgr.emit_host_event("ime.composition_end", &payload, EventScope::Surface);
}

pub(super) fn emit_resized(
    mgr: &mut PluginManager,
    surface_id: u32,
    width_px: u32,
    height_px: u32,
) {
    let payload = SurfaceResized {
        surface_id,
        width_px,
        height_px,
    };
    mgr.emit_host_event("surface.resized", &payload, EventScope::Surface);
}

pub(super) fn emit_refresh_requested(
    mgr: &mut PluginManager,
    surface_id: u32,
    kind: String,
    trigger: &'static str,
) {
    let payload = SurfaceRefreshRequested {
        surface_id,
        kind,
        trigger: trigger.to_string(),
    };
    mgr.emit_host_event("surface.refresh_requested", &payload, EventScope::Surface);
}

/// `(change, trigger)` 는 `in`·`out`·`reset` 과 `shortcut`·`palette` 다.
pub(super) fn emit_zoom_requested(
    mgr: &mut PluginManager,
    surface_id: u32,
    kind: String,
    (change, trigger): (&'static str, &'static str),
    zoom: Option<f64>,
) {
    let payload = SurfaceZoomRequested {
        surface_id,
        kind,
        change: change.to_string(),
        trigger: trigger.to_string(),
        zoom,
    };
    mgr.emit_host_event("surface.zoom_requested", &payload, EventScope::Surface);
}

#[allow(clippy::too_many_arguments)] // reason: host event payload 전체 컨텍스트
pub(super) fn emit_created(
    mgr: &mut PluginManager,
    lua: Option<&crate::hooks::lua::LuaSend<'_>>,
    autofire: AutofireCtx<'_>,
    surface_id: u32,
    kind: &'static str,
    tab_id: u32,
    pane_id: u32,
    workspace_id: u32,
    created_by_plugin: Option<String>,
) {
    let created_by = match created_by_plugin {
        Some(pid) => SurfaceCreatedBy::Agent { source_plugin: pid },
        None => SurfaceCreatedBy::User,
    };
    let payload = SurfaceCreated {
        surface_id,
        kind: kind.to_string(),
        tab_id,
        pane_id,
        workspace_id,
        created_by,
    };
    mgr.emit_host_event("surface.created", &payload, EventScope::Surface);
    crate::hooks::lua::fire(lua, autofire, "surface.create.post", &payload);
}
