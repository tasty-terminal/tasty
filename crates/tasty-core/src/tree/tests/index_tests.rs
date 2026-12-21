//! 색인(`tree::index`)의 노드 id·부모와 그 위의 finders가 전수 탐색 참조와 같은지 본다.
//!
//! 참조 함수는 색인을 쓰기 전 finders 본문을 옮긴 사본과, 저장된 실제 노드를 직접 도는 부모 계산이다.
//! 무작위 구조는 고정 씨앗의 결정적 생성기로 트리 입구(가변 접근자)를 섞어 부른다.

use std::collections::{HashMap, HashSet};

use tasty_model::{
    Pane, PaneNode, RemoteBinding, SplitDirection, SurfaceDescriptor, SurfaceLayout, Workspace,
};

use super::index::{NodeKind, TreeNodeId, WorkspaceSlot};
use crate::CoreState;

// ---- 참조: 색인을 쓰기 전 finders 본문 사본 ----

fn ref_find_surface_by_id(core: &CoreState, surface_id: u32) -> Option<&SurfaceDescriptor> {
    for workspace in &core.workspaces() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    if !tab.contains_surface(surface_id) {
                        continue;
                    }
                    if let Some(s) = tab.layout().find_surface(surface_id) {
                        return Some(s);
                    }
                }
            }
        }
    }
    None
}

fn ref_live_surface_ids(core: &CoreState) -> HashSet<u32> {
    let mut ids = HashSet::new();
    for workspace in &core.workspaces() {
        ids.extend(workspace.all_surface_ids());
    }
    ids
}

fn ref_find_workspace_index_for_surface(core: &CoreState, surface_id: u32) -> Option<(usize, u32)> {
    for (i, workspace) in core.workspaces().into_iter().enumerate() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    if tab.contains_surface(surface_id) {
                        return Some((i, pid));
                    }
                }
            }
        }
    }
    None
}

fn ref_find_tab_for_surface(core: &CoreState, surface_id: u32) -> Option<u32> {
    for workspace in &core.workspaces() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    if tab.contains_surface(surface_id) {
                        return Some(tab.id);
                    }
                }
            }
        }
    }
    None
}

fn ref_find_workspace_index_for_pane(core: &CoreState, pane_id: u32) -> Option<usize> {
    core.workspaces()
        .into_iter()
        .position(|workspace| workspace.pane_layout().find_pane(pane_id).is_some())
}

fn ref_find_pane_by_id(core: &CoreState, pane_id: u32) -> Option<&Pane> {
    for workspace in &core.workspaces() {
        if let Some(pane) = workspace.pane_layout().find_pane(pane_id) {
            return Some(pane);
        }
    }
    None
}

fn ref_find_pane_for_tab(core: &CoreState, tab_id: u32) -> Option<u32> {
    for workspace in &core.workspaces() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid)
                && pane.tabs.iter().any(|t| t.id == tab_id)
            {
                return Some(pid);
            }
        }
    }
    None
}

fn ref_workspace_display_name(core: &CoreState, surface_id: u32) -> Option<(String, u32)> {
    for workspace in &core.workspaces() {
        for pid in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    if tab.contains_surface(surface_id) {
                        return Some((workspace.name.clone(), tab.id));
                    }
                }
            }
        }
    }
    None
}

/// 지금 본문의 `workspace_at_mut`이 고르는 저장 위치(화면 순번의 id → 저장 벡터의 첫 일치).
fn ref_workspace_at_mut_slot(core: &CoreState, index: usize) -> Option<WorkspaceSlot> {
    let id = core.workspaces().get(index)?.id;
    stored(core)
        .into_iter()
        .find(|(_, workspace)| workspace.id == id)
        .map(|(slot, _)| slot)
}

fn stored(core: &CoreState) -> Vec<(WorkspaceSlot, &Workspace)> {
    core.local_workspaces
        .iter()
        .enumerate()
        .map(|(at, w)| (WorkspaceSlot::Local(at), w))
        .chain(
            core.mirror_workspaces
                .iter()
                .enumerate()
                .map(|(at, w)| (WorkspaceSlot::Mirror(at), w)),
        )
        .collect()
}

// ---- 참조: 저장된 실제 노드를 직접 돌아 구한 부모 ----

#[derive(Default)]
pub(super) struct RefTree {
    /// 실제 노드 → 부모. 순회 순서대로 담는다.
    pub(super) nodes: Vec<(TreeNodeId, Option<TreeNodeId>)>,
    depth: HashMap<TreeNodeId, usize>,
    /// 실제 노드 → 그 노드가 든 workspace의 저장 위치.
    pub(super) slots: HashMap<TreeNodeId, WorkspaceSlot>,
    /// 실제 노드 → 그 노드 값에서 읽은 도메인 id. 분할은 None이다.
    pub(super) domains: HashMap<TreeNodeId, Option<u32>>,
}

