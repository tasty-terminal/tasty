//! Process-local runtime identity of a tree node (workspace, pane split, pane, tab, surface split,
//! surface leaf). It is neither a domain id nor a journal/replay identity and is never saved,
//! compared in the canonical digest, or sent on wire.
//!
//! A node receives its key once, when the node value is built. Moving or recombining a node moves
//! the value, so the key follows it. The key a node holds cannot be copied into another node: the
//! held form [`OwnedNodeKey`] has no `Clone`, and only this crate allocates or swaps one.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicU64, Ordering};

/// A read of a node key, for lookups and map keys. It cannot be put back into a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeKey(u64);

/// The key a node holds. Not `Clone`, so a live key never exists twice.
#[derive(Debug)]
pub struct OwnedNodeKey(NodeKey);

impl OwnedNodeKey {
    /// A key no other node in this process has held.
    pub(crate) fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NodeKey(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("node key space exhausted"),
        ))
    }

    pub fn get(&self) -> NodeKey {
        self.0
    }
}

impl OwnedNodeKey {
    /// Exchanges the keys of two nodes. The set of live keys stays the same.
    pub(crate) fn swap(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.0, &mut other.0);
    }
}

impl crate::Workspace {
    /// Hands node keys from `old`, the value this workspace replaces, over to this value. The
    /// workspace key always moves over. A pane, tab or surface leaf takes the old key only when its
    /// domain id occurs exactly once on its layer in both values; split nodes and every other node
    /// keep the key they were built with. Keys are exchanged, never copied, so `old` holds the
    /// keys this value gave up and no key is live twice once `old` leaves the tree.
    ///
    /// The only caller outside tests is the mirror replacement in tasty-core; a source guard pins it.
    pub fn take_keys_from(&mut self, old: &mut crate::Workspace) {
        self.swap_key(old);
        swap_one_to_one(
            panes_of(self),
            panes_of(old),
            |pane| Some(pane.id),
            |a, b| a.swap_key(b),
        );
        swap_one_to_one(
            tabs_of(self),
            tabs_of(old),
            |tab| Some(tab.id),
            |a, b| a.swap_key(b),
        );
        swap_one_to_one(
            leaves_of(self),
            leaves_of(old),
            |leaf| leaf.surface_id(),
            |a, b| a.swap_key(b),
        );
    }
}

/// Swaps `swap` between the nodes of `new` and `old` whose id occurs exactly once in each list.
fn swap_one_to_one<T>(
    new: Vec<&mut T>,
    old: Vec<&mut T>,
    id: impl Fn(&T) -> Option<u32>,
    swap: impl Fn(&mut T, &mut T),
) {
    let mut old = unique_by_id(old, &id);
    for (at, node) in unique_by_id(new, &id) {
        if let Some(previous) = old.remove(&at) {
            swap(node, previous);
        }
    }
}

/// The nodes whose id occurs exactly once in `nodes`. Nodes without an id are left out.
fn unique_by_id<'a, T>(
    nodes: Vec<&'a mut T>,
    id: &impl Fn(&T) -> Option<u32>,
) -> HashMap<u32, &'a mut T> {
    let mut seen: HashMap<u32, Option<&'a mut T>> = HashMap::new();
    for node in nodes {
        let Some(at) = id(node) else { continue };
        match seen.entry(at) {
            Entry::Vacant(entry) => {
                entry.insert(Some(node));
            }
            Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    seen.into_iter()
        .filter_map(|(at, node)| Some((at, node?)))
        .collect()
}

/// Every pane leaf of the workspace, walking both children of each split.
fn panes_of(workspace: &mut crate::Workspace) -> Vec<&mut crate::Pane> {
    fn walk<'a>(node: &'a mut crate::PaneNode, out: &mut Vec<&'a mut crate::Pane>) {
        match node {
            crate::PaneNode::Leaf(pane) => out.push(pane),
            crate::PaneNode::Split { first, second, .. } => {
                walk(first, out);
                walk(second, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(workspace.pane_layout_mut(), &mut out);
    out
}

/// Every tab of every pane leaf, duplicate pane ids included.
fn tabs_of(workspace: &mut crate::Workspace) -> Vec<&mut crate::Tab> {
    panes_of(workspace)
        .into_iter()
        .flat_map(|pane| pane.tabs.iter_mut())
        .collect()
}

/// Every surface leaf of every tab that has a layout.
fn leaves_of(workspace: &mut crate::Workspace) -> Vec<&mut crate::SurfaceLeaf> {
    fn walk<'a>(layout: &'a mut crate::SurfaceLayout, out: &mut Vec<&'a mut crate::SurfaceLeaf>) {
        match layout {
            crate::SurfaceLayout::Leaf(leaf) => out.push(leaf),
            crate::SurfaceLayout::Split { first, second, .. } => {
                walk(first, out);
                walk(second, out);
            }
        }
    }
    let mut out = Vec::new();
    for tab in tabs_of(workspace) {
        if let Some(layout) = tab.layout_opt.as_mut() {
            walk(layout, &mut out);
        }
    }
    out
}
