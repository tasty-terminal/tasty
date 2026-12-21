use super::*;

fn surface(id: u32) -> ParentKey {
    ParentKey::Surface(id)
}

fn external(key: &str) -> ParentKey {
    ParentKey::External(key.into())
}

fn live(ids: &[u32]) -> HashSet<u32> {
    ids.iter().copied().collect()
}

/// root(1) → a(2) → me(3) → c(4) → gc(5), root → b(6) → bc(7).
fn family() -> Relations {
    Relations::from_edges(&[
        (surface(1), 2),
        (surface(2), 3),
        (surface(3), 4),
        (surface(4), 5),
        (surface(1), 6),
        (surface(6), 7),
    ])
}

const FAMILY: &[u32] = &[1, 2, 3, 4, 5, 6, 7];

fn ids(graph: &ChildGraph) -> Vec<NodeId> {
    graph.nodes.iter().map(|node| node.id.clone()).collect()
}

fn locals(ids: &[u32]) -> Vec<NodeId> {
    ids.iter().copied().map(NodeId::Local).collect()
}

fn parent_of(graph: &ChildGraph, id: &NodeId) -> Option<NodeId> {
    graph
        .nodes
        .iter()
        .find(|node| &node.id == id)
        .unwrap_or_else(|| panic!("{id:?} is not in {graph:?}"))
        .parent
        .clone()
}

/// 꺼짐 모드는 조상과 모든 깊이 자손만 싣고 삼촌(6·7)은 뺀다.
#[test]
fn without_the_full_tree_the_base_shows_its_ancestors_and_every_descendant() {
    let graph = visible(&family(), &live(FAMILY), NodeId::Local(3), false);
    assert_eq!(ids(&graph), locals(&[1, 2, 3, 4, 5]));
    assert_eq!(parent_of(&graph, &NodeId::Local(1)), None);
    assert_eq!(parent_of(&graph, &NodeId::Local(3)), Some(NodeId::Local(2)));
    assert_eq!(parent_of(&graph, &NodeId::Local(5)), Some(NodeId::Local(4)));
    assert!(graph.diagnostics.is_empty());
}

