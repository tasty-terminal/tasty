//! ID-based navigation over the selection cells of tree nodes. The owner decides whether the
//! choices are a local View's selection or the defaults of a headless command context. Selection
//! operations write node cells only; reconciling never changes structure or the tree index.
//!
//! A parent node holds which child it shows (see `tasty_model::SelectionCell` and friends). Nodes that
//! share a domain id share one choice, as the former id-keyed maps did: a single choice is written
//! to every node with that id, and operations that read and write many entries run the former map
//! algorithm on a [`SelectionScratch`] loaded from the tree and store it back to every node.

use std::collections::HashMap;
use tasty_core::workspaces::WorkspaceRead;

use crate::model::{ChildSelection, NodeKey, Pane, SurfaceId, Tab, Workspace, WorkspaceId};

/// One owner's navigation: the selection generation and collapsed categories. The choices
/// themselves live on the nodes of the tree the owner reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct NavigationState {
    /// Selection intent generation; never a structural revision or journal input.
    #[cfg(any(feature = "gui", debug_assertions, test))]
    generation: std::sync::Arc<()>,
    #[cfg(feature = "gui")]
    display_changes: Option<Vec<crate::state::display::pins::Selection>>,
    pub(crate) collapsed_categories: std::sync::Arc<std::collections::HashSet<u32>>,
}

impl NavigationState {
    pub(crate) fn collapsed_categories_mut(&mut self) -> &mut std::collections::HashSet<u32> {
        std::sync::Arc::make_mut(&mut self.collapsed_categories)
    }

    pub(crate) fn apply_replacement(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        replacement: tasty_core::Replacement,
    ) {
        let mut scratch = SelectionScratch::load(workspaces);
        scratch.apply_replacement(replacement);
        self.store(workspaces, scratch);
    }
    #[cfg(feature = "gui")]
    pub(crate) fn generation(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.generation)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn matches_generation(&self, generation: &std::sync::Weak<()>) -> bool {
        self.generation().ptr_eq(generation)
    }
    #[cfg(any(feature = "gui", debug_assertions, test))]
    fn note_selection_change(&mut self, _ws: &WorkspaceRead<'_>, changed: bool) -> bool {
        if changed {
            self.generation = std::sync::Arc::new(());
            #[cfg(feature = "gui")]
            if self.display_changes.is_some() {
                let selection = crate::state::display::pins::Selection::read(self, _ws);
                if let Some(changes) = self.display_changes.as_mut() {
                    changes.push(selection);
                }
            }
        }
        changed
    }

