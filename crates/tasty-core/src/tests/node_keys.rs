//! 제품 변환 경로(`projection::apply`)에서 노드 키가 어떻게 되는지 본다. 닫은 노드의 키는 되살아나지 않고
//! 되돌리기가 다시 만든 노드는 새 키를 받는다. 구조 교체는 source 값을 옮기므로 source 키는 따라가고 target
//! 키는 사라진다. 트리 쪽 읽기는 공개 API(`path_to_root`·`domain_id_of`·`parent_of`·노드 `key()`)만 쓴다.

use std::collections::{HashMap, HashSet};

use tasty_model::{NodeKey, PaneNode, SplitDirection, SurfaceLayout, Workspace};

use super::common::{batch, split, surface};
use crate::{
    CoreState, DomainEvent as E, EntityId, IdKind, JournalModel, NodeKind, Placement, Replacement,
    TreeNodeId, evolve, projection,
};

/// 증분 적용 중인 화면 트리와 저장 모양.
struct Live {
    core: CoreState,
    model: JournalModel,
    batch: u64,
    revision: u64,
}

impl Live {
    fn new() -> Self {
        let mut core = CoreState::new_base();
        let model = JournalModel::default();
        projection::bootstrap::initialize(&mut core, &model).expect("empty bootstrap");
        let mut live = Self {
            core,
            model,
            batch: 0,
            revision: 0,
        };
        live.apply(&[E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        }]);
        live
    }

    fn apply(&mut self, events: &[E]) {
        self.batch += 1;
        let input = batch(self.batch, self.revision, events);
        self.revision += events.len() as u64;
        let mut retired = Vec::new();
        projection::apply(&mut self.core, &self.model, &input, &mut retired)
            .unwrap_or_else(|error| panic!("batch {}: {error}", self.batch));
        evolve(&mut self.model, &input).expect("evolve");
    }

    /// 마지막 저장 모양으로 새로 지은 화면 트리(교체 후 자리의 기준).
    fn fresh(&self) -> CoreState {
        let mut fresh = CoreState::new_base();
        projection::bootstrap::initialize(&mut fresh, &self.model).expect("bootstrap");
        fresh
    }
}

/// workspace 하나와 pane·tab·surface·분할 생성 사건. `base`가 1이면 workspace 1, pane 2(탭 11: 잎 101)와
/// pane 3(탭 12: 잎 102·103 분할, 탭 13: 잎 104)의 분할이다.
fn workspace_events(base: u32, index: usize) -> Vec<E> {
    vec![
        E::WorkspaceCreated {
            id: base,
            name: format!("w{base}"),
            category: 0,
            index,
            pane: base + 1,
        },
        E::WorkspaceDetailsSet {
            id: base,
            subtitle: "s".into(),
            description: "d".into(),
        },
        E::TabCreated {
            id: base + 10,
            pane: base + 1,
            index: 0,
            name: "a".into(),
            surface: surface(base + 100, "terminal"),
        },
        E::PaneSplit {
            target: base + 1,
            pane: base + 2,
            split: split(SplitDirection::Vertical, 0.5, Placement::After),
        },
        E::TabCreated {
            id: base + 11,
            pane: base + 2,
            index: 0,
            name: "b".into(),
            surface: surface(base + 101, "terminal"),
        },
        E::SurfaceSplit {
            target: base + 101,
            surface: surface(base + 102, "terminal"),
            split: split(SplitDirection::Horizontal, 0.5, Placement::After),
        },
        E::TabCreated {
            id: base + 12,
            pane: base + 2,
            index: 1,
            name: "c".into(),
            surface: surface(base + 103, "terminal"),
        },
    ]
}

/// 저장된 모든 노드의 키. 노드 값을 직접 돈다(색인을 거치지 않음).
fn stored_keys(core: &CoreState) -> Vec<NodeKey> {
    fn surfaces(layout: &SurfaceLayout, out: &mut Vec<NodeKey>) {
        match layout {
            SurfaceLayout::Leaf(leaf) => out.push(leaf.key()),
            SurfaceLayout::Split { first, second, .. } => {
                out.push(layout.split_node().expect("split").id());
                surfaces(first, out);
                surfaces(second, out);
            }
        }
    }
    fn panes(node: &PaneNode, out: &mut Vec<NodeKey>) {
        match node {
            PaneNode::Leaf(pane) => {
                out.push(pane.key());
                for tab in &pane.tabs {
                    out.push(tab.key());
                    if let Some(layout) = &tab.layout_opt {
                        surfaces(layout, out);
                    }
                }
            }
            PaneNode::Split { first, second, .. } => {
                out.push(node.split_key().expect("split"));
                panes(first, out);
                panes(second, out);
            }
        }
    }
    let mut out = Vec::new();
    for workspace in core
        .local_workspaces()
        .iter()
        .chain(core.mirror_workspaces())
    {
        out.push(workspace.key());
        panes(workspace.pane_layout(), &mut out);
    }
    out
}