impl RefTree {
    fn push(&mut self, node: TreeNodeId, parent: Option<TreeNodeId>, domain: Option<u32>) {
        let depth = parent.map_or(0, |p| self.depth[&p] + 1);
        self.depth.insert(node, depth);
        self.domains.insert(node, domain);
        self.nodes.push((node, parent));
    }
    fn panes(&mut self, node: &PaneNode, parent: TreeNodeId) {
        match node {
            PaneNode::Leaf(pane) => {
                let p = TreeNodeId::new(NodeKind::Pane, pane.key());
                self.push(p, Some(parent), Some(pane.id));
                for tab in &pane.tabs {
                    let t = TreeNodeId::new(NodeKind::Tab, tab.key());
                    self.push(t, Some(p), Some(tab.id));
                    if let Some(layout) = &tab.layout_opt {
                        self.surfaces(layout, t);
                    }
                }
            }
            PaneNode::Split { first, second, .. } => {
                let key = node.split_key().expect("split has a key");
                let s = TreeNodeId::new(NodeKind::PaneSplit, key);
                self.push(s, Some(parent), None);
                self.panes(first, s);
                self.panes(second, s);
            }
        }
    }
    fn surfaces(&mut self, layout: &SurfaceLayout, parent: TreeNodeId) {
        match layout {
            SurfaceLayout::Leaf(surface) => {
                let n = TreeNodeId::new(NodeKind::Surface, surface.key());
                self.push(n, Some(parent), Some(surface.id));
            }
            SurfaceLayout::Split { first, second, .. } => {
                let key = layout.split_node().expect("split has a node").id();
                let s = TreeNodeId::new(NodeKind::SurfaceSplit, key);
                self.push(s, Some(parent), None);
                self.surfaces(first, s);
                self.surfaces(second, s);
            }
        }
    }
}

pub(super) fn ref_tree(core: &CoreState) -> RefTree {
    let mut tree = RefTree::default();
    for (slot, workspace) in stored(core) {
        let first = tree.nodes.len();
        let w = TreeNodeId::new(NodeKind::Workspace, workspace.key());
        tree.push(w, None, Some(workspace.id));
        tree.panes(workspace.pane_layout(), w);
        let added: Vec<TreeNodeId> = tree.nodes[first..].iter().map(|(n, _)| *n).collect();
        tree.slots
            .extend(added.into_iter().map(|node| (node, slot)));
    }
    tree
}

