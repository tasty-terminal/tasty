//! surface 이벤트로 여는 플러그인 이벤트 팝업을 연다. surface 범위는 대상 surface 의 소유를 확인한 뒤
//! 그 surface 에 연다. 플러그인이 자기 surface 가 아닌 곳에 팝업을 띄우지 못하게 하는 경계다
//! (docs/design/systems/popup.md). 창 범위는 그 surface 가 있는 창에만 연다.

use tasty_host_plugin::manager::PendingSurfacePopup;

use crate::app::App;
use crate::plugin::PluginManager;
use crate::runtime::engine_access::EngineRef;
use crate::state::MainViewState;

impl App {
    pub(crate) fn dispatch_pending_surface_popups(&mut self) {
        let Some(pending) = self
            .plugin_manager
            .as_mut()
            .map(|m| m.take_pending_surface_popups())
        else {
            return;
        };
        for req in pending {
            if req.scope == tasty_plugin_manifest::PopupScopeDecl::Window {
                self.open_event_window_popup(req);
                continue;
            }
            let sites = surface_sites(self.engines().windows(), req.surface_id);
            let wid = match authorize(&req, &sites) {
                Ok(wid) => wid,
                Err(reason) => {
                    tracing::warn!(
                        "popup '{}/{}' refused: {reason}",
                        req.plugin_id,
                        req.popup_id
                    );
                    continue;
                }
            };
            let Some(mgr) = self.plugin_manager.as_mut() else {
                return;
            };
            if let Some(instance_id) =
                mgr.open_popup_instance(&req.plugin_id, &req.popup_id, req.context)
            {
                self.place_plugin_opened_popup(
                    wid,
                    &req.plugin_id,
                    instance_id,
                    Some(req.surface_id),
                    Some(req.surface_id),
                );
            }
        }
    }

    /// plugin 이 스스로 연 팝업(surface 이벤트·`popup.show`)을 `wid` 창에 장착하고 포커스를 정한다
    /// ([`place_opened_popup`]). `target_id`는 surface 범위 결속 대상이고, `event_surface`는 surface 이벤트를 낸
    /// surface 다(`popup.show` 면 없다).
    pub(super) fn place_plugin_opened_popup(
        &mut self,
        wid: winit::window::WindowId,
        plugin_id: &str,
        instance_id: u64,
        target_id: Option<u32>,
        event_surface: Option<u32>,
    ) {
        let (Some(main), Some(engine), Some(mgr)) = (
            self.view
                .views
                .get_mut(&wid)
                .and_then(|view| view.as_main_mut()),
            self.engines.window_engine(wid),
            self.plugin_manager.as_mut(),
        ) else {
            return;
        };
        place_opened_popup(
            &mut main.state,
            &engine,
            mgr,
            OpenedPopup {
                plugin_id,
                instance_id,
                target_id,
                event_surface,
            },
        );
    }

    /// 창 범위 이벤트 팝업을 대상 surface 가 있는 창에 연다. 그 surface 가 창에 없으면 열지 않는다.
    /// 창 범위는 surface 를 지목하지 않으므로 소유·발행자를 대조하지 않는다.
    fn open_event_window_popup(&mut self, req: PendingSurfacePopup) {
        let Some(wid) = self.find_main_with_surface(req.surface_id) else {
            tracing::warn!(
                "popup '{}/{}' not opened: surface {} is not in a window",
                req.plugin_id,
                req.popup_id,
                req.surface_id
            );
            return;
        };
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        let Some(instance_id) = mgr.open_popup_instance(&req.plugin_id, &req.popup_id, req.context)
        else {
            return;
        };
        self.place_plugin_opened_popup(
            wid,
            &req.plugin_id,
            instance_id,
            None,
            Some(req.surface_id),
        );
    }
}

/// 창 하나에서 본 surface id. 창마다 engine 이 따로라 같은 id 가 여러 창에 있을 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceSite<W> {
    pub(crate) window: W,
    /// 그 창 engine 에서 이 id 의 surface 를 가진 plugin. plugin surface 가 아니면(터미널·비어 있는 잎) 없다.
    pub(crate) owner: Option<String>,
}

