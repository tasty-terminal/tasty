//! surface 잎의 실행 객체 칸 접근자.
//!
//! id X의 객체는 id X 잎 중 하나의 칸에만 있다. 조회는 색인의 잎 주소 표(저장된 모든 잎, 저장 순서)에서
//! 칸이 찬 잎을 읽고, 넣기는 칸이 찬 잎이 있으면 그 칸, 없으면 주소 표의 첫 잎에 넣는다. 그 id의 잎이
//! 없으면 넣지 않고 객체를 돌려준다.
//!
//! 칸은 트리 모양(id·부모·저장 위치·주소)이 아니므로 이 접근자는 색인을 비우지 않는다. 잎을 만들거나
//! 없애거나 옮기는 연산은 여기에 없다.

use super::index::LeafAddress;
use crate::CoreState;
use tasty_model::{PaneNode, Surface, SurfaceLayout, SurfaceLeaf, Workspace};

fn leaf_in<'a>(workspace: &'a Workspace, address: &LeafAddress) -> Option<&'a SurfaceLeaf> {
    let mut node = workspace.pane_layout();
    for second in &address.pane_path {
        node = match node {
            PaneNode::Split {
                first,
                second: right,
                ..
            } => {
                if *second {
                    right
                } else {
                    first
                }
            }
            PaneNode::Leaf(_) => return None,
        };
    }
    let PaneNode::Leaf(pane) = node else {
        return None;
    };
    let mut layout = pane.tabs.get(address.tab)?.layout_if_initialized()?;
    for second in &address.surface_path {
        layout = match layout {
            SurfaceLayout::Split {
                first,
                second: right,
                ..
            } => {
                if *second {
                    right
                } else {
                    first
                }
            }
            SurfaceLayout::Leaf(_) => return None,
        };
    }
    match layout {
        SurfaceLayout::Leaf(leaf) => Some(leaf),
        SurfaceLayout::Split { .. } => None,
    }
}

fn leaf_in_mut<'a>(
    workspace: &'a mut Workspace,
    address: &LeafAddress,
) -> Option<&'a mut SurfaceLeaf> {
    let mut node = workspace.pane_layout_mut();
    for second in &address.pane_path {
        node = match node {
            PaneNode::Split {
                first,
                second: right,
                ..
            } => {
                if *second {
                    right
                } else {
                    first
                }
            }
            PaneNode::Leaf(_) => return None,
        };
    }
    let PaneNode::Leaf(pane) = node else {
        return None;
    };
    let mut layout = pane.tabs.get_mut(address.tab)?.layout_opt.as_mut()?;
    for second in &address.surface_path {
        layout = match layout {
            SurfaceLayout::Split {
                first,
                second: right,
                ..
            } => {
                if *second {
                    right
                } else {
                    first
                }
            }
            SurfaceLayout::Leaf(_) => return None,
        };
    }
    match layout {
        SurfaceLayout::Leaf(leaf) => Some(leaf),
        SurfaceLayout::Split { .. } => None,
    }
}

fn panes_leaves<'a>(node: &'a PaneNode, out: &mut Vec<&'a SurfaceLeaf>) {
    match node {
        PaneNode::Leaf(pane) => {
            for tab in &pane.tabs {
                if let Some(layout) = tab.layout_if_initialized() {
                    layout_leaves(layout, out);
                }
            }
        }
        PaneNode::Split { first, second, .. } => {
            panes_leaves(first, out);
            panes_leaves(second, out);
        }
    }
}

fn layout_leaves<'a>(layout: &'a SurfaceLayout, out: &mut Vec<&'a SurfaceLeaf>) {
    match layout {
        SurfaceLayout::Leaf(leaf) => out.push(leaf),
        SurfaceLayout::Split { first, second, .. } => {
            layout_leaves(first, out);
            layout_leaves(second, out);
        }
    }
}

fn for_each_leaf_mut_in(node: &mut PaneNode, f: &mut dyn FnMut(&mut SurfaceLeaf)) {
    match node {
        PaneNode::Leaf(pane) => {
            for tab in &mut pane.tabs {
                tab.for_each_leaf_mut(f);
            }
        }
        PaneNode::Split { first, second, .. } => {
            for_each_leaf_mut_in(first, f);
            for_each_leaf_mut_in(second, f);
        }
    }
}

fn take_in(node: &mut PaneNode, out: &mut Vec<Box<dyn Surface>>) {
    for_each_leaf_mut_in(node, &mut |leaf| out.extend(leaf.take_object()));
}

/// 트리 밖 workspace 값의 객체를 모두 꺼낸다(전위 순서).
pub(in crate::tree) fn take_all_in(workspace: &mut Workspace, out: &mut Vec<Box<dyn Surface>>) {
    take_in(workspace.pane_layout_mut(), out);
}

