//! 화면 트리의 노드 id와 부모 색인.
//!
//! 색인은 [`CoreState`]의 트리 칸이 바뀌면 비우고, 다음 읽기에서 트리를 한 번 돌아 다시 짓는다.
//! 트리 칸은 `tree` 모듈 밖에서 접근자로만 닿고, 가변 접근자가 첫 칸 변경 직전에 색인을 비운다.
//! 노드 표는 저장된 실제 노드마다 부모와 그 노드가 든 workspace의 저장 위치를, 대표 표는 기존 id
//! 조회(finders)의 첫 반환을 든다. 잎 주소 표는 surface id마다 저장된 모든 잎의 자리를 든다. 잎의
//! 실행 객체 칸이 찼는지는 들지 않는다(칸은 구조가 아니라서 칸을 바꿔도 색인은 참이다).

use std::collections::{HashMap, HashSet};

use tasty_model::{NodeKey, PaneNode, SurfaceLayout, Workspace};

use super::address::{Branch, NodeAddress, Position};
use crate::CoreState;

/// 화면 트리 노드의 층.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Workspace,
    PaneSplit,
    Pane,
    Tab,
    SurfaceSplit,
    Surface,
}

/// 화면 트리 노드 id: 층과 그 노드가 든 노드 키([`NodeKey`]). 키는 노드 값을 만들 때 한 번 받고 값과 함께
/// 옮겨지므로, 다른 노드의 도메인 id가 사라지거나 겹쳐도 같은 노드는 같은 id다. 키는 층을 넘어 겹치지 않는다.
/// 색인이 노드에서 읽어 짓는 값이라 `tree` 모듈 밖에서는 만들 수 없다. 런타임 값이며 저장하지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TreeNodeId {
    kind: NodeKind,
    key: NodeKey,
}

impl TreeNodeId {
    pub(super) fn new(kind: NodeKind, key: NodeKey) -> Self {
        Self { kind, key }
    }

    pub fn kind(self) -> NodeKind {
        self.kind
    }

    pub fn key(self) -> NodeKey {
        self.key
    }
}

/// 시작 노드에서 workspace까지의 노드. 시작 노드가 맨 앞이다.
pub type TreePath = Vec<TreeNodeId>;

/// `local_workspaces`·`mirror_workspaces` 벡터 안의 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum WorkspaceSlot {
    Local(usize),
    Mirror(usize),
}

struct Entry {
    node: TreeNodeId,
    parent: Option<TreeNodeId>,
    address: NodeAddress,
    /// workspace·pane·tab·surface 노드의 도메인 id. 분할 노드는 None이다.
    domain: Option<u32>,
}

struct TabNodes {
    id: u32,
    node: TreeNodeId,
    /// 탭 안 surface 잎. 전위 순서다.
    surfaces: Vec<(u32, TreeNodeId)>,
}

struct PaneNodes {
    id: u32,
    node: TreeNodeId,
    tabs: Vec<TabNodes>,
}

struct SlotNodes {
    id: u32,
    /// pane 잎. 전위 순서다.
    panes: Vec<PaneNodes>,
}

/// surface id의 대표: 화면 순서의 workspace를 돌며 그 workspace에서 id로 닿는 pane의 탭 중
/// 그 surface를 담은 첫 탭.
pub(crate) struct SurfaceRep {
    pub(crate) display: usize,
    pub(crate) pane: u32,
    pub(crate) tab: u32,
    pub(crate) node: TreeNodeId,
}

/// pane id의 대표: 화면 순서에서 그 id의 pane을 가진 첫 workspace 안의 첫 pane.
pub(crate) struct PaneRep {
    pub(crate) display: usize,
    pub(crate) node: TreeNodeId,
}

/// tab id의 대표: id로 닿는 pane 중 그 탭을 가진 첫 pane의 첫 탭.
pub(crate) struct TabRep {
    pub(crate) pane: u32,
    node: TreeNodeId,
}

