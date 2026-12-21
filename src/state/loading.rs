//! Presentation of non-interactive work. The request owns completion and cancellation.
use super::{MainViewState, attach_pending::waits::WaitKind};
use crate::core::CoreState;
use tasty_model::PhysicalRect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    View,
    Workspace,
    Pane,
    Tab,
    Surface,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct Loading {
    #[serde(skip)]
    pub conversion_error: Option<super::attach_pending::PendingId>,
    pub scope: Scope,
    #[serde(rename = "layout_id")]
    pub target: u32,
    #[serde(default)]
    pub replace: bool,
    pub message: Option<String>,
    pub progress: Option<f32>,
}

impl Loading {
    fn rect(
        &self,
        state: &MainViewState,
        core: &CoreState,
        work: PhysicalRect,
        scale: f32,
        screen: egui::Rect,
    ) -> Option<egui::Rect> {
        use crate::adapters::ui::to_egui_rect;
        if self.scope == Scope::View {
            return Some(screen);
        }
        let ws = core.workspace_at(state.active_workspace_index(core))?;
        match self.scope {
            Scope::Workspace => (ws.id == self.target).then(|| to_egui_rect(work, scale)),
            Scope::Pane | Scope::Tab => {
                let pane = if self.scope == Scope::Pane {
                    self.target
                } else {
                    core.find_pane_for_tab(self.target)?
                };
                let (_, mut rect) = state
                    .pane_rects(core, ws, work, scale)
                    .into_iter()
                    .find(|(id, _)| *id == pane)?;
                if self.scope == Scope::Tab {
                    if state.drawn_tab(ws.pane_layout().find_pane(pane)?)?.id != self.target {
                        return None;
                    }
                    rect = state.tab_content_rect(rect);
                }
                Some(to_egui_rect(rect, scale))
            }
            Scope::Surface => state
                .surface_rect_by_id(core, self.target, work, scale)
                .map(|r| to_egui_rect(r, scale)),
            Scope::View => None,
        }
    }

    fn covers(&self, core: &CoreState, sid: u32) -> bool {
        match self.scope {
            Scope::View => true,
            Scope::Workspace => core
                .find_workspace_index_for_surface(sid)
                .and_then(|(i, _)| core.workspace_at(i))
                .is_some_and(|ws| ws.id == self.target),
            Scope::Pane => core.find_pane_for_surface(sid) == Some(self.target),
            Scope::Tab => core.find_tab_for_surface(sid) == Some(self.target),
            Scope::Surface => sid == self.target,
        }
    }
}

impl MainViewState {
    fn loadings(&self, core: &CoreState) -> impl Iterator<Item = Loading> {
        let workspace = core
            .workspace_at(self.active_workspace_index(core))
            .map(|ws| ws.id);
        let requests = self
            .attach_pending
            .entries
            .iter()
            .filter(move |e| {
                e.wait_kind == WaitKind::Convert
                    && Some(e.workspace) == workspace
                    && e.visible
                    && e.view.strong_count() > 0
                    && e.live(core)
            })
            .map(|e| Loading {
                conversion_error: e.failed.then_some(e.id),
                scope: Scope::Surface,
                target: e.anchor,
                replace: e.failed,
                message: None,
                progress: None,
            });
        #[cfg(debug_assertions)]
        let requests = requests.chain(self.debug_loading.iter().cloned());
        requests
    }

    pub(crate) fn loading_surface(&self, core: &CoreState, sid: u32) -> bool {
        self.loadings(core).any(|l| l.covers(core, sid))
    }

    pub(crate) fn loading_regions(
        &self,
        core: &CoreState,
        work: PhysicalRect,
        scale: f32,
        screen: egui::Rect,
    ) -> impl Iterator<Item = (Loading, egui::Rect)> {
        self.loadings(core).filter_map(move |l| {
            let bounds = l.rect(self, core, work, scale, screen)?.intersect(screen);
            bounds.is_positive().then_some((l, bounds))
        })
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use tasty_model::PhysicalPx;

    #[test]
    fn guards_and_bounds_share_the_same_branch() {
        let (mut state, engine) = crate::state::tests::two_pane_fixture();
        let core = &engine.core_state;
        let work = PhysicalRect {
            x: PhysicalPx(10.),
            y: PhysicalPx(50.),
            width: PhysicalPx(1000.),
            height: PhysicalPx(500.),
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 600.));
        for (scope, target, shared) in [
            (Scope::View, 0, true),
            (Scope::Workspace, 1, true),
            (Scope::Pane, 20, false),
            (Scope::Tab, 201, false),
            (Scope::Surface, 201, false),
        ] {
            for replace in [true, false] {
                state.debug_loading = Some(Loading {
                    conversion_error: None,
                    scope,
                    target,
                    replace,
                    message: None,
                    progress: Some(0.5),
                });
                let (l, rect) = state
                    .loading_regions(core, work, 1., screen)
                    .next()
                    .unwrap();
                assert_eq!(l.replace, replace);
                assert_eq!(rect == screen, scope == Scope::View);
                assert!(state.loading_surface(core, 201));
                assert_eq!(state.loading_surface(core, 101), shared);
                assert!(state.command_surface_target(core).is_none());
                for (_, _, regions) in state.surface_regions(core, work, 1.) {
                    for region in regions {
                        let center = crate::adapters::ui::to_egui_rect(region.rect, 1.).center();
                        assert_eq!(
                            rect.contains(center),
                            state.loading_surface(core, region.id)
                        );
                    }
                }
            }
        }
        state.debug_loading = None;
        assert!(state.command_surface_target(core).is_some());
    }
}
