//! 노드 키(`TreeNodeId { kind, key }`)가 구조 변경과 mirror 교체·제거 뒤에도 같은 노드를 가리키는지 본다.
//!
//! 무작위 열은 색인 시험의 생성기(`index_tests::random_core`)를 쓰고, 기준값은 저장된 노드 값을 직접 도는
//! 참조 트리(`index_tests::ref_tree`)다. mirror 교체의 키 인계는 `replace_mirror_workspace`를 거쳐 본다.

use std::collections::{HashMap, HashSet};

use tasty_model::{
    EmptySurface, NodeKey, Pane, PaneNode, SplitDirection, SplitNode, Surface, SurfaceDescriptor,
    SurfaceLayout, Tab, Workspace,
};

use super::index::{NodeKind, TreeNodeId};
use super::index_tests::{SEEDS, random_core, ref_tree, structural_node_count};
use crate::CoreState;

// ---- 장면 도구 ----

fn leaf(id: u32) -> SurfaceLayout {
    SurfaceLayout::leaf(SurfaceDescriptor::new(id, "terminal"))
}

fn surface_split(first: SurfaceLayout, second: SurfaceLayout) -> SurfaceLayout {
    SurfaceLayout::split(
        SplitDirection::Horizontal,
        0.5,
        first,
        second,
        SplitNode::allocate(),
    )
}

fn tab(id: u32, layout: SurfaceLayout) -> Tab {
    Tab::from_parts(id, format!("t{id}"), None, Some(layout))
}

fn pane(id: u32, tabs: Vec<Tab>) -> PaneNode {
    PaneNode::Leaf(Pane::new(id, tabs))
}

fn pane_split(first: PaneNode, second: PaneNode) -> PaneNode {
    PaneNode::split(SplitDirection::Vertical, 0.5, first, second)
}

fn mirror(id: u32, layout: PaneNode) -> Workspace {
    let mut workspace = Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
    workspace.mirror = true;
    workspace
}

fn local(id: u32, layout: PaneNode) -> Workspace {
    Workspace::from_restored(id, format!("l{id}"), String::new(), layout)
}

/// 원격 구조 하나: pane 20(탭 200: surface 2000·2001 분할)과 pane 21(탭 210: surface 2100)의 분할.
fn shape(id: u32) -> Workspace {
    mirror(
        id,
        pane_split(
            pane(20, vec![tab(200, surface_split(leaf(2000), leaf(2001)))]),
            pane(21, vec![tab(210, leaf(2100))]),
        ),
    )
}

/// 한 workspace 값의 노드: (종류, 도메인 id, 키). 분할은 도메인 id가 None이다. 저장된 값을 직접 돈다.
fn nodes_of(workspace: &Workspace) -> Vec<(NodeKind, Option<u32>, NodeKey)> {
    fn surfaces(layout: &SurfaceLayout, out: &mut Vec<(NodeKind, Option<u32>, NodeKey)>) {
        match layout {
            SurfaceLayout::Leaf(leaf) => out.push((NodeKind::Surface, Some(leaf.id), leaf.key())),
            SurfaceLayout::Split { first, second, .. } => {
                let key = layout.split_node().expect("split").id();
                out.push((NodeKind::SurfaceSplit, None, key));
                surfaces(first, out);
                surfaces(second, out);
            }
        }
    }
    fn panes(node: &PaneNode, out: &mut Vec<(NodeKind, Option<u32>, NodeKey)>) {
        match node {
            PaneNode::Leaf(pane) => {
                out.push((NodeKind::Pane, Some(pane.id), pane.key()));
                for tab in &pane.tabs {
                    out.push((NodeKind::Tab, Some(tab.id), tab.key()));
                    if let Some(layout) = &tab.layout_opt {
                        surfaces(layout, out);
                    }
                }
            }
            PaneNode::Split { first, second, .. } => {
                out.push((NodeKind::PaneSplit, None, node.split_key().expect("split")));
                panes(first, out);
                panes(second, out);
            }
        }
    }
    let mut out = vec![(NodeKind::Workspace, Some(workspace.id), workspace.key())];
    panes(workspace.pane_layout(), &mut out);
    out
}

