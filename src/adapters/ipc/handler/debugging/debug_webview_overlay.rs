//! native WebView 오버레이 모드의 debug 조회·강제 명령.
//!
//! backend 가 보고하는 지원 모드를 덮어써 적용 경로를 재현하므로 debug 빌드에만 둔다. 지원하지 않는
//! backend 에 `opaque` 를 강제하면 적용이 실패해 그 프레임부터 숨김으로 돌아가고 경고가 남는다
//! (docs/design/systems/webview.md).

use serde_json::{Value, json};

use crate::ipc::protocol::JsonRpcResponse;
use crate::state::RequestContext;
use crate::state::pointer::webview_overlay::{
    OverlayHostSlot, OverlayMode, OverlayPaintSource, TargetKind,
};

fn mode_name(mode: OverlayMode) -> &'static str {
    match mode {
        OverlayMode::Hide => "hide",
        OverlayMode::Opaque => "opaque",
        OverlayMode::Transparent => "transparent",
    }
}

fn source_name(source: OverlayPaintSource) -> &'static str {
    match source {
        OverlayPaintSource::MainSurface => "main_surface",
        OverlayPaintSource::OverlaySurface => "overlay_surface",
    }
}

fn host_name(slot: OverlayHostSlot) -> &'static str {
    match slot {
        OverlayHostSlot::Absent => "absent",
        OverlayHostSlot::Attached => "attached",
        OverlayHostSlot::FailedThisEpisode => "failed_this_episode",
        OverlayHostSlot::Unavailable => "unavailable",
    }
}

fn kind_name(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::HostPopup => "host_popup",
        TargetKind::PluginPopup => "plugin_popup",
        TargetKind::Dropdown => "dropdown",
    }
}

/// `debug.webview.overlay` — 마지막 동기화의 모드·대상을 돌려준다. `force` 가 있으면 다음 redraw 부터
/// backend 지원 모드를 덮어쓴다(`off` 는 덮어쓰기 해제).
pub(in super::super) fn handle_overlay(
    state: &mut RequestContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    match params.get("force").and_then(|v| v.as_str()) {
        None => {}
        Some(force) => {
            let forced = match force {
                "off" => None,
                "hide" => Some(OverlayMode::Hide),
                "opaque" => Some(OverlayMode::Opaque),
                "transparent" => Some(OverlayMode::Transparent),
                _ => {
                    return JsonRpcResponse::invalid_params(
                        id,
                        "'force' must be one of off, hide, opaque, transparent",
                    );
                }
            };
            // 응답 뒤 라우터가 이 창을 dirty 로 표시하므로 다음 redraw 에서 반영된다.
            state.webview_overlay.forced = forced;
        }
    }
    let ov = &state.webview_overlay;
    let rect = |r: egui::Rect| json!([r.min.x, r.min.y, r.width(), r.height()]);
    // 배너는 페이지를 숨기지 않고 카드 영역만 잘라 낸다. 팝업의 모드 결정과 구별한다.
    let cards = state.banners.shown_banners().filter_map(|banner| {
        let card = state.banners.card_rect(&banner.scope, &banner.key())?;
        Some(json!({
            "kind": "banner",
            "instance_id": banner.instance_id.0,
            "rect": rect(card),
            "scrim": null,
            "clip_only": true,
        }))
    });
    JsonRpcResponse::success(
        id,
        json!({
            "mode": mode_name(ov.mode),
            "paint_source": source_name(ov.paint_source),
            "forced": ov.forced.map(mode_name),
            "applied": ov.applied,
            "failed": ov.health.failed(),
            "host": host_name(ov.host),
            "targets": ov.targets.iter().map(|t| json!({
                "kind": kind_name(t.kind),
                "rect": rect(t.rect),
                "scrim": t.scrim.map(rect),
            })).chain(cards).collect::<Vec<_>>(),
            "pages": ov.pages.iter().map(|r| rect(*r)).collect::<Vec<_>>(),
            "planned_pages": ov.planned_pages.iter().map(|r| rect(*r)).collect::<Vec<_>>(),
            "painted": ov.painted.as_ref().map(|p| json!({
                "mode": mode_name(p.mode),
                "source": source_name(p.source),
                "pages": p.pages.iter().map(|r| rect(*r)).collect::<Vec<_>>(),
                "surface_size": p.surface_size,
            })),
        }),
    )
}