/// 노드 수를 tasty-model API로 따로 센다(id 없는 노드가 없는지 대조).
pub(super) fn structural_node_count(core: &CoreState) -> usize {
    stored(core)
        .into_iter()
        .map(|(_, workspace)| {
            let layout = workspace.pane_layout();
            let mut count = 1 + layout.split_node_ids().len() + layout.all_pane_ids().len();
            count += pane_leaves(layout)
                .into_iter()
                .map(|pane| {
                    pane.tabs.len()
                        + pane
                            .tabs
                            .iter()
                            .map(|tab| {
                                // 레이아웃이 없는 탭은 탭 노드만 있다(색인도 잎을 짓지 않는다).
                                let Some(layout) = &tab.layout_opt else {
                                    return 0;
                                };
                                let mut splits = Vec::new();
                                layout.split_node_ids(&mut splits);
                                layout.all_surface_ids().len() + splits.len()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>();
            count
        })
        .sum()
}

fn pane_leaves(node: &PaneNode) -> Vec<&Pane> {
    match node {
        PaneNode::Leaf(pane) => vec![pane],
        PaneNode::Split { first, second, .. } => {
            let mut v = pane_leaves(first);
            v.extend(pane_leaves(second));
            v
        }
    }
}

// ---- 대조 ----

fn all_ids(core: &CoreState) -> (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut workspaces = vec![0, 999_999];
    let mut panes = vec![0, 999_999];
    let mut tabs = vec![0, 999_999];
    let mut surfaces = vec![0, 999_999];
    for (_, workspace) in stored(core) {
        workspaces.push(workspace.id);
        for pane in pane_leaves(workspace.pane_layout()) {
            panes.push(pane.id);
            for tab in &pane.tabs {
                tabs.push(tab.id);
                surfaces.extend(tab.all_surface_ids());
            }
        }
    }
    (workspaces, panes, tabs, surfaces)
}

/// finders 13개·`workspace_at`·`workspace_at_mut`의 답이 참조와 같은지.
fn assert_finders_match_reference(core: &mut CoreState, context: &str) {
    let (workspaces, panes, tabs, surfaces) = all_ids(core);
    assert_surface_finders_match_reference(core, &surfaces, context);
    for &pid in &panes {
        assert_eq!(
            core.find_workspace_index_for_pane(pid),
            ref_find_workspace_index_for_pane(core, pid),
            "{context}: find_workspace_index_for_pane({pid})"
        );
        assert_eq!(
            core.find_pane_by_id(pid).map(|p| p as *const _),
            ref_find_pane_by_id(core, pid).map(|p| p as *const _),
            "{context}: find_pane_by_id({pid})"
        );
        assert_eq!(
            core.has_pane(pid),
            core.workspaces()
                .into_iter()
                .any(|ws| ws.pane_layout().all_pane_ids().contains(&pid)),
            "{context}: has_pane({pid})"
        );
    }
    for &tid in &tabs {
        assert_eq!(
            core.find_pane_for_tab(tid),
            ref_find_pane_for_tab(core, tid),
            "{context}: find_pane_for_tab({tid})"
        );
    }
    for &wid in &workspaces {
        assert_eq!(
            core.find_workspace_index_for_id(wid),
            core.workspaces().into_iter().position(|w| w.id == wid),
            "{context}: find_workspace_index_for_id({wid})"
        );
        assert_eq!(
            core.has_workspace(wid),
            core.workspaces().into_iter().any(|w| w.id == wid),
            "{context}: has_workspace({wid})"
        );
    }
    let len = core.workspaces().len();
    for i in 0..=len {
        assert_eq!(
            core.workspace_at(i).map(|w| w as *const _),
            core.workspaces().get(i).map(|w| w as *const _),
            "{context}: workspace_at({i})"
        );
    }
    for i in 0..=len {
        let expected = ref_workspace_at_mut_slot(core, i);
        let picked = core.workspace_at_mut(i).map(|w| w as *const Workspace);
        let picked = picked.map(|ptr| {
            stored(core)
                .into_iter()
                .find(|(_, w)| std::ptr::eq(*w, ptr))
                .map(|(slot, _)| slot)
                .expect("stored")
        });
        assert_eq!(picked, expected, "{context}: workspace_at_mut({i})");
    }
}

/// finders 13개 중 surface id로 찾는 것과 `live_surface_ids`.
fn assert_surface_finders_match_reference(core: &CoreState, surfaces: &[u32], context: &str) {
    for &sid in surfaces {
        assert_eq!(
            core.find_surface_by_id(sid).map(|s| s as *const _),
            ref_find_surface_by_id(core, sid).map(|s| s as *const _),
            "{context}: find_surface_by_id({sid})"
        );
        assert_eq!(
            core.find_workspace_index_for_surface(sid),
            ref_find_workspace_index_for_surface(core, sid),
            "{context}: find_workspace_index_for_surface({sid})"
        );
        assert_eq!(
            core.find_pane_for_surface(sid),
            ref_find_workspace_index_for_surface(core, sid).map(|(_, pane)| pane),
            "{context}: find_pane_for_surface({sid})"
        );
        assert_eq!(
            core.find_tab_for_surface(sid),
            ref_find_tab_for_surface(core, sid),
            "{context}: find_tab_for_surface({sid})"
        );
        assert_eq!(
            core.has_surface(sid),
            ref_live_surface_ids(core).contains(&sid),
            "{context}: has_surface({sid})"
        );
        let presentation = tasty_model::StructurePresentationSnapshot::default();
        assert_eq!(
            core.surface_display_path(sid, &presentation)
                .map(|path| path.workspace_name),
            ref_workspace_display_name(core, sid).map(|(name, _)| name),
            "{context}: surface_display_path({sid})"
        );
    }
    assert_eq!(
        core.live_surface_ids(),
        ref_live_surface_ids(core),
        "{context}: live_surface_ids"
    );
}

/// 모든 실제 노드의 부모가 참조와 같고, 경로가 깊이+1 걸음 안에 workspace에서 끝나며 노드를 두 번 지나지 않는다.
/// 트리 id는 모두 다르고, id 없는 노드가 없다.
fn assert_tree_ids_and_parents(core: &CoreState, context: &str) {
    let reference = ref_tree(core);
    let ids: HashSet<TreeNodeId> = reference.nodes.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        ids.len(),
        reference.nodes.len(),
        "{context}: 트리 id가 겹친다"
    );
    assert_eq!(
        reference.nodes.len(),
        structural_node_count(core),
        "{context}: id 없는 노드가 있다"
    );
    let workspaces: HashMap<WorkspaceSlot, &Workspace> = stored(core).into_iter().collect();
    for (node, parent) in &reference.nodes {
        assert_eq!(
            core.parent_of(*node),
            *parent,
            "{context}: parent_of({node:?})"
        );
        let slot = reference.slots[node];
        assert_eq!(
            core.index().slot_of(*node),
            Some(slot),
            "{context}: slot_of({node:?})"
        );
        assert!(
            core.workspace_of_node(*node)
                .is_some_and(|found| std::ptr::eq(found, workspaces[&slot])),
            "{context}: workspace_of_node({node:?})"
        );
        let path = core.path_to_root(*node).expect("트리의 노드");
        assert!(
            path.len() <= reference.depth[node] + 1,
            "{context}: {node:?} 경로가 깊이+1보다 길다"
        );
        let unique: HashSet<_> = path.iter().collect();
        assert_eq!(
            unique.len(),
            path.len(),
            "{context}: {node:?} 경로가 노드를 두 번 지난다"
        );
        assert_eq!(path.first(), Some(node));
        assert!(
            path.last().map(|n| n.kind()) == Some(NodeKind::Workspace),
            "{context}: {node:?} 경로가 workspace에서 끝나지 않는다"
        );
    }
}

// ---- 무작위 구조 ----

pub(super) struct Rng(pub(super) u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

struct Ids(u32);
impl Ids {
    fn next(&mut self) -> u32 {
        self.0 += 1;
        self.0
    }
}

fn terminal_workspace(ids: &mut Ids, mirror: bool) -> Workspace {
    let mut workspace = Workspace::new_with_terminal_marker(
        ids.next(),
        "ws".into(),
        ids.next(),
        ids.next(),
        ids.next(),
    );
    workspace.mirror = mirror;
    workspace
}

/// 닫은 pane과 그 자리. 되돌리기에 쓴다.
struct Closed {
    workspace: u32,
    pane: Pane,
    direction: SplitDirection,
    ratio: f32,
    first: bool,
    anchor: u32,
}

/// 트리 입구 하나를 무작위로 골라 부른다. 부르기 전에 색인을 지어 둔다.
fn random_step(core: &mut CoreState, rng: &mut Rng, ids: &mut Ids, closed: &mut Vec<Closed>) {
    core.index(); // 색인을 지어 둔다.
    let len = core.workspaces().len();
    let direction = if rng.below(2) == 0 {
        SplitDirection::Horizontal
    } else {
        SplitDirection::Vertical
    };
    match rng.below(13) {
        0 => core.push_local_workspace(terminal_workspace(ids, false)),
        1 => core.push_mirror_workspace(terminal_workspace(ids, true)),
        2 if len > 1 => {
            core.remove_workspace_at(rng.below(len));
        }
        3 => {
            // pane 나누기.
            let at = rng.below(len);
            if let Some(workspace) = core.workspace_at_mut(at) {
                let panes = workspace.pane_layout().all_pane_ids();
                let target = panes[rng.below(panes.len())];
                let pane = Pane::new_with_terminal_marker(ids.next(), ids.next(), ids.next());
                assert!(
                    workspace
                        .pane_layout_mut()
                        .split_pane_in_place(target, direction, pane)
                        .is_none()
                );
            }
        }
        4 => {
            // surface 나누기.
            let at = rng.below(len);
            if let Some(workspace) = core.workspace_at_mut(at) {
                let panes = workspace.pane_layout().all_pane_ids();
                let target = panes[rng.below(panes.len())];
                let pane = workspace.pane_layout_mut().find_pane_mut(target).unwrap();
                let surfaces = pane.all_surface_ids();
                if !surfaces.is_empty() {
                    let sid = surfaces[rng.below(surfaces.len())];
                    pane.split_surface_by_id_marker(sid, direction, ids.next())
                        .unwrap();
                }
            }
        }
        5 => {
            // 탭 더하기.
            let at = rng.below(len);
            if let Some(workspace) = core.workspace_at_mut(at) {
                let panes = workspace.pane_layout().all_pane_ids();
                let target = panes[rng.below(panes.len())];
                let (tab, surface) = (ids.next(), ids.next());
                workspace
                    .pane_layout_mut()
                    .find_pane_mut(target)
                    .unwrap()
                    .add_surface_tab(
                        tab,
                        "tab".into(),
                        None,
                        SurfaceDescriptor::new(surface, "terminal"),
                    );
            }
        }
        6 => {
            // 탭을 같은 workspace의 다른 pane으로 옮기기.
            let at = rng.below(len);
            if let Some(workspace) = core.workspace_at_mut(at) {
                let panes = workspace.pane_layout().all_pane_ids();
                let from = panes[rng.below(panes.len())];
                let to = panes[rng.below(panes.len())];
                let layout = workspace.pane_layout_mut();
                let source = layout.find_pane_mut(from).unwrap();
                if from != to && source.tabs.len() > 1 {
                    let tab = source.tabs.remove(rng.below(source.tabs.len()));
                    layout.find_pane_mut(to).unwrap().tabs.push(tab);
                }
            }
        }
        7 => {
            // pane 닫기(되돌리기 자료를 남긴다).
            let at = rng.below(len);
            if let Some(workspace) = core.workspace_at_mut(at) {
                let panes = workspace.pane_layout().all_pane_ids();
                if panes.len() > 1 {
                    let target = panes[rng.below(panes.len())];
                    let (direction, ratio, first, anchor) = workspace
                        .pane_layout()
                        .locate_split_context(target)
                        .unwrap();
                    let id = workspace.id;
                    let pane = workspace.pane_layout_mut().detach_pane(target).unwrap();
                    closed.push(Closed {
                        workspace: id,
                        pane,
                        direction,
                        ratio,
                        first,
                        anchor,
                    });
                }
            }
        }
        8 => {
            // 닫은 pane 되돌리기.
            if let Some(entry) = closed.pop()
                && let Some(at) = core.find_workspace_index_for_id(entry.workspace)
                && let Some(workspace) = core.workspace_at_mut(at)
                && workspace.pane_layout().find_pane(entry.anchor).is_some()
            {
                assert!(
                    workspace
                        .pane_layout_mut()
                        .insert_pane_beside(
                            entry.anchor,
                            entry.direction,
                            entry.ratio,
                            entry.pane,
                            entry.first,
                        )
                        .is_none()
                );
            }
        }
        9 => {
            // mirror 통째 교체.
            if let Some(id) = core.mirror_workspaces.first().map(|w| w.id) {
                let mut replacement = terminal_workspace(ids, true);
                replacement.id = id;
                assert!(core.replace_mirror_workspace(replacement).is_ok());
            }
        }
        10 => {
            // 화면 순서: mirror 하나를 다른 자리로 옮긴다(local 상대 순서는 그대로).
            let mut order: Vec<u32> = core.workspaces().into_iter().map(|w| w.id).collect();
            if let Some(id) = core.mirror_workspaces.first().map(|w| w.id)
                && let Some(from) = order.iter().position(|x| *x == id)
            {
                order.remove(from);
                let to = rng.below(order.len() + 1);
                order.insert(to, id);
                assert!(core.apply_workspace_display_order(order));
            }
        }
        11 => {
            // local 순서 뒤집기.
            let order: Vec<u32> = core.local_workspaces.iter().rev().map(|w| w.id).collect();
            core.reorder_local_workspaces(&order).unwrap();
        }
        _ => {
            if let Some(id) = core.mirror_workspaces.last().map(|w| w.id)
                && core.mirror_workspaces.len() > 1
            {
                core.remove_mirror_workspace(id);
            }
        }
    }
}

pub(super) fn random_core(seed: u64, steps: usize, mut check: impl FnMut(&mut CoreState, usize)) {
    let mut core = CoreState::new_base();
    let mut ids = Ids(0);
    let mut rng = Rng(seed);
    let mut closed = Vec::new();
    core.push_local_workspace(terminal_workspace(&mut ids, false));
    for step in 0..steps {
        random_step(&mut core, &mut rng, &mut ids, &mut closed);
        check(&mut core, step);
    }
}

pub(super) const SEEDS: [u64; 4] = [0x9E37_79B9_7F4A_7C15, 7, 0xDEAD_BEEF, 12_345];

#[test]
fn random_structure_gives_every_node_one_unique_id() {
    for seed in SEEDS {
        random_core(seed, 120, |core, step| {
            let context = format!("seed {seed} step {step}");
            assert_tree_ids_and_parents(core, &context);
            // 생성기 구조는 도메인 id도 같은 층 안에서 겹치지 않는다.
            let mut seen = HashSet::new();
            for (node, _) in ref_tree(core).nodes {
                if let Some(id) = core.domain_id_of(node) {
                    assert!(
                        seen.insert((node.kind(), id)),
                        "{context}: {node:?}의 도메인 id {id}가 같은 층에서 겹친다"
                    );
                }
            }
        });
    }
}

#[test]
fn parent_of_matches_full_scan_after_random_ops() {
    for seed in SEEDS {
        random_core(seed, 120, |core, step| {
            let reference = ref_tree(core);
            for (node, parent) in reference.nodes {
                assert_eq!(
                    core.parent_of(node),
                    parent,
                    "seed {seed} step {step}: {node:?}"
                );
            }
        });
    }
}

#[test]
fn path_to_root_ends_at_workspace_within_depth_without_revisit() {
    for seed in SEEDS {
        random_core(seed, 80, |core, step| {
            assert_tree_ids_and_parents(core, &format!("seed {seed} step {step}"));
        });
    }
}

#[test]
fn finders_match_full_scan_reference_after_random_ops() {
    for seed in SEEDS {
        random_core(seed, 80, |core, step| {
            assert_finders_match_reference(core, &format!("seed {seed} step {step}"));
        });
    }
}

// ---- 고정 사례: 겹치는 id ----

fn bare_pane(id: u32) -> Pane {
    Pane::new(id, vec![])
}

fn pane_with_tab(id: u32, tab: u32, surface: u32) -> Pane {
    Pane::new_with_terminal_marker(id, tab, surface)
}

fn mirror(id: u32, layout: PaneNode) -> Workspace {
    let mut workspace = Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
    workspace.mirror = true;
    workspace
}

fn local(id: u32, pane: u32, tab: u32, surface: u32) -> Workspace {
    Workspace::new_with_terminal_marker(id, format!("l{id}"), pane, tab, surface)
}

/// (a) 한 mirror workspace의 두 pane이 같은 id P이고 두 번째 pane에만 탭·surface가 있다.
fn same_pane_id_in_one_mirror() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    core.push_mirror_workspace(mirror(
        2,
        PaneNode::split(
            SplitDirection::Vertical,
            0.5,
            PaneNode::Leaf(bare_pane(20)),
            PaneNode::Leaf(pane_with_tab(20, 200, 2000)),
        ),
    ));
    core
}

/// (b) 서로 다른 pane P1·P2의 탭이 같은 id T이고 surface S는 P2의 T에만 있다.
fn same_tab_id_in_two_panes() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    let mut first = bare_pane(21);
    first.tabs.push(tasty_model::Tab::new_with_surface(
        300,
        "t".into(),
        SurfaceDescriptor::new(3001, "terminal"),
    ));
    core.push_mirror_workspace(mirror(
        2,
        PaneNode::split(
            SplitDirection::Vertical,
            0.5,
            PaneNode::Leaf(first),
            PaneNode::Leaf(pane_with_tab(22, 300, 3000)),
        ),
    ));
    core
}

/// (c) 저장 원격 행 둘: 행마다 자리표시 pane(id 0)이 있다.
fn two_remote_rows() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    for (at, id) in [5, 6].into_iter().enumerate() {
        let row = Workspace::new_remote_row(
            id,
            format!("row{id}"),
            RemoteBinding {
                profile: "p".into(),
                remote_workspace: id,
            },
        );
        core.insert_mirror_workspace(at, row);
    }
    core
}

/// (d) 같은 id의 mirror workspace 둘(둘째는 화면 반복자에 보이지 않는다).
fn duplicate_mirror_workspace() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(pane_with_tab(70, 700, 7000))));
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(pane_with_tab(71, 710, 7100))));
    core
}

