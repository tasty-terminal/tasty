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