impl CoreState {
    /// 그 id의 잎 주소. 저장 순서다.
    fn leaf_addresses(&self, id: u32) -> &[LeafAddress] {
        self.index()
            .surface_leaves
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn leaf_at(&self, address: &LeafAddress) -> Option<&SurfaceLeaf> {
        leaf_in(self.workspace_in(address.slot), address)
    }

    /// 칸이 찬 그 id의 잎 주소. 같은 id 잎이 여럿이면 저장 순서로 처음 찬 것이다.
    fn object_address(&self, id: u32) -> Option<LeafAddress> {
        self.leaf_addresses(id)
            .iter()
            .find(|address| self.leaf_at(address).is_some_and(SurfaceLeaf::has_object))
            .cloned()
    }

    fn leaf_at_mut(&mut self, address: &LeafAddress) -> Option<&mut SurfaceLeaf> {
        leaf_in_mut(self.workspace_in_mut(address.slot), address)
    }

    /// 트리에 그 id의 잎이 하나라도 있는가. 칸이 찼는지는 보지 않는다.
    pub fn has_surface_leaf(&self, id: u32) -> bool {
        !self.leaf_addresses(id).is_empty()
    }

    /// 그 id의 잎 칸에 든 객체.
    pub fn leaf_object(&self, id: u32) -> Option<&dyn Surface> {
        self.leaf_addresses(id)
            .iter()
            .find_map(|address| self.leaf_at(address)?.object())
    }

    /// 그 id의 잎 칸에 든 객체를 가변으로 빌린다. 색인을 비우지 않는다.
    pub fn leaf_object_mut(&mut self, id: u32) -> Option<&mut (dyn Surface + 'static)> {
        let address = self.object_address(id)?;
        self.leaf_at_mut(&address)?.object_mut()
    }

    pub fn has_leaf_object(&self, id: u32) -> bool {
        self.object_address(id).is_some()
    }

    /// 객체를 그 id의 잎 칸에 넣고 바꿔 끼운 옛 객체를 돌려준다. 칸이 찬 잎이 있으면 그 칸, 없으면
    /// 저장 순서의 첫 잎이다. 그 id의 잎이 없으면 넣지 않고 `Err`로 객체를 돌려준다.
    pub fn put_leaf_object(
        &mut self,
        id: u32,
        object: Box<dyn Surface>,
    ) -> Result<Option<Box<dyn Surface>>, Box<dyn Surface>> {
        let Some(address) = self
            .object_address(id)
            .or_else(|| self.leaf_addresses(id).first().cloned())
        else {
            return Err(object);
        };
        match self.leaf_at_mut(&address) {
            Some(leaf) => Ok(leaf.replace_object(object)),
            None => Err(object),
        }
    }

    /// 그 id의 잎 칸에서 객체를 꺼낸다.
    pub fn take_leaf_object(&mut self, id: u32) -> Option<Box<dyn Surface>> {
        let address = self.object_address(id)?;
        self.leaf_at_mut(&address)?.take_object()
    }

    /// 잎 칸에 든 객체 전부. 저장 순서(local → mirror, workspace 안 전위 순서)이고 객체마다 한 번이다.
    pub fn leaf_objects(&self) -> Vec<&dyn Surface> {
        let mut leaves = Vec::new();
        for workspace in self.local_workspaces.iter().chain(&self.mirror_workspaces) {
            panes_leaves(workspace.pane_layout(), &mut leaves);
        }
        leaves.into_iter().filter_map(SurfaceLeaf::object).collect()
    }

    /// [`Self::leaf_objects`]와 같은 순서의 (잎 id, 객체).
    pub fn leaf_objects_by_id(&self) -> Vec<(u32, &dyn Surface)> {
        let mut leaves = Vec::new();
        for workspace in self.local_workspaces.iter().chain(&self.mirror_workspaces) {
            panes_leaves(workspace.pane_layout(), &mut leaves);
        }
        leaves
            .into_iter()
            .filter_map(|leaf| Some((leaf.id, leaf.object()?)))
            .collect()
    }

    /// 트리에서 빠진 workspace `old`의 객체를 남은 트리의 같은 id 잎으로 넘긴다. 그 id의 잎이 트리에
    /// 있고 칸이 비었을 때만 넘긴다. 넘기지 못한 객체는 `old`의 칸에 그대로 남는다. 색인은 부르는 쪽이
    /// 이미 비웠고 여기서는 비우지 않는다.
    pub(in crate::tree) fn hand_over_objects(&mut self, old: &mut Workspace) {
        let mut carried = Vec::new();
        for_each_leaf_mut_in(old.pane_layout_mut(), &mut |leaf| {
            let id = leaf.id;
            if leaf.has_object() && self.has_surface_leaf(id) && !self.has_leaf_object(id) {
                carried.extend(leaf.take_object().map(|object| (id, object)));
            }
        });
        for (id, object) in carried {
            if let Err(object) = self.put_leaf_object(id, object) {
                // 위에서 잎이 있음을 확인했으므로 오지 않는다. 객체를 잃지 않게 옛 잎의 빈 칸에 되돌린다.
                let mut object = Some(object);
                for_each_leaf_mut_in(old.pane_layout_mut(), &mut |leaf| {
                    if leaf.id == id
                        && !leaf.has_object()
                        && let Some(object) = object.take()
                    {
                        drop(leaf.replace_object(object));
                    }
                });
            }
        }
    }

    /// 잎 칸의 객체를 모두 꺼낸다. 순서는 [`Self::leaf_objects`]와 같다. 색인을 비우지 않는다.
    pub fn take_leaf_objects(&mut self) -> Vec<Box<dyn Surface>> {
        let mut out = Vec::new();
        for workspace in self
            .local_workspaces
            .iter_mut()
            .chain(self.mirror_workspaces.iter_mut())
        {
            take_in(workspace.pane_layout_mut(), &mut out);
        }
        out
    }
}
