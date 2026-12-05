//! Downward addresses in a fixed layout snapshot. Re-entry checks the key on the live node.

use std::sync::Arc;

use super::index::{NodeKind, TreeNodeId, WorkspaceSlot};
use crate::CoreState;
use tasty_model::{
    BinaryTree, NodeKey, PaneNode, Surface, SurfaceLayout, SurfaceLeaf, Tab, Workspace,
};

/// A storage position from one tree snapshot. A structural edit may give the same position to a
/// different node. Pass the original key to [`CoreState::node_at`] or [`CoreState::node_mut`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeAddress {
    pub(super) slot: WorkspaceSlot,
    pub(super) position: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Position {
    Workspace,
    Pane(Branch),
    Tab {
        pane: Branch,
        index: usize,
    },
    Surface {
        pane: Branch,
        tab: usize,
        path: Branch,
    },
}

/// A prefix is shared by its two child addresses and by every captured event path.
/// Each split edge costs one allocation when building the index. Capturing a snapshot
/// address then clones only the tip, regardless of its depth.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Branch(Option<Arc<Edge>>);

#[derive(Debug, PartialEq, Eq)]
struct Edge {
    parent: Branch,
    second: bool,
}

impl Branch {
    pub(super) fn push(&mut self, second: bool) {
        self.0 = Some(Arc::new(Edge {
            parent: self.clone(),
            second,
        }));
    }

    pub(super) fn pop(&mut self) {
        *self = self.0.as_ref().expect("pushed split edge").parent.clone();
    }
}

fn descend<'a, T: BinaryTree>(root: &'a T, path: &Branch) -> Option<&'a T> {
    let Some(edge) = &path.0 else {
        return Some(root);
    };
    let (_, _, left, right) = descend(root, &edge.parent)?.split_parts()?;
    Some(if edge.second { right } else { left })
}

fn descend_mut<'a, T: BinaryTree>(root: &'a mut T, path: &Branch) -> Option<&'a mut T> {
    let Some(edge) = &path.0 else {
        return Some(root);
    };
    let (_, _, left, right) = descend_mut(root, &edge.parent)?.split_parts_mut()?;
    Some(if edge.second { right } else { left })
}

fn tab_at<'a>(workspace: &'a Workspace, path: &Branch, index: usize) -> Option<&'a Tab> {
    let PaneNode::Leaf(pane) = descend(workspace.pane_layout(), path)? else {
        return None;
    };
    pane.tabs.get(index)
}

fn surface_id(layout: &SurfaceLayout) -> Option<(TreeNodeId, Option<u32>)> {
    Some(match layout {
        SurfaceLayout::Leaf(leaf) => (
            TreeNodeId::new(NodeKind::Surface, leaf.key()),
            Some(leaf.id),
        ),
        SurfaceLayout::Split { .. } => (
            TreeNodeId::new(NodeKind::SurfaceSplit, layout.split_node()?.id()),
            None,
        ),
    })
}

impl Position {
    fn identify(&self, workspace: &Workspace) -> Option<(TreeNodeId, Option<u32>)> {
        match self {
            Self::Workspace => Some((
                TreeNodeId::new(NodeKind::Workspace, workspace.key()),
                Some(workspace.id),
            )),
            Self::Pane(path) => {
                let node = descend(workspace.pane_layout(), path)?;
                match node {
                    PaneNode::Leaf(pane) => {
                        Some((TreeNodeId::new(NodeKind::Pane, pane.key()), Some(pane.id)))
                    }
                    PaneNode::Split { .. } => Some((
                        TreeNodeId::new(NodeKind::PaneSplit, node.split_key()?),
                        None,
                    )),
                }
            }
            Self::Tab { pane, index } => {
                let tab = tab_at(workspace, pane, *index)?;
                Some((TreeNodeId::new(NodeKind::Tab, tab.key()), Some(tab.id)))
            }
            Self::Surface { .. } => surface_id(self.surface(workspace)?),
        }
    }

    fn surface<'a>(&self, workspace: &'a Workspace) -> Option<&'a SurfaceLayout> {
        let Self::Surface { pane, tab, path } = self else {
            return None;
        };
        descend(
            tab_at(workspace, pane, *tab)?.layout_if_initialized()?,
            path,
        )
    }

    fn surface_mut<'a>(&self, workspace: &'a mut Workspace) -> Option<&'a mut SurfaceLayout> {
        let Self::Surface { pane, tab, path } = self else {
            return None;
        };
        let PaneNode::Leaf(pane) = descend_mut(workspace.pane_layout_mut(), pane)? else {
            return None;
        };
        descend_mut(pane.tabs.get_mut(*tab)?.layout_opt.as_mut()?, path)
    }

    pub(super) fn leaf<'a>(&self, workspace: &'a Workspace) -> Option<&'a SurfaceLeaf> {
        let SurfaceLayout::Leaf(leaf) = self.surface(workspace)? else {
            return None;
        };
        Some(leaf)
    }

    pub(super) fn leaf_mut<'a>(&self, workspace: &'a mut Workspace) -> Option<&'a mut SurfaceLeaf> {
        let SurfaceLayout::Leaf(leaf) = self.surface_mut(workspace)? else {
            return None;
        };
        Some(leaf)
    }
}

