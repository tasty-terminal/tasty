//! 플러그인 배너의 대상은 열 때 한 창에 결속한다.
use super::surface_popups::plugin_surface_owner_in;
use crate::adapters::ui::{BannerScope, BannerState};
use crate::app::App;
use crate::runtime::engine::engine_access::EngineRef;
use crate::view::ui::View as _;
use tasty_plugin_protocol::{BannerCloseReason, BannerTarget};

pub(crate) fn declare_banner(
    mgr: &mut crate::plugin::PluginManager,
    call: &tasty_host_plugin::manager::PendingPluginCall,
) -> Result<(), String> {
    let p =
        serde_json::from_value::<tasty_plugin_protocol::BannerDeclareParams>(call.params.clone())
            .map_err(|e| e.to_string())?;
    mgr.declare_banner(&call.plugin_id, &p.banner_id, p.decl)
}

fn scope(target: BannerTarget) -> BannerScope {
    match target {
        BannerTarget::Surface(id) => BannerScope::Surface(id),
        BannerTarget::Tab(id) => BannerScope::Tab(id),
        BannerTarget::Pane(id) => BannerScope::Pane(id),
        BannerTarget::Workspace(id) => BannerScope::Workspace(id),
    }
}

fn owner(engine: &EngineRef<'_>, target: BannerTarget, caller: Option<&str>) -> Option<String> {
    match target {
        BannerTarget::Surface(id) => match plugin_surface_owner_in(engine, id) {
            Some(plugin) => return caller.is_none_or(|p| p == plugin).then_some(plugin),
            // 터미널은 소유 플러그인이 없다. 탭·패인처럼 호출한 플러그인의 배너를 받는다.
            None => {
                engine.find_terminal_by_id(id)?;
                return caller.map(String::from);
            }
        },
        BannerTarget::Workspace(id) => engine.node_of_workspace(id)?,
        BannerTarget::Pane(id) => engine.node_of_pane(id)?,
        BannerTarget::Tab(id) => engine.node_of_tab(id)?,
    };
    caller.map(String::from)
}

pub(super) fn flush_banner_closes(
    state: &mut crate::state::MainViewState,
    mut manager: Option<&mut crate::plugin::PluginManager>,
) {
    for (id, reason) in state.banners.drain_closed_plugin_banners() {
        state.plugin_mesh_banner_pending_repaint.remove(&id);
        if let Some(mgr) = manager.as_deref_mut() {
            mgr.close_banner_instance(id, reason);
        }
    }
}

impl App {
    pub(crate) fn open_plugin_banner(
        &mut self,
        caller: Option<(&str, Option<u64>)>,
        banner_id: &str,
        target: BannerTarget,
    ) -> Result<u64, String> {
        let caller = match caller {
            Some((plugin, request))
                if self
                    .plugin_manager
                    .as_ref()
                    .is_some_and(|m| m.has_banner_input(plugin, request)) =>
            {
                Some(plugin)
            }
            None if cfg!(debug_assertions) => None,
            _ => {
                tracing::debug!(?caller, "banner requires a user action");
                return Err("banner.open: a user input or command callback is required".to_owned());
            }
        };
        let (wid, plugin) = {
            let mut matches = self.engines().windows().filter_map(|(wid, engine)| {
                self.view.views.get(&wid)?.as_main()?;
                Some((wid, owner(&engine, target, caller)?))
            });
            let first = matches
                .next()
                .ok_or_else(|| format!("banner.open: missing or unowned target {target:?}"))?;
            if matches.next().is_some() {
                return Err(format!("banner.open: ambiguous target {target:?}"));
            }
            first
        };
        let main = self
            .view
            .views
            .get_mut(&wid)
            .and_then(|w| w.as_main_mut())
            .ok_or("banner.open: window unavailable")?;
        let mgr = self
            .plugin_manager
            .as_mut()
            .ok_or("banner.open: plugin manager unavailable")?;
        let scope = scope(target);
        let banners = &mut main.state.banners;
        if let Some(id) = banners.reuse_plugin(&scope, &plugin, banner_id) {
            // The old process may have exited before this round drained its retired routes.
            if mgr.owns_banner(&plugin, id) {
                main.mark_dirty();
                return Ok(id);
            }
            banners.close_by_instance(id, BannerCloseReason::HostShutdown);
        }
        let decl = mgr
            .banner_decl(&plugin, banner_id, target)
            .ok_or("banner.open: missing declaration or scope mismatch")?;
        let (_, iid) = banners.admit(
            tasty_model::banner_kind::BannerOrigin::User,
            BannerState::plugin_mesh(scope, plugin.clone(), banner_id.to_owned(), decl),
        );
        let iid = iid.ok_or("banner.open: target queue is full")?;
        if !mgr.send_banner_open(&plugin, banner_id, target, wid.into(), iid) {
            banners.close_by_instance(iid, BannerCloseReason::HostShutdown);
            return Err("banner.open: plugin unavailable".into());
        }
        main.mark_dirty();
        Ok(iid)
    }