fn node(kind: NodeKind, key: NodeKey) -> TreeNodeId {
    TreeNodeId::new(kind, key)
}

fn found(core: &CoreState, kind: NodeKind, key: NodeKey) -> bool {
    core.path_to_root(node(kind, key)).is_some()
}

/// 키 중복 0(층 무관, 분할 포함)과 키 없는 노드 0.
fn assert_keys_unique(core: &CoreState, context: &str) {
    let reference = ref_tree(core);
    let keys: HashSet<NodeKey> = reference.nodes.iter().map(|(n, _)| n.key()).collect();
    assert_eq!(keys.len(), reference.nodes.len(), "{context}: 키가 겹친다");
    assert_eq!(
        reference.nodes.len(),
        structural_node_count(core),
        "{context}: 키 없는 노드가 있다"
    );
}

/// 키가 이 slot의 workspace 값 안 노드를 찾는다(트리에 있고 도메인 id가 같다).
fn assert_found_in(core: &CoreState, kind: NodeKind, id: u32, key: NodeKey, slot: usize) {
    let n = node(kind, key);
    assert!(
        core.path_to_root(n).is_some(),
        "{kind:?} {id}: 옛 키가 없다"
    );
    assert_eq!(core.domain_id_of(n), Some(id), "{kind:?} {id}");
    assert!(
        core.workspace_of_node(n)
            .is_some_and(|found| std::ptr::eq(found, &core.mirror_workspaces[slot])),
        "{kind:?} {id}: 교체된 슬롯 밖의 노드를 찾는다"
    );
}

fn domain_layers(kind: NodeKind) -> bool {
    !matches!(kind, NodeKind::PaneSplit | NodeKind::SurfaceSplit)
}

// ---- 무작위 열 ----

/// R1·D1: 매 걸음 키 중복 0·키 없는 노드 0, 도메인 id 읽기가 참조와 같고, 런 전체에서 같은 (종류, 도메인
/// id)는 같은 키, 같은 키는 같은 (종류, 도메인 id)다.
#[test]
fn random_structure_keeps_one_key_per_node_for_the_whole_run() {
    for seed in SEEDS {
        let mut by_node: HashMap<(NodeKind, u32), NodeKey> = HashMap::new();
        let mut by_key: HashMap<NodeKey, (NodeKind, u32)> = HashMap::new();
        random_core(seed, 120, |core, step| {
            let context = format!("seed {seed} step {step}");
            assert_keys_unique(core, &context);
            let reference = ref_tree(core);
            for (n, _) in &reference.nodes {
                assert_eq!(
                    core.domain_id_of(*n),
                    reference.domains[n],
                    "{context}: domain_id_of({n:?})"
                );
                let Some(id) = reference.domains[n] else {
                    continue;
                };
                let identity = (n.kind(), id);
                assert_eq!(
                    *by_node.entry(identity).or_insert(n.key()),
                    n.key(),
                    "{context}: {identity:?}의 키가 바뀌었다"
                );
                assert_eq!(
                    *by_key.entry(n.key()).or_insert(identity),
                    identity,
                    "{context}: 키 {:?}가 다른 노드를 가리킨다",
                    n.key()
                );
            }
        });
    }
}

/// D1: 트리에 없는 키는 경로도 도메인 id도 없다.
#[test]
fn a_key_outside_the_tree_reads_nothing() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, pane(10, vec![tab(100, leaf(1000))])));
    let outside = Pane::new(10, Vec::new());
    for kind in [NodeKind::Pane, NodeKind::Workspace] {
        let n = node(kind, outside.key());
        assert_eq!(core.path_to_root(n), None);
        assert_eq!(core.domain_id_of(n), None);
    }
    // 같은 키라도 종류가 다르면 다른 노드다.
    let ws = core.local_workspaces[0].key();
    assert!(found(&core, NodeKind::Workspace, ws));
    assert!(!found(&core, NodeKind::Pane, ws));
}

