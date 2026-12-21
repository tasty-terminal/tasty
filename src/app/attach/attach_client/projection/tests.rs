use super::*;
use crate::app::attach::attach_client::tests::test_ids;
use crate::model::{PaneNode, SplitDirection, SurfaceLayout};
use std::collections::{HashMap, HashSet};
use tasty_remote::client_session::MirrorStructureIds;

#[test]
fn build_layout_preserves_split_and_remaps_ids() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();

    let ids = test_ids();
    let mut map = HashMap::new();
    map.insert(100u32, 5u32); // 100 → local 5 (terminal)
    map.insert(101u32, 6u32); // 101 → local 6 (placeholder)
    let mut term = HashSet::new();
    term.insert(5u32);
    let node = serde_json::json!({
        "type": "Split",
        "direction": "vertical",
        "ratio": 0.3,
        "focus_second": true,
        "first": { "type": "Leaf", "id": 100, "kind": "terminal" },
        "second": { "type": "Leaf", "id": 101, "kind": "empty" },
    });
    let layout = build_layout(
        &mut navigation,
        &node,
        &MirrorLayoutSources {
            ids: &ids,
            map: &map,
            term: &term,
            mesh: &HashMap::new(),
            explorer: &HashMap::new(),
        },
        &mut HashMap::new(),
    )
    .expect("fixture construction")
    .expect("layout");
    let split = layout.split_node().expect("split").id();
    match layout {
        SurfaceLayout::Split {
            direction,
            ratio,
            first,
            second,
            ..
        } => {
            assert_eq!(direction, SplitDirection::Vertical);
            assert!((ratio - 0.3).abs() < 1e-6);
            assert!(navigation.split_hint(split).unwrap());
            assert_eq!(first.first_surface_id(), Some(5));
            assert_eq!(second.first_surface_id(), Some(6));
            assert_eq!(first.find_surface(5).unwrap().kind(), "terminal");
            assert_ne!(second.find_surface(6).unwrap().kind(), "terminal");
        }
        _ => panic!("expected Split"),
    }
}

#[test]
fn build_layout_preserves_explorer_descriptor_from_explorer_map() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();

    let ids = test_ids();
    let map = HashMap::from([(200u32, 9u32)]);
    let term = HashSet::new();
    let mesh = HashMap::new();
    let explorer = HashMap::from([(9u32, std::path::PathBuf::from("/remote/project"))]);
    let node = serde_json::json!({ "type": "Leaf", "id": 200, "kind": "explorer" });
    let layout = build_layout(
        &mut navigation,
        &node,
        &MirrorLayoutSources {
            ids: &ids,
            map: &map,
            term: &term,
            mesh: &mesh,
            explorer: &explorer,
        },
        &mut HashMap::new(),
    )
    .expect("fixture construction")
    .expect("layout");
    let SurfaceLayout::Leaf(surface) = layout else {
        panic!("expected Leaf");
    };
    assert_eq!(surface.kind(), "explorer");
    assert_eq!(surface.id, 9);
    assert_eq!(
        explorer[&surface.id],
        std::path::PathBuf::from("/remote/project")
    );
}

#[test]
fn build_mirror_workspace_single_pane_tab() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let ids = test_ids();
    let mut map = HashMap::new();
    map.insert(1u32, 50u32);
    let mut term = HashSet::new();
    term.insert(50u32);
    let tree = serde_json::json!({
        "id": 9, "name": "remote", "focused_pane": 7,
        "panes": [ {
            "id": 7,
            "tabs": [ {
                "id": 3, "name": "Shell", "active": true, "focused_surface": 1,
                "layout": { "type": "Leaf", "id": 1, "kind": "terminal" }
            } ]
        } ]
    });
    let ws = build_mirror_workspace(
        &mut structure_ids,
        &mut navigation,
        99,
        "remote",
        &tree,
        &ids,
        &map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction");
    assert_eq!(ws.id, 99);
    assert_eq!(ws.all_surface_ids(), vec![50]);
}