/// (d') 같은 id 둘이 모두 순서 목록 밖이라 대체 단계에서 차례로 나온다.
fn duplicate_mirror_outside_order() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    for (pane, tab, surface) in [(80, 800, 8000), (81, 810, 8100), (82, 820, 8200)] {
        core.push_mirror_workspace(mirror(8, PaneNode::Leaf(pane_with_tab(pane, tab, surface))));
    }
    core.remove_mirror_workspace(8);
    core
}

fn fixed_cases() -> Vec<(&'static str, CoreState)> {
    vec![
        (
            "(a) same pane id in one mirror",
            same_pane_id_in_one_mirror(),
        ),
        ("(b) same tab id in two panes", same_tab_id_in_two_panes()),
        ("(c) two remote rows", two_remote_rows()),
        (
            "(d) duplicate mirror workspace",
            duplicate_mirror_workspace(),
        ),
        (
            "(d') duplicates outside the order",
            duplicate_mirror_outside_order(),
        ),
    ]
}

#[test]
fn duplicate_ids_keep_the_full_scan_answers_and_their_own_parents() {
    for (name, mut core) in fixed_cases() {
        assert_finders_match_reference(&mut core, name);
        assert_tree_ids_and_parents(&core, name);
    }
    // (a) id 경유 해석은 두 번째 pane의 탭에 닿지 않지만 surface는 살아 있다.
    let core = same_pane_id_in_one_mirror();
    assert_eq!(core.find_pane_for_tab(200), None);
    assert_eq!(core.find_pane_for_surface(2000), None);
    assert!(core.has_surface(2000));
    // (b) S의 경로는 P2 안의 둘째 T를 지난다.
    let core = same_tab_id_in_two_panes();
    let path = core
        .path_to_root(core.node_of_surface(3000).unwrap())
        .unwrap();
    let second = core.find_pane_by_id(22).unwrap();
    assert!(path.contains(&TreeNodeId::new(NodeKind::Tab, second.tabs[0].key())));
    assert!(path.contains(&TreeNodeId::new(NodeKind::Pane, second.key())));
    assert_eq!(core.find_pane_for_surface(3000), Some(22));
    // (d) 숨은 객체 아래 노드도 자기 workspace를 부모로 갖는다.
    let core = duplicate_mirror_workspace();
    let hidden_workspace = &core.mirror_workspaces[1];
    let hidden = TreeNodeId::new(NodeKind::Workspace, hidden_workspace.key());
    let hidden_pane = TreeNodeId::new(
        NodeKind::Pane,
        hidden_workspace.pane_layout().find_pane(71).unwrap().key(),
    );
    assert_eq!(core.parent_of(hidden_pane), Some(hidden));
    assert_eq!(core.find_pane_by_id(71).map(|p| p.id), None);
    // 숨은 객체 아래 노드도 위치 색인으로 자기 workspace 객체에 닿는다.
    let found = core
        .workspace_of_node(hidden_pane)
        .expect("숨은 객체의 pane");
    assert!(found.pane_layout().find_pane(71).is_some());
    assert_eq!(core.index().slot_of(hidden), Some(WorkspaceSlot::Mirror(1)));
}

