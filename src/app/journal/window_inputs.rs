//! Owned window observations used to publish structural commands and resume visible surfaces.
use super::JournalApplication;

use super::commands::split_floor::{ShownWorkspace, SplitGeometry};
use crate::app::engine_registry::{RootId, SessionRoots, WindowAttachment};
use crate::state::navigation::NavigationState;

/// Window-owned facts only. A suspended window can leave this observation in place while the
/// session owner continues to resolve selection and displayed surfaces against its current tree.
pub(crate) struct JournalWindowInput {
    pub(in crate::app) attachment: WindowAttachment,
    pub(crate) navigation: NavigationState,
    pub(crate) geometry: SplitGeometry,
}

impl JournalApplication {
    /// Advance the same owners that will answer a committed command. Native Views supply only
    /// the observations captured before this round, and receive publication effects afterwards.
    pub(in crate::app) fn poll_sessions(
        &mut self,
        sessions: &mut SessionRoots,
        inputs: &[JournalWindowInput],
        plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        self.apply_window_inputs(inputs, sessions);
        self.poll_bootstrap(&mut sessions.ordered_mut(), plugins)
    }

    fn apply_window_inputs(&mut self, inputs: &[JournalWindowInput], sessions: &mut SessionRoots) {
        // Parked owners keep their last selection. A subsequent attachment must publish its own
        // defaults, even when the native window ID has been reused.
        self.completion_windows.retain(|id, binding| {
            if matches!(sessions.root_of(*id), Some(RootId::Window(_)))
                && !binding.current(sessions)
            {
                self.completion_views.remove(id);
                false
            } else {
                true
            }
        });
        let mut geometries: std::collections::HashMap<_, Vec<_>> = std::collections::HashMap::new();
        let mut displayed = Vec::new();
        for input in inputs {
            let id = input.attachment.engine;
            if !input.attachment.current(sessions) {
                continue;
            }
            let Some(session) = sessions.get(id) else {
                continue;
            };
            let core = &session.core_state;
            let navigation = &input.navigation;
            let selection = crate::model::StructurePresentationSnapshot::capture(
                core.workspaces(),
                core.categories(),
                navigation,
            );
            self.completion_windows.insert(id, input.attachment);
            self.update_completion_view(
                id,
                crate::runtime::journaling::journal_product::CompletionView::capture(
                    core, &selection,
                ),
            );
            let Some(workspace) = core.workspace_at(navigation.workspace_index(&core.workspaces()))
            else {
                continue;
            };
            geometries.entry(id).or_default().push(ShownWorkspace {
                workspace: workspace.id,
                geometry: input.geometry,
            });
            let surfaces: Vec<_> = workspace
                .pane_layout()
                .all_pane_ids()
                .into_iter()
                .filter_map(|id| workspace.pane_layout().find_pane(id))
                .filter_map(|pane| pane.tabs.get(navigation.tab_index(pane)))
                .flat_map(|tab| tab.all_surface_ids())
                .collect();
            displayed.push((id, surfaces));
        }
        self.split_geometries = geometries;
        for (id, surfaces) in displayed {
            let Some(session) = sessions.get_mut(id) else {
                continue;
            };
            session
                .borrow_mut()
                .reify_displayed_mirror_resources(&surfaces);
            for surface in surfaces {
                match self.activate_restored_surface(session, surface) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::error!("selected surface restore failed: {error}");
                        break;
                    }
                }
            }
        }
    }
}
