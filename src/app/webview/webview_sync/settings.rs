//! 보이는 웹뷰에만 배율과 색 구성을 갱신한다. 보안 설정은 표시 여부와 관계없이 적용한다.
use super::*;

/// 살아있는 webview 마다 현재 설정을 해석해, 마지막 적용값과 다를 때만 backend 에 재적용한다
/// (변경 없으면 backend 호출 0 — 매 프레임 호출 회피).
pub(super) fn reapply_changed_settings(
    view: &mut MainView,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    revealed: &[u32],
) {
    for (&sid, wv) in &view.webviews {
        let desired = resolve_webview_settings(engine, sid);
        let previous = view.webview_applied_settings.get(&sid).copied();
        let next = desired.for_visibility(previous, revealed.contains(&sid));
        if previous != Some(next) {
            tracing::debug!("WebView surface {sid}: requesting settings {next:?}");
            next.apply_changes(wv, previous);
            view.webview_applied_settings.insert(sid, next);
        }
    }
}

/// surface kind를 등록한 plugin의 WebView 설정을 읽는다. 기본값은 그 plugin의 선언을 따른다.
/// 소유 plugin이 `webview.set_zoom`으로 든 배율이 있으면 배율만 그 값이 설정 값보다 앞선다.
/// 생성·재동기화와 `surface.zoom_requested`의 `zoom`이 이 함수 하나로 배율을 정한다.
/// html의 문서 단위 스크립트 허용은 이 값을 전역 sandbox로 받아 backend 게이트가 적용한다(docs/surfaces/html/index.md).
pub(crate) fn resolve_webview_settings(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    surface_id: u32,
) -> crate::webview::HtmlWebViewSettings {
    let surface = engine.find_surface_by_id(surface_id);
    let source = surface.map(|s| s.kind()).and_then(
        crate::runtime::surfaces::surface_registry::webview_kind::webview_settings_source,
    );
    let mut settings =
        crate::webview::HtmlWebViewSettings::resolve(source.as_ref(), &engine.runtime.settings);
    if let Some(zoom) = surface
        .and_then(|s| {
            s.as_any()
                .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
        })
        .and_then(|remote| remote.plugin_zoom())
    {
        settings.zoom_percent = zoom;
    }
    settings
}