/// 켜짐 모드는 root 아래 전체를 깊이 우선 전위, 형제 id 순으로 싣는다.
#[test]
fn the_full_tree_is_everything_under_the_root_in_preorder() {
    let graph = visible(&family(), &live(FAMILY), NodeId::Local(3), true);
    assert_eq!(ids(&graph), locals(&[1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(parent_of(&graph, &NodeId::Local(7)), Some(NodeId::Local(6)));
}

#[test]
fn a_root_base_shows_the_same_nodes_in_both_modes() {
    let off = visible(&family(), &live(FAMILY), NodeId::Local(1), false);
    let on = visible(&family(), &live(FAMILY), NodeId::Local(1), true);
    assert_eq!(ids(&off), locals(FAMILY));
    assert_eq!(off, on);
}

#[test]
fn a_base_without_relations_is_the_only_node() {
    let graph = visible(
        &family(),
        &live(&[1, 2, 3, 4, 5, 6, 7, 9]),
        NodeId::Local(9),
        true,
    );
    assert_eq!(ids(&graph), locals(&[9]));
    assert_eq!(graph.nodes[0].entry, None);
    assert!(graph.diagnostics.is_empty());
}

#[test]
fn an_empty_registry_leaves_the_base_alone() {
    let graph = visible(&Relations::default(), &live(&[4]), NodeId::Local(4), false);
    assert_eq!(ids(&graph), locals(&[4]));
    assert!(graph.diagnostics.is_empty());
}

/// surface 가 아닌 부모는 external 노드 하나이며 그 위로 가지 않는다.
#[test]
fn a_non_surface_parent_is_one_external_node() {
    let relations = Relations::from_edges(&[(external("codex:t1"), 3), (surface(3), 4)]);
    let graph = visible(&relations, &live(&[3, 4]), NodeId::Local(3), false);
    let codex = NodeId::External("codex:t1".into());
    assert_eq!(
        ids(&graph),
        vec![codex.clone(), NodeId::Local(3), NodeId::Local(4)]
    );
    assert_eq!(parent_of(&graph, &codex), None);
    assert_eq!(parent_of(&graph, &NodeId::Local(3)), Some(codex));
}

/// 원격 출처 부모 키는 external 과 다른 머신 경계 노드다.
#[test]
fn a_remote_origin_parent_is_a_frontier_node() {
    let relations = Relations::from_edges(&[(external("attach:o3"), 3)]);
    let graph = visible(&relations, &live(&[3]), NodeId::Local(3), false);
    let frontier = NodeId::RemoteFrontier {
        origin: 3,
        key: "attach:o3".into(),
    };
    assert_eq!(ids(&graph), vec![frontier.clone(), NodeId::Local(3)]);
    assert_eq!(parent_of(&graph, &NodeId::Local(3)), Some(frontier));
}

/// 원격 출처 아래 형제(8)는 켜짐 모드에서도 펼치지 않는다. 출처 노드, 기준까지의 경로, 기준의 자손만 나온다.
/// 출처를 기준으로 열면 그 아래 자식 전체가 나온다.
#[test]
fn the_full_tree_does_not_expand_siblings_under_a_remote_origin() {
    let relations = Relations::from_edges(&[
        (external("attach:o3"), 2),
        (external("attach:o3"), 8),
        (surface(2), 3),
        (surface(3), 4),
        (surface(2), 9),
    ]);
    let frontier = NodeId::RemoteFrontier {
        origin: 3,
        key: "attach:o3".into(),
    };
    let alive = live(&[2, 3, 4, 8, 9]);
    let path_and_below = vec![
        frontier.clone(),
        NodeId::Local(2),
        NodeId::Local(3),
        NodeId::Local(4),
    ];
    for full_tree in [false, true] {
        let graph = visible(&relations, &alive, NodeId::Local(3), full_tree);
        assert_eq!(ids(&graph), path_and_below, "full_tree={full_tree}");
    }
    let from_origin = visible(&relations, &alive, frontier.clone(), true);
    assert_eq!(
        ids(&from_origin),
        vec![
            frontier,
            NodeId::Local(2),
            NodeId::Local(3),
            NodeId::Local(4),
            NodeId::Local(9),
            NodeId::Local(8),
        ]
    );
}

/// 출처 번호가 없는 `attach:` 키는 경계도 external 도 아니다. 자식을 root 로 두고 진단을 남긴다.
#[test]
fn a_malformed_remote_parent_is_a_diagnostic_and_the_child_is_a_root() {
    let relations = Relations::from_edges(&[(external("attach:bad"), 3)]);
    let graph = visible(&relations, &live(&[3]), NodeId::Local(3), true);
    assert_eq!(ids(&graph), locals(&[3]));
    assert_eq!(parent_of(&graph, &NodeId::Local(3)), None);
    assert_eq!(
        graph.diagnostics,
        vec![Diagnostic::MalformedParent {
            child: 3,
            parent: "attach:bad".into()
        }]
    );
}

#[test]
fn a_malformed_remote_key_is_not_a_node_key() {
    assert_eq!(
        NodeId::of_key(&external("attach:bad")),
        Err("attach:bad".into())
    );
    assert_eq!(
        NodeId::of_key(&external("codex:attach:o1")),
        Ok(NodeId::External("codex:attach:o1".into()))
    );
}

/// external root 아래 형제는 켜짐 모드에서만 나온다.
#[test]
fn siblings_under_an_external_root_appear_only_in_the_full_tree() {
    let relations = Relations::from_edges(&[(external("codex:t1"), 3), (external("codex:t1"), 8)]);
    let codex = NodeId::External("codex:t1".into());
    let off = visible(&relations, &live(&[3, 8]), NodeId::Local(3), false);
    let on = visible(&relations, &live(&[3, 8]), NodeId::Local(3), true);
    assert_eq!(ids(&off), vec![codex.clone(), NodeId::Local(3)]);
    assert_eq!(
        ids(&on),
        vec![codex.clone(), NodeId::Local(3), NodeId::Local(8)]
    );
}

/// external 키를 기준으로 열면 그 아래 자식 전체가 나온다.
#[test]
fn an_external_base_shows_all_of_its_children() {
    let relations = Relations::from_edges(&[(external("codex:t1"), 8), (external("codex:t1"), 3)]);
    let codex = NodeId::External("codex:t1".into());
    let graph = visible(&relations, &live(&[3, 8]), codex.clone(), false);
    assert_eq!(ids(&graph), vec![codex, NodeId::Local(3), NodeId::Local(8)]);
}

/// 닫힌 중간 부모(2) 아래 살아 있는 자식(3)은 root 가 되고 그 아래 자손은 그대로 나온다.
#[test]
fn a_child_of_a_closed_parent_is_a_root_with_its_descendants() {
    let without_two = live(&[1, 3, 4, 5, 6, 7]);
    for full_tree in [false, true] {
        let graph = visible(&family(), &without_two, NodeId::Local(3), full_tree);
        assert_eq!(ids(&graph), locals(&[3, 4, 5]), "full_tree={full_tree}");
        assert_eq!(parent_of(&graph, &NodeId::Local(3)), None);
        assert_eq!(
            graph.diagnostics,
            vec![Diagnostic::ParentClosed {
                child: 3,
                parent: 2
            }]
        );
        assert!(
            graph.nodes[0].entry.is_some(),
            "root 가 된 자식도 항목이 남는다"
        );
    }
}

/// 살아 있는 부모는 어느 창의 것이든 간선이다. 이 함수는 live 표만 본다.
#[test]
fn a_live_parent_is_an_edge_and_the_same_parent_absent_from_live_is_closed() {
    let relations = Relations::from_edges(&[(surface(40), 41)]);
    let edge = visible(&relations, &live(&[40, 41]), NodeId::Local(41), false);
    assert_eq!(ids(&edge), locals(&[40, 41]));
    let closed = visible(&relations, &live(&[41]), NodeId::Local(41), false);
    assert_eq!(ids(&closed), locals(&[41]));
}

/// 닫힌 자식은 그리지 않는다.
#[test]
fn a_child_that_is_not_live_is_left_out() {
    let relations = Relations::from_edges(&[(surface(1), 2), (surface(1), 3)]);
    let graph = visible(&relations, &live(&[1, 3]), NodeId::Local(1), true);
    assert_eq!(ids(&graph), locals(&[1, 3]));
}

/// A(1)→B(2)→A(1) 순환은 되돌아가는 간선 하나를 잘라 진단으로 남기고 끝난다.
#[test]
fn a_cycle_is_cut_at_the_edge_that_returns_to_the_path() {
    let relations = Relations::from_edges(&[(surface(2), 1), (surface(1), 2), (surface(1), 3)]);
    for full_tree in [false, true] {
        let graph = visible(&relations, &live(&[1, 2, 3]), NodeId::Local(1), full_tree);
        assert_eq!(ids(&graph), locals(&[2, 1, 3]), "full_tree={full_tree}");
        assert_eq!(parent_of(&graph, &NodeId::Local(2)), None);
        assert_eq!(parent_of(&graph, &NodeId::Local(1)), Some(NodeId::Local(2)));
        assert_eq!(
            graph.diagnostics,
            vec![Diagnostic::Cycle {
                child: 2,
                parent: 1
            }]
        );
    }
}

/// 기준 위의 순환(4 → 2 → 3 → 2)도 잘라 끝난다.
#[test]
fn a_cycle_above_the_base_is_cut_too() {
    let relations = Relations::from_edges(&[(surface(2), 4), (surface(3), 2), (surface(2), 3)]);
    let graph = visible(&relations, &live(&[2, 3, 4]), NodeId::Local(4), true);
    assert_eq!(ids(&graph), locals(&[3, 2, 4]));
    assert_eq!(
        graph.diagnostics,
        vec![Diagnostic::Cycle {
            child: 3,
            parent: 2
        }]
    );
}

/// 조상 경로와 자손 걷기가 만나는 기준은 한 번만 나온다. 같은 노드가 두 번 나오지 않는다.
#[test]
fn every_node_appears_once() {
    for base in FAMILY {
        for full_tree in [false, true] {
            let graph = visible(&family(), &live(FAMILY), NodeId::Local(*base), full_tree);
            let mut seen = HashSet::new();
            for id in ids(&graph) {
                assert!(seen.insert(id.clone()), "{id:?} twice for base {base}");
            }
            assert!(seen.contains(&NodeId::Local(*base)));
        }
    }
}

/// 여러 트리가 있어도 기준의 트리만 나온다.
#[test]
fn only_the_base_tree_appears_when_there_are_several_roots() {
    let relations = Relations::from_edges(&[(surface(1), 2), (surface(5), 6)]);
    let graph = visible(&relations, &live(&[1, 2, 5, 6]), NodeId::Local(2), true);
    assert_eq!(ids(&graph), locals(&[1, 2]));
}