#[test]
fn remote_rows_give_each_placeholder_pane_its_own_node() {
    let mut core = two_remote_rows();
    let rows: Vec<TreeNodeId> = [5, 6]
        .into_iter()
        .map(|id| core.node_of_workspace(id).unwrap())
        .collect();
    let placeholders: Vec<TreeNodeId> = core
        .mirror_workspaces
        .iter()
        .map(|row| {
            TreeNodeId::new(
                NodeKind::Pane,
                row.pane_layout().find_pane(0).unwrap().key(),
            )
        })
        .collect();
    assert_eq!(placeholders.len(), 2);
    let parents: HashSet<_> = placeholders
        .iter()
        .map(|pane| core.parent_of(*pane).unwrap())
        .collect();
    assert_eq!(parents, rows.iter().copied().collect::<HashSet<_>>());
    assert_eq!(
        core.find_workspace_index_for_pane(0),
        ref_find_workspace_index_for_pane(&core, 0)
    );
    let first_row = core.node_of_pane(0).unwrap();
    let first_row_ws = *core.path_to_root(first_row).unwrap().last().unwrap();
    let expected = core
        .workspace_at(ref_find_workspace_index_for_pane(&core, 0).unwrap())
        .unwrap()
        .id;
    assert_eq!(first_row_ws.kind(), NodeKind::Workspace);
    assert_eq!(core.domain_id_of(first_row_ws), Some(expected));
    assert_finders_match_reference(&mut core, "two remote rows");
}

