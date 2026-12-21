//! A journal poll or mirror operation settles the plugin popups whose scope disappeared in it.
use crate::app::App;
use crate::runtime::engine::engine_session::EngineId;
use std::collections::HashSet;
use std::sync::Arc;
use tasty_core::TreeIndex;

impl App {
    fn refresh_popup_owners(&mut self, engine: EngineId, index: Arc<TreeIndex>) -> Vec<u64> {
        let state = if let Some(window) = self.engines.window_of(engine) {
            self.view
                .views
                .get_mut(&window)
                .and_then(|view| view.as_main_mut())
                .map(|main| &mut main.state)
        } else {
            self.engines.parked_view_mut(engine)
        };
        let Some(state) = state else {
            return Vec::new();
        };
        state
            .popups
            .refresh_layout_snapshot(state.window_key.get(), index);
        state.popups.unresolved_plugin_ids()
    }

    pub(in crate::app) fn finish_journal_popup_layouts(
        &mut self,
        publications: Vec<crate::app::journal::PopupPublication>,
    ) {
        let mut missing = MissingPlugins::default();
        // A later batch can restore a local domain within this poll. An ACK failure can
        // change the final tree without invalidating an earlier batch's successful ACK.
        for batch in publications.chunk_by(|a, b| a.batch_id == b.batch_id) {
            let acknowledged = batch[0].acknowledged;
            for change in batch {
                let ids = self.refresh_popup_owners(change.engine, change.index.clone());
                missing.observe(change.engine, ids, acknowledged);
            }
        }
        for group in missing.0.chunk_by(|a, b| a.acknowledged == b.acknowledged) {
            let ids: Vec<_> = group.iter().map(|item| item.id).collect();
            self.finish_plugin_popup_layout_change(&ids, group[0].acknowledged);
        }
    }

    pub(in crate::app) fn popup_layout_before_mirror(
        &self,
        engine: Option<EngineId>,
    ) -> Option<(EngineId, Arc<TreeIndex>)> {
        let engine = engine?;
        Some((engine, self.engines.read(engine)?.tree_snapshot()))
    }

    pub(in crate::app) fn finish_mirror_popup_layout(
        &mut self,
        previous: Option<(EngineId, Arc<TreeIndex>)>,
    ) {
        let Some((engine, previous)) = previous else {
            return;
        };
        let Some(current) = self.engines.read(engine).map(|read| read.tree_snapshot()) else {
            return;
        };
        if !Arc::ptr_eq(&current, &previous) {
            let ids = self.refresh_popup_owners(engine, current);
            if !ids.is_empty() {
                self.finish_plugin_popup_layout_change(&ids, !self.journal.is_halted());
            }
        }
    }
}

struct MissingPlugin {
    engine: EngineId,
    id: u64,
    acknowledged: bool,
}

#[derive(Default)]
struct MissingPlugins(Vec<MissingPlugin>);

impl MissingPlugins {
    fn observe(&mut self, engine: EngineId, ids: Vec<u64>, acknowledged: bool) {
        let mut new: HashSet<_> = ids.iter().copied().collect();
        self.0
            .retain(|item| item.engine != engine || new.remove(&item.id));
        self.0.extend(
            ids.into_iter()
                .filter(|id| new.remove(id))
                .map(|id| MissingPlugin {
                    engine,
                    id,
                    acknowledged,
                }),
        );
    }
}
