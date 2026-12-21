use crate::app::App;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::display::pins::{Selection, Stage};
use winit::window::WindowId;

impl App {
    pub(super) fn selected_path(&self, engine: EngineId) -> Option<Selection> {
        let window = self.engines.window_of(engine)?;
        let (main, engine) = self.engines().window_pair(window)?;
        Some(Selection::read(
            &main.state.navigation,
            &engine.core.workspaces(),
        ))
    }

    pub(crate) fn pin_display_tab(
        &mut self,
        window: WindowId,
        tab: u32,
        stage: Option<Stage>,
    ) -> Result<(), String> {
        let display = self.engines.of_window(window).ok_or("display missing")?;
        let main = *self
            .display_relations
            .attached
            .get(&display)
            .ok_or("display is not attached")?;
        let pane = self
            .engines
            .get(display)
            .and_then(|e| e.core.find_pane_for_tab(tab))
            .ok_or("tab not in display")?;
        if let Some(stage) = stage {
            let source = self
                .selected_path(main)
                .and_then(|s| s.0[stage as usize])
                .ok_or("main selection unavailable")?;
            self.display_relations
                .pins
                .entry(display)
                .or_default()
                .set(stage, source, tab, pane);
        } else if let Some(pins) = self.display_relations.pins.get_mut(&display) {
            pins.remove(tab);
        }
        Ok(())
    }

    pub(crate) fn sync_display_pins(&mut self) {
        let links: Vec<_> = self
            .display_relations
            .attached
            .iter()
            .map(|(&d, &m)| (d, m))
            .collect();
        for (wid, view) in &mut self.view.views {
            if let Some(main) = view.as_main_mut()
                && self
                    .engines
                    .of_window(*wid)
                    .is_none_or(|e| !links.iter().any(|(_, m)| *m == e))
            {
                main.state.navigation.stop_display_changes();
            }
        }
        let mut paths = std::collections::BTreeMap::new();
        for &(display, main) in &links {
            if let Some(window) = self.engines.window_of(main)
                && let Some(view) = self
                    .view
                    .views
                    .get_mut(&window)
                    .and_then(|w| w.as_main_mut())
            {
                paths
                    .entry(main)
                    .or_insert_with(|| view.state.navigation.take_display_changes());
            }
            if self.engines.window_of(display).is_none() || self.engines.window_of(main).is_none() {
                self.display_relations.baselines.remove(&display);
            }
        }
        for (display, main) in links {
            let Some(wid) = self.engines.window_of(display) else {
                continue;
            };
            let Some(after) = self.selected_path(main) else {
                continue;
            };
            let Some(mut before) = self.display_relations.baselines.insert(display, after) else {
                continue;
            };
            let Some(pins) = self.display_relations.pins.get_mut(&display) else {
                continue;
            };
            let (Some(parent), Some(child)) = (self.engines.get(main), self.engines.get(display))
            else {
                continue;
            };
            pins.reconcile(
                |stage, id| match stage {
                    Stage::Workspace => parent.core.has_workspace(id),
                    Stage::Pane => parent.core.find_pane_by_id(id).is_some(),
                    Stage::Tab => parent.core.find_pane_for_tab(id).is_some(),
                    Stage::Surface => parent.core.has_surface(id),
                },
                |tab| child.core.find_pane_for_tab(tab),
            );
            let Some(view) = self.view.views.get_mut(&wid).and_then(|w| w.as_main_mut()) else {
                continue;
            };
            for next in paths[&main].iter().copied().chain(std::iter::once(after)) {
                if next == before {
                    continue;
                }
                let changes = pins.changes(before, next, |id| {
                    view.state
                        .navigation
                        .tab_id(child.core.find_pane_by_id(id)?)
                });
                before = next;
                if let Some(focus) = changes.focus {
                    for (pane, tab) in changes.selected_tabs {
                        if let Some(pane) = child.core.find_pane_by_id(pane) {
                            view.state
                                .navigation
                                .select_tab(&child.core.workspaces(), pane, tab);
                        }
                    }
                    view.state.attach_pending.deselect();
                    view.state.select_pane(child.core, focus);
                    view.base.state.dirty = true;
                    view.base.winit.request_redraw();
                }
            }
        }
    }
}
