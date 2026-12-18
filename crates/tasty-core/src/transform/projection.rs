//! Apply committed facts to the live tree without recreating surviving kind instances.
//!
//! Prepared objects and retired objects each have one owner. Resource execution is the caller's
//! responsibility; this module neither spawns a process nor reads a stored payload.

pub mod bootstrap;
mod layout;
mod replacement;
mod structure;
mod transfer;
pub use transfer::{apply_mirror_transfer, apply_transfer};

use crate::{DomainBatch, DomainEvent, JournalModel};

use crate::CoreState;
use crate::canonical::{Canonical, SkipData, live};
use tasty_model::{Pane, SurfaceDescriptor, SurfaceLeaf, Tab, Workspace};

pub enum Retired {
    Workspace(Workspace),
    Pane(Pane),
    Tab(Tab),
    Surface(SurfaceLeaf),
}

impl Retired {
    /// Moves out the kind instances a retired value still holds. A close usually captures the
    /// instances first; a close path whose capture leaves one behind hands it to the caller here.
    pub fn take_objects(&mut self) -> Vec<Box<dyn tasty_model::Surface>> {
        let mut out = Vec::new();
        let mut take = |leaf: &mut SurfaceLeaf| out.extend(leaf.take_object());
        match self {
            Retired::Workspace(workspace) => {
                pane_leaves_mut(workspace.pane_layout_mut(), &mut take)
            }
            Retired::Pane(pane) => pane
                .tabs
                .iter_mut()
                .for_each(|tab| tab.for_each_leaf_mut(&mut take)),
            Retired::Tab(tab) => tab.for_each_leaf_mut(&mut take),
            Retired::Surface(leaf) => take(leaf),
        }
        out
    }
}

fn pane_leaves_mut(node: &mut tasty_model::PaneNode, f: &mut dyn FnMut(&mut SurfaceLeaf)) {
    match node {
        tasty_model::PaneNode::Leaf(pane) => pane
            .tabs
            .iter_mut()
            .for_each(|tab| tab.for_each_leaf_mut(f)),
        tasty_model::PaneNode::Split { first, second, .. } => {
            pane_leaves_mut(first, f);
            pane_leaves_mut(second, f);
        }
    }
}

type Result<T> = std::result::Result<T, String>;

/// A mismatch halts publication. The caller must not publish any engine in a partially applied batch.
/// Both comparisons exclude content payloads, resource status, and the View selection cells of
/// tree nodes (`canonical::DIGEST_EXCLUDED`).
pub fn apply(
    engine: &mut CoreState,
    before: &JournalModel,
    batch: &DomainBatch,
    retired: &mut Vec<Retired>,
) -> Result<()> {
    let after = preflight(engine, before, batch)?;
    apply_checked(engine, batch, retired, &after)
}

fn apply_checked(
    engine: &mut CoreState,
    batch: &DomainBatch,
    retired: &mut Vec<Retired>,
    after: &JournalModel,
) -> Result<()> {
    for recorded in &batch.events {
        structure::apply_event(engine, &recorded.event, retired)?;
    }
    verify_after(engine, after)
}

fn verify_after(engine: &mut CoreState, after: &JournalModel) -> Result<()> {
    if live::core_canonical(engine) != Canonical::of_journal(after, &SkipData) {
        return Err("committed live projection differs from the canonical result".into());
    }
    engine.committed_structure_revision = after.applied.revision;
    for (id, surface) in &after.surfaces {
        engine.set_surface_activation_generation(
            *id,
            surface.activation.map(|activation| activation.generation),
        );
    }
    Ok(())
}

fn preflight(
    engine: &CoreState,
    before: &JournalModel,
    batch: &DomainBatch,
) -> Result<JournalModel> {
    if live::core_canonical(engine) != Canonical::of_journal(before, &SkipData) {
        return Err("live projection is not at the command's committed predecessor".into());
    }
    let mut after = before.clone();
    crate::evolve(&mut after, batch).map_err(|error| error.to_string())?;
    Ok(after)
}

fn workspace(engine: &mut CoreState, id: u32) -> Result<&mut Workspace> {
    engine
        .local_workspaces_mut()
        .iter_mut()
        .find(|workspace| workspace.id == id)
        .ok_or_else(|| format!("local workspace {id} is missing"))
}

fn pane(engine: &mut CoreState, id: u32) -> Result<&mut Pane> {
    engine
        .local_workspaces_mut()
        .iter_mut()
        .find_map(|workspace| workspace.pane_layout_mut().find_pane_mut(id))
        .ok_or_else(|| format!("local pane {id} is missing"))
}

fn tab(engine: &mut CoreState, id: u32) -> Result<&mut Tab> {
    engine
        .local_workspaces_mut()
        .iter_mut()
        .find_map(|workspace| layout::find_tab_mut(workspace.pane_layout_mut(), id))
        .ok_or_else(|| format!("local tab {id} is missing"))
}