/// Immutable node lookup for one version of the layout tree.
pub struct TreeIndex {
    /// 합성 화면 순번 → 저장 위치. 화면 반복자와 같은 순서와 중복을 담는다.
    pub(crate) display: Vec<WorkspaceSlot>,
    /// workspace id → 첫 저장 위치(local 먼저, 저장 순서).
    pub(crate) first_slot: HashMap<u32, WorkspaceSlot>,
    /// workspace id → 화면 순번(처음 나온 자리).
    pub(crate) workspace_display: HashMap<u32, usize>,
    slot_node: HashMap<WorkspaceSlot, TreeNodeId>,
    surfaces_in_tabs: HashMap<(NodeKey, u32), TreeNodeId>,
    /// 실제 노드 → 부모·저장 위치.
    nodes: HashMap<NodeKey, Entry>,
    pub(crate) panes: HashMap<u32, PaneRep>,
    pub(crate) tabs: HashMap<u32, TabRep>,
    pub(crate) surfaces: HashMap<u32, SurfaceRep>,
    /// 화면 반복자에 보이는 workspace 안의 실제 surface 잎 전부.
    pub(crate) live_surfaces: HashSet<u32>,
    /// surface id → 저장된 모든 잎의 노드 키(주소는 노드 표에서 얻는다). 저장 순서(local → mirror, workspace 안 전위 순서)다.
    /// 화면 순서·pane 중복 필터를 거치는 대표 표와 달리 화면에 안 나오는 잎도 든다.
    pub(crate) surface_leaves: HashMap<u32, Vec<NodeKey>>,
    /// pane id → 가변 순서(저장 객체 전부를 화면 순서 목록의 첫 위치로 안정 정렬)에서
    /// 그 id의 pane을 가진 첫 workspace 저장 위치.
    pub(crate) mut_pane_first: HashMap<u32, WorkspaceSlot>,
}

struct Builder {
    nodes: HashMap<NodeKey, Entry>,
    /// 지금 돌고 있는 workspace의 저장 위치.
    slot: WorkspaceSlot,
    /// 지금 내려온 pane 경로·탭 순번·surface 경로.
    pane_path: Branch,
    tab: usize,
    surface_path: Branch,
    leaves: HashMap<u32, Vec<NodeKey>>,
    surfaces_in_tabs: HashMap<(NodeKey, u32), TreeNodeId>,
}

impl Builder {
    fn add(&mut self, node: TreeNodeId, parent: Option<TreeNodeId>, domain: Option<u32>) {
        let position = match node.kind() {
            NodeKind::Workspace => Position::Workspace,
            NodeKind::Pane | NodeKind::PaneSplit => Position::Pane(self.pane_path.clone()),
            NodeKind::Tab => Position::Tab {
                pane: self.pane_path.clone(),
                index: self.tab,
            },
            NodeKind::Surface | NodeKind::SurfaceSplit => Position::Surface {
                pane: self.pane_path.clone(),
                tab: self.tab,
                path: self.surface_path.clone(),
            },
        };
        self.nodes.insert(
            node.key(),
            Entry {
                node,
                parent,
                address: NodeAddress {
                    slot: self.slot,
                    position,
                },
                domain,
            },
        );
    }