/// R2: surface 분할을 떼고 다시 나눠도 살아남은 분할 키는 그대로이고 새 분할은 새 키다. pane 분할도 pane
/// 이동 뒤 남은 분할 키가 그대로다.
#[test]
fn splits_keep_their_keys_through_extract_resplit_and_pane_moves() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(
        1,
        pane_split(
            pane_split(
                pane(
                    10,
                    vec![tab(
                        100,
                        surface_split(leaf(1), surface_split(leaf(2), leaf(3))),
                    )],
                ),
                pane(11, vec![tab(110, leaf(4))]),
            ),
            pane(12, vec![tab(120, leaf(5))]),
        ),
    ));
    let before: HashSet<NodeKey> = nodes_of(&core.local_workspaces[0])
        .into_iter()
        .map(|(_, _, key)| key)
        .collect();
    let surface_splits = |core: &CoreState| {
        let mut out = Vec::new();
        core.find_pane_by_id(10).unwrap().tabs[0]
            .layout()
            .split_node_ids(&mut out);
        out
    };
    let [outer, inner] = surface_splits(&core)[..] else {
        panic!("두 surface 분할");
    };
    let leaf_keys = |core: &CoreState| {
        let mut out = HashMap::new();
        core.find_pane_by_id(10).unwrap().tabs[0].for_each_leaf(&mut |leaf| {
            out.insert(leaf.id, leaf.key());
        });
        out
    };
    let leaves = leaf_keys(&core);

    // surface 1을 떼면 바깥 분할이 사라지고 안쪽 분할이 승격된다.
    let workspace = core.workspace_at_mut(0).unwrap();
    let tab = &mut workspace.pane_layout_mut().find_pane_mut(10).unwrap().tabs[0];
    let (rest, removed) = tab.take_layout().extract_surface(1);
    tab.put_layout(rest);
    let removed = removed.expect("surface 1");
    assert_eq!(removed.key(), leaves[&1]);
    assert_eq!(surface_splits(&core), vec![inner]);
    assert!(!found(&core, NodeKind::SurfaceSplit, outer));
    assert!(found(&core, NodeKind::SurfaceSplit, inner));
    // 다시 나누면 새 분할이 새 키를 받는다.
    let workspace = core.workspace_at_mut(0).unwrap();
    let pane10 = workspace.pane_layout_mut().find_pane_mut(10).unwrap();
    pane10
        .split_surface_by_id_marker(3, SplitDirection::Vertical, 6)
        .unwrap();
    let after = surface_splits(&core);
    assert_eq!(after.len(), 2);
    assert!(after.contains(&inner));
    let new_split = *after.iter().find(|key| **key != inner).unwrap();
    assert!(!before.contains(&new_split), "새 분할이 옛 키를 받았다");
    let now = leaf_keys(&core);
    assert_eq!(now[&2], leaves[&2]);
    assert_eq!(now[&3], leaves[&3]);
    assert!(!before.contains(&now[&6]));

    // pane 11을 떼었다 pane 12 옆에 다시 붙인다. 남은 분할(바깥)의 키는 그대로다.
    let pane_splits = |core: &CoreState| core.local_workspaces[0].pane_layout().split_node_ids();
    let [root, left] = pane_splits(&core)[..] else {
        panic!("두 pane 분할");
    };
    let pane11 = core.find_pane_by_id(11).unwrap().key();
    let workspace = core.workspace_at_mut(0).unwrap();
    let moved = workspace.pane_layout_mut().detach_pane(11).unwrap();
    assert!(!found(&core, NodeKind::PaneSplit, left));
    assert!(found(&core, NodeKind::PaneSplit, root));
    let workspace = core.workspace_at_mut(0).unwrap();
    assert!(
        workspace
            .pane_layout_mut()
            .insert_pane_beside(12, SplitDirection::Horizontal, 0.5, moved, false)
            .is_none()
    );
    let splits = pane_splits(&core);
    assert!(splits.contains(&root));
    assert!(!splits.contains(&left));
    assert!(found(&core, NodeKind::Pane, pane11));
    assert_keys_unique(&core, "after pane move");
}

// ---- mirror 교체: 양성 ----

