//! The server traverses relationships across windows, retaining evidence from each owning engine.
use crate::{
    core::state::child_liveness::ChildLiveness,
    runtime::{engine::engine_access::EngineRef, terminals::child_terminal::Relations},
};
use std::collections::{HashMap, HashSet};
#[derive(Default)]
pub(crate) struct World {
    pub(super) live: HashSet<u32>,
    pub(super) relations: Relations,
    pub(super) evidence: HashMap<u32, (ChildLiveness, Option<u64>)>,
    pub(super) workspace_names_by_surface: HashMap<u32, String>,
    pub(super) holders: HashMap<u32, u32>,
}
impl World {
    pub(crate) fn capture<'a>(engines: impl IntoIterator<Item = EngineRef<'a>>) -> Self {
        let mut world = Self::default();
        for e in engines {
            let owned = e.live_surface_ids();
            world
                .relations
                .extend_owned(e.runtime.child_terminals.relations(), &owned);
            for &sid in &owned {
                world.evidence.insert(
                    sid,
                    (
                        e.child_liveness_with_live(sid, &owned),
                        e.runtime.child_terminals.last_state_report_at(sid),
                    ),
                );
                if let Some(c) = e.live.occupancy.holder(sid) {
                    world.holders.insert(sid, c);
                }
            }
            for ws in e.core.workspaces() {
                for sid in ws.all_surface_ids() {
                    world
                        .workspace_names_by_surface
                        .insert(sid, ws.name.clone());
                }
            }
            world.live.extend(owned);
        }
        world
    }
}
