//! 플러그인 프로세스의 수명과 창에 남는 자리를 분리한다.
//! 저널의 원래 kind와 id는 유지하고 실행 객체만 교체한다.
use crate::app::App;
use crate::runtime::engine::engine_session::EngineSession;
use crate::view::ui::View as _;
use tasty_model::{DeferredPlugin, EmptyCause, EmptyReason, EmptySurface};

fn replace(session: &mut EngineSession, id: u32, surface: Box<dyn tasty_model::Surface>) {
    if let Err(object) = session.put_surface_object(id, surface)
        && let Some(slot) = session
            .runtime
            .unplaced_mirror_objects
            .iter_mut()
            .find(|obj| obj.surface_id() == Some(id))
    {
        *slot = object;
    }
}

/// 실행 객체를 바꾼 surface의 id를 돌려준다. 이미 빈 자리의 이유만 고친 surface는 들지 않는다.
fn stop_slots(session: &mut EngineSession, reason: &EmptyReason) -> Vec<u32> {
    let mut stopped = Vec::new();
    for id in session
        .surface_objects()
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>()
    {
        let Some(object) = session.surface_object(id) else {
            continue;
        };
        if object.as_any().is::<EmptySurface>() {
            if let Some(empty) = session
                .surface_object_mut(id)
                .and_then(|s| s.as_any_mut().downcast_mut::<EmptySurface>())
                && let Some(previous) = &mut empty.reason
                && previous.plugin_id == reason.plugin_id
            {
                previous.cause = reason.cause;
            }
            continue;
        }
        let Some(def) = session.runtime.surface_registry.get(object.kind()) else {
            continue;
        };
        if def.source.plugin_id() != Some(&reason.plugin_id) {
            continue;
        }
        let remote = object
            .as_any()
            .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>();
        if remote.is_some_and(|r| r.plugin_id != reason.plugin_id) {
            continue;
        }
        let deferred = DeferredPlugin {
            kind: object.kind().to_owned(),
            snapshot: (def.snapshot)(object).unwrap_or_else(|| {
                remote.and_then(|r| r.initial_file.as_ref()).map_or_else(
                    || serde_json::json!({}),
                    |file| serde_json::json!({"file":file}),
                )
            }),
        };
        let empty = EmptySurface::with_reason(id, reason.clone(), Some(deferred))
            .with_cwd(object.source_cwd());
        replace(session, id, Box::new(empty));
        stopped.push(id);
    }
    stopped
}

/// 멈춘 소유자의 자리에 남길 안내.
fn stopped_reason(mgr: &crate::plugin::PluginManager, plugin_id: &str) -> EmptyReason {
    let cause = if mgr.config.is_disabled(plugin_id) {
        EmptyCause::Disabled
    } else {
        EmptyCause::Disconnected
    };
    let plugin_name = mgr
        .packages()
        .iter()
        .find(|p| p.manifest.id == plugin_id)
        .map_or_else(|| plugin_id.to_owned(), |pkg| pkg.manifest.name.clone());
    EmptyReason {
        cause,
        plugin_id: plugin_id.to_owned(),
        plugin_name,
    }
}

fn restore_slots(session: &mut EngineSession, plugin_id: &str) {
    for id in session
        .surface_objects()
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>()
    {
        let Some(empty) = session
            .surface_object(id)
            .and_then(|s| s.as_any().downcast_ref::<EmptySurface>())
        else {
            continue;
        };
        if empty
            .reason
            .as_ref()
            .is_none_or(|r| r.plugin_id != plugin_id)
        {
            continue;
        }
        let Some(saved) = &empty.deferred else {
            continue;
        };
        let Some(def) = session.runtime.surface_registry.get_live(&saved.kind) else {
            continue;
        };
        if def.source.plugin_id() != Some(plugin_id) {
            continue;
        }
        if session.core_state.is_mirror_surface(id)
            && !crate::app::attach::attach_client::documents::deferred_available(
                &session.runtime.surface_registry,
                saved,
            )
        {
            continue;
        }
        match (def.restore)(id, empty.cwd.as_deref(), &saved.snapshot).and_then(|p| p.publish()) {
            Ok(surface) => replace(session, id, surface),
            Err(error) => tracing::warn!(id, plugin_id, "plugin restore failed: {error}"),
        }
    }
}

impl App {
    /// 멈춘 플러그인이 남긴 화면과 창을 정리한다. 저널이 중단된 동안에는 창을 닫거나 다른 플러그인에 알리지 않는 범위만
    /// 정리한다.
    pub(crate) fn drain_stopped_owners(&mut self) {
        if self.journal.is_halted() {
            self.clear_stopped_owners_while_halted();
            return;
        }
        let Some(manager) = self.plugin_manager.as_mut() else {
            return;
        };
        let stopped = manager.take_stopped_owners();
        if stopped.is_empty() {
            return;
        }
        for (plugin_id, popups) in stopped {
            self.close_plugin_windows(&plugin_id);
            let Some(mgr) = self.plugin_manager.as_ref() else {
                break;
            };
            let reason = stopped_reason(mgr, &plugin_id);
            for session in self.engines.all_sessions_mut() {
                stop_slots(session, &reason);
            }
            for id in popups {
                self.enqueue_plugin_popup_close(
                    id,
                    tasty_plugin_protocol::PopupCloseReason::PluginStopped,
                );
            }
        }
        self.dispatch_plugin_popup_events();
        for main in self.main_windows_iter_mut() {
            main.mark_dirty();
        }
    }

