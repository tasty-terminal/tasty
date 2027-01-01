//! 플러그인 전용 호출이다. GUI와 헤드리스에서 같은 인자·대상 검사를 거친다.
use crate::plugin_bridge::remote_surface::RemoteSurface;
use crate::runtime::engine::engine_access::EngineRef;
use crate::runtime::surfaces::surface_registry::RegisteredRendering;
use serde_json::Value;
use tasty_plugin_protocol::webview_script::valid_script_name;

type Rejection = (i32, String);
pub(crate) type Outcome = Result<Value, Rejection>;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Request<'a> {
    pub(crate) sid: u32,
    name: &'a str,
    source: Option<&'a str>,
}

pub(crate) fn parse_set_script(params: &Value) -> Result<Request<'_>, Rejection> {
    let invalid = |field: &str| {
        (
            -32602,
            format!("webview.set_script: invalid or missing '{field}'"),
        )
    };
    let sid = super::super::pipeline::params::read_u32(params, "surface_id")
        .map_err(|message| (-32602, format!("webview.set_script: {message}")))?
        .ok_or_else(|| invalid("surface_id"))?;
    let name = params["name"]
        .as_str()
        .filter(|s| valid_script_name(s))
        .ok_or_else(|| invalid("name"))?;
    let source = match params.get("source") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) => None,
        _ => return Err(invalid("source")),
    };
    Ok(Request { sid, name, source })
}

fn reject(message: &str) -> Rejection {
    (-32000, format!("webview.set_script: {message}"))
}

pub(crate) fn script_target_missing(sid: u32) -> Rejection {
    reject(&format!("surface {sid} not found"))
}

pub(crate) fn set_plugin_script(
    engine: &EngineRef<'_>,
    plugin_id: &str,
    request: Request<'_>,
) -> Option<Outcome> {
    let surface = engine.find_surface_by_id(request.sid)?;
    let webview = engine
        .runtime
        .surface_registry
        .get_live(surface.kind())
        .is_some_and(|def| {
            def.rendering == RegisteredRendering::Webview
                && def.source.plugin_id() == Some(plugin_id)
                && !def.capabilities.script_gate
                && !def.capabilities.address_band
        });
    let Some(remote) = surface
        .as_any()
        .downcast_ref::<RemoteSurface>()
        .filter(|rs| {
            webview
                && rs.plugin_id == plugin_id
                && rs.html_mirror.is_none()
                && !rs.capabilities.script_gate
                && !rs.capabilities.address_band
        })
    else {
        return Some(Err(reject("expected an owned plugin HTML WebView")));
    };
    Some(apply(remote, request))
}

#[cfg(all(feature = "gui", any(windows, test)))]
fn register(remote: &RemoteSurface, request: Request<'_>) -> Outcome {
    let scripts = &remote.webview_scripts;
    match request.source {
        Some(source) => scripts
            .set(request.name, source)
            .map(|entry| serde_json::json!(entry))
            .map_err(reject),
        None => Ok(serde_json::json!({"removed": scripts.remove(request.name)})),
    }
}

fn apply(remote: &RemoteSurface, request: Request<'_>) -> Outcome {
    #[cfg(all(windows, feature = "gui"))]
    {
        register(remote, request)
    }
    #[cfg(not(all(windows, feature = "gui")))]
    {
        // 미지원 빌드에서는 대상과 입력만 검사하고 등록 표를 만들지 않는다.
        let _ = (remote, request.name, request.source);
        Err(reject("not supported on this host"))
    }
}

pub(crate) fn script_call_result(outcome: Outcome) -> (Option<Value>, Option<String>, Option<i32>) {
    match outcome {
        Ok(result) => (Some(result), None, None),
        Err((code, message)) => (None, Some(message), Some(code)),
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::super::tests::{fixture, remote_surface};
    use super::*;
    use serde_json::json;

    const OWNER: &str = "com.tasty.markdown";

    #[test]
    fn set_script_rejects_bad_params() {
        for value in [
            json!({"name":"a","source":"ok"}),
            json!({"surface_id":"1","name":"a","source":"ok"}),
            json!({"surface_id":4294967296_u64,"name":"a","source":null}),
            json!({"surface_id":1,"source":null}),
            json!({"surface_id":1,"name":5,"source":"ok"}),
            json!({"surface_id":1,"name":"../a","source":"ok"}),
            json!({"surface_id":1,"name":"a"}),
            json!({"surface_id":1,"name":"a","source":false}),
        ] {
            assert_eq!(parse_set_script(&value).unwrap_err().0, -32602);
        }
    }

    #[test]
    fn set_script_requires_the_owner_and_an_eligible_webview() {
        let (_, mut session) = fixture(1, false);
        let params = json!({"surface_id":2,"name":"a.js","source":"ok"});
        let req = parse_set_script(&params).unwrap();
        let engine = session.as_ref();
        assert!(set_plugin_script(&engine, OWNER, Request { sid: 99, ..req }).is_none());
        assert_eq!(script_target_missing(99).0, -32000);
        let denied = reject("expected an owned plugin HTML WebView");
        assert_eq!(
            set_plugin_script(&engine, OWNER, Request { sid: 1, ..req }),
            Some(Err(denied.clone()))
        );
        assert_eq!(
            set_plugin_script(&engine, "other", req),
            Some(Err(denied.clone()))
        );
        let outcome = set_plugin_script(&engine, OWNER, req).unwrap();
        let remote = remote_surface(&engine, 2);
        if cfg!(windows) {
            assert_eq!(outcome.unwrap()["bytes"], 2);
        } else {
            assert_eq!(
                outcome,
                Err((
                    -32000,
                    "webview.set_script: not supported on this host".into()
                ))
            );
            assert!(remote.webview_scripts.is_empty());
        }
        let registered = register(remote, req).unwrap();
        assert_eq!(registered["bytes"], 2);
        assert!(
            registered["url"]
                .as_str()
                .unwrap()
                .starts_with("http://r2-")
        );
        let removal = json!({"surface_id":2,"name":"a.js","source":null});
        for removed in [true, false] {
            assert_eq!(
                register(remote, parse_set_script(&removal).unwrap()).unwrap(),
                json!({"removed":removed})
            );
        }
        for role in ["mirror", "gate", "address"] {
            let mut surface = RemoteSurface::new(2, "markdown", OWNER.into(), "doc".into());
            surface.capabilities.script_gate = role == "gate";
            surface.capabilities.address_band = role == "address";
            if role == "mirror" {
                let (sender, _frames) = tasty_remote::connection::channel();
                surface.html_mirror = Some(std::sync::Arc::new(std::sync::Mutex::new(
                    tasty_remote::html_mirror::HtmlMirror::new(7, 9, sender.epoch()),
                )));
            }
            session.install_surface_object(2, Box::new(surface));
            assert_eq!(
                set_plugin_script(&session.as_ref(), OWNER, req),
                Some(Err(denied.clone())),
                "{role}"
            );
        }
    }
}