#[test]
fn build_mirror_workspace_preserves_survivor_and_inserts_new_leaf() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let ids = test_ids();
    let survivor_local = 50u32;
    let mut map = HashMap::new();
    map.insert(1u32, survivor_local);
    let new_local = ids.next_surface().expect("fixture ID lease"); // 역반영이 신규에 발급하는 것과 동형.
    map.insert(2u32, new_local);
    let mut term = HashSet::new();
    term.insert(survivor_local);
    term.insert(new_local);
    let tree = serde_json::json!({
        "id": 9, "focused_pane": 7,
        "panes": [ {
            "id": 7,
            "tabs": [ {
                "id": 3, "name": "Shell", "active": true, "focused_surface": 1,
                "layout": {
                    "type": "Split", "direction": "vertical", "ratio": 0.5,
                    "focus_second": false,
                    "first": { "type": "Leaf", "id": 1, "kind": "terminal" },
                    "second": { "type": "Leaf", "id": 2, "kind": "terminal" }
                }
            } ]
        } ]
    });
    let ws = build_mirror_workspace(
        &mut structure_ids,
        &mut navigation,
        99,
        "remote",
        &tree,
        &ids,
        &map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction");
    let sids = ws.all_surface_ids();
    assert!(
        sids.contains(&survivor_local),
        "survivor local id({survivor_local}) 가 유지돼야 한다: {sids:?}"
    );
    assert!(
        sids.contains(&new_local),
        "신규 leaf local id({new_local}) 가 트리에 삽입돼야 한다: {sids:?}"
    );
    assert_eq!(sids.len(), 2, "survivor + 신규 = 2개 leaf");
}

#[test]
fn build_mirror_workspace_empty_tree_fallback() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let ids = test_ids();
    let map = HashMap::new();
    let term = HashSet::new();
    let ws = build_mirror_workspace(
        &mut structure_ids,
        &mut navigation,
        1,
        "remote",
        &serde_json::Value::Null,
        &ids,
        &map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction");
    assert_eq!(ws.id, 1);
    assert_eq!(ws.all_surface_ids().len(), 1);
}

#[test]
fn build_mirror_workspace_preserves_vertical_pane_split() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let ids = test_ids();
    let map = HashMap::new(); // 이 테스트는 focused_surface 매핑 불필요(pane 레벨 검증 목적)
    let term = HashSet::new();
    let tree = serde_json::json!({
        "id": 9, "name": "remote", "focused_pane": 8,
        "panes": [],
        "pane_layout": {
            "type": "Split",
            "direction": "vertical",
            "ratio": 0.3,
            "first": { "type": "Leaf", "id": 7, "tabs": [] },
            "second": { "type": "Leaf", "id": 8, "tabs": [] }
        }
    });
    let ws = build_mirror_workspace(
        &mut structure_ids,
        &mut navigation,
        99,
        "remote",
        &tree,
        &ids,
        &map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction");
    match ws.pane_layout() {
        PaneNode::Split {
            direction,
            ratio,
            second,
            ..
        } => {
            assert_eq!(*direction, SplitDirection::Vertical);
            assert!((*ratio - 0.3).abs() < 0.001);
            if let PaneNode::Leaf(p) = second.as_ref() {
                assert_eq!(navigation.pane_id(&ws).unwrap(), p.id);
            } else {
                panic!("expected second to be Leaf");
            }
        }
        _ => panic!("expected Split, got Leaf"),
    }
}

