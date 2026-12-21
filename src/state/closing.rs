//! View-only user close projection. Runtime ownership remains with the journal.
use super::MainViewState;
use crate::runtime::engine::engine_read::EngineRead;
use std::collections::BTreeSet;

impl MainViewState {
    /// Explicit tab and pane commands preserve their last child. Only
    /// surface closes cascade to the parent (tasty_core::close_facts).
    pub(crate) fn can_project_close(
        core: &crate::core::CoreState,
        target: tasty_core::CloseTarget,
    ) -> bool {
        use tasty_core::CloseTarget as T;
        match target {
            T::Tab(id) => core
                .find_pane_for_tab(id)
                .and_then(|pane| core.find_pane_by_id(pane))
                .is_some_and(|pane| pane.tabs.len() > 1),
            T::Pane(id) => core
                .find_workspace_index_for_pane(id)
                .and_then(|index| core.workspace_at(index))
                .is_some_and(|ws| ws.pane_layout().all_pane_ids().len() > 1),
            T::Workspace(_) | T::Surface(_) => true,
        }
    }

    pub(crate) fn hide_user_targets(
        &mut self,
        engine: &EngineRead<'_>,
        targets: impl IntoIterator<Item = u32>,
    ) {
        let mut next = self.closing.clone();
        next.extend(targets);
        if self.project_closing(engine, next) {
            self.close_frame_pending = true;
        }
    }

    pub(crate) fn project_closing(&mut self, engine: &EngineRead<'_>, next: BTreeSet<u32>) -> bool {
        if self.closing == next {
            return false;
        }
        let old = self.focused_surface_id(engine);
        self.closing = next;
        if let Some(old) = old
            && self.closing.contains(&old)
        {
            self.select_after_close(engine, old);
        }
        true
    }

    fn select_after_close(&mut self, engine: &EngineRead<'_>, sid: u32) {
        let Some((index, pid)) = engine.find_workspace_index_for_surface(sid) else {
            return;
        };
        let Some(ws) = engine.workspace_at(index) else {
            return;
        };
        let Some(pane) = ws.pane_layout().find_pane(pid) else {
            return;
        };
        let Some(tab) = pane.tabs.iter().position(|tab| tab.contains_surface(sid)) else {
            return;
        };
        let available = |id: &u32| !self.closing.contains(id);
        let sibling = pane.tabs[tab]
            .all_surface_ids()
            .into_iter()
            .chain(self.pane_sibling_tab_focus_candidates(pane, tab))
            .chain(ws.all_surface_ids())
            .find(available);
        if let Some(target) = sibling {
            self.reveal_surface(engine, target);
            return;
        }
        // A cascade can retire the whole workspace. Keep the destination's
        // existing selection whenever it survives the batch.
        let all = engine.workspaces();
        let candidates = (index + 1..all.len()).chain((0..index).rev());
        for same_category in [true, false] {
            for next in candidates.clone() {
                let Some(candidate) = engine.workspace_at(next) else {
                    continue;
                };
                if (candidate.category == ws.category) != same_category {
                    continue;
                }
                if let Some(target) = candidate.all_surface_ids().into_iter().find(available) {
                    self.switch_workspace(engine, next);
                    if self.focused_surface_id(engine).is_none() {
                        self.reveal_surface(engine, target);
                    }
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn close_moves_only_the_user_selection_and_does_not_rewind_it() {
        let (mut state, session) = crate::state::tests::two_pane_fixture();
        let read = session.read();
        let live = read.live_surface_ids();
        assert_eq!(state.focused_surface_id(&read), Some(201));
        assert!(state.project_closing(&read, [201].into()));
        let selected = state.focused_surface_id(&read).unwrap();
        assert_ne!(selected, 201);
        assert_eq!(read.live_surface_ids(), live);
        assert!(state.project_closing(&read, Default::default()));
        assert_eq!(state.focused_surface_id(&read), Some(selected));
        assert!(state.project_closing(&read, [201].into()));
        assert_eq!(state.focused_surface_id(&read), Some(selected));
    }
}