fn assert_keys_unique(core: &CoreState, context: &str) {
    let keys = stored_keys(core);
    let unique: HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len(), "{context}: 키가 겹친다");
}

/// 색인에 있는 모든 노드: 도메인 id로 닿는 노드와 그 조상(분할 포함).
fn indexed_nodes(core: &CoreState) -> HashSet<TreeNodeId> {
    let mut starts = Vec::new();
    for workspace in core
        .local_workspaces()
        .iter()
        .chain(core.mirror_workspaces())
    {
        starts.extend(core.node_of_workspace(workspace.id));
        for pane in workspace.pane_layout().all_pane_ids() {
            starts.extend(core.node_of_pane(pane));
            for tab in &workspace.pane_layout().find_pane(pane).expect("pane").tabs {
                starts.extend(core.node_of_tab(tab.id));
                for surface in tab.all_surface_ids() {
                    starts.extend(core.node_of_surface(surface));
                }
            }
        }
    }
    starts
        .into_iter()
        .flat_map(|node| core.path_to_root(node).expect("indexed"))
        .collect()
}

fn found(core: &CoreState, node: TreeNodeId) -> bool {
    core.path_to_root(node).is_some()
}

/// 노드 `root`와 그 아래 노드.
fn subtree(core: &CoreState, root: TreeNodeId) -> HashSet<TreeNodeId> {
    indexed_nodes(core)
        .into_iter()
        .filter(|node| core.path_to_root(*node).expect("indexed").contains(&root))
        .collect()
}

/// 경로의 도메인 조상(workspace·pane·tab 층의 도메인 id), 시작 노드는 뺀다.
fn domain_ancestors(core: &CoreState, node: TreeNodeId) -> Vec<(NodeKind, u32)> {
    core.path_to_root(node)
        .expect("indexed")
        .into_iter()
        .skip(1)
        .filter_map(|step| Some((step.kind(), core.domain_id_of(step)?)))
        .collect()
}

/// 노드가 그 층의 부모 안에서 몇 번째인가: 잎은 tab 레이아웃의 잎 순서, tab은 pane의 tab 순서, pane은
/// workspace의 pane 순서.
fn position(core: &CoreState, kind: NodeKind, id: u32) -> usize {
    if kind == NodeKind::Workspace {
        return core
            .find_workspace_index_for_id(id)
            .expect("workspace position");
    }
    let workspaces: Vec<&Workspace> = core
        .local_workspaces()
        .iter()
        .chain(core.mirror_workspaces())
        .collect();
    for workspace in workspaces {
        let panes = workspace.pane_layout().all_pane_ids();
        for (at, pane_id) in panes.iter().enumerate() {
            if kind == NodeKind::Pane && *pane_id == id {
                return at;
            }
            let pane = workspace.pane_layout().find_pane(*pane_id).expect("pane");
            for (at, tab) in pane.tabs.iter().enumerate() {
                if kind == NodeKind::Tab && tab.id == id {
                    return at;
                }
                if let Some(at) = tab.all_surface_ids().iter().position(|s| *s == id)
                    && kind == NodeKind::Surface
                {
                    return at;
                }
            }
        }
    }
    panic!("{kind:?} {id} missing")
}

fn node_of(core: &CoreState, kind: NodeKind, id: u32) -> TreeNodeId {
    match kind {
        NodeKind::Workspace => core.node_of_workspace(id),
        NodeKind::Pane => core.node_of_pane(id),
        NodeKind::Tab => core.node_of_tab(id),
        NodeKind::Surface => core.node_of_surface(id),
        NodeKind::PaneSplit | NodeKind::SurfaceSplit => None,
    }
    .unwrap_or_else(|| panic!("{kind:?} {id}"))
}

// ---- X1: journal 되돌리기 ----

