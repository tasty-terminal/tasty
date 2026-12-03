//! 잎 객체 칸 접근자(`tree::objects`)가 색인의 잎 주소 표를 읽고 색인을 비우지 않는지 본다.

use tasty_model::{EmptySurface, Pane, PaneNode, Surface, Workspace};

use crate::CoreState;

fn mirror(id: u32, layout: PaneNode) -> Workspace {
    let mut workspace = Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
    workspace.mirror = true;
    workspace
}

fn local(id: u32, pane: u32, tab: u32, surface: u32) -> Workspace {
    Workspace::new_with_terminal_marker(id, format!("l{id}"), pane, tab, surface)
}

fn object(id: u32) -> Box<dyn Surface> {
    Box::new(EmptySurface::new(id))
}

/// 그 id의 잎 칸에 새 객체를 넣고 바꿔 끼운 옛 객체를 돌려준다. 잎이 없으면 시험 실패다.
fn put(core: &mut CoreState, id: u32) -> Option<Box<dyn Surface>> {
    match core.put_leaf_object(id, object(id)) {
        Ok(old) => old,
        Err(_) => panic!("surface {id} has no leaf"),
    }
}

fn address_of(object: &dyn Surface) -> *const () {
    object as *const dyn Surface as *const ()
}

#[test]
fn object_slot_access_keeps_the_index() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    core.push_mirror_workspace(mirror(
        2,
        PaneNode::Leaf(Pane::new_with_terminal_marker(20, 200, 2000)),
    ));
    assert!(core.has_surface_leaf(1000));
    assert!(
        core.index.get().is_some(),
        "the first read builds the index"
    );

    assert!(put(&mut core, 1000).is_none());
    assert!(core.index.get().is_some(), "put keeps the index");
    let first = address_of(core.leaf_object(1000).expect("object in the leaf"));

    let replaced = put(&mut core, 1000);
    assert_eq!(
        replaced.as_deref().map(address_of),
        Some(first),
        "put returns the displaced object"
    );
    assert!(core.leaf_object_mut(1000).is_some());
    assert!(core.index.get().is_some(), "mutable access keeps the index");

    assert!(put(&mut core, 2000).is_none());
    assert_eq!(
        core.leaf_objects()
            .iter()
            .map(|o| o.surface_id())
            .collect::<Vec<_>>(),
        vec![Some(1000), Some(2000)],
        "stored order: local, then mirror"
    );
    assert!(core.take_leaf_object(1000).is_some());
    assert!(!core.has_leaf_object(1000));
    assert!(
        core.has_surface_leaf(1000),
        "taking the object leaves the leaf"
    );
    assert!(core.index.get().is_some(), "take keeps the index");

    let missing = core.put_leaf_object(4242, object(4242));
    assert!(missing.is_err(), "an id without a leaf is not stored");
    assert_eq!(core.take_leaf_objects().len(), 1);
    assert!(core.leaf_objects().is_empty());
    assert!(core.index.get().is_some());
}

/// 같은 id의 mirror workspace 둘. 둘째의 잎 `7100`은 화면 반복자에 보이지 않아 대표 표에 없다.
#[test]
fn leaf_addresses_cover_stored_leaves_outside_the_display_table() {
    let mut core = CoreState::new_base();
    core.push_local_workspace(local(1, 10, 100, 1000));
    core.push_mirror_workspace(mirror(
        7,
        PaneNode::Leaf(Pane::new_with_terminal_marker(70, 700, 7000)),
    ));
    core.push_mirror_workspace(mirror(
        7,
        PaneNode::Leaf(Pane::new_with_terminal_marker(71, 710, 7100)),
    ));
    assert!(
        core.node_of_surface(7100).is_none(),
        "outside the display table"
    );
    assert!(
        core.has_surface_leaf(7100),
        "the stored leaf has an address"
    );
    assert!(put(&mut core, 7100).is_none());
    assert_eq!(
        core.leaf_object(7100).and_then(|o| o.surface_id()),
        Some(7100)
    );
}

/// 같은 id 잎 둘: 칸이 찬 잎이 있으면 다른 잎을 거쳐도 그 객체를 보고, 넣기는 그 칸을 바꾼다.
#[test]
fn duplicate_leaves_share_the_filled_slot() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(
        7,
        PaneNode::Leaf(Pane::new_with_terminal_marker(70, 700, 9)),
    ));
    core.push_mirror_workspace(mirror(
        8,
        PaneNode::Leaf(Pane::new_with_terminal_marker(80, 800, 9)),
    ));
    assert!(put(&mut core, 9).is_none());
    let first = address_of(core.leaf_object(9).expect("object"));
    assert!(put(&mut core, 9).is_some());
    assert_ne!(address_of(core.leaf_object(9).expect("object")), first);
    assert_eq!(core.leaf_objects().len(), 1, "one object for both leaves");
}

/// 객체마다 그 id의 잎 하나에만 들고, 그 id 조회가 그 객체를 낸다. 객체가 든 잎 수 = 트리 안 객체 수(계획
/// 1.8 등식). 객체가 없는 잎은 세지 않는다.
fn assert_each_object_in_one_leaf(core: &CoreState, context: &str) {
    let pairs = core.leaf_objects_by_id();
    let mut seen = std::collections::HashSet::new();
    for (id, object) in &pairs {
        assert_eq!(
            object.surface_id(),
            Some(*id),
            "{context}: the leaf id is the object id"
        );
        assert!(seen.insert(*id), "{context}: surface {id} has one object");
        let found = core.leaf_object(*id).expect("lookup finds the object");
        assert_eq!(
            address_of(found),
            address_of(*object),
            "{context}: lookup of {id}"
        );
    }
    assert_eq!(core.leaf_objects().len(), pairs.len(), "{context}");
}

