//! Apply committed facts to the live tree without recreating surviving kind instances.
//!
//! Prepared objects and retired objects each have one owner. Resource execution is the caller's
//! responsibility; this module neither spawns a process nor reads a stored payload.

pub mod bootstrap;
mod layout;
mod replacement;
mod structure;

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
    /// Whether a retired leaf still holds a kind instance. A close captures the instances first,
    /// so a projection's retired values are expected to hold none.
    pub fn holds_object(&self) -> bool {
        let mut held = false;
        let mut look = |leaf: &SurfaceLeaf| held |= leaf.has_object();
        match self {
            Retired::Workspace(workspace) => pane_leaves(workspace.pane_layout(), &mut look),
            Retired::Pane(pane) => pane
                .tabs
                .iter()
                .for_each(|tab| tab.for_each_leaf(&mut look)),
            Retired::Tab(tab) => tab.for_each_leaf(&mut look),
            Retired::Surface(leaf) => look(leaf),
        }
        held
    }
}

fn pane_leaves(node: &tasty_model::PaneNode, f: &mut dyn FnMut(&SurfaceLeaf)) {
    match node {
        tasty_model::PaneNode::Leaf(pane) => pane.tabs.iter().for_each(|tab| tab.for_each_leaf(f)),
        tasty_model::PaneNode::Split { first, second, .. } => {
            pane_leaves(first, f);
            pane_leaves(second, f);
        }
    }
}

type Result<T> = std::result::Result<T, String>;

/// A mismatch halts publication. The caller must not publish any engine in a partially applied batch.
/// Both comparisons exclude content payloads, resource status, and View selections.
pub fn apply(
    engine: &mut CoreState,
    before: &JournalModel,
    batch: &DomainBatch,
    retired: &mut Vec<Retired>,
) -> Result<()> {
    preflight(engine, before, batch)?;
    for recorded in &batch.events {
        structure::apply_event(engine, &recorded.event, retired)?;
    }
    let mut after = before.clone();
    crate::evolve(&mut after, batch).map_err(|error| error.to_string())?;
    if live::core_canonical(engine) != Canonical::of_journal(&after, &SkipData) {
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

fn preflight(engine: &CoreState, before: &JournalModel, batch: &DomainBatch) -> Result<()> {
    if live::core_canonical(engine) != Canonical::of_journal(before, &SkipData) {
        return Err("live projection is not at the command's committed predecessor".into());
    }
    let mut after = before.clone();
    crate::evolve(&mut after, batch).map_err(|error| error.to_string())?;
    Ok(())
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