    fn panes(&mut self, node: &PaneNode, parent: TreeNodeId, out: &mut Vec<PaneNodes>) {
        match node {
            PaneNode::Leaf(pane) => {
                let pane_node = TreeNodeId::new(NodeKind::Pane, pane.key());
                self.add(pane_node, Some(parent), Some(pane.id));
                let tabs = pane
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(at, tab)| {
                        self.tab = at;
                        let tab_node = TreeNodeId::new(NodeKind::Tab, tab.key());
                        self.add(tab_node, Some(pane_node), Some(tab.id));
                        let mut surfaces = Vec::new();
                        if let Some(layout) = &tab.layout_opt {
                            self.surfaces(layout, tab_node, tab.key(), &mut surfaces);
                        }
                        TabNodes {
                            id: tab.id,
                            node: tab_node,
                            surfaces,
                        }
                    })
                    .collect();
                out.push(PaneNodes {
                    id: pane.id,
                    node: pane_node,
                    tabs,
                });
            }
            PaneNode::Split { first, second, .. } => {
                let split = TreeNodeId::new(
                    NodeKind::PaneSplit,
                    node.split_key().expect("split has a key"),
                );
                self.add(split, Some(parent), None);
                self.pane_path.push(false);
                self.panes(first, split, out);
                self.pane_path.pop();
                self.pane_path.push(true);
                self.panes(second, split, out);
                self.pane_path.pop();
            }
        }
    }

    fn surfaces(
        &mut self,
        layout: &SurfaceLayout,
        parent: TreeNodeId,
        tab: NodeKey,
        out: &mut Vec<(u32, TreeNodeId)>,
    ) {
        match layout {
            SurfaceLayout::Leaf(surface) => {
                if let Some(id) = surface.surface_id() {
                    let node = TreeNodeId::new(NodeKind::Surface, surface.key());
                    self.add(node, Some(parent), Some(id));
                    self.surfaces_in_tabs.entry((tab, id)).or_insert(node);
                    out.push((id, node));
                    self.leaves.entry(id).or_default().push(node.key());
                }
            }
            SurfaceLayout::Split { first, second, .. } => {
                let split = TreeNodeId::new(
                    NodeKind::SurfaceSplit,
                    layout.split_node().expect("split has a node").id(),
                );
                self.add(split, Some(parent), None);
                self.surface_path.push(false);
                self.surfaces(first, split, tab, out);
                self.surface_path.pop();
                self.surface_path.push(true);
                self.surfaces(second, split, tab, out);
                self.surface_path.pop();
            }
        }
    }
}

impl TreeIndex {
    /// 트리를 한 번 돌아 짓는다. 이 함수는 색인을 읽지 않는다.
    pub(crate) fn build(core: &CoreState) -> Self {
        let stored: Vec<(WorkspaceSlot, &Workspace)> = core
            .local_workspaces
            .iter()
            .enumerate()
            .map(|(at, workspace)| (WorkspaceSlot::Local(at), workspace))
            .chain(
                core.mirror_workspaces
                    .iter()
                    .enumerate()
                    .map(|(at, workspace)| (WorkspaceSlot::Mirror(at), workspace)),
            )
            .collect();

        let mut builder = Builder {
            nodes: HashMap::new(),
            slot: WorkspaceSlot::Local(0),
            pane_path: Branch::default(),
            tab: 0,
            surface_path: Branch::default(),
            leaves: HashMap::new(),
            surfaces_in_tabs: HashMap::new(),
        };
        let mut first_slot = HashMap::new();
        let mut slot_node = HashMap::new();
        let mut nodes: HashMap<WorkspaceSlot, SlotNodes> = HashMap::new();
        for (slot, workspace) in &stored {
            first_slot.entry(workspace.id).or_insert(*slot);
            builder.slot = *slot;
            let node = TreeNodeId::new(NodeKind::Workspace, workspace.key());
            builder.add(node, None, Some(workspace.id));
            slot_node.insert(*slot, node);
            let mut panes = Vec::new();
            builder.panes(workspace.pane_layout(), node, &mut panes);
            nodes.insert(
                *slot,
                SlotNodes {
                    id: workspace.id,
                    panes,
                },
            );
        }

        // 화면 반복자(`WorkspaceIter`)와 같은 두 단계: 순서 목록의 id마다 첫 객체, 이어서 목록에 없는 객체.
        // mirror가 없으면 반복자는 local을 저장 순서로 낸다.
        let display: Vec<WorkspaceSlot> = if core.mirror_workspaces.is_empty() {
            (0..core.local_workspaces.len())
                .map(WorkspaceSlot::Local)
                .collect()
        } else {
            let order = &core.workspace_display_order;
            let listed: HashSet<u32> = order.iter().copied().collect();
            order
                .iter()
                .filter_map(|id| first_slot.get(id).copied())
                .chain(
                    stored
                        .iter()
                        .filter(|(_, workspace)| !listed.contains(&workspace.id))
                        .map(|(slot, _)| *slot),
                )
                .collect()
        };

        let mut workspace_display = HashMap::new();
        let mut panes = HashMap::new();
        let mut tabs = HashMap::new();
        let mut surfaces = HashMap::new();
        let mut live_surfaces = HashSet::new();
        let mut visited = HashSet::new();
        for (at, slot) in display.iter().enumerate() {
            let Some(slot_nodes) = nodes.get(slot) else {
                continue;
            };
            workspace_display.entry(slot_nodes.id).or_insert(at);
            if !visited.insert(*slot) {
                continue;
            }
            // id로 닿는 pane: 이 workspace에서 그 도메인 id가 처음 나온 pane(`find_pane`이 돌려주는 것).
            let mut reached = HashSet::new();
            for pane in &slot_nodes.panes {
                for tab in &pane.tabs {
                    live_surfaces.extend(tab.surfaces.iter().map(|(id, _)| *id));
                }
                if !reached.insert(pane.id) {
                    continue;
                }
                panes.entry(pane.id).or_insert(PaneRep {
                    display: at,
                    node: pane.node,
                });
                for tab in &pane.tabs {
                    tabs.entry(tab.id).or_insert(TabRep {
                        pane: pane.id,
                        node: tab.node,
                    });
                    for (id, node) in &tab.surfaces {
                        surfaces.entry(*id).or_insert(SurfaceRep {
                            display: at,
                            pane: pane.id,
                            tab: tab.id,
                            node: *node,
                        });
                    }
                }
            }
        }

        // 가변 순서: 저장 객체 전부를 화면 순서 목록의 첫 위치로 안정 정렬한다(목록에 없으면 끝).
        let mut order_position = HashMap::new();
        for (at, id) in core.workspace_display_order.iter().enumerate() {
            order_position.entry(*id).or_insert(at);
        }
        let mut mut_order: Vec<&(WorkspaceSlot, &Workspace)> = stored.iter().collect();
        mut_order.sort_by_key(|(_, workspace)| {
            order_position
                .get(&workspace.id)
                .copied()
                .unwrap_or(usize::MAX)
        });
        let mut mut_pane_first = HashMap::new();
        for (slot, _) in mut_order {
            if let Some(slot_nodes) = nodes.get(slot) {
                for pane in &slot_nodes.panes {
                    mut_pane_first.entry(pane.id).or_insert(*slot);
                }
            }
        }

        Self {
            display,
            first_slot,
            workspace_display,
            slot_node,
            nodes: builder.nodes,
            surfaces_in_tabs: builder.surfaces_in_tabs,
            panes,
            tabs,
            surfaces,
            live_surfaces,
            surface_leaves: builder.leaves,
            mut_pane_first,
        }
    }

