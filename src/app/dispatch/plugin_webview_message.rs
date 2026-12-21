//! Plugin-only messages go directly to a live view. Parked sessions never retain page data.
use crate::app::{App, webview::webview_sync::resolve_webview_settings};
use crate::plugin_bridge::remote_surface::RemoteSurface;
use serde_json::{Value, json};
use tasty_host_plugin::manager::PendingPluginCall;

type Rejection = (i32, &'static str);

fn params(value: &Value) -> Result<(u32, &Value), Rejection> {
    let sid = value
        .get("surface_id")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or((-32602, "expected a surface_id"))?;
    let data = value.get("data").ok_or((-32602, "missing data"))?;
    Ok((sid, data))
}

fn authorize(caller: &str, owner: &str, authored: bool, scripts: bool) -> Result<(), Rejection> {
    if caller != owner || !authored {
        return Err((-32000, "not the document owner"));
    }
    if !scripts {
        return Err((-32000, "scripts disabled"));
    }
    Ok(())
}

impl App {
    fn send_webview_message(&self, call: &PendingPluginCall) -> Result<(), Rejection> {
        let (sid, data) = params(&call.params)?;
        for (id, engine) in self.engines.windows_in(self.view.views.keys().copied()) {
            let Some(surface) = engine.find_surface_by_id(sid) else {
                continue;
            };
            let Some(wv) = self
                .view
                .views
                .get(&id)
                .and_then(|view| view.as_main())
                .and_then(|main| main.webviews.get(&sid))
            else {
                break;
            };
            let Some(rs) = surface.as_any().downcast_ref::<RemoteSurface>() else {
                break;
            };
            if rs.html_mirror.is_some()
                || !engine
                    .runtime
                    .surface_registry
                    .get_live(surface.kind())
                    .is_some_and(|def| {
                        def.rendering
                            == crate::runtime::surfaces::surface_registry::RegisteredRendering::Webview
                    })
            {
                break;
            }
            authorize(
                &call.plugin_id,
                &rs.plugin_id,
                rs.webview_page_by_owner(),
                resolve_webview_settings(&engine, sid).javascript_enabled,
            )?;
            return wv
                .post_message(&rs.message_epoch, data)
                .map_err(|why| (-32000, why));
        }
        Err((-32000, "no live plugin WebView"))
    }
    pub(super) fn handle_webview_message(&mut self, call: &PendingPluginCall) {
        let result = self.send_webview_message(call);
        if let Some(manager) = self.plugin_manager.as_mut() {
            match result {
                Ok(()) => {
                    manager.send_plugin_call_result(call, Some(json!({"ok":true})), None, None)
                }
                Err((code, error)) => manager.send_plugin_call_result(
                    call,
                    None,
                    Some(format!("webview.post_message: {error}")),
                    Some(code),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn post_message_needs_the_author_and_effective_script_permission() {
        assert!(authorize("a", "a", true, true).is_ok());
        assert!(authorize("b", "a", true, true).is_err());
        assert!(authorize("a", "a", false, true).is_err());
        assert!(authorize("a", "a", true, false).is_err());
    }
    #[test]
    fn post_message_accepts_explicit_null_but_not_missing_data() {
        assert_eq!(
            params(&json!({"surface_id":1,"data":null})),
            Ok((1, &Value::Null))
        );
        assert!(params(&json!({"surface_id":1})).is_err());
        assert!(params(&json!({"surface_id":4294967296_u64,"data":false})).is_err());
    }
}