/// P1·N2·T1: 같은 모양으로 다시 지은 mirror로 바꾸면 네 층의 옛 키는 교체된 슬롯의 노드를 찾고, 분할의 옛
/// 키는 없다. 같은 하위 id를 가진 local·다른 mirror의 키는 그대로이고, projection token은 새로 난다.
#[test]
fn one_to_one_nodes_keep_their_keys_across_a_mirror_replacement() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(
        1,
        pane(20, vec![tab(200, surface_split(leaf(2000), leaf(2100)))]),
    ));
    core.push_mirror_workspace(shape(2));
    core.push_mirror_workspace(mirror(3, pane(21, vec![tab(210, leaf(2100))])));
    let old = nodes_of(&core.mirror_workspaces[0]);
    let others = (
        nodes_of(&core.local_workspaces[0]),
        nodes_of(&core.mirror_workspaces[1]),
    );
    let token = core.mirror_projection_token(2).expect("token");

    let rest = core
        .replace_mirror_workspace(shape(2))
        .ok()
        .expect("mirror 2");
    assert!(rest.is_empty());

    for (kind, id, key) in &old {
        match id {
            Some(id) => assert_found_in(&core, *kind, *id, *key, 0),
            None => assert!(
                !found(&core, *kind, *key),
                "{kind:?}: 분할의 옛 키가 남았다"
            ),
        }
    }
    assert_eq!(
        (
            nodes_of(&core.local_workspaces[0]),
            nodes_of(&core.mirror_workspaces[1]),
        ),
        others,
        "교체 슬롯 밖의 키가 바뀌었다"
    );
    assert!(
        !core.matches_mirror_projection(2, &token),
        "token은 새로 난다"
    );
    assert_keys_unique(&core, "after replacement");
}

/// P2: 같은 id mirror가 둘이면 첫 슬롯이 교체되고 그 슬롯의 workspace 키가 남는다. 둘째 슬롯은 그대로다.
#[test]
fn the_first_duplicate_mirror_slot_keeps_its_workspace_key() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(7, pane(70, vec![tab(700, leaf(7000))])));
    core.push_mirror_workspace(mirror(7, pane(71, vec![tab(710, leaf(7100))])));
    let first = core.mirror_workspaces[0].key();
    let second = nodes_of(&core.mirror_workspaces[1]);
    assert!(
        core.replace_mirror_workspace(mirror(7, pane(72, vec![tab(720, leaf(7200))])))
            .is_ok()
    );
    assert_found_in(&core, NodeKind::Workspace, 7, first, 0);
    assert_eq!(nodes_of(&core.mirror_workspaces[1]), second);
    assert_keys_unique(&core, "duplicate mirror");
}

// ---- mirror 교체: 음성 ----