    fn entry(&self, id: TreeNodeId) -> Option<&Entry> {
        self.nodes.get(&id.key()).filter(|entry| entry.node == id)
    }

    /// First leaf with this domain id in the concrete tab, in layout traversal order.
    pub fn surface_in_tab(&self, tab: NodeKey, surface_id: u32) -> Option<TreeNodeId> {
        self.surfaces_in_tabs.get(&(tab, surface_id)).copied()
    }

    /// Storage position of an actual node, including nodes hidden by duplicate domain IDs.
    pub fn address_of(&self, key: NodeKey) -> Option<&NodeAddress> {
        Some(&self.nodes.get(&key)?.address)
    }

    /// Freeze the endpoint-to-root route with the addresses for this event. Re-enter each step
    /// with the corresponding key. No path or index lookup is needed while delivering the event.
    pub fn addressed_path(&self, start: NodeKey) -> Option<Vec<(TreeNodeId, NodeAddress)>> {
        let first = self.nodes.get(&start)?;
        Some(
            std::iter::successors(Some(first), |entry| self.entry(entry.parent?))
                .map(|entry| (entry.node, entry.address.clone()))
                .collect(),
        )
    }

    fn parent_of(&self, node: TreeNodeId) -> Option<TreeNodeId> {
        self.entry(node)?.parent
    }

    /// 실제 노드가 든 workspace의 저장 위치. 트리에 없는 노드면 None이다.
    pub(crate) fn slot_of(&self, node: TreeNodeId) -> Option<WorkspaceSlot> {
        self.entry(node).map(|entry| entry.address.slot)
    }

    fn path_to_root(&self, node: TreeNodeId) -> Option<TreePath> {
        self.entry(node)?;
        let mut path = vec![node];
        let mut current = node;
        while let Some(parent) = self.parent_of(current) {
            path.push(parent);
            current = parent;
        }
        Some(path)
    }
}