/// `surface_id` 가 있는 창마다 그 창과 그 창에서 본 소유 plugin. `windows` 는 창에 붙은 engine 만 준다. parked
/// engine 은 화면이 없어 팝업을 그릴 곳이 없으므로 들어오지 않는다.
pub(crate) fn surface_sites<'a>(
    windows: impl Iterator<Item = (winit::window::WindowId, EngineRef<'a>)>,
    surface_id: u32,
) -> Vec<SurfaceSite<winit::window::WindowId>> {
    windows
        .filter(|(_, e)| e.has_surface(surface_id))
        .map(|(window, e)| SurfaceSite {
            window,
            owner: plugin_surface_owner_in(&e, surface_id),
        })
        .collect()
}

/// 이 engine 에 있는 plugin surface 의 소유 plugin. webview(RemoteSurface)와 egui-mesh 를 모두 본다.
pub(crate) fn plugin_surface_owner_in(engine: &EngineRef<'_>, surface_id: u32) -> Option<String> {
    let surface = engine.find_surface_by_id(surface_id)?;
    let any = surface.as_any();
    if let Some(rs) = any.downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>() {
        return Some(rs.plugin_id.clone());
    }
    any.downcast_ref::<crate::runtime::egui_mesh_surface::EguiMeshSurface>()
        .map(|ms| ms.plugin_id.clone())
}

/// [`place_opened_popup`] 이 장착·포커스할 인스턴스와 그 출처.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OpenedPopup<'a> {
    pub(crate) plugin_id: &'a str,
    pub(crate) instance_id: u64,
    pub(crate) target_id: Option<u32>,
    pub(crate) event_surface: Option<u32>,
}

/// 방금 연 인스턴스를 이 창에 장착하고(`popup_scope::mount_opened_popup`) 이 창의 포커스 노드로 할지 정한다
/// (`popup_scope::opened_by_user`). 포커스 판정의 엔진 포커스 surface 와 그 소유 plugin 도 같은 창 engine 에서
/// 본다. 이미 열린 인스턴스를 돌려받았으면 노드 키가 없어 장착하지 않으므로 처음의 부모를 유지한다.
pub(crate) fn place_opened_popup(
    state: &mut MainViewState,
    engine: &EngineRef<'_>,
    mgr: &mut PluginManager,
    opened: OpenedPopup<'_>,
) {
    crate::plugin_bridge::popup_scope::mount_opened_popup(
        state,
        mgr,
        opened.instance_id,
        opened.target_id,
    );
    // A programmatic open can name an unselected layout node before the next frame.
    // Such a popup becomes eligible for input when its owner is drawn.
    let workspace = engine.workspace_at(state.active_workspace_index(engine));
    let visible = match state.popups.plugin_scope(opened.instance_id) {
        Some(crate::adapters::ui::popup::PopupScope::Workspace(id)) => {
            workspace.is_some_and(|w| w.id == *id)
        }
        Some(crate::adapters::ui::popup::PopupScope::Pane(id)) => {
            workspace.is_some_and(|w| w.pane_layout().find_pane(*id).is_some())
        }
        Some(crate::adapters::ui::popup::PopupScope::Tab(id)) => engine
            .find_pane_for_tab(*id)
            .and_then(|pane| workspace?.pane_layout().find_pane(pane))
            .and_then(|pane| state.drawn_tab(pane).map(|tab| (pane, tab)))
            .is_some_and(|(pane, tab)| tab.id == *id && state.draws_tab(engine, pane, tab)),
        _ => true,
    };
    if !visible {
        state
            .popups
            .set_plugin_scope_visible(opened.instance_id, false);
        return;
    }
    let focused = state.focused_surface_id(engine);
    let owner = focused.and_then(|sid| plugin_surface_owner_in(engine, sid));
    let opener = crate::plugin_bridge::popup_scope::PopupOpener::Plugin {
        plugin_id: opened.plugin_id,
        event_surface: opened.event_surface,
        focused_surface: focused,
        focused_surface_owner: owner.as_deref(),
    };
    crate::plugin_bridge::popup_scope::focus_opened_popup(state, mgr, opened.instance_id, opener);
}