/// A checked event target. Only the addressed leaf's own runtime object can be mutated here.
pub struct NodeMut<'a> {
    id: TreeNodeId,
    domain: Option<u32>,
    object: Option<&'a mut (dyn Surface + 'static)>,
}

impl NodeMut<'_> {
    pub fn id(&self) -> TreeNodeId {
        self.id
    }

    pub fn domain_id(&self) -> Option<u32> {
        self.domain
    }

    pub fn surface_object_mut(&mut self) -> Option<&mut (dyn Surface + 'static)> {
        self.object.as_deref_mut()
    }
}

impl CoreState {
    fn workspace_at_address(&self, address: &NodeAddress) -> Option<&Workspace> {
        match address.slot {
            WorkspaceSlot::Local(at) => self.local_workspaces.get(at),
            WorkspaceSlot::Mirror(at) => self.mirror_workspaces.get(at),
        }
    }

    /// The addressed surface, including its descriptor when no runtime object is installed.
    pub fn surface_at(&self, address: &NodeAddress, key: NodeKey) -> Option<&SurfaceLeaf> {
        let leaf = address.position.leaf(self.workspace_at_address(address)?)?;
        (leaf.key() == key).then_some(leaf)
    }

    /// Re-enter the live tree without consulting or rebuilding the index. A missing address or a
    /// different key at its endpoint means this step of the original route has disappeared.
    pub fn node_at(&self, address: &NodeAddress, key: NodeKey) -> Option<TreeNodeId> {
        let (node, _) = address
            .position
            .identify(self.workspace_at_address(address)?)?;
        (node.key() == key).then_some(node)
    }

    /// Re-enter one addressed node for input. This does not expose structural fields or invalidate
    /// the snapshot. Objects in another leaf with the same domain ID are never used as a fallback.
    pub fn node_mut(&mut self, address: &NodeAddress, key: NodeKey) -> Option<NodeMut<'_>> {
        let workspace = match address.slot {
            WorkspaceSlot::Local(at) => self.local_workspaces.get_mut(at)?,
            WorkspaceSlot::Mirror(at) => self.mirror_workspaces.get_mut(at)?,
        };
        let (id, domain, object) = match &address.position {
            Position::Surface { .. } => {
                let layout = address.position.surface_mut(workspace)?;
                let (id, domain) = surface_id(layout)?;
                let object = match layout {
                    SurfaceLayout::Leaf(leaf) => leaf.object_mut(),
                    SurfaceLayout::Split { .. } => None,
                };
                (id, domain, object)
            }
            position => {
                let (id, domain) = position.identify(workspace)?;
                (id, domain, None)
            }
        };
        (id.key() == key).then_some(NodeMut { id, domain, object })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_model::{Pane, SplitDirection, SurfaceDescriptor};

    #[test]
    fn capturing_a_skewed_branch_clones_only_the_shared_tips() {
        let pane =
            |id| Pane::new_with_surface(id, id, "".into(), SurfaceDescriptor::new(id, "terminal"));
        let first = pane(1);
        let key = first.key();
        let mut layout = PaneNode::Leaf(first);
        for id in 2..=65 {
            layout = PaneNode::split(
                SplitDirection::Vertical,
                0.5,
                layout,
                PaneNode::Leaf(pane(id)),
            );
        }
        let mut core = CoreState::new_base();
        let mut workspace = Workspace::from_restored(1, "".into(), "".into(), layout);
        workspace.mirror = true;
        core.push_mirror_workspace(workspace);
        let index = core.tree_snapshot();
        let route = index.addressed_path(key).unwrap();
        assert_eq!(route.len(), 66);
        for pair in route.windows(2).take(64) {
            let (id, position) = &pair[0];
            let Position::Pane(Branch(Some(edge))) = &position.position else {
                panic!("non-root pane position")
            };
            let Position::Pane(Branch(Some(stored))) =
                &index.address_of(id.key()).unwrap().position
            else {
                panic!("stored address")
            };
            assert!(Arc::ptr_eq(edge, stored), "capture allocated an edge");
            let Position::Pane(parent) = &pair[1].1.position else {
                panic!("parent pane")
            };
            match (&edge.parent.0, &parent.0) {
                (Some(previous), Some(tip)) => assert!(
                    Arc::ptr_eq(previous, tip),
                    "index allocated a duplicate prefix"
                ),
                (None, None) => {}
                _ => panic!("broken parent chain"),
            }
            assert_eq!(core.node_at(position, id.key()), Some(*id));
        }
    }
}