#[test]
fn build_mirror_workspace_falls_back_to_horizontal_chain_without_pane_layout_field() {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let ids = test_ids();
    let mut map = HashMap::new();
    map.insert(1u32, 50u32);
    map.insert(2u32, 51u32);
    let mut term = HashSet::new();
    term.insert(50u32);
    term.insert(51u32);
    let tree = serde_json::json!({
        "id": 9, "name": "remote", "focused_pane": 2,
        "panes": [
            { "id": 1, "tabs": [ { "id": 3, "name": "Shell", "active": true,
                "focused_surface": 1, "layout": { "type": "Leaf", "id": 1, "kind": "terminal" } } ] },
            { "id": 2, "tabs": [ { "id": 4, "name": "Shell", "active": true,
                "focused_surface": 2, "layout": { "type": "Leaf", "id": 2, "kind": "terminal" } } ] }
        ]
    });
    let ws = build_mirror_workspace(
        &mut structure_ids,
        &mut navigation,
        99,
        "remote",
        &tree,
        &ids,
        &map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction");
    match ws.pane_layout() {
        PaneNode::Split {
            direction, ratio, ..
        } => {
            assert_eq!(*direction, SplitDirection::Horizontal);
            assert!((*ratio - 0.5).abs() < 1e-6);
        }
        _ => panic!("expected Split (2 panes → horizontal chain fallback)"),
    }
}

// ---- 노드 키: 빌더가 새 도메인 id를 준 노드는 mirror 교체 뒤 옛 키로 찾지 못한다 ----

/// 교체 전 mirror 노드(도메인 id로 찾은 색인 노드).
struct MirrorNodes {
    workspace: tasty_core::TreeNodeId,
    panes: Vec<tasty_core::TreeNodeId>,
    tabs: Vec<tasty_core::TreeNodeId>,
    surfaces: Vec<tasty_core::TreeNodeId>,
}

fn mirror_nodes(core: &tasty_core::CoreState, id: u32) -> MirrorNodes {
    let workspace = core
        .mirror_workspaces()
        .iter()
        .find(|workspace| workspace.id == id)
        .expect("mirror");
    let layout = workspace.pane_layout();
    let mut nodes = MirrorNodes {
        workspace: core.node_of_workspace(id).expect("workspace node"),
        panes: Vec::new(),
        tabs: Vec::new(),
        surfaces: Vec::new(),
    };
    for pane in layout.all_pane_ids() {
        nodes.panes.extend(core.node_of_pane(pane));
        for tab in &layout.find_pane(pane).expect("pane").tabs {
            nodes.tabs.extend(core.node_of_tab(tab.id));
            for surface in tab.all_surface_ids() {
                nodes.surfaces.extend(core.node_of_surface(surface));
            }
        }
    }
    nodes
}

fn build(
    structure_ids: &mut MirrorStructureIds,
    tree: &serde_json::Value,
    map: &HashMap<u32, u32>,
    ids: &crate::runtime::journaling::id_reservations::ReservedIds,
) -> crate::model::Workspace {
    let mut navigation = crate::state::navigation::SelectionScratch::default();
    let term: HashSet<u32> = map.values().copied().collect();
    build_mirror_workspace(
        structure_ids,
        &mut navigation,
        99,
        "remote",
        tree,
        ids,
        map,
        &term,
        &HashMap::new(),
        &HashMap::new(),
        &mut HashMap::new(),
    )
    .expect("fixture construction")
}

/// 같은 트리를 같은 `MirrorStructureIds`로 두 번 지어 둘째로 첫째를 바꾼다. 교체 전 노드와 교체 뒤 core.
fn rebuild_and_replace(
    tree: &serde_json::Value,
    map: &HashMap<u32, u32>,
) -> (MirrorNodes, tasty_core::CoreState) {
    let ids = test_ids();
    let mut structure_ids = MirrorStructureIds::default();
    let mut core = tasty_core::CoreState::new_base();
    core.push_mirror_workspace(build(&mut structure_ids, tree, map, &ids));
    let before = mirror_nodes(&core, 99);
    let rest = core
        .replace_mirror_workspace(build(&mut structure_ids, tree, map, &ids))
        .ok()
        .expect("same workspace id");
    assert!(rest.is_empty());
    (before, core)
}

fn found(core: &tasty_core::CoreState, node: tasty_core::TreeNodeId) -> bool {
    core.path_to_root(node).is_some()
}

/// (가) 원격 0번 pane·tab은 지을 때마다 새 id라 옛 키가 없다. 매핑된 surface는 일대일이라 옛 키가 남는다.
#[test]
fn remote_zero_ids_drop_their_old_keys_but_mapped_surfaces_keep_theirs() {
    let tree = serde_json::json!({
        "panes": [ {
            "id": 0,
            "tabs": [ { "id": 0, "name": "Shell", "layout": { "type": "Leaf", "id": 1, "kind": "terminal" } } ]
        } ]
    });
    let map = HashMap::from([(1u32, 50u32)]);
    let (before, core) = rebuild_and_replace(&tree, &map);
    assert!(found(&core, before.workspace));
    assert!(!before.panes.is_empty() && !before.tabs.is_empty());
    for node in before.panes.iter().chain(&before.tabs) {
        assert!(
            !found(&core, *node),
            "새 id를 받은 {node:?}의 옛 키가 남았다"
        );
    }
    assert_eq!(before.surfaces.len(), 1);
    assert!(
        found(&core, before.surfaces[0]),
        "매핑된 surface 50의 옛 키"
    );
    assert_eq!(core.domain_id_of(before.surfaces[0]), Some(50));
}

/// (나) 빈 트리 fallback은 pane·tab·surface 모두 새 id라 옛 키가 없다. workspace 키는 남는다.
#[test]
fn an_empty_tree_fallback_drops_every_old_key_below_the_workspace() {
    let (before, core) = rebuild_and_replace(&serde_json::Value::Null, &HashMap::new());
    assert!(found(&core, before.workspace));
    let below: Vec<_> = before
        .panes
        .iter()
        .chain(&before.tabs)
        .chain(&before.surfaces)
        .collect();
    assert_eq!(below.len(), 3);
    for node in below {
        assert!(!found(&core, *node), "{node:?}");
    }
}

/// (다) 저장 원격 행의 자리표시 pane(id 0)은 빌더 출력에 없으므로 옛 키가 없다. workspace 키는 남는다.
#[test]
fn a_remote_row_placeholder_pane_drops_its_key() {
    let mut core = tasty_core::CoreState::new_base();
    core.push_mirror_workspace(crate::model::Workspace::new_remote_row(
        99,
        "row".into(),
        crate::model::RemoteBinding {
            profile: "p".into(),
            remote_workspace: 9,
        },
    ));
    let workspace = core.node_of_workspace(99).expect("row");
    let placeholder = core.node_of_pane(0).expect("placeholder pane");
    let tree = serde_json::json!({
        "panes": [ { "id": 7, "tabs": [ { "id": 3, "name": "Shell", "layout": { "type": "Leaf", "id": 1, "kind": "terminal" } } ] } ]
    });
    let ids = test_ids();
    let mut structure_ids = MirrorStructureIds::default();
    let map = HashMap::from([(1u32, 50u32)]);
    assert!(
        core.replace_mirror_workspace(build(&mut structure_ids, &tree, &map, &ids))
            .is_ok()
    );
    assert!(found(&core, workspace));
    assert!(!found(&core, placeholder));
}

/// (라) 유효한 pane·tab 안에서 빌더가 surface에 새 id를 주면(매핑에 없는 잎, 레이아웃을 짓지 못한 탭) 그
/// surface의 옛 키만 없고 pane·tab 옛 키는 새 값 안의 노드를 찾는다.
#[test]
fn new_surface_ids_under_kept_panes_and_tabs_drop_only_the_surface_keys() {
    let tree = serde_json::json!({
        "panes": [ {
            "id": 7,
            "tabs": [
                { "id": 3, "name": "a", "layout": { "type": "Leaf", "id": 1, "kind": "terminal" } },
                { "id": 4, "name": "b", "layout": null }
            ]
        } ]
    });
    let (before, core) = rebuild_and_replace(&tree, &HashMap::new());
    assert!(found(&core, before.workspace));
    assert_eq!((before.panes.len(), before.tabs.len()), (1, 2));
    for node in before.panes.iter().chain(&before.tabs) {
        assert!(found(&core, *node), "일대일인 {node:?}의 옛 키");
        assert_eq!(core.workspace_of_node(*node).map(|w| w.id), Some(99));
    }
    assert_eq!(before.surfaces.len(), 2);
    for node in &before.surfaces {
        assert!(
            !found(&core, *node),
            "새 id를 받은 surface {node:?}의 옛 키가 남았다"
        );
    }
}
