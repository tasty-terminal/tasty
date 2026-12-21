//! Translate committed user operations into practice events with their original object IDs.
use crate::app::journal::commands::CreatedStructure;
use crate::core::CoreState;
use crate::state::MainViewState;
use tasty_tutorial::PracticeEvent;

impl MainViewState {
    pub(crate) fn selected_tab_location(&self, engine: &CoreState) -> Option<(u32, u32, u32)> {
        let ws = engine.workspace_at(self.active_workspace_index(engine))?;
        let pane = ws
            .pane_layout()
            .find_pane(self.navigation.pane_id(ws).unwrap_or(0))?;
        Some((
            ws.id,
            pane.id,
            pane.tabs.get(self.navigation.tab_index(pane))?.id,
        ))
    }
    pub(crate) fn tab_selection_changed(
        &mut self,
        engine: &CoreState,
        before: Option<(u32, u32, u32)>,
    ) {
        if let (Some((workspace, pane, from)), Some((ws, p, to))) =
            (before, self.selected_tab_location(engine))
            && workspace == ws
            && pane == p
        {
            self.tutorial.observe(PracticeEvent::SwitchTab {
                workspace,
                pane,
                from,
                to,
            });
        }
    }
    pub(crate) fn observe_creation(&mut self, core: &CoreState, created: &CreatedStructure) {
        if self.tutorial.active.is_none() {
            return;
        }
        if let Some(event) = practice_event(core, created) {
            self.tutorial.observe(event);
        }
    }
}

fn practice_event(core: &CoreState, created: &CreatedStructure) -> Option<PracticeEvent> {
    let workspace_for_pane = |pane| {
        Some(
            core.workspace_at(core.find_workspace_index_for_pane(pane)?)?
                .id,
        )
    };
    Some(match *created {
        CreatedStructure::Tab { pane, tab } => PracticeEvent::NewTab {
            workspace: workspace_for_pane(pane)?,
            pane,
            tab,
        },
        CreatedStructure::Pane { target, pane } => PracticeEvent::SplitPane {
            workspace: workspace_for_pane(pane)?,
            original: target,
            new_pane: pane,
        },
        CreatedStructure::Surface { surface } => {
            let (index, pane) = core.find_workspace_index_for_surface(surface)?;
            PracticeEvent::SplitSurface {
                workspace: core.workspace_at(index)?.id,
                pane,
                tab: core.find_tab_for_surface(surface)?,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ui::chrome::tab_bar::{TabBarAction, apply_tab_bar_actions};
    use crate::state::tests::two_pane_fixture;

    #[test]
    fn committed_layout_actions_reach_the_practice_in_order() {
        for switch_by_click in [false, true] {
            let (mut view, session) = two_pane_fixture();
            let core = &session.core_state;
            let click_tab = |view: &mut MainViewState, index| {
                apply_tab_bar_actions(
                    view,
                    &session.read(),
                    vec![TabBarAction::SwitchTab {
                        pane_id: 10,
                        tab_index: index,
                    }],
                    &[],
                    160.0,
                    1.0,
                )
            };
            click_tab(&mut view, 0);
            let topic = tasty_tutorial::all_topics()
                .iter()
                .position(|t| t.id == "layout-practice")
                .unwrap();
            view.tutorial.request_start(topic);
            view.tutorial.start_pending();
            view.tutorial.begin_preparation();
            view.tutorial.prepared(tasty_tutorial::PracticeContext {
                workspace: 1,
                pane: 10,
                tab: 101,
            });
            view.tutorial.advance();

            view.observe_creation(core, &CreatedStructure::Surface { surface: 201 });
            assert!(!view.tutorial.ready());
            view.observe_creation(core, &CreatedStructure::Surface { surface: 101 });
            assert!(view.tutorial.ready());
            view.tutorial.advance();
            view.observe_creation(core, &CreatedStructure::Tab { pane: 10, tab: 102 });
            assert!(view.tutorial.ready());
            view.tutorial.advance();

            click_tab(&mut view, 0);
            assert!(
                !view.tutorial.ready(),
                "reselecting the original tab is not a switch"
            );
            click_tab(&mut view, 1);
            assert!(!view.tutorial.ready());
            if switch_by_click {
                click_tab(&mut view, 0);
            } else {
                view.goto_tab_in(core, Some(10), 0);
            }
            assert!(view.tutorial.ready());
            view.tutorial.advance();
            view.observe_creation(
                core,
                &CreatedStructure::Pane {
                    target: 10,
                    pane: 20,
                },
            );
            assert!(view.tutorial.ready());
        }
    }
}