/// 팝업을 열 창을 고른다. 대상은 팝업 소유 플러그인의 surface 여야 하고, 플러그인이 발행한 이벤트라면
/// 발행자도 팝업 소유 플러그인이어야 한다. 호스트 발행 이벤트는 발행자 검사를 생략한다. 같은 id 의 surface 가
/// 여러 창에 있으면 팝업 소유 플러그인의 surface 가 있는 창이다. 다른 창의 같은 id(다른 plugin 의 surface·터미널)
/// 로는 열지 않는다.
pub(crate) fn authorize<W: Copy>(
    req: &PendingSurfacePopup,
    sites: &[SurfaceSite<W>],
) -> Result<W, String> {
    if let Some(publisher) = req.publisher.as_deref()
        && publisher != req.plugin_id
    {
        return Err(format!(
            "event from plugin '{publisher}' cannot place another plugin's popup on surface {}",
            req.surface_id
        ));
    }
    if let Some(site) = sites
        .iter()
        .find(|site| site.owner.as_deref() == Some(req.plugin_id.as_str()))
    {
        return Ok(site.window);
    }
    match sites.iter().find_map(|site| site.owner.as_deref()) {
        Some(owner) => Err(format!(
            "surface {} belongs to plugin '{owner}'",
            req.surface_id
        )),
        None => Err(format!(
            "surface {} is not a live plugin surface",
            req.surface_id
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(publisher: Option<&str>) -> PendingSurfacePopup {
        PendingSurfacePopup {
            plugin_id: "com.tasty.markdown".to_string(),
            popup_id: "large-file-confirm".to_string(),
            scope: tasty_plugin_manifest::PopupScopeDecl::Surface,
            context: serde_json::Value::Null,
            publisher: publisher.map(str::to_string),
            surface_id: 7,
        }
    }

    fn site(window: u8, owner: Option<&str>) -> SurfaceSite<u8> {
        SurfaceSite {
            window,
            owner: owner.map(str::to_string),
        }
    }

    #[test]
    fn own_surface_from_own_event_is_allowed() {
        let sites = [site(1, Some("com.tasty.markdown"))];
        assert_eq!(authorize(&req(Some("com.tasty.markdown")), &sites), Ok(1));
        assert_eq!(authorize(&req(None), &sites), Ok(1));
    }

    #[test]
    fn another_plugins_surface_is_refused() {
        let err = authorize(
            &req(Some("com.tasty.markdown")),
            &[site(1, Some("com.tasty.html"))],
        )
        .expect_err("foreign surface");
        assert!(err.contains("belongs to plugin 'com.tasty.html'"), "{err}");
    }

    #[test]
    fn a_host_surface_or_a_missing_one_is_refused() {
        for sites in [vec![site(1, None)], vec![]] {
            let err = authorize(&req(Some("com.tasty.markdown")), &sites).expect_err("no owner");
            assert!(err.contains("not a live plugin surface"), "{err}");
        }
    }

    #[test]
    fn another_plugins_event_cannot_place_the_popup() {
        let err = authorize(
            &req(Some("com.tasty.html")),
            &[site(1, Some("com.tasty.markdown"))],
        )
        .expect_err("foreign publisher");
        assert!(err.contains("event from plugin 'com.tasty.html'"), "{err}");
    }

    /// 같은 id 가 다른 창의 터미널·다른 plugin surface 에도 있으면, 앞에 오는 창과 무관하게 팝업 소유 plugin 의
    /// surface 가 있는 창을 고른다.
    #[test]
    fn the_window_holding_the_popup_owners_surface_is_chosen_among_same_ids() {
        for others in [None, Some("com.tasty.html")] {
            let sites = [site(1, others), site(2, Some("com.tasty.markdown"))];
            assert_eq!(authorize(&req(None), &sites), Ok(2), "{others:?}");
            let reversed = [site(2, Some("com.tasty.markdown")), site(1, others)];
            assert_eq!(authorize(&req(None), &reversed), Ok(2), "{others:?}");
        }
        let err = authorize(
            &req(Some("com.tasty.html")),
            &[
                site(1, Some("com.tasty.html")),
                site(2, Some("com.tasty.markdown")),
            ],
        )
        .expect_err("a foreign event stays refused");
        assert!(err.contains("event from plugin 'com.tasty.html'"), "{err}");
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "surface_popups_tests.rs"]
mod open_tests;