    /// 저널이 중단된 동안 끊긴 플러그인이 화면에 남긴 surface·팝업·배너를 치운다. 저널 명령을 만들거나 다른
    /// 플러그인을 부르지 않는 정리만 한다. 플러그인 창과 자식이 열린 팝업은 남으므로 멈춘 소유자 목록을 비우지 않고,
    /// `drain_stopped_owners`가 나중에 나머지를 정리할 수 있게 둔다. 다시 불러도 이미 치운 화면은 그리지 않는다.
    pub(crate) fn clear_stopped_owners_while_halted(&mut self) {
        use crate::adapters::ui::popup::key_input::focus::PopupNode;
        use tasty_plugin_protocol::BannerCloseReason;
        let Some(manager) = self.plugin_manager.as_mut() else {
            return;
        };
        let banners = manager.take_retired_banners();
        let mut surfaces = Vec::new();
        let mut popups = Vec::new();
        for (plugin_id, ids) in manager.stopped_owners() {
            let reason = stopped_reason(manager, plugin_id);
            for session in self.engines.all_sessions_mut() {
                surfaces.extend(stop_slots(session, &reason));
            }
            popups.extend(ids.iter().copied());
        }
        for (&window, view) in &mut self.view.views {
            let Some(main) = view.as_main_mut() else {
                continue;
            };
            let mut changed = false;
            for &(_, id) in banners.iter().filter(|(w, _)| *w == u64::from(window)) {
                changed |= main
                    .state
                    .banners
                    .close_by_instance(id, BannerCloseReason::PluginStopped);
            }
            for &id in &popups {
                if !main.state.popups.has_open_child(PopupNode::Plugin(id)) {
                    main.state.popups.detach_plugin(id);
                    main.state.plugin_popup_bound_scopes.remove(&id);
                }
            }
            changed |= main.state.popups.take_stale_frame();
            // 중단된 프레임은 페이지를 만들거나 지우지 않는다. 빈 자리 안내를 가리지 않게 숨긴다.
            for id in &surfaces {
                if let Some(page) = main.webviews.get(id) {
                    page.set_visible(false);
                }
            }
            if changed || !surfaces.is_empty() {
                main.mark_dirty();
                main.base.winit.request_redraw();
            }
        }
    }

    pub(crate) fn mark_plugin_removed(&mut self, id: &str) {
        let reason = EmptyReason {
            cause: EmptyCause::Removed,
            plugin_id: id.into(),
            plugin_name: id.into(),
        };
        for session in self.engines.all_sessions_mut() {
            stop_slots(session, &reason);
        }
        for main in self.main_windows_iter_mut() {
            main.mark_dirty();
        }
    }

    pub(crate) fn restore_plugin_slots(&mut self, id: &str) {
        for session in self.engines.all_sessions_mut() {
            restore_slots(session, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tasty_core::DomainEvent as E;

    #[test]
    fn a_document_survives_owner_loss_but_a_replacement_is_not_revived() {
        let model = crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: 10,
            },
            E::TabCreated {
                id: 100,
                pane: 10,
                index: 0,
                name: "doc".into(),
                surface: tasty_core::SurfaceSpec {
                    id: 5,
                    kind: "doc".into(),
                    data: None,
                },
            },
        ]);
        let (_, mut session) = crate::state::tests::test_state_from_model(model);
        let (sender, _receiver) = std::sync::mpsc::channel();
        let decl = serde_json::from_value(json!({"kind":"doc","display_name_i18n_key":"surface.kind.markdown","rendering":"webview"})).unwrap();
        let plugin = "com.example.doc";
        crate::plugin_bridge::remote_kind::register_remote_kind(
            &session.runtime.surface_registry,
            plugin,
            &decl,
            sender,
        );
        let def = session.runtime.surface_registry.get_live("doc").unwrap();
        let data = json!({"file":"notes.md"});
        let surface = (def.restore)(5, None, &data).unwrap().publish().unwrap();
        session.install_surface_object(5, surface);
        let mut reason = EmptyReason {
            plugin_id: plugin.into(),
            plugin_name: "Document".into(),
            cause: EmptyCause::Disconnected,
        };
        for cause in [
            EmptyCause::Disconnected,
            EmptyCause::Disabled,
            EmptyCause::Removed,
        ] {
            reason.cause = cause;
            let scripts = {
                let surface = session
                    .surface_object(5)
                    .unwrap()
                    .as_any()
                    .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
                    .unwrap();
                surface.webview_scripts.set("a.js", "ok").unwrap();
                std::sync::Arc::downgrade(&surface.webview_scripts)
            };
            stop_slots(&mut session, &reason);
            assert!(scripts.upgrade().is_none());
            restore_slots(&mut session, "com.other");
            let empty = session
                .surface_object(5)
                .unwrap()
                .as_any()
                .downcast_ref::<EmptySurface>()
                .unwrap();
            assert_eq!(empty.reason.as_ref().unwrap().cause, cause);
            assert_eq!(empty.deferred.as_ref().unwrap().snapshot, data);
            restore_slots(&mut session, plugin);
            assert_eq!(session.surface_object(5).unwrap().kind(), "doc");
        }
        stop_slots(&mut session, &reason);
        session.install_surface_object(5, Box::new(EmptySurface::new(5)));
        restore_slots(&mut session, plugin);
        assert_eq!(session.surface_object(5).unwrap().kind(), "empty");
    }
}