/// 닫은 pane·workspace의 키는 되살아나지 않고, 되돌리기가 내는 생성 사건으로 다시 만든 노드는 새 키를
/// 받는다. 도메인 id를 새로 발급한 경우와 같은 id를 다시 쓴 경우 모두 그렇다.
#[test]
fn closed_nodes_stay_gone_and_restored_nodes_take_new_keys() {
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    live.apply(&workspace_events(200, 1));
    let recorded: HashSet<TreeNodeId> = indexed_nodes(&live.core);
    let recorded_keys: HashSet<NodeKey> = recorded.iter().map(|node| node.key()).collect();
    assert_eq!(recorded.len(), stored_keys(&live.core).len());

    let pane = node_of(&live.core, NodeKind::Pane, 3);
    let closed_pane = subtree(&live.core, pane);
    let pane_split = live.core.parent_of(pane).expect("pane split");
    assert_eq!(pane_split.kind(), NodeKind::PaneSplit);
    assert!(closed_pane.len() >= 6, "pane·tab 둘·잎 셋·분할");
    live.apply(&[E::PaneClosed { id: 3 }]);
    for node in closed_pane.iter().chain([&pane_split]) {
        assert!(!found(&live.core, *node), "닫은 {node:?}의 키가 남았다");
    }

    let workspace = node_of(&live.core, NodeKind::Workspace, 1);
    let closed_workspace = subtree(&live.core, workspace);
    live.apply(&[E::WorkspaceClosed { id: 1 }]);
    for node in &closed_workspace {
        assert!(!found(&live.core, *node), "닫은 {node:?}의 키가 남았다");
    }

    // 재발급한 도메인 id로 다시 짓는다.
    live.apply(&workspace_events(400, 0));
    // 닫은 workspace를 같은 도메인 id로 다시 짓는다.
    live.apply(&workspace_events(1, 0));
    let restored: Vec<TreeNodeId> = indexed_nodes(&live.core)
        .into_iter()
        .filter(|node| {
            live.core
                .domain_id_of(*node)
                .is_none_or(|id| !(200..400).contains(&id))
                && live
                    .core
                    .workspace_of_node(*node)
                    .is_some_and(|w| w.id != 200)
        })
        .collect();
    assert!(restored.len() >= 2 * 10, "다시 지은 두 workspace의 노드");
    for node in &restored {
        assert!(
            !recorded_keys.contains(&node.key()),
            "다시 지은 {node:?}가 옛 키를 받았다"
        );
    }
    for node in closed_pane.iter().chain(&closed_workspace) {
        assert!(!found(&live.core, *node), "닫은 {node:?}의 키가 되살아났다");
    }
    assert_keys_unique(&live.core, "restored");
}

// ---- X2: 구조 교체 ----

/// 교체 한 번을 적용하고 source·target의 키를 본다. `gone`은 곁가지로 사라져야 할 노드다.
fn replace_and_check(live: &mut Live, kind: IdKind, source: u32, target: u32, gone: &[TreeNodeId]) {
    let layer = match kind {
        IdKind::Workspace => NodeKind::Workspace,
        IdKind::Surface => NodeKind::Surface,
        IdKind::Tab => NodeKind::Tab,
        IdKind::Pane => NodeKind::Pane,
        _ => unreachable!(),
    };
    let source_node = node_of(&live.core, layer, source);
    let target_node = node_of(&live.core, layer, target);
    let moved: HashMap<TreeNodeId, Option<TreeNodeId>> = subtree(&live.core, source_node)
        .into_iter()
        .map(|node| (node, live.core.parent_of(node)))
        .collect();
    let replaced = subtree(&live.core, target_node);

    let replacement = Replacement {
        source: EntityId { kind, id: source },
        target: EntityId { kind, id: target },
    };
    let (_, removed) = replacement.simulate(&live.model).expect("simulate");
    live.apply(&[E::StructureReplaced {
        replacement,
        removed,
    }]);
    let context = format!("{kind:?} {source} -> {target}");

    // 이동한 source는 교체 후 저장 모양의 source 자리에 있다.
    let fresh = live.fresh();
    assert!(
        found(&live.core, source_node),
        "{context}: source 키가 없다"
    );
    assert_eq!(
        live.core.domain_id_of(source_node),
        Some(source),
        "{context}"
    );
    assert_eq!(
        domain_ancestors(&live.core, source_node),
        domain_ancestors(&fresh, node_of(&fresh, layer, source)),
        "{context}: source의 도메인 조상"
    );
    assert_eq!(
        position(&live.core, layer, source),
        position(&fresh, layer, source),
        "{context}: source의 층 안 순서"
    );
    // source 안의 노드는 부모 관계가 그대로다.
    for (node, parent) in &moved {
        assert!(found(&live.core, *node), "{context}: {node:?}");
        if *node != source_node {
            assert_eq!(live.core.parent_of(*node), *parent, "{context}: {node:?}");
        }
    }
    for node in replaced.iter().chain(gone) {
        assert!(
            !found(&live.core, *node),
            "{context}: {node:?}의 키가 남았다"
        );
    }
    assert_keys_unique(&live.core, &context);
}

