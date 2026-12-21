/// 팝업·토스트의 표시 범위와 화면 안 배치를 계산할 pane·surface·workspace 영역.
pub struct LayoutContext {
    pub active_workspace: usize,
    /// 팝업 범위는 순서가 바뀌어도 대상을 따라가도록 ID로 비교한다.
    pub active_workspace_id: u32,
    /// (pane_id, rect) for all visible panes.
    pub pane_rects: Vec<(u32, egui::Rect)>,
    /// (surface_id, rect) for all visible surfaces.
    pub surface_rects: Vec<(u32, egui::Rect)>,
    /// (pane_id, active_tab_id) for each pane.
    pub active_tab_ids: Vec<(u32, u32)>,
    /// 활성 workspace 의 콘텐츠 영역(탭 바와 pane). 사이드바·상단바·하단바·상태바는 들어가지 않는다.
    pub workspace_rect: Option<egui::Rect>,
    /// 보이는 surface 마다 소속 (surface_id, tab_id, pane_id). 이벤트의 범위 경로를 계산할 때 쓴다.
    pub surface_owners: Vec<SurfaceOwner>,
    /// (pane_id, rect): pane 마다 탭 바 아래 활성 탭의 콘텐츠 영역. surface 배치와 같은 사각형이며, attach
    /// 대기 중인 새 탭·새 surface 자리처럼 surface 가 없는 곳도 덮는다.
    pub tab_content_rects: Vec<(u32, egui::Rect)>,
}

/// surface 하나가 속한 tab 과 pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceOwner {
    pub surface: u32,
    pub tab: u32,
    pub pane: u32,
}

impl LayoutContext {
    /// A window without workspaces or panes, for a window that draws only `Window` scope toasts
    /// (the quit dialog and the boot screens).
    pub(crate) fn window_only() -> Self {
        Self {
            active_workspace: 0,
            active_workspace_id: 0,
            pane_rects: Vec::new(),
            surface_rects: Vec::new(),
            active_tab_ids: Vec::new(),
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        }
    }
}

/// 현재 상태와 레이아웃으로 팝업·토스트·배너가 공유할 영역 정보를 만든다.
pub(crate) fn build_layout_context(
    state: &crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    pane_rects: &[(u32, crate::model::PhysicalRect)],
    terminal_rect: crate::model::PhysicalRect,
    scale_factor: f32,
) -> LayoutContext {
    let active_workspace = state.active_workspace_index(engine);

    let ws = state.active_workspace(engine);
    // Suppress only the presentation. Keep popup instances, banner queues
    // and their completion owners alive for release, timeout and cancellation.
    let grants = &engine.live.occupancy;
    if grants.blocks_structure(ws.id) {
        return LayoutContext {
            active_workspace,
            active_workspace_id: ws.id,
            ..LayoutContext::window_only()
        };
    }

    let pane_rects_logical: Vec<(u32, egui::Rect)> = pane_rects
        .iter()
        .map(|(id, r)| (*id, crate::adapters::ui::to_egui_rect(*r, scale_factor)))
        .collect();

    let mut active_tab_ids = Vec::new();
    for &pid in &ws.pane_layout().all_pane_ids() {
        if let Some(pane) = ws.pane_layout().find_pane(pid)
            && let Some(tab) = pane.tabs.get(state.navigation.tab_index(pane))
        {
            active_tab_ids.push((pid, tab.id));
        }
    }

    let mut surface_rects = Vec::new();
    let mut surface_owners = Vec::new();
    let mut tab_content_rects = Vec::new();
    for (pane_id, pane_rect, regions) in state.surface_regions(engine, terminal_rect, scale_factor)
    {
        let tab = active_tab_ids
            .iter()
            .find(|(pid, _)| *pid == pane_id)
            .map(|(_, tid)| *tid);
        if tab.is_some() {
            tab_content_rects.push((
                pane_id,
                crate::adapters::ui::to_egui_rect(state.tab_content_rect(pane_rect), scale_factor),
            ));
        }
        for r in regions {
            if grants.is_hard_occupied(r.id) {
                continue;
            }
            surface_rects.push((
                r.id,
                crate::adapters::ui::to_egui_rect(r.rect, scale_factor),
            ));
            if let Some(tab) = tab {
                surface_owners.push(SurfaceOwner {
                    surface: r.id,
                    tab,
                    pane: pane_id,
                });
            }
        }
    }

    LayoutContext {
        active_workspace,
        active_workspace_id: ws.id,
        pane_rects: pane_rects_logical,
        surface_rects,
        active_tab_ids,
        workspace_rect: Some(crate::adapters::ui::to_egui_rect(
            terminal_rect,
            scale_factor,
        )),
        surface_owners,
        tab_content_rects,
    }
}

#[cfg(test)]
mod held_scopes {
    use super::*;
    use crate::adapters::ui::popup::{PopupManager, PopupScope as S};
    use crate::model::{PhysicalPx, PhysicalRect};

    #[test]
    fn an_exclusive_grant_only_hides_the_covered_scopes_and_release_restores_them() {
        let (state, mut session) = crate::state::tests::two_pane_fixture();
        let bounds = PhysicalRect {
            x: PhysicalPx(0.),
            y: PhysicalPx(0.),
            width: PhysicalPx(1240.),
            height: PhysicalPx(860.),
        };
        let layout = |engine: &crate::runtime::engine::engine_session::EngineSession| {
            let read = engine.read();
            let panes = state.pane_rects(&read, state.active_workspace(&read), bounds, 1.);
            build_layout_context(&state, &read, &panes, bounds, 1.)
        };
        let scopes = [
            S::Window,
            S::Workspace(1),
            S::Pane(20),
            S::Tab(201),
            S::Surface(201),
            S::Surface(101),
        ];
        let check = |ctx: LayoutContext, expected: [bool; 6]| {
            for (scope, shown) in scopes.iter().zip(expected) {
                assert_eq!(
                    PopupManager::is_scope_visible(scope, Some(&ctx)),
                    shown,
                    "{scope:?}"
                );
                if !matches!(scope, S::Window) {
                    assert_eq!(
                        PopupManager::scope_rect(scope, Some(&ctx)).is_some(),
                        shown,
                        "banner {scope:?}"
                    );
                }
            }
        };
        check(layout(&session), [true; 6]);
        session.live.occupancy.acquire(201, 7).unwrap();
        check(layout(&session), [true, true, true, true, false, true]);
        session.live.occupancy.release(201, 7).unwrap();
        session
            .live
            .occupancy
            .acquire_workspace(1, &[101, 102, 201], &[101, 102, 201], 8)
            .unwrap();
        check(layout(&session), [true, false, false, false, false, false]);
        session.live.occupancy.release_all_for_client(8);
        check(layout(&session), [true; 6]);
    }
}
