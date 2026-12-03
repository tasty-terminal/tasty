//! 포커스와 무관하게 ID의 소속과 객체를 찾는다. 소속은 색인(`tree::index`)의 대표 표로 답하고,
//! 객체는 그 workspace 하나 안에서만 내려가 찾는다.

use crate::CoreState;

impl CoreState {
    pub fn find_surface_by_id(&self, surface_id: u32) -> Option<&tasty_model::SurfaceDescriptor> {
        let rep = self.index().surfaces.get(&surface_id)?;
        let pane = self
            .workspace_of_node(rep.node)?
            .pane_layout()
            .find_pane(rep.pane)?;
        pane.tabs
            .iter()
            .filter(|tab| tab.contains_surface(surface_id))
            .find_map(|tab| tab.layout().find_surface(surface_id))
    }

    pub fn live_surface_ids(&self) -> std::collections::HashSet<u32> {
        self.index().live_surfaces.clone()
    }

    pub fn find_pane_for_surface(&self, surface_id: u32) -> Option<u32> {
        self.index().surfaces.get(&surface_id).map(|rep| rep.pane)
    }

    pub fn find_tab_for_surface(&self, surface_id: u32) -> Option<u32> {
        self.index().surfaces.get(&surface_id).map(|rep| rep.tab)
    }

    pub fn find_workspace_index_for_pane(&self, pane_id: u32) -> Option<usize> {
        self.index().panes.get(&pane_id).map(|rep| rep.display)
    }

    pub fn find_pane_by_id(&self, pane_id: u32) -> Option<&tasty_model::Pane> {
        let rep = self.index().panes.get(&pane_id)?;
        self.workspace_of_node(rep.node)?
            .pane_layout()
            .find_pane(pane_id)
    }

    pub fn find_pane_for_tab(&self, tab_id: u32) -> Option<u32> {
        self.index().tabs.get(&tab_id).map(|rep| rep.pane)
    }

    pub fn find_workspace_index_for_surface(&self, surface_id: u32) -> Option<(usize, u32)> {
        self.index()
            .surfaces
            .get(&surface_id)
            .map(|rep| (rep.display, rep.pane))
    }

    pub fn find_workspace_index_for_id(&self, ws_id: u32) -> Option<usize> {
        self.index().workspace_display.get(&ws_id).copied()
    }

    /// surface가 mirror workspace에 속하는지 확인한다. ID를 못 찾으면 false다.
    pub fn is_mirror_surface(&self, surface_id: u32) -> bool {
        self.find_workspace_index_for_surface(surface_id)
            .and_then(|(idx, _)| self.workspace_at(idx))
            .map(|ws| ws.mirror)
            .unwrap_or(false)
    }

    /// 카테고리 안의 workspace와 전역 인덱스를 함께 반환한다. 인덱스는 카테고리 내부 순번이 아니다.
    pub fn workspaces_in_category(
        &self,
        category: tasty_model::WorkspaceCategoryId,
    ) -> Vec<(usize, &tasty_model::Workspace)> {
        self.workspaces()
            .into_iter()
            .enumerate()
            .filter(|(_, w)| w.category == category)
            .collect()
    }

    pub fn category_index(&self, category_id: tasty_model::WorkspaceCategoryId) -> Option<usize> {
        self.categories.iter().position(|c| c.id == category_id)
    }

    /// surface의 workspace 이름과 탭 표시 이름. 트리에 없으면 None이다.
    pub fn surface_display_path(
        &self,
        surface_id: u32,
        presentation: &dyn tasty_model::StructurePresentation,
    ) -> Option<SurfaceDisplayPath> {
        let rep = self.index().surfaces.get(&surface_id)?;
        let workspace = self.workspace_of_node(rep.node)?;
        let tab = workspace
            .pane_layout()
            .find_pane(rep.pane)?
            .tabs
            .iter()
            .find(|tab| tab.contains_surface(surface_id))?;
        Some(SurfaceDisplayPath {
            workspace_name: workspace.name.clone(),
            tab_name: Some(
                tab.display_name(
                    presentation
                        .surface_id(tab)
                        .and_then(|id| presentation.surface_title(id)),
                ),
            ),
        })
    }
}

#[derive(Clone, Debug)]
pub struct SurfaceDisplayPath {
    pub workspace_name: String,
    pub tab_name: Option<String>,
}

impl crate::CoreState {
    pub fn has_surface(&self, surface_id: u32) -> bool {
        self.index().live_surfaces.contains(&surface_id)
    }

    pub fn has_workspace(&self, workspace_id: u32) -> bool {
        self.index().workspace_display.contains_key(&workspace_id)
    }

    pub fn has_pane(&self, pane_id: u32) -> bool {
        self.index().panes.contains_key(&pane_id)
    }
}