/// N1: 옛·새 어느 한쪽에서 같은 층의 도메인 id가 겹치면 그 id의 옛 키는 인계되지 않는다.
#[test]
fn a_duplicated_id_on_either_side_drops_the_old_key() {
    // (옛 값, 새 값, 겹친 층, 겹친 id)
    type Build = fn() -> Workspace;
    let cases: [(&str, Build, Build, NodeKind, u32); 6] = [
        (
            "pane twice before",
            || mirror(2, pane_split(pane(20, vec![]), pane(20, vec![]))),
            || mirror(2, pane(20, vec![])),
            NodeKind::Pane,
            20,
        ),
        (
            "pane twice after",
            || mirror(2, pane(20, vec![])),
            || mirror(2, pane_split(pane(20, vec![]), pane(20, vec![]))),
            NodeKind::Pane,
            20,
        ),
        (
            "tab twice before",
            || {
                mirror(
                    2,
                    pane_split(
                        pane(20, vec![tab(200, leaf(2000))]),
                        pane(21, vec![tab(200, leaf(2001))]),
                    ),
                )
            },
            || mirror(2, pane(20, vec![tab(200, leaf(2000))])),
            NodeKind::Tab,
            200,
        ),
        (
            "tab twice after",
            || mirror(2, pane(20, vec![tab(200, leaf(2000))])),
            || {
                mirror(
                    2,
                    pane(20, vec![tab(200, leaf(2000)), tab(200, leaf(2001))]),
                )
            },
            NodeKind::Tab,
            200,
        ),
        (
            "surface twice before",
            || {
                mirror(
                    2,
                    pane(20, vec![tab(200, leaf(2000)), tab(201, leaf(2000))]),
                )
            },
            || {
                mirror(
                    2,
                    pane(20, vec![tab(200, leaf(2000)), tab(201, leaf(2001))]),
                )
            },
            NodeKind::Surface,
            2000,
        ),
        (
            "surface twice after",
            || mirror(2, pane(20, vec![tab(200, leaf(2000))])),
            || {
                mirror(
                    2,
                    pane(20, vec![tab(200, surface_split(leaf(2000), leaf(2000)))]),
                )
            },
            NodeKind::Surface,
            2000,
        ),
    ];
    for (name, before, after, kind, id) in cases {
        let mut core = CoreState::new_base();
        core.push_mirror_workspace(before());
        let old: Vec<NodeKey> = nodes_of(&core.mirror_workspaces[0])
            .into_iter()
            .filter(|(k, i, _)| *k == kind && *i == Some(id))
            .map(|(_, _, key)| key)
            .collect();
        assert!(!old.is_empty(), "{name}");
        assert!(core.replace_mirror_workspace(after()).is_ok(), "{name}");
        for key in old {
            assert!(!found(&core, kind, key), "{name}: 겹친 id의 옛 키가 남았다");
        }
        assert_keys_unique(&core, name);
    }
}

/// N1b: 같은 id pane이 둘이어도 그 아래 tab·surface는 빠짐없이 센다. 레이아웃이 없는 tab도 tab으로 센다.
#[test]
fn nodes_under_a_duplicated_pane_are_still_counted() {
    let build = || {
        let bare = Tab::from_parts(300, "bare".into(), None, None);
        mirror(
            2,
            pane_split(
                pane_split(pane(20, vec![]), pane(20, vec![tab(202, leaf(2020))])),
                pane(30, vec![bare]),
            ),
        )
    };
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(build());
    let old = nodes_of(&core.mirror_workspaces[0]);
    let key = |kind: NodeKind, id: u32| {
        old.iter()
            .find(|(k, i, _)| *k == kind && *i == Some(id))
            .map(|(_, _, key)| *key)
            .unwrap()
    };
    assert!(core.replace_mirror_workspace(build()).is_ok());
    for (_, _, k) in old
        .iter()
        .filter(|(k, i, _)| *k == NodeKind::Pane && *i == Some(20))
    {
        assert!(
            !found(&core, NodeKind::Pane, *k),
            "겹친 pane 20의 옛 키가 남았다"
        );
    }
    assert_found_in(&core, NodeKind::Tab, 202, key(NodeKind::Tab, 202), 0);
    assert_found_in(
        &core,
        NodeKind::Surface,
        2020,
        key(NodeKind::Surface, 2020),
        0,
    );
    assert_found_in(&core, NodeKind::Pane, 30, key(NodeKind::Pane, 30), 0);
    assert_found_in(&core, NodeKind::Tab, 300, key(NodeKind::Tab, 300), 0);
    assert_keys_unique(&core, "duplicated pane");
}

/// N3: mirror를 지우면 옛 키는 모두 없다. 같은 id로 새로 지은 값을 다시 넣어도 옛 키는 없고 새 키는 옛 키와
/// 모두 다르다. 지울 때 돌려받은 값을 그대로 다시 넣으면 값 이동이라 옛 키가 다시 조회된다.
#[test]
fn removed_mirror_keys_stay_gone_unless_the_same_value_comes_back() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, pane(10, vec![tab(100, leaf(1000))])));
    core.push_mirror_workspace(shape(2));
    let old = nodes_of(&core.mirror_workspaces[0]);
    let old_keys: HashSet<NodeKey> = old.iter().map(|(_, _, key)| *key).collect();
    let gone = |core: &CoreState| old.iter().all(|(kind, _, key)| !found(core, *kind, *key));

    let removed = core.remove_mirror_workspace(2).expect("mirror 2");
    assert!(gone(&core), "지운 mirror의 키가 남았다");
    core.push_mirror_workspace(shape(2));
    assert!(gone(&core), "다시 지은 mirror가 옛 키를 받았다");
    assert!(
        nodes_of(&core.mirror_workspaces[0])
            .iter()
            .all(|(_, _, key)| !old_keys.contains(key))
    );
    assert_keys_unique(&core, "rebuilt");

    core.remove_mirror_workspace(2).expect("rebuilt mirror 2");
    core.push_mirror_workspace(removed);
    for (kind, id, key) in &old {
        assert!(
            found(&core, *kind, *key),
            "{kind:?} {id:?}: 되넣은 값의 키가 없다"
        );
    }
    assert_keys_unique(&core, "reinserted");
}