/// 객체가 없는 잎마다 새 객체를 넣는다.
fn fill_empty_leaves(core: &mut CoreState) {
    let mut ids = Vec::new();
    for workspace in core.local_workspaces.iter().chain(&core.mirror_workspaces) {
        for pane in workspace.pane_layout().all_pane_ids() {
            if let Some(pane) = workspace.pane_layout().find_pane(pane) {
                ids.extend(pane.all_surface_ids());
            }
        }
    }
    for id in ids {
        if !core.has_leaf_object(id) {
            assert!(put(core, id).is_none(), "an empty slot displaces nothing");
        }
    }
}

/// 여러 잎이 있는 탭에서 잎 하나를 떼어 다른 잎(같은 탭·다른 탭·다른 pane·다른 workspace) 옆에 붙인다.
/// `SurfaceMoved` 투영과 같은 모델 연산(`extract_surface`·`split_with_surface`)이다.
fn move_random_surface(core: &mut CoreState, rng: &mut super::index_tests::Rng) {
    let len = core.workspaces().len();
    let source = rng.below(len);
    let Some(workspace) = core.workspace_at_mut(source) else {
        return;
    };
    let mut tabs = Vec::new();
    for pane in workspace.pane_layout().all_pane_ids() {
        let tab_count = workspace
            .pane_layout()
            .find_pane(pane)
            .map_or(0, |p| p.tabs.len());
        for tab in 0..tab_count {
            let leaves = workspace.pane_layout().find_pane(pane).unwrap().tabs[tab]
                .layout()
                .all_surface_ids();
            if leaves.len() > 1 {
                tabs.push((pane, tab, leaves));
            }
        }
    }
    if tabs.is_empty() {
        return;
    }
    let (pane, tab, leaves) = tabs.swap_remove(rng.below(tabs.len()));
    let moved = leaves[rng.below(leaves.len())];
    let tab = &mut workspace
        .pane_layout_mut()
        .find_pane_mut(pane)
        .unwrap()
        .tabs[tab];
    let (layout, leaf) = tab.take_layout().extract_surface(moved);
    tab.put_layout(layout);
    let leaf = leaf.expect("a tab with two leaves gives one up");

    let target = rng.below(len);
    let workspace = core.workspace_at_mut(target).expect("target workspace");
    let panes = workspace.pane_layout().all_pane_ids();
    let pane = panes[rng.below(panes.len())];
    let pane = workspace.pane_layout_mut().find_pane_mut(pane).unwrap();
    let tab = rng.below(pane.tabs.len());
    let tab = &mut pane.tabs[tab];
    let anchors = tab.layout().all_surface_ids();
    let anchor = anchors[rng.below(anchors.len())];
    assert!(tab.split_surface_by_id_generic(anchor, tasty_model::SplitDirection::Vertical, leaf));
}

/// 무작위 구조 변경(분할·탭 이동·pane 닫기와 되돌리기·mirror 넣기·교체·제거·순서 바꾸기)과 surface 이동을
/// 섞어도 객체마다 정확히 한 잎에 있다.
#[test]
fn random_structure_keeps_each_object_in_exactly_one_leaf() {
    for seed in super::index_tests::SEEDS {
        let mut rng = super::index_tests::Rng(seed ^ 0x5DEE_CE66);
        random_core(seed, 300, |core, step| {
            fill_empty_leaves(core);
            assert_each_object_in_one_leaf(core, &format!("seed {seed} step {step}"));
            move_random_surface(core, &mut rng);
            assert_each_object_in_one_leaf(core, &format!("seed {seed} step {step} moved"));
        });
    }
}

/// 같은 id 잎 둘(같은 id mirror workspace 둘): 객체는 한 칸에만 있고, 그 workspace를 지우거나 바꾸면
/// 남은 같은 id 잎으로 넘어간다.
#[test]
fn duplicate_leaves_hand_their_object_over() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(
        7,
        PaneNode::Leaf(Pane::new_with_terminal_marker(70, 700, 9)),
    ));
    core.push_mirror_workspace(mirror(
        8,
        PaneNode::Leaf(Pane::new_with_terminal_marker(80, 800, 9)),
    ));
    assert!(put(&mut core, 9).is_none());
    let nine = address_of(core.leaf_object(9).expect("object"));
    assert_each_object_in_one_leaf(&core, "two leaves");
    assert!(core.remove_mirror_workspace(7).is_some());
    assert_eq!(address_of(core.leaf_object(9).expect("handed over")), nine);
    assert_each_object_in_one_leaf(&core, "after removal");
    core.push_mirror_workspace(mirror(
        7,
        PaneNode::Leaf(Pane::new_with_terminal_marker(70, 700, 9)),
    ));
    let rest = core
        .replace_mirror_workspace(mirror(
            8,
            PaneNode::Leaf(Pane::new_with_terminal_marker(81, 810, 11)),
        ))
        .ok()
        .expect("mirror 8 exists");
    assert!(rest.is_empty());
    assert_eq!(address_of(core.leaf_object(9).expect("handed over")), nine);
    assert_each_object_in_one_leaf(&core, "after replacement");
}

use super::index_tests::random_core;