#[test]
fn workspace_replacement_preserves_the_entire_subtree_in_both_directions() {
    for (source, target, order) in [(1, 41, [21, 1]), (41, 1, [41, 21])] {
        let mut live = Live::new();
        for (index, id) in [1, 21, 41].into_iter().enumerate() {
            live.apply(&workspace_events(id, index));
        }
        let r = Replacement {
            source: EntityId {
                kind: IdKind::Workspace,
                id: source,
            },
            target: EntityId {
                kind: IdKind::Workspace,
                id: target,
            },
        };
        assert_eq!(
            r.surfaces(&live.model, r.source).unwrap(),
            (source + 100..=source + 103).collect::<Vec<_>>()
        );
        replace_and_check(&mut live, IdKind::Workspace, source, target, &[]);
        assert_eq!(live.model.workspace_order, order);
    }
}

#[test]
fn a_replaced_surface_takes_the_source_key_and_drops_the_target() {
    // 다른 탭의 잎으로 바꾼다.
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    replace_and_check(&mut live, IdKind::Surface, 103, 101, &[]);

    // 같은 분할의 두 잎: source를 떼면 형제 target이 승격되고 옛 분할은 사라진다.
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    let leaf = node_of(&live.core, NodeKind::Surface, 103);
    let old_split = live.core.parent_of(leaf).expect("surface split");
    assert_eq!(old_split.kind(), NodeKind::SurfaceSplit);
    replace_and_check(&mut live, IdKind::Surface, 103, 102, &[old_split]);

    // 잎 하나뿐인 source tab은 버려진다.
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    let source_tab = node_of(&live.core, NodeKind::Tab, 13);
    replace_and_check(&mut live, IdKind::Surface, 104, 101, &[source_tab]);
}

#[test]
fn a_replaced_tab_takes_the_source_key_and_drops_the_target() {
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    replace_and_check(&mut live, IdKind::Tab, 13, 11, &[]);
}

#[test]
fn a_replaced_pane_takes_the_source_key_and_drops_the_target() {
    // 같은 분할의 두 pane: source를 떼면 target이 승격되고 옛 분할은 사라진다.
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    let pane = node_of(&live.core, NodeKind::Pane, 3);
    let old_split = live.core.parent_of(pane).expect("pane split");
    replace_and_check(&mut live, IdKind::Pane, 3, 2, &[old_split]);

    // source가 workspace의 유일 pane이면 그 workspace가 통째로 빠진다.
    let mut live = Live::new();
    live.apply(&workspace_events(1, 0));
    live.apply(&[
        E::WorkspaceCreated {
            id: 50,
            name: "solo".into(),
            category: 0,
            index: 1,
            pane: 51,
        },
        E::TabCreated {
            id: 52,
            pane: 51,
            index: 0,
            name: "s".into(),
            surface: surface(53, "terminal"),
        },
    ]);
    let solo = node_of(&live.core, NodeKind::Workspace, 50);
    replace_and_check(&mut live, IdKind::Pane, 51, 2, &[solo]);
}

