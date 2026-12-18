//! A transfer carries the selected tree, never the other workspaces, operation log or undo history.
//! The single-child ancestors of a partial move are temporary attachment points for Replacement.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferTree {
    #[serde(default)]
    pop_out: Option<(EntityId, Vec<EntityId>)>,
    workspace_id: u32,
    workspace: Workspace,
    #[serde(with = "entries")]
    panes: BTreeMap<u32, Pane>,
    #[serde(with = "entries")]
    tabs: BTreeMap<u32, Tab>,
    #[serde(with = "entries")]
    surfaces: BTreeMap<u32, Surface>,
    #[serde(with = "entries")]
    generations: BTreeMap<u32, u64>,
}

fn missing() -> Rejection {
    Rejection("transfer source missing".into())
}

impl TransferTree {
    pub fn capture(model: &JournalModel, root: EntityId) -> Result<(Self, DomainEvent), Rejection> {
        let id = root.id;
        let mut tab = None;
        let mut pane = None;
        match root.kind {
            IdKind::Surface => tab = Some(model.surfaces.get(&id).ok_or_else(missing)?.tab),
            IdKind::Tab => tab = Some(id),
            IdKind::Pane => pane = Some(id),
            IdKind::Workspace => {}
            IdKind::Category => return Err(Rejection("cannot transfer a category".into())),
        }
        if let Some(t) = tab {
            pane = Some(model.tabs.get(&t).ok_or_else(missing)?.pane);
        }
        let workspace_id = if let Some(p) = pane {
            model.panes.get(&p).ok_or_else(missing)?.workspace
        } else {
            id
        };
        let mut workspace = model
            .workspaces
            .get(&workspace_id)
            .ok_or_else(missing)?
            .clone();
        let mut close = CloseTarget::Workspace(workspace_id);
        if let Some(p) = pane {
            let leaves = workspace.layout.leaves();
            if !leaves.contains(&p) {
                return Err(missing());
            }
            if leaves.len() > 1 {
                close = CloseTarget::Pane(p);
            }
            workspace.layout = SplitTree::Leaf(p);
            workspace.name.clear();
            workspace.subtitle.clear();
            workspace.description.clear();
            workspace.metadata.clear();
        }
        let mut tree = Self {
            pop_out: None,
            workspace_id,
            workspace,
            panes: BTreeMap::new(),
            tabs: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            generations: BTreeMap::new(),
        };
        for p in tree.workspace.layout.leaves() {
            let mut parent = model.panes.get(&p).ok_or_else(missing)?.clone();
            if let Some(t) = tab {
                if !parent.tabs.contains(&t) {
                    return Err(missing());
                }
                if parent.tabs.len() > 1 {
                    close = CloseTarget::Tab(t);
                }
                parent.tabs = vec![t];
            }
            for &t in &parent.tabs {
                let mut node = model.tabs.get(&t).ok_or_else(missing)?.clone();
                if root.kind == IdKind::Surface {
                    let leaves = node.layout.leaves();
                    if !leaves.contains(&id) {
                        return Err(missing());
                    }
                    if leaves.len() > 1 {
                        close = CloseTarget::Surface(id);
                    }
                    node.layout = SplitTree::Leaf(id);
                    node.name.clear();
                    node.explicit_name = None;
                }
                for s in node.layout.leaves() {
                    let surface = model.surfaces.get(&s).ok_or_else(missing)?;
                    tree.surfaces.insert(s, surface.clone());
                    if let Some(&g) = model.activation_high_water.get(&s) {
                        tree.generations.insert(s, g);
                    }
                }
                tree.tabs.insert(t, node);
            }
            tree.panes.insert(p, parent);
        }
        let (event, _, ids) =
            crate::command::retirement::close_facts(model, close).ok_or_else(missing)?;
        if ids.len() != tree.surfaces.len() || ids.iter().any(|s| !tree.surfaces.contains_key(s)) {
            return Err(Rejection("transfer would remove unrelated surfaces".into()));
        }
        Ok((tree, event))
    }

