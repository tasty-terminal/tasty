//! 실행 중인 플러그인의 팝업을 대상 창에 장착하고 surface 소유를 확인한다.

use crate::app::App;
use crate::plugin::PluginManager;
use crate::runtime::engine::engine_access::EngineRef;
use crate::state::MainViewState;

impl App {
    /// `popup.show`로 연 인스턴스를 대상 창에 장착한다.
    pub(super) fn place_plugin_opened_popup(
        &mut self,
        wid: winit::window::WindowId,
        plugin_id: &str,
        instance_id: u64,
        target_id: Option<u32>,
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
            },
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
    any.downcast_ref::<crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface>()
        .map(|ms| ms.plugin_id.clone())
}

/// [`place_opened_popup`] 이 장착·포커스할 인스턴스와 그 출처.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OpenedPopup<'a> {
    pub(crate) plugin_id: &'a str,
    pub(crate) instance_id: u64,
    pub(crate) target_id: Option<u32>,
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
    // 계정 창이 그리는 페이지다. 이 창에는 장착할 것도 포커스를 줄 것도 없다.
    if mgr.is_account_page(opened.instance_id) {
        return;
    }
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
        focused_surface_owner: owner.as_deref(),
    };
    crate::plugin_bridge::popup_scope::focus_opened_popup(state, mgr, opened.instance_id, opener);
}

/// 요청한 플러그인이 소유한 surface가 있는 창을 고른다.
pub(crate) fn authorize<W: Copy>(
    plugin_id: &str,
    surface_id: u32,
    sites: &[SurfaceSite<W>],
) -> Result<W, String> {
    if let Some(site) = sites
        .iter()
        .find(|site| site.owner.as_deref() == Some(plugin_id))
    {
        return Ok(site.window);
    }
    match sites.iter().find_map(|site| site.owner.as_deref()) {
        Some(owner) => Err(format!(
            "surface {} belongs to plugin '{owner}'",
            surface_id
        )),
        None => Err(format!(
            "surface {} is not a live plugin surface",
            surface_id
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(window: u8, owner: Option<&str>) -> SurfaceSite<u8> {
        SurfaceSite {
            window,
            owner: owner.map(str::to_string),
        }
    }

    #[test]
    fn the_requesting_plugins_surface_is_allowed() {
        let sites = [site(1, Some("com.tasty.markdown"))];
        assert_eq!(authorize("com.tasty.markdown", 7, &sites), Ok(1));
    }

    #[test]
    fn another_plugins_surface_is_refused() {
        let err = authorize("com.tasty.markdown", 7, &[site(1, Some("com.tasty.html"))])
            .expect_err("foreign surface");
        assert!(err.contains("belongs to plugin 'com.tasty.html'"), "{err}");
    }

    #[test]
    fn a_host_surface_or_a_missing_one_is_refused() {
        for sites in [vec![site(1, None)], vec![]] {
            let err = authorize("com.tasty.markdown", 7, &sites).expect_err("no owner");
            assert!(err.contains("not a live plugin surface"), "{err}");
        }
    }

    /// 같은 id 가 다른 창의 터미널·다른 plugin surface 에도 있으면, 앞에 오는 창과 무관하게 팝업 소유 plugin 의
    /// surface 가 있는 창을 고른다.
    #[test]
    fn the_window_holding_the_popup_owners_surface_is_chosen_among_same_ids() {
        for others in [None, Some("com.tasty.html")] {
            let sites = [site(1, others), site(2, Some("com.tasty.markdown"))];
            assert_eq!(
                authorize("com.tasty.markdown", 7, &sites),
                Ok(2),
                "{others:?}"
            );
            let reversed = [site(2, Some("com.tasty.markdown")), site(1, others)];
            assert_eq!(
                authorize("com.tasty.markdown", 7, &reversed),
                Ok(2),
                "{others:?}"
            );
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/surface_popups_tests.rs"]
mod open_tests;