#[test]
fn transfer_moves_the_live_subtree_across_streams_and_replays_both_sides() {
    use crate::{
        DataRef, OperationId, RetiredSurface, StructuralCommand, TransferTree, decide_structure,
    };
    for (kind, node, source, target) in [
        (IdKind::Workspace, NodeKind::Workspace, 1, 41),
        (IdKind::Pane, NodeKind::Pane, 3, 42),
        (IdKind::Tab, NodeKind::Tab, 12, 51),
        (IdKind::Surface, NodeKind::Surface, 102, 141),
        (IdKind::Surface, NodeKind::Surface, 101, 141),
    ] {
        let mut from = Live::new();
        let mut to = Live::new();
        from.apply(&workspace_events(1, 0));
        to.apply(&workspace_events(41, 0));
        let original = node_of(&from.core, node, source);
        let keys = subtree(&from.core, original);
        let replacement = Replacement {
            source: EntityId { kind, id: source },
            target: EntityId { kind, id: target },
        };
        let (packet, departure) = TransferTree::capture(&from.model, replacement.source).unwrap();
        let mut combined = to.model.clone();
        packet.attach(&mut combined).unwrap();
        assert!(packet.attach(&mut combined).is_err());
        let expected = [replacement.source, replacement.target]
            .into_iter()
            .flat_map(|e| replacement.surfaces(&combined, e).unwrap())
            .map(|id| RetiredSurface {
                id,
                kind: combined.surfaces[&id].kind.clone(),
                activation_generation: None,
            })
            .collect();
        let decision = decide_structure(
            &combined,
            &StructuralCommand::Replace {
                operation: OperationId("move".into()),
                command_id: "move".into(),
                input: DataRef(1),
                replacement,
                expected,
            },
        )
        .unwrap();
        let out = batch(3, from.revision, &[departure]);
        let mut incoming = vec![E::StructureReceived {
            tree: Box::new(packet),
        }];
        incoming.extend(decision.events);
        let arrival = batch(3, to.revision, &incoming);
        let mut retired = Vec::new();
        projection::apply_transfer(
            (&mut from.core, &from.model, &out),
            (&mut to.core, &to.model, &arrival),
            &mut retired,
        )
        .unwrap();
        assert_eq!(retired.len(), 1);
        for key in keys {
            assert!(!found(&from.core, key));
            assert!(found(&to.core, key));
        }
        evolve(&mut from.model, &out).unwrap();
        evolve(&mut to.model, &arrival).unwrap();
        assert_eq!(
            position(&to.core, node, source),
            position(&to.fresh(), node, source)
        );
        assert_eq!(
            from.core.workspaces().len(),
            from.fresh().workspaces().len()
        );
    }
}

#[test]
fn popped_subtrees_keep_their_keys_in_a_new_stream_without_a_dummy_terminal() {
    use IdKind::{Pane, Surface, Tab, Workspace};
    for (kind, node, id, count) in [
        (Workspace, NodeKind::Workspace, 1, 0),
        (Pane, NodeKind::Pane, 3, 1),
        (Tab, NodeKind::Tab, 12, 2),
        (Surface, NodeKind::Surface, 102, 3),
    ] {
        let mut from = Live::new();
        from.apply(&workspace_events(1, 0));
        let root = EntityId { kind, id };
        let original = node_of(&from.core, node, id);
        let keys = subtree(&from.core, original);
        let (tree, closing) = crate::TransferTree::capture(&from.model, root).unwrap();
        let parents: Vec<_> = [Workspace, Pane, Tab]
            .into_iter()
            .take(count)
            .enumerate()
            .map(|(i, kind)| EntityId {
                kind,
                id: 500 + i as u32,
            })
            .collect();
        let moved: Vec<_> = tree.surface_ids().collect();
        let tree = tree.into_display(root, &parents).unwrap();
        let mut target = CoreState::new_base();
        let mut model = JournalModel::default();
        let opened = crate::decide_structure(
            &model,
            &crate::StructuralCommand::OpenEngine {
                expected_incarnation: 0,
                reset_structure: false,
                normal_category_name: "General".into(),
            },
        )
        .unwrap();
        let mut events = opened.events;
        events.push(E::StructureReceived {
            tree: Box::new(tree),
        });
        let out = batch(3, from.revision, &[closing]);
        let arrival = batch(3, 0, &events);
        let mut retired = Vec::new();
        projection::apply_transfer(
            (&mut from.core, &from.model, &out),
            (&mut target, &model, &arrival),
            &mut retired,
        )
        .unwrap();
        assert!(retired.is_empty());
        for key in keys {
            assert!(!found(&from.core, key));
            assert!(found(&target, key));
        }
        evolve(&mut model, &arrival).unwrap();
        assert_eq!(model.surfaces.keys().copied().collect::<Vec<_>>(), moved);
        assert_eq!(model.workspaces.len(), 1);
    }
}