    #[cfg(feature = "gui")]
    pub(crate) fn take_display_changes(&mut self) -> Vec<crate::state::display::pins::Selection> {
        self.display_changes.replace(Vec::new()).unwrap_or_default()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn stop_display_changes(&mut self) {
        self.display_changes = None;
    }

    /// Write the scratch to every node of the tree, an absent entry as an empty cell, and renew
    /// the generation once if any operation on the scratch noted a change.
    pub(crate) fn store(&mut self, workspaces: &WorkspaceRead<'_>, scratch: SelectionScratch) {
        let nodes = workspaces.selection_nodes();
        workspaces
            .workspace_selection()
            .write_selection(scratch.workspace);
        for workspace in nodes.workspaces {
            workspace.pane_selection().write_selection(
                scratch
                    .panes
                    .get(&workspace.id)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        for pane in nodes.panes {
            pane.tab_selection().write_selection(
                scratch
                    .selected_tabs
                    .get(&pane.id)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        for tab in nodes.tabs {
            tab.surface_selection()
                .write_selection(scratch.surfaces.get(&tab.id).cloned().unwrap_or_default());
        }
        for split in nodes.splits {
            split
                .hint()
                .write_selection(scratch.split_hints.get(&split.id()).copied());
        }
        #[cfg(feature = "gui")]
        self.note_selection_change(workspaces, scratch.changed);
    }

    #[cfg(feature = "gui")]
    pub(crate) fn restore(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        restored: &crate::model::RestoredPresentation,
    ) {
        self.collapsed_categories = restored.selection.collapsed_categories.clone().into();
        let mut scratch = SelectionScratch::load(workspaces);
        scratch.split_hints = restored.selection.split_hints.clone();
        scratch.reconcile(workspaces);
        if let Some(id) = restored.active_workspace {
            scratch.select_workspace(workspaces, id);
        }
        scratch.apply_snapshot(workspaces, &restored.selection);
        self.store(workspaces, scratch);
    }

    #[cfg(all(feature = "gui", test))]
    pub(crate) fn apply_snapshot(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        selection: &crate::model::StructurePresentationSnapshot,
    ) {
        let mut scratch = SelectionScratch::load(workspaces);
        scratch.apply_snapshot(workspaces, selection);
        self.store(workspaces, scratch);
    }

    pub(crate) fn workspace_id(&self, workspaces: &WorkspaceRead<'_>) -> Option<WorkspaceId> {
        workspaces
            .workspace_selection()
            .resolve(&workspace_ids(workspaces))
    }

    pub(crate) fn workspace_index(&self, workspaces: &WorkspaceRead<'_>) -> usize {
        self.workspace_id(workspaces)
            .and_then(|id| workspaces.iter().position(|ws| ws.id == id))
            .unwrap_or(0)
    }

    pub(crate) fn pane_id(&self, workspace: &Workspace) -> Option<u32> {
        let cell = workspace.pane_selection();
        cell.selected()
            .filter(|id| workspace.pane_layout().find_pane(*id).is_some())
            .or_else(|| cell.resolve(&workspace.pane_layout().all_pane_ids()))
    }

    pub(crate) fn tab_id(&self, pane: &Pane) -> Option<u32> {
        resolve_tab(pane, &pane.tab_selection().get())
    }

    pub(crate) fn tab_index(&self, pane: &Pane) -> usize {
        tab_index(pane, self.tab_id(pane))
    }

    pub(crate) fn surface_id(&self, tab: &Tab) -> Option<SurfaceId> {
        let cell = tab.surface_selection();
        cell.selected()
            .filter(|id| tab.contains_surface(*id))
            .or_else(|| cell.resolve(&surface_ids(tab)))
    }

    #[cfg(any(feature = "gui", debug_assertions, test))]
    pub(crate) fn select_workspace(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        id: WorkspaceId,
    ) -> bool {
        let cell = workspaces.workspace_selection();
        let mut selection = cell.get();
        let changed = selection.select(id, workspace_ids(workspaces));
        cell.write_selection(selection);
        self.note_selection_change(workspaces, changed)
    }

    #[cfg(any(feature = "gui", test))]
    pub(crate) fn select_pane(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        workspace: &Workspace,
        id: u32,
    ) -> bool {
        if workspace.pane_layout().find_pane(id).is_none() {
            return false;
        }
        let changed = self.pane_id(workspace) != Some(id);
        for node in workspaces.selection_nodes().workspaces {
            if node.id == workspace.id {
                node.pane_selection().write_selection(ChildSelection {
                    selected: Some(id),
                    previous_order: workspace.pane_layout().all_pane_ids(),
                });
            }
        }
        self.note_selection_change(workspaces, changed)
    }

    #[cfg(any(feature = "gui", debug_assertions, test))]
    pub(crate) fn select_tab(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        pane: &Pane,
        id: u32,
    ) -> bool {
        let mut selection = pane.tab_selection().get();
        let changed = selection.select(id, tab_ids(pane));
        for node in workspaces.selection_nodes().panes {
            if node.id == pane.id {
                node.tab_selection().write_selection(selection.clone());
            }
        }
        self.note_selection_change(workspaces, changed)
    }

    #[cfg(any(feature = "gui", test))]
    pub(crate) fn select_surface(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        tab: &Tab,
        id: SurfaceId,
    ) -> bool {
        if !tab.contains_surface(id) {
            return false;
        }
        let changed = self.surface_id(tab) != Some(id);
        for node in workspaces.selection_nodes().tabs {
            if node.id == tab.id {
                node.surface_selection().write_selection(ChildSelection {
                    selected: Some(id),
                    previous_order: surface_ids(tab),
                });
            }
        }
        self.note_selection_change(workspaces, changed)
    }

    #[cfg(any(feature = "gui", debug_assertions, test))]
    pub(crate) fn goto_tab(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        pane: &Pane,
        index: usize,
    ) -> crate::model::TabSwitch {
        let Some(tab) = pane.tabs.get(index) else {
            return crate::model::TabSwitch::OutOfRange {
                tabs: pane.tabs.len(),
            };
        };
        if self.select_tab(workspaces, pane, tab.id) {
            crate::model::TabSwitch::Switched
        } else {
            crate::model::TabSwitch::AlreadyActive
        }
    }

    #[cfg(test)]
    pub(crate) fn remap_surface_selection(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        removed: u32,
        replacement: u32,
    ) {
        let mut scratch = SelectionScratch::load(workspaces);
        scratch.remap_surface_selection(removed, replacement);
        self.store(workspaces, scratch);
    }

    /// Apply the current structural result. Surviving siblings retain their selection. Replaced
    /// containers enter their first descendants. Initialize new children without
    /// selecting them in their already existing parent.
    pub(crate) fn reconcile(&mut self, workspaces: &WorkspaceRead<'_>) {
        let mut scratch = SelectionScratch::load(workspaces);
        scratch.reconcile(workspaces);
        self.store(workspaces, scratch);
    }
}

/// The node choices of one tree, keyed by node id like the former navigation maps. Operations
/// that read and write several entries run here in the former order and are stored back to every
/// node with [`NavigationState::store`]. Mirror construction also builds on a scratch before the
/// new nodes are installed.
#[derive(Debug, Default)]
pub(crate) struct SelectionScratch {
    workspace: ChildSelection,
    panes: HashMap<WorkspaceId, ChildSelection>,
    selected_tabs: HashMap<u32, ChildSelection>,
    surfaces: HashMap<u32, ChildSelection>,
    split_hints: HashMap<NodeKey, bool>,
    /// A selection operation reported a change; the generation is renewed once on store.
    #[cfg(feature = "gui")]
    changed: bool,
}

impl SelectionScratch {
    /// Read every node cell. Nodes sharing a domain id hold one value.
    pub(crate) fn load(workspaces: &WorkspaceRead<'_>) -> Self {
        let nodes = workspaces.selection_nodes();
        let mut scratch = Self {
            workspace: workspaces.workspace_selection().get(),
            ..Self::default()
        };
        let mut seen = HashMap::new();
        for workspace in nodes.workspaces {
            let value = workspace.pane_selection().get();
            same_as_seen(&mut seen, ("workspace", workspace.id), value.clone());
            if !value.is_empty() {
                scratch.panes.insert(workspace.id, value);
            }
        }
        let mut seen = HashMap::new();
        for pane in nodes.panes {
            let value = pane.tab_selection().get();
            same_as_seen(&mut seen, pane.id, value.clone());
            if !value.is_empty() {
                scratch.selected_tabs.insert(pane.id, value);
            }
        }
        let mut seen = HashMap::new();
        for tab in nodes.tabs {
            let value = tab.surface_selection().get();
            same_as_seen(&mut seen, tab.id, value.clone());
            if !value.is_empty() {
                scratch.surfaces.insert(tab.id, value);
            }
        }
        for split in nodes.splits {
            if let Some(hint) = split.hint().get() {
                scratch.split_hints.insert(split.id(), hint);
            }
        }
        scratch
    }

    #[cfg(feature = "gui")]
    fn note(&mut self, changed: bool) -> bool {
        self.changed |= changed;
        changed
    }

    fn apply_replacement(&mut self, replacement: tasty_core::Replacement) {
        match replacement.source.kind {
            tasty_core::IdKind::Workspace
                if self.workspace.selected == Some(replacement.target.id) =>
            {
                self.workspace.selected = Some(replacement.source.id);
                #[cfg(feature = "gui")]
                self.note(true);
            }
            tasty_core::IdKind::Surface => {
                self.remap_surface_selection(replacement.target.id, replacement.source.id)
            }
            tasty_core::IdKind::Tab => {
                self.remap_tab_selection(replacement.target.id, replacement.source.id)
            }
            tasty_core::IdKind::Pane => {
                self.remap_pane_selection(replacement.target.id, replacement.source.id)
            }
            _ => {}
        }
    }

    #[cfg(feature = "gui")]
    fn apply_snapshot(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        selection: &crate::model::StructurePresentationSnapshot,
    ) {
        self.split_hints
            .extend(selection.split_hints.iter().map(|(id, hint)| (*id, *hint)));
        self.reconcile(workspaces);
        for ws in workspaces {
            if let Some(id) = selection.panes.get(&ws.id) {
                self.select_pane(ws, *id);
            }
            for id in ws.pane_layout().all_pane_ids() {
                let Some(pane) = ws.pane_layout().find_pane(id) else {
                    continue;
                };
                if let Some(id) = selection.selected_tabs.get(&pane.id) {
                    self.select_tab(pane, *id);
                }
                for tab in &pane.tabs {
                    if let Some(id) = selection.surfaces.get(&tab.id) {
                        self.select_surface(tab, *id);
                    }
                }
            }
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn pane_id(&self, workspace: &Workspace) -> Option<u32> {
        self.panes
            .get(&workspace.id)
            .and_then(|choice| choice.resolve(&workspace.pane_layout().all_pane_ids()))
            .or_else(|| workspace.pane_layout().all_pane_ids().first().copied())
    }

    #[cfg(feature = "gui")]
    pub(crate) fn surface_id(&self, tab: &Tab) -> Option<SurfaceId> {
        self.surfaces
            .get(&tab.id)
            .and_then(|choice| choice.resolve(&surface_ids(tab)))
            .or_else(|| surface_ids(tab).first().copied())
    }

    #[cfg(feature = "gui")]
    pub(crate) fn tab_id(&self, pane: &Pane) -> Option<u32> {
        let selection = self
            .selected_tabs
            .get(&pane.id)
            .cloned()
            .unwrap_or_default();
        resolve_tab(pane, &selection)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn tab_index(&self, pane: &Pane) -> usize {
        tab_index(pane, self.tab_id(pane))
    }

    #[cfg(all(test, feature = "gui"))]
    pub(crate) fn split_hint(&self, node: NodeKey) -> Option<bool> {
        self.split_hints.get(&node).copied()
    }

    #[cfg(test)]
    pub(crate) fn split_hint_count(&self) -> usize {
        self.split_hints.len()
    }

    #[cfg(feature = "gui")]
    fn select_workspace(&mut self, workspaces: &WorkspaceRead<'_>, id: WorkspaceId) -> bool {
        let changed = self.workspace.select(id, workspace_ids(workspaces));
        self.note(changed)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn select_pane(&mut self, workspace: &Workspace, id: u32) -> bool {
        if workspace.pane_layout().find_pane(id).is_none() {
            return false;
        }
        let changed = self.pane_id(workspace) != Some(id);
        self.panes
            .entry(workspace.id)
            .or_default()
            .select(id, workspace.pane_layout().all_pane_ids());
        self.note(changed)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn select_tab(&mut self, pane: &Pane, id: u32) -> bool {
        let changed = self
            .selected_tabs
            .entry(pane.id)
            .or_default()
            .select(id, tab_ids(pane));
        self.note(changed)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn select_surface(&mut self, tab: &Tab, id: SurfaceId) -> bool {
        if !tab.contains_surface(id) {
            return false;
        }
        let changed = self.surface_id(tab) != Some(id);
        self.surfaces
            .entry(tab.id)
            .or_default()
            .select(id, surface_ids(tab));
        self.note(changed)
    }

    // The wire supplies the initial selection. Later snapshots repair the local path
    // bottom-up, so a replaced container can reset the entire path beneath it.
    #[cfg(feature = "gui")]
    pub(crate) fn initialize_surface(&mut self, tab: &Tab, surface: u32) {
        let choice = self.surfaces.entry(tab.id).or_default();
        choice.selected.get_or_insert(surface);
        choice.reconcile(surface_ids(tab));
    }

    #[cfg(feature = "gui")]
    pub(crate) fn initialize_tab(&mut self, pane: &Pane, index: usize) {
        let choice = self.selected_tabs.entry(pane.id).or_default();
        if choice.selected.is_none() {
            choice.selected = pane.tabs.get(index).map(|tab| tab.id);
        }
        self.repair_tab(pane, false);
    }

    #[cfg(feature = "gui")]
    pub(crate) fn initialize_pane(&mut self, workspace: &Workspace, pane: u32) {
        let choice = self.panes.entry(workspace.id).or_default();
        // A saved, disconnected remote row has a synthetic pane 0. Attaching
        // it for the first time must respect the server's initial selection.
        if choice.selected.is_none() || choice.selected == Some(0) {
            choice.selected = Some(pane);
        }
        if let Some(id) = self.repair_pane(workspace, false)
            && let Some(target) = workspace.pane_layout().find_pane(id)
        {
            self.repair_tab(target, true);
        }
    }

    /// Return the pane whose descendants must be entered from the beginning.
    fn repair_pane(&mut self, ws: &Workspace, first: bool) -> Option<u32> {
        let choice = self.panes.entry(ws.id).or_default();
        let replaced = repair(choice, ws.pane_layout().all_pane_ids(), first);
        choice.selected.filter(|_| replaced)
    }

    fn repair_tab(&mut self, pane: &Pane, first: bool) {
        let choice = self.selected_tabs.entry(pane.id).or_default();
        if repair(choice, tab_ids(pane), first)
            && let Some(tab) = pane.tabs.iter().find(|tab| Some(tab.id) == choice.selected)
        {
            repair(
                self.surfaces.entry(tab.id).or_default(),
                surface_ids(tab),
                true,
            );
        }
    }
    /// The default-focus hint of a split node being built.
    #[cfg(feature = "gui")]
    pub(crate) fn set_split_hint(&mut self, node: NodeKey, focus_second: bool) {
        self.split_hints.insert(node, focus_second);
    }

    fn remap_surface_selection(&mut self, removed: u32, replacement: u32) {
        for selected in self.surfaces.values_mut() {
            if selected.selected == Some(removed) {
                selected.selected = Some(replacement);
            }
        }
    }
    fn remap_tab_selection(&mut self, removed: u32, replacement: u32) {
        for selection in self.selected_tabs.values_mut() {
            if selection.selected == Some(removed) {
                selection.selected = Some(replacement);
            }
        }
    }
    fn remap_pane_selection(&mut self, removed: u32, replacement: u32) {
        for selected in self.panes.values_mut() {
            if selected.selected == Some(removed) {
                selected.selected = Some(replacement);
            }
        }
    }

    fn reconcile(&mut self, workspaces: &WorkspaceRead<'_>) {
        let replaced = repair(&mut self.workspace, workspace_ids(workspaces), false);
        self.panes
            .retain(|ws, _| workspaces.iter().any(|w| w.id == *ws));
        let mut pane_ids = Vec::new();
        let mut live_tabs = Vec::new();
        let mut split_nodes = Vec::new();
        for ws in workspaces {
            let enter = self.repair_pane(ws, replaced && self.workspace.selected == Some(ws.id));
            for id in ws.pane_layout().all_pane_ids() {
                let Some(pane) = ws.pane_layout().find_pane(id) else {
                    continue;
                };
                pane_ids.push(id);
                self.repair_tab(pane, enter == Some(id));
                for tab in &pane.tabs {
                    live_tabs.push(tab.id);
                    if let Some(layout) = tab.layout_if_initialized() {
                        layout.split_node_ids(&mut split_nodes);
                    }
                    self.surfaces
                        .entry(tab.id)
                        .or_default()
                        .reconcile(surface_ids(tab));
                }
            }
        }
        self.split_hints.retain(|id, _| split_nodes.contains(id));
        self.selected_tabs.retain(|id, _| pane_ids.contains(id));
        self.surfaces.retain(|id, _| live_tabs.contains(id));
    }
}

/// Nodes that share a domain id must hold one choice; a divergence means a write skipped a node.
fn same_as_seen<K, V>(seen: &mut HashMap<K, V>, key: K, value: V)
where
    K: std::hash::Hash + Eq + std::fmt::Debug,
    V: PartialEq + std::fmt::Debug,
{
    match seen.get(&key) {
        Some(previous) => debug_assert_eq!(
            previous, &value,
            "nodes sharing {key:?} hold different selections"
        ),
        None => {
            seen.insert(key, value);
        }
    }
}

/// Only a lost selection resets descendants. Initial selection and reorder keep history.
fn repair(choice: &mut ChildSelection, order: Vec<u32>, first: bool) -> bool {
    let lost = choice.selected.is_some_and(|id| !order.contains(&id));
    if first {
        choice.selected = order.first().copied();
    }
    choice.reconcile(order);
    lost || first
}

fn resolve_tab(pane: &Pane, selection: &ChildSelection) -> Option<u32> {
    selection
        .resolve(&tab_ids(pane))
        .or_else(|| pane.tabs.first().map(|tab| tab.id))
}

fn tab_index(pane: &Pane, id: Option<u32>) -> usize {
    id.and_then(|id| pane.tabs.iter().position(|tab| tab.id == id))
        .unwrap_or(0)
}

fn surface_ids(tab: &Tab) -> Vec<SurfaceId> {
    tab.layout_if_initialized()
        .map(|layout| layout.all_surface_ids())
        .unwrap_or_default()
}

fn workspace_ids(workspaces: &WorkspaceRead<'_>) -> Vec<u32> {
    workspaces.iter().map(|ws| ws.id).collect()
}

fn tab_ids(pane: &Pane) -> Vec<u32> {
    pane.tabs.iter().map(|tab| tab.id).collect()
}

#[cfg(all(test, feature = "gui"))]
#[path = "navigation/tests/node_parity_tests.rs"]
mod node_parity_tests;
#[cfg(test)]
mod tests;

impl crate::model::StructurePresentation for NavigationState {
    fn split_focus_second(&self, node: &crate::model::SplitNode) -> bool {
        node.hint().get().unwrap_or(true)
    }
    fn category_collapsed(&self, category: u32) -> bool {
        self.collapsed_categories.contains(&category)
    }
    fn pane_id(&self, workspace: &Workspace) -> Option<u32> {
        self.pane_id(workspace)
    }
    fn tab_index(&self, pane: &Pane) -> usize {
        self.tab_index(pane)
    }
    fn surface_id(&self, tab: &Tab) -> Option<SurfaceId> {
        self.surface_id(tab)
    }
}

#[test]
fn a_replaced_active_workspace_follows_the_incoming_workspace_only() {
    let entity = |id| tasty_core::EntityId {
        kind: tasty_core::IdKind::Workspace,
        id,
    };
    for (selected, expected) in [(1, 1), (2, 1), (3, 3)] {
        let mut scratch = SelectionScratch::default();
        scratch.workspace.select(selected, vec![1, 2, 3]);
        scratch.apply_replacement(tasty_core::Replacement {
            source: entity(1),
            target: entity(2),
        });
        scratch.workspace.reconcile(vec![1, 3]);
        assert_eq!(scratch.workspace.selected, Some(expected));
    }
}