impl CoreState {
    /// 색인. 비어 있으면 지금 트리로 한 번 짓는다.
    pub(crate) fn index(&self) -> &TreeIndex {
        self.shared_index()
    }

    fn shared_index(&self) -> &std::sync::Arc<TreeIndex> {
        self.index
            .get_or_init(|| std::sync::Arc::new(TreeIndex::build(self)))
    }

    /// Keep a read-only lookup across a View operation. A structural edit invalidates the
    /// core's cached index and the next snapshot refers to the updated layout.
    pub fn tree_snapshot(&self) -> std::sync::Arc<TreeIndex> {
        self.shared_index().clone()
    }

    /// 트리 칸을 바꾸기 직전에 부른다. 같은 연산 안에서 이 뒤에는 색인을 읽지 않는다.
    pub(crate) fn invalidate_index(&mut self) {
        self.index = std::sync::OnceLock::new();
    }

    /// 실제 노드의 부모. workspace(화면 트리의 맨 위)와 트리에 없는 노드는 None이다.
    pub fn parent_of(&self, node: TreeNodeId) -> Option<TreeNodeId> {
        self.index().parent_of(node)
    }

    /// `node`에서 workspace까지의 경로. 깊이+1 걸음이다. 트리에 없는 노드면 None이다.
    pub fn path_to_root(&self, node: TreeNodeId) -> Option<TreePath> {
        self.index().path_to_root(node)
    }

    /// 실제 노드가 든 workspace. 색인의 저장 위치로 바로 꺼낸다(분할 노드와 도메인 id가 겹치는
    /// 노드도 자기 workspace를 낸다). 트리에 없는 노드면 None이다.
    pub fn workspace_of_node(&self, node: TreeNodeId) -> Option<&Workspace> {
        let slot = self.index().slot_of(node)?;
        Some(self.workspace_in(slot))
    }

    /// 트리에 있는 workspace·pane·tab·surface 노드의 도메인 id. 분할 노드와 트리에 없는 노드는 None이다.
    pub fn domain_id_of(&self, node: TreeNodeId) -> Option<u32> {
        self.index().entry(node)?.domain
    }

    pub fn node_of_workspace(&self, id: u32) -> Option<TreeNodeId> {
        self.index().node_of_workspace(id)
    }

    pub fn node_of_pane(&self, id: u32) -> Option<TreeNodeId> {
        self.index().node_of_pane(id)
    }

    pub fn node_of_tab(&self, id: u32) -> Option<TreeNodeId> {
        self.index().node_of_tab(id)
    }

    pub fn node_of_surface(&self, id: u32) -> Option<TreeNodeId> {
        self.index().node_of_surface(id)
    }
}

impl TreeIndex {
    /// workspace id의 대표 노드: 그 id의 첫 저장 객체(화면 반복자가 그 id에 내는 객체).
    pub fn node_of_workspace(&self, id: u32) -> Option<TreeNodeId> {
        self.slot_node.get(self.first_slot.get(&id)?).copied()
    }

    /// pane id의 대표 노드: 지금 `find_pane_by_id`가 돌려주는 pane.
    pub fn node_of_pane(&self, id: u32) -> Option<TreeNodeId> {
        self.panes.get(&id).map(|rep| rep.node)
    }

    /// tab id의 대표 노드: 지금 `find_pane_for_tab`이 고르는 pane 안의 그 탭.
    pub fn node_of_tab(&self, id: u32) -> Option<TreeNodeId> {
        self.tabs.get(&id).map(|rep| rep.node)
    }

    /// surface id의 대표 노드: 지금 `find_pane_for_surface`·`find_tab_for_surface`가 고르는 탭 안의 그 잎.
    pub fn node_of_surface(&self, id: u32) -> Option<TreeNodeId> {
        self.surfaces.get(&id).map(|rep| rep.node)
    }

    /// 이 층의 이 키로 저장된 노드의 도메인 id. 대표가 아니어도 저장돼 있으면 낸다. 없으면 None이다.
    pub fn domain_of(&self, kind: NodeKind, key: NodeKey) -> Option<u32> {
        self.entry(TreeNodeId::new(kind, key))?.domain
    }
}
