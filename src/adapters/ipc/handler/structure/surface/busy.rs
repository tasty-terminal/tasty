//! Explicit busy reports are independent of foreground process detection.
use crate::model::{Surface, TerminalSurface};
use crate::plugin_bridge::remote_surface::RemoteSurface;
use crate::runtime::{
    engine::engine_access::EngineMut, surfaces::egui_mesh_surface::EguiMeshSurface,
};
use serde_json::{Value, json};
use tasty_ipc::{caller::CallerContext, protocol::JsonRpcResponse};

fn authorize(surface: &dyn Surface, plugin: Option<&str>) -> Result<(), &'static str> {
    let object = surface.as_any();
    if object.is::<TerminalSurface>() {
        return Ok(());
    }
    let owner = object
        .downcast_ref::<RemoteSurface>()
        .map(|s| s.plugin_id.as_str())
        .or_else(|| {
            object
                .downcast_ref::<EguiMeshSurface>()
                .map(|s| s.plugin_id.as_str())
        })
        .ok_or("surface.set_busy: unsupported surface")?;
    if plugin != Some(owner) {
        return Err("surface.set_busy: only the owning plugin may report busy");
    }
    Ok(())
}

pub(crate) fn handle(
    engine: &mut EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let sid = match super::require_surface_id(params, &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(busy) = params.get("busy").and_then(Value::as_bool) else {
        return JsonRpcResponse::invalid_params(id, "surface.set_busy: busy must be a boolean");
    };
    if engine.is_mirror_surface(sid) {
        return JsonRpcResponse::invalid_params(id, "surface.set_busy: remote mirror is read-only");
    }
    let Some(surface) = engine.find_surface_by_id(sid) else {
        return JsonRpcResponse::invalid_params(id, "surface.set_busy: no live surface");
    };
    let plugin = match caller {
        CallerContext::Plugin { plugin_id } => Some(plugin_id.as_str()),
        _ => None,
    };
    if let Err(message) = authorize(surface, plugin) {
        return JsonRpcResponse::invalid_params(id, message);
    }
    engine
        .live
        .busy_reports
        .set(sid, plugin.map(str::to_owned), busy);
    JsonRpcResponse::success(
        id,
        json!({"surface_id":sid,"busy":engine.read().is_surface_busy(sid)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(name: &str) -> CallerContext {
        CallerContext::Plugin {
            plugin_id: name.into(),
        }
    }

    fn report(
        engine: &mut EngineMut<'_>,
        sid: u32,
        caller: &CallerContext,
        busy: bool,
    ) -> JsonRpcResponse {
        handle(
            engine,
            caller,
            json!(1),
            &json!({"surface_id":sid,"busy":busy}),
        )
    }

    #[test]
    fn terminal_reports_survive_polling_and_each_source_releases_only_its_vote() {
        let (state, mut session) = crate::state::tests::test_state();
        let mut e = session.borrow_mut();
        let sid = state.focused_surface_id(&e).unwrap();
        let local = CallerContext::local();
        let a = plugin("a");
        let b = plugin("b");
        for caller in [&a, &b, &local, &local] {
            assert_eq!(
                report(&mut e, sid, caller, true).result.unwrap()["busy"],
                true
            );
        }
        assert!(e.refresh_busy_surfaces());
        assert_eq!(e.read().busy_count(&[sid]), 1);
        assert_eq!(
            report(&mut e, sid, &local, false).result.unwrap()["busy"],
            true
        );
        e.live.busy_reports.retain_plugins(|id| id != "a");
        assert!(e.read().is_surface_busy(sid));
        e.live.busy_reports.retain_plugins(|_| false);
        assert!(!e.read().is_surface_busy(sid));
        e.live.busy_surfaces.insert(sid);
        assert_eq!(report(&mut e, sid, &b, false).result.unwrap()["busy"], true);
        assert!(report(&mut e, sid, &a, true).error.is_none());
        e.cleanup_surface_observations(sid);
        assert!(!e.read().is_surface_busy(sid));
    }

    #[test]
    fn both_plugin_renderers_check_the_process_owner() {
        for mesh in [false, true] {
            let (state, mut session) = crate::state::tests::test_state();
            let sid = state.focused_surface_id(&session.borrow_mut()).unwrap();
            let object: Box<dyn Surface> = if mesh {
                Box::new(EguiMeshSurface::new(
                    sid,
                    "doc",
                    "owner".into(),
                    "title".into(),
                    None,
                ))
            } else {
                Box::new(RemoteSurface::new(
                    sid,
                    "doc",
                    "owner".into(),
                    "title".into(),
                ))
            };
            session.install_surface_object(sid, object);
            let mut e = session.borrow_mut();
            for caller in [CallerContext::local(), plugin("other")] {
                assert!(
                    report(&mut e, sid, &caller, true)
                        .error
                        .unwrap()
                        .message
                        .contains("owning plugin")
                );
                assert!(!e.read().is_surface_busy(sid));
            }
            for busy in [true, false] {
                let reply = report(&mut e, sid, &plugin("owner"), busy);
                assert!(reply.error.is_none(), "{:?}", reply.error);
                e.refresh_busy_surfaces();
                assert_eq!(e.read().is_surface_busy(sid), busy);
                let rows = super::super::list::handle_surface_list(&e.as_ref(), json!(1))
                    .result
                    .unwrap();
                assert_eq!(rows[0]["busy"], busy);
            }
        }
    }

    #[test]
    fn mirrors_placeholders_and_invalid_values_never_record_a_report() {
        let (state, mut session) = crate::state::tests::test_mirror_state();
        let mut e = session.borrow_mut();
        let sid = state.focused_surface_id(&e).unwrap();
        assert!(
            report(&mut e, sid, &plugin("a"), true)
                .error
                .unwrap()
                .message
                .contains("mirror")
        );
        assert!(!e.live.busy_reports.contains(sid));
        let (state, mut session) = crate::state::tests::test_state();
        let sid = state.focused_surface_id(&session.borrow_mut()).unwrap();
        session.install_surface_object(sid, Box::new(crate::model::EmptySurface::new(sid)));
        let mut e = session.borrow_mut();
        assert!(
            report(&mut e, sid, &plugin("a"), true)
                .error
                .unwrap()
                .message
                .contains("unsupported")
        );
        for value in [json!("true"), json!(null), json!(1)] {
            let response = handle(
                &mut e,
                &CallerContext::local(),
                json!(2),
                &json!({"surface_id":sid,"busy":value}),
            );
            assert!(response.error.unwrap().message.contains("boolean"));
        }
        assert!(!e.live.busy_reports.contains(sid));
    }
}
