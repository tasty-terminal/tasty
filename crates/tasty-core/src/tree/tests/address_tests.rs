use std::collections::HashSet;
use std::sync::Arc;

use super::index_tests::{SEEDS, random_core, ref_tree};
use crate::{CoreState, NodeKind};
use tasty_model::{EmptySurface, Pane, PaneNode, SurfaceDescriptor, Workspace};

#[test]
fn snapshot_paths_reenter_every_kind_after_structural_edits() {
    let mut kinds = HashSet::new();
    for seed in SEEDS {
        random_core(seed, 64, |core, _| {
            let reference = ref_tree(core);
            let snapshot = core.tree_snapshot();
            let parents: std::collections::HashMap<_, _> =
                reference.nodes.iter().copied().collect();
            for (node, _) in &reference.nodes {
                kinds.insert(node.kind());
                let route = snapshot.addressed_path(node.key()).unwrap();
                let expected: Vec<_> =
                    std::iter::successors(Some(*node), |node| parents[node]).collect();
                assert_eq!(
                    route.iter().map(|(node, _)| *node).collect::<Vec<_>>(),
                    expected
                );
                for (id, address) in route {
                    assert_eq!(snapshot.address_of(id.key()), Some(&address));
                    assert_eq!(core.node_at(&address, id.key()), Some(id));
                    let target = core.node_mut(&address, id.key()).unwrap();
                    assert_eq!(target.id(), id);
                    assert_eq!(target.domain_id(), reference.domains[&id]);
                }
            }
            assert!(Arc::ptr_eq(&snapshot, &core.tree_snapshot()));
        });
    }
    assert_eq!(kinds.len(), 6);
}

fn mirror(id: u32) -> Workspace {
    let mut row = Workspace::new_with_terminal_marker(id, "mirror".into(), 9, 10, 11);
    row.mirror = true;
    row
}

#[test]
fn an_old_route_cannot_enter_another_row_with_the_same_domain_ids() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(1));
    core.push_mirror_workspace(mirror(1));
    let first = core.node_of_surface(11).unwrap();
    let second = ref_tree(&core)
        .nodes
        .iter()
        .map(|(node, _)| *node)
        .find(|node| node.kind() == NodeKind::Surface && *node != first)
        .unwrap();
    let snapshot = core.tree_snapshot();
    let old_route = snapshot.addressed_path(first.key()).unwrap();
    let shifted_route = snapshot.addressed_path(second.key()).unwrap();
    assert!(
        core.put_leaf_object(11, Box::new(EmptySurface::new(11)))
            .is_ok()
    );
    assert!(
        core.node_mut(&old_route[0].1, first.key())
            .unwrap()
            .surface_object_mut()
            .is_some()
    );
    assert!(
        core.node_mut(&shifted_route[0].1, second.key())
            .unwrap()
            .surface_object_mut()
            .is_none()
    );

    // Removal hands the object to the remaining leaf. Both the occupied old slot and the now
    // out-of-bounds slot must reject the old routes, including every ancestor on each route.
    core.remove_mirror_workspace(1).unwrap();
    for (node, address) in old_route.iter().chain(&shifted_route) {
        assert_eq!(core.node_at(address, node.key()), None);
        assert!(core.node_mut(address, node.key()).is_none());
    }
    let next = core.tree_snapshot();
    assert_eq!(next.address_of(first.key()), None);
    let current = next.address_of(second.key()).unwrap();
    assert!(
        core.node_mut(current, second.key())
            .unwrap()
            .surface_object_mut()
            .is_some()
    );
    assert!(core.node_mut(current, first.key()).is_none());
}

#[test]
fn reentry_does_not_rebuild_an_invalidated_index_or_drop_an_unmoved_target() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(1));
    let node = core.node_of_surface(11).unwrap();
    let snapshot = core.tree_snapshot();
    let path = snapshot.addressed_path(node.key()).unwrap();
    core.push_mirror_workspace(mirror(2));
    assert!(core.index.get().is_none());
    for (node, address) in &path {
        assert_eq!(core.node_at(address, node.key()), Some(*node));
        assert_eq!(core.node_mut(address, node.key()).unwrap().id(), *node);
    }
    assert!(
        core.index.get().is_none(),
        "routing must not rebuild the index"
    );
    assert_eq!(snapshot.addressed_path(node.key()).unwrap(), path);
}

#[test]
fn addressed_surface_kind_does_not_follow_a_duplicate_domain_id() {
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(mirror(1));
    let pane = Pane::new_with_surface(
        9,
        10,
        "Explorer".into(),
        SurfaceDescriptor::new(11, "explorer"),
    );
    let tab_key = pane.tabs[0].key();
    let key = match pane.tabs[0].layout_if_initialized().unwrap() {
        tasty_model::SurfaceLayout::Leaf(leaf) => leaf.key(),
        _ => unreachable!(),
    };
    let mut other =
        Workspace::from_restored(2, "mirror".into(), String::new(), PaneNode::Leaf(pane));
    other.mirror = true;
    core.push_mirror_workspace(other);

    let representative = core.node_of_surface(11).unwrap().key();
    let snapshot = core.tree_snapshot();
    assert_eq!(snapshot.surface_in_tab(tab_key, 11).unwrap().key(), key);
    assert_eq!(snapshot.surface_in_tab(tab_key, 99), None);
    assert_eq!(snapshot.surface_in_tab(key, 11), None);
    let explorer = snapshot.address_of(key).unwrap();
    assert_ne!(representative, key);
    assert_eq!(core.surface_at(explorer, key).unwrap().kind(), "explorer");
    assert!(core.surface_at(explorer, key).unwrap().object().is_none());
    assert!(core.surface_at(explorer, representative).is_none());
    assert_eq!(
        core.surface_at(snapshot.address_of(representative).unwrap(), representative)
            .unwrap()
            .kind(),
        "terminal"
    );
}

#[test]
fn duplicate_surface_ids_in_one_tab_choose_the_first_branch() {
    use tasty_model::{SplitDirection, SurfaceLayout};

    let mut pane =
        Pane::new_with_surface(7, 9, "tab".into(), SurfaceDescriptor::new(11, "terminal"));
    let tab = &mut pane.tabs[0];
    assert!(tab.split_surface_by_id_generic(
        11,
        SplitDirection::Horizontal,
        SurfaceDescriptor::new(11, "explorer")
    ));
    let tab_key = tab.key();
    let SurfaceLayout::Split { first, second, .. } = tab.layout_if_initialized().unwrap() else {
        panic!("two leaves")
    };
    let key = |tree: &SurfaceLayout| match tree {
        SurfaceLayout::Leaf(leaf) => leaf.key(),
        _ => panic!("leaf"),
    };
    let (first, second) = (key(first), key(second));
    assert_ne!(first, second);
    let mut workspace =
        Workspace::from_restored(1, "mirror".into(), String::new(), PaneNode::Leaf(pane));
    workspace.mirror = true;
    let mut core = CoreState::new_base();
    core.push_mirror_workspace(workspace);
    let index = core.tree_snapshot();
    assert_eq!(index.surface_in_tab(tab_key, 11).unwrap().key(), first);
    assert!(
        index.address_of(second).is_some(),
        "the later duplicate is still part of the snapshot"
    );
}