    /// A hidden tab remains live. Only loss of the node or of surface ownership ends its lane.
    pub(crate) fn close_gone_plugin_banners(&mut self) {
        if let Some(mgr) = self.plugin_manager.as_mut() {
            for (window, id) in mgr.take_retired_banners() {
                self.remove_banner_from_window(window, id, BannerCloseReason::PluginStopped);
            }
        }
        for (wid, view) in &mut self.view.views {
            let Some(main) = view.as_main_mut() else {
                continue;
            };
            let engine = self.engines.window_engine(*wid);
            if main.state.banners.retain_instances(|b| {
                let Some(engine) = engine.as_ref() else {
                    return false;
                };
                match b.scope {
                    BannerScope::View => true,
                    BannerScope::Workspace(id) => engine.node_of_workspace(id).is_some(),
                    BannerScope::Pane(id) => engine.node_of_pane(id).is_some(),
                    BannerScope::Tab(id) => engine.node_of_tab(id).is_some(),
                    BannerScope::Surface(id) => {
                        engine.has_surface(id)
                            && b.plugin().is_none_or(|p| {
                                match plugin_surface_owner_in(engine, id) {
                                    Some(owner) => owner == p,
                                    None => engine.find_terminal_by_id(id).is_some(),
                                }
                            })
                    }
                }
            }) {
                main.mark_dirty();
            }
            // A detached view no longer participates in the session drain below.
            if engine.is_none() {
                flush_banner_closes(&mut main.state, self.plugin_manager.as_mut());
            }
        }
    }

    pub(crate) fn close_plugin_banner(
        &mut self,
        instance_id: u64,
        reason: BannerCloseReason,
    ) -> bool {
        let Some(window) = self
            .plugin_manager
            .as_ref()
            .and_then(|m| m.banner_window(instance_id))
        else {
            return false;
        };
        self.remove_banner_from_window(window, instance_id, reason)
    }

    fn remove_banner_from_window(
        &mut self,
        window: u64,
        id: u64,
        reason: BannerCloseReason,
    ) -> bool {
        let Some(main) = self
            .view
            .views
            .get_mut(&winit::window::WindowId::from(window))
            .and_then(|view| view.as_main_mut())
        else {
            return false;
        };
        let removed = main.state.banners.close_by_instance(id, reason);
        if removed {
            main.mark_dirty();
        }
        flush_banner_closes(&mut main.state, self.plugin_manager.as_mut());
        removed
    }

    #[cfg(debug_assertions)]
    pub(crate) fn debug_close_banner(&mut self, id: u64) -> bool {
        if self
            .plugin_manager
            .as_ref()
            .is_some_and(|m| m.banner_window(id).is_some())
        {
            return self.close_plugin_banner(id, BannerCloseReason::PluginRequest);
        }
        self.engines_mut().window_pairs().any(|(_, main, _)| {
            let removed = main
                .state
                .banners
                .close_by_instance(id, BannerCloseReason::HostShutdown);
            if removed {
                main.mark_dirty();
            }
            removed
        })
    }

    pub(crate) fn plugin_owns_banner(&self, plugin_id: &str, instance_id: u64) -> bool {
        self.plugin_manager
            .as_ref()
            .is_some_and(|m| m.owns_banner(plugin_id, instance_id))
    }
}

#[cfg(test)]
pub(in crate::app) fn assert_mirror_banner_owner(
    engine: &EngineRef<'_>,
    surface: u32,
    plugin: &str,
) {
    let target = BannerTarget::Surface(surface);
    assert_eq!(owner(engine, target, Some(plugin)).as_deref(), Some(plugin));
    assert_eq!(owner(engine, target, Some("com.example.unrelated")), None);
}