/// N5: mirror 잎의 객체가 교체·제거로 다른 workspace의 local 잎에 넘어가도 local 노드 키는 그대로다.
#[test]
fn handing_an_object_to_a_local_leaf_keeps_the_local_keys() {
    fn object(id: u32) -> Box<dyn Surface> {
        Box::new(EmptySurface::new(id))
    }
    fn address(object: &dyn Surface) -> *const () {
        object as *const dyn Surface as *const ()
    }
    for remove in [false, true] {
        let mut core = CoreState::new_base();
        core.push_mirror_workspace(mirror(2, pane(20, vec![tab(200, leaf(9))])));
        assert!(matches!(core.put_leaf_object(9, object(9)), Ok(None)));
        let installed = address(core.leaf_object(9).expect("object"));
        // 객체를 mirror에 먼저 둔 뒤 같은 surface id의 빈 잎을 가진 local을 넣는다.
        core.push_local_workspace(local(1, pane(10, vec![tab(100, leaf(9))])));
        let local_nodes = nodes_of(&core.local_workspaces[0]);
        let mut local_has_object = None;
        core.local_workspaces[0]
            .pane_layout()
            .find_pane(10)
            .unwrap()
            .tabs[0]
            .for_each_leaf(&mut |leaf| local_has_object = Some(leaf.has_object()));
        assert_eq!(local_has_object, Some(false), "local 잎은 비어 있어야 한다");
        assert_eq!(address(core.leaf_object(9).expect("object")), installed);

        if remove {
            assert!(core.remove_mirror_workspace(2).is_some());
        } else {
            let rest = core
                .replace_mirror_workspace(mirror(2, pane(21, vec![tab(210, leaf(11))])))
                .ok()
                .expect("mirror 2");
            assert!(rest.is_empty());
        }
        let mut handed = None;
        core.local_workspaces[0]
            .pane_layout()
            .find_pane(10)
            .unwrap()
            .tabs[0]
            .for_each_leaf(&mut |leaf| handed = leaf.object().map(address));
        assert_eq!(
            handed,
            Some(installed),
            "remove {remove}: 객체가 local 잎으로"
        );
        assert_eq!(
            nodes_of(&core.local_workspaces[0]),
            local_nodes,
            "remove {remove}"
        );
        for (kind, _, key) in &local_nodes {
            assert!(found(&core, *kind, *key));
        }
        assert_keys_unique(&core, "handed over");
    }
}

/// 네 층 외에 분할 층까지 포함해 같은 교체를 두 번 해도 인계가 겹치지 않는다(키 집합은 맞바꿈으로만 바뀐다).
#[test]
fn repeated_replacements_keep_the_workspace_and_layer_keys() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(shape(4));
    let first: Vec<_> = nodes_of(&core.mirror_workspaces[0])
        .into_iter()
        .filter(|(kind, _, _)| domain_layers(*kind))
        .collect();
    for round in 0..3 {
        assert!(core.replace_mirror_workspace(shape(4)).is_ok());
        let now: Vec<_> = nodes_of(&core.mirror_workspaces[0])
            .into_iter()
            .filter(|(kind, _, _)| domain_layers(*kind))
            .collect();
        assert_eq!(now, first, "round {round}");
        assert_keys_unique(&core, "repeated");
    }
}