/// 색인을 지어 둔 상태에서 트리 입구 하나를 부른 직후 finders 답이 참조와 같다.
#[test]
fn index_follows_every_mutating_entry() {
    type Entry = (&'static str, fn(&mut CoreState));
    let entries: Vec<Entry> = vec![
        ("push_local_workspace", |c| {
            c.push_local_workspace(local(50, 500, 5000, 50_000))
        }),
        ("insert_local_workspace", |c| {
            c.insert_local_workspace(1, local(51, 510, 5100, 51_000))
        }),
        ("push_mirror_workspace", |c| {
            c.push_mirror_workspace(mirror(52, PaneNode::Leaf(pane_with_tab(520, 5200, 52_000))))
        }),
        ("insert_mirror_workspace", |c| {
            c.insert_mirror_workspace(
                0,
                mirror(53, PaneNode::Leaf(pane_with_tab(530, 5300, 53_000))),
            )
        }),
        ("remove_workspace_at front", |c| {
            c.remove_workspace_at(0);
        }),
        ("remove_workspace_at middle", |c| {
            c.remove_workspace_at(1);
        }),
        ("remove_workspace_at end", |c| {
            let last = c.workspaces().len() - 1;
            c.remove_workspace_at(last);
        }),
        ("replace_mirror_workspace ok", |c| {
            assert!(
                c.replace_mirror_workspace(mirror(
                    3,
                    PaneNode::Leaf(pane_with_tab(540, 5400, 54_000))
                ))
                .is_ok()
            )
        }),
        ("replace_mirror_workspace missing", |c| {
            assert!(
                c.replace_mirror_workspace(mirror(
                    99,
                    PaneNode::Leaf(pane_with_tab(541, 5410, 54_100))
                ))
                .is_err()
            )
        }),
        ("apply_workspace_display_order ok", |c| {
            assert!(c.apply_workspace_display_order(vec![3, 1, 2]))
        }),
        ("apply_workspace_display_order rejected", |c| {
            assert!(!c.apply_workspace_display_order(vec![2, 1, 3]))
        }),
        ("reorder_local_workspaces ok", |c| {
            c.reorder_local_workspaces(&[2, 1]).unwrap()
        }),
        ("reorder_local_workspaces rejected", |c| {
            assert!(c.reorder_local_workspaces(&[1]).is_err())
        }),
        ("replace_local_workspaces", |c| {
            c.replace_local_workspaces(vec![local(2, 20, 200, 2000), local(55, 550, 5500, 55_000)])
        }),
        ("mirror_workspace_mut", |c| {
            let ws = c.mirror_workspace_mut(3).unwrap();
            let pid = ws.pane_layout().all_pane_ids()[0];
            assert!(
                ws.pane_layout_mut()
                    .split_pane_in_place(
                        pid,
                        SplitDirection::Vertical,
                        pane_with_tab(560, 5600, 56_000)
                    )
                    .is_none()
            );
        }),
        ("remove_mirror_workspace", |c| {
            c.remove_mirror_workspace(3);
        }),
        ("workspace_at_mut", |c| {
            let ws = c.workspace_at_mut(0).unwrap();
            let pid = ws.pane_layout().all_pane_ids()[0];
            ws.pane_layout_mut()
                .find_pane_mut(pid)
                .unwrap()
                .add_surface_tab(
                    570,
                    "t".into(),
                    None,
                    SurfaceDescriptor::new(57_000, "terminal"),
                );
        }),
        ("local_workspaces_mut", |c| {
            assert!(c.local_workspaces_mut()[0].pane_layout_mut().close_pane(11));
        }),
        ("mirror_workspaces_mut", |c| {
            c.mirror_workspaces_mut()[0].category = 0;
            c.mirror_workspaces_mut()[0]
                .pane_layout_mut()
                .find_pane_mut(30)
                .unwrap()
                .tabs
                .clear();
        }),
        ("set_surface_activation_generation", |c| {
            assert!(c.set_surface_activation_generation(1000, Some(4)));
        }),
    ];
    for (name, entry) in entries {
        let mut core = CoreState::new_base();
        let mut first = local(1, 10, 100, 1000);
        assert!(
            first
                .pane_layout_mut()
                .split_pane_in_place(10, SplitDirection::Vertical, pane_with_tab(11, 110, 1100))
                .is_none()
        );
        core.push_local_workspace(first);
        core.push_local_workspace(local(2, 20, 200, 2000));
        core.insert_mirror_workspace(1, mirror(3, PaneNode::Leaf(pane_with_tab(30, 300, 3000))));
        // 입구 안의 읽기가 변경 전 색인을 다시 지어 남기는 경우를 잡도록 색인을 먼저 짓는다.
        assert_finders_match_reference(&mut core, name);
        core.index(); // 색인을 지어 둔다.
        entry(&mut core);
        assert_finders_match_reference(&mut core, name);
        assert_tree_ids_and_parents(&core, name);
    }
}

// ---- activation generation setter ----

/// 지금 `find_surface_descriptor_mut`·`find_pane_by_id_mut`·`workspaces_mut` 본문 사본으로 쓴다.
fn ref_set_activation(core: &mut CoreState, id: u32, generation: Option<u64>) {
    let Some(pane) = ref_find_workspace_index_for_surface(core, id).map(|(_, pane)| pane) else {
        return;
    };
    let order = core.workspace_display_order.clone();
    let mut workspaces: Vec<&mut Workspace> = core
        .local_workspaces
        .iter_mut()
        .chain(&mut core.mirror_workspaces)
        .collect();
    workspaces.sort_by_key(|workspace| {
        order
            .iter()
            .position(|id| *id == workspace.id)
            .unwrap_or(usize::MAX)
    });
    let mut found = None;
    for workspace in workspaces {
        if let Some(p) = workspace.pane_layout_mut().find_pane_mut(pane) {
            found = Some(p);
            break;
        }
    }
    if let Some(descriptor) = found.and_then(|p| {
        p.tabs.iter_mut().find_map(|tab| {
            tab.layout_opt
                .as_mut()
                .and_then(|layout| layout.find_leaf_mut(id))
        })
    }) {
        descriptor.activation_generation = generation;
    }
}

fn generations(core: &CoreState) -> Vec<(u32, Option<u64>)> {
    let mut out = Vec::new();
    for (_, workspace) in stored(core) {
        for pane in pane_leaves(workspace.pane_layout()) {
            for tab in &pane.tabs {
                tab.for_each_surface(&mut |s| out.push((s.id, s.activation_generation)));
            }
        }
    }
    out
}

/// pane id P가 앞 workspace에도 있고 surface S는 뒤 workspace의 P에만 있다.
fn pane_id_across_workspaces() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(Workspace::new_with_pane(1, "a".into(), bare_pane(40)));
    core.push_mirror_workspace(mirror(2, PaneNode::Leaf(pane_with_tab(40, 400, 4000))));
    core
}

