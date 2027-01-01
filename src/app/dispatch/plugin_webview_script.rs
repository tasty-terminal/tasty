//! 창이 없는 세션에서도 같은 surface 등록을 유지한다.
use crate::app::{App, engine_registry::EngineRegistry};
use crate::ipc::handler::webview::script;
use tasty_host_plugin::manager::PendingPluginCall;
use winit::window::WindowId;

impl App {
    pub(super) fn handle_ipc_webview_set_script(&mut self, call: &PendingPluginCall) {
        let outcome = script::parse_set_script(&call.params).and_then(|req| {
            record_plugin_script(
                &self.engines,
                self.view.views.keys().copied(),
                &call.plugin_id,
                req,
            )
        });
        let (result, error, code) = script::script_call_result(outcome);
        if let Some(mgr) = self.plugin_manager.as_mut() {
            mgr.send_plugin_call_result(call, result, error, code);
        }
    }
}

pub(super) fn record_plugin_script<'a>(
    engines: &'a EngineRegistry,
    windows: impl Iterator<Item = WindowId> + 'a,
    plugin_id: &str,
    req: script::Request<'_>,
) -> script::Outcome {
    engines
        .windows_in(windows)
        .map(|(_, engine)| engine)
        .chain(engines.all_sessions().map(|session| session.as_ref()))
        .find_map(|engine| script::set_plugin_script(&engine, plugin_id, req))
        .unwrap_or_else(|| Err(script::script_target_missing(req.sid)))
}