    pub fn pop_out(&self) -> Option<(EntityId, &[EntityId])> {
        self.pop_out
            .as_ref()
            .map(|(id, parents)| (*id, parents.as_slice()))
    }

    /// Only ancestors above the chosen root need fresh IDs. All nodes at or
    /// below it keep their original IDs, activations and payloads.
    pub fn into_display(mut self, root: EntityId, parents: &[EntityId]) -> Result<Self, Rejection> {
        let mut ids = parents.iter();
        let mut fresh = |kind| {
            ids.next()
                .filter(|e| e.kind == kind)
                .map(|e| e.id)
                .ok_or_else(|| Rejection("missing display parent ID".into()))
        };
        if root.kind != IdKind::Workspace {
            self.workspace_id = fresh(IdKind::Workspace)?;
            self.workspace.name = "Workspace 1".into();
            for pane in self.panes.values_mut() {
                pane.workspace = self.workspace_id;
            }
        }
        if matches!(root.kind, IdKind::Tab | IdKind::Surface) {
            let id = fresh(IdKind::Pane)?;
            let (_, node) = self.panes.pop_first().ok_or_else(missing)?;
            self.panes.insert(id, node);
            self.workspace.layout = SplitTree::Leaf(id);
            for tab in self.tabs.values_mut() {
                tab.pane = id;
            }
        }
        if root.kind == IdKind::Surface {
            let id = fresh(IdKind::Tab)?;
            let (_, mut node) = self.tabs.pop_first().ok_or_else(missing)?;
            node.name = "Shell".into();
            self.tabs.insert(id, node);
            self.panes.values_mut().next().ok_or_else(missing)?.tabs = vec![id];
            for s in self.surfaces.values_mut() {
                s.tab = id;
            }
        }
        if ids.next().is_some() {
            return Err(Rejection("extra display parent ID".into()));
        }
        self.pop_out = Some((root, parents.to_vec()));
        Ok(self)
    }
    pub fn workspace_id(&self) -> u32 {
        self.workspace_id
    }
    pub fn surface_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.surfaces.keys().copied()
    }
    pub(crate) fn data_refs(&self) -> Vec<DataRef> {
        self.surfaces
            .values()
            .flat_map(|s| s.data.into_iter().chain(s.creation_seed))
            .collect()
    }
    pub fn attach(&self, model: &mut JournalModel) -> Result<(), Rejection> {
        if model.workspaces.contains_key(&self.workspace_id)
            || model.remote_rows.contains_key(&self.workspace_id)
            || self.panes.keys().any(|k| model.panes.contains_key(k))
            || self.tabs.keys().any(|k| model.tabs.contains_key(k))
            || self.surfaces.keys().any(|k| model.surfaces.contains_key(k))
        {
            return Err(Rejection(
                "transfer identity already present at destination".into(),
            ));
        }
        let mut ws = self.workspace.clone();
        ws.category = 0;
        model.workspace_order.push(self.workspace_id);
        model.workspaces.insert(self.workspace_id, ws);
        model.panes.extend(self.panes.clone());
        model.tabs.extend(self.tabs.clone());
        model.surfaces.extend(self.surfaces.clone());
        for (&id, &generation) in &self.generations {
            let old = model.activation_high_water.entry(id).or_default();
            *old = (*old).max(generation);
        }
        Ok(())
    }
}

// Internally tagged events buffer JSON keys as strings. Keep numeric IDs as tuple values.
mod entries {
    use super::*;
    pub(super) fn serialize<T: Serialize, S: serde::Serializer>(
        items: &BTreeMap<u32, T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(items.iter())
    }
    pub(super) fn deserialize<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<u32, T>, D::Error> {
        let mut result = BTreeMap::new();
        for (id, item) in Vec::<(u32, T)>::deserialize(d)? {
            if result.insert(id, item).is_some() {
                return Err(serde::de::Error::custom("duplicate transfer ID"));
            }
        }
        Ok(result)
    }
}
