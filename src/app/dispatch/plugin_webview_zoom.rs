//! 플러그인의 `webview.set_zoom`을 모든 세션(parked 포함)에서 찾아 기록하고, 값이 바뀐 surface가 있는 창을 다시 그린다.
//! 기록 규칙(대상 확인·자르기)은 두 빌드 공용 함수 `ipc::handler::webview::set_plugin_zoom`이 정한다.

#[cfg(test)]
mod tests;

use tasty_host_plugin::manager::PendingPluginCall;
use winit::window::WindowId;

use crate::adapters::ipc::handler::webview as zoom;
use crate::app::App;
use crate::app::engine_registry::EngineRegistry;
use crate::view::ui::View as _;

impl App {
    /// 권한은 진입부 게이트에서 검사한다.
    pub(super) fn handle_ipc_webview_set_zoom(&mut self, call: &PendingPluginCall) {
        let windows: Vec<WindowId> = self.view.views.keys().copied().collect();
        let (redraw, outcome) = match zoom::parse_set_zoom(&call.params) {
            Ok((sid, value)) => {
                record_plugin_zoom(&self.engines, windows, &call.plugin_id, sid, value)
            }
            Err(rejection) => (None, Err(rejection)),
        };
        if let Some(main) = redraw
            .and_then(|wid| self.view.views.get_mut(&wid))
            .and_then(|w| w.as_main_mut())
        {
            main.mark_dirty();
        }
        let (result, error, code) = zoom::zoom_call_result(&outcome);
        if let Some(mgr) = self.plugin_manager.as_mut() {
            mgr.send_plugin_call_result(call, result, error, code);
        }
    }
}

/// 창에 붙은 세션을 `windows` 순서로 먼저 보고, 없으면 parked·대기·철거 중 세션을 본다. 돌려주는 창은 값이 바뀌었고
/// 세션이 창에 붙어 있을 때만 있다. 붙지 않은 세션은 다시 그릴 창이 없고, 다시 붙으면 다음 동기화가 기록한 값을 건다.
pub(super) fn record_plugin_zoom(
    engines: &EngineRegistry,
    windows: Vec<WindowId>,
    plugin_id: &str,
    sid: u32,
    value: Option<f64>,
) -> (
    Option<WindowId>,
    Result<zoom::ZoomRecord, zoom::ZoomRejection>,
) {
    if let Some((wid, outcome)) = engines
        .windows_in(windows.into_iter())
        .find_map(|(wid, e)| {
            zoom::set_plugin_zoom(&e, plugin_id, sid, value).map(|outcome| (wid, outcome))
        })
    {
        let changed = matches!(&outcome, Ok(record) if record.changed);
        return (changed.then_some(wid), outcome);
    }
    let outcome = engines
        .all_sessions()
        .find_map(|session| zoom::set_plugin_zoom(&session.as_ref(), plugin_id, sid, value))
        .unwrap_or_else(|| Err(zoom::zoom_target_missing(sid)));
    (None, outcome)
}