/// 숨은 중복 workspace만 pane P를 갖고 다음 workspace의 P에 surface S가 있다.
fn hidden_duplicate_owns_the_pane() -> CoreState {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(pane_with_tab(70, 700, 7000))));
    core.push_mirror_workspace(mirror(7, PaneNode::Leaf(bare_pane(45))));
    core.push_mirror_workspace(mirror(8, PaneNode::Leaf(pane_with_tab(45, 450, 4500))));
    core
}

fn plain_split() -> CoreState {
    let mut core = CoreState::new_base();
    let mut first = local(1, 10, 100, 1000);
    first
        .pane_layout_mut()
        .find_pane_mut(10)
        .unwrap()
        .split_surface_by_id_marker(1000, SplitDirection::Horizontal, 1001)
        .unwrap();
    core.push_local_workspace(first);
    core.push_mirror_workspace(mirror(2, PaneNode::Leaf(pane_with_tab(20, 200, 2000))));
    core
}

/// 장면 이름과 그 장면을 짓는 함수.
type Scene = (&'static str, fn() -> CoreState);

#[test]
fn activation_generation_writes_the_same_descriptor_as_before() {
    let builders: [Scene; 4] = [
        ("plain", plain_split),
        ("pane id across workspaces", pane_id_across_workspaces),
        (
            "hidden duplicate owns the pane",
            hidden_duplicate_owns_the_pane,
        ),
        ("same pane id in one mirror", same_pane_id_in_one_mirror),
    ];
    for (name, build) in builders {
        let mut subject = build();
        let mut reference = build();
        let surfaces: Vec<u32> = generations(&subject)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for (n, sid) in surfaces.into_iter().chain([999_999]).enumerate() {
            subject.index(); // 색인을 지어 둔다.
            subject.set_surface_activation_generation(sid, Some(n as u64 + 1));
            ref_set_activation(&mut reference, sid, Some(n as u64 + 1));
        }
        assert_eq!(generations(&subject), generations(&reference), "{name}");
        assert_finders_match_reference(&mut subject, name);
    }
    // 참조가 쓰지 않는 두 상태에서 setter도 쓰지 않는다.
    let mut core = pane_id_across_workspaces();
    assert!(!core.set_surface_activation_generation(4000, Some(1)));
    let mut core = hidden_duplicate_owns_the_pane();
    assert!(!core.set_surface_activation_generation(4500, Some(1)));
}
