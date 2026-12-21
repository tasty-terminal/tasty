//! attach 명령 열에서 단계마다 객체를 가진 surface id 집합과 트리 밖 보관 id 집합을 본다.
//!
//! 기준은 이전 객체 맵이다. 그 맵은 세션 매핑 id마다 객체 하나를 들었으므로, 단계마다 "잎 칸 ∪ 미배치
//! 보관"의 id 집합이 그 단계의 매핑 id 집합과 같아야 하고, 잎이 빠진 생존자는 같은 객체로 남아야 한다.

use super::*;
use crate::app::attach::attach_client::projection::build_mirror_workspace;
use crate::app::attach::attach_client::tests::{
    MARKDOWN_PLUGIN_ID, markdown_descriptor, merge_through_unplaced, place_through_unplaced,
    register_markdown_kind, supply_ids, test_ids, test_session,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use tasty_remote::client_session::MirrorStructureIds;

/// 원격 문서 `remote_id` 하나만 잎으로 둔 mirror 트리.
fn tree_with_leaf(remote_id: u32) -> Value {
    crate::app::attach::attach_client::tests::single_leaf_tree(remote_id)
}

/// 잎 칸에 객체가 든 id.
fn leaf_ids(engine: &EngineMut<'_>) -> BTreeSet<u32> {
    engine
        .core
        .leaf_objects_by_id()
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// (잎 칸에 객체가 든 id, engine 미배치 보관의 id). 시험 engine이 처음부터 가진 로컬 잎 `local`은 뺀다.
fn object_sets(engine: &EngineMut<'_>, local: &BTreeSet<u32>) -> (BTreeSet<u32>, BTreeSet<u32>) {
    let leaves = leaf_ids(engine).difference(local).copied().collect();
    let unplaced = engine
        .runtime
        .unplaced_mirror_objects
        .iter()
        .filter_map(|object| object.surface_id())
        .collect();
    (leaves, unplaced)
}

fn address(engine: &EngineMut<'_>, id: u32) -> *const () {
    let object = engine
        .surface_object(id)
        .unwrap_or_else(|| panic!("surface {id} has an object"));
    object as *const dyn crate::model::Surface as *const ()
}

/// 새 연결(잎 하나, descriptor만 있는 문서 하나) → 구조 delta(잎이 다른 문서로 옮겨 감) → 구조 delta(잎이
/// 빠진 문서가 매핑에서도 빠짐).
#[test]
fn mirror_objects_enter_and_leave_when_the_map_did() {
    let mut navigation = crate::state::navigation::NavigationState::default();
    let mut scratch = crate::state::navigation::SelectionScratch::default();
    let mut structure_ids = MirrorStructureIds::default();
    let (_, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    supply_ids(&engine);
    let _plugin = register_markdown_kind(&engine, MARKDOWN_PLUGIN_ID);
    let ids = test_ids();
    let (frame_tx, _frames) = tasty_remote::connection::channel();
    let documents = [markdown_descriptor(30), markdown_descriptor(31)];
    let local = leaf_ids(&engine);

    // 1. 새 연결: 30은 잎, 31은 descriptor만 있다.
    let mut first =
        merge_through_unplaced(&HashMap::new(), &documents, &ids, &frame_tx, &mut engine)
            .expect("new connection");
    let (a, b) = (first.remote_to_local[&30], first.remote_to_local[&31]);
    let ws_id = 999;
    let mut ws = build_mirror_workspace(
        &mut structure_ids,
        &mut scratch,
        ws_id,
        "mirror",
        &tree_with_leaf(30),
        &ids,
        &first.remote_to_local,
        &first.terminals,
        &first.mesh,
        &first.explorer,
        &mut first.markdown,
    )
    .expect("mirror workspace");
    ws.mirror = true;
    place_through_unplaced(&mut ws, &first.remote_to_local, &mut engine);
    engine.push_mirror_workspace(ws);
    navigation.store(&engine.workspaces(), scratch);
    assert_eq!(
        object_sets(&engine, &local),
        (BTreeSet::from([a]), BTreeSet::from([b])),
        "new connection: the leaf holds its object, the descriptor-only document stays unplaced"
    );
    let (object_a, object_b) = (address(&engine, a), address(&engine, b));

    // 2. 구조 delta: 잎이 31로 옮겨 가고 30은 descriptor만 남는다.
    let mut sess = test_session(ws_id, first.remote_to_local.clone());
    sess.state.markdown_locals = HashSet::from([a, b]);
    apply_mirror_structural_delta(
        &mut navigation,
        &mut sess,
        &mut engine,
        7,
        &tree_with_leaf(31),
        &documents,
        None,
    )
    .expect("structural delta");
    assert_eq!(
        object_sets(&engine, &local),
        (BTreeSet::from([b]), BTreeSet::from([a])),
        "delta: the objects swap places between the leaf and the unplaced store"
    );
    assert_eq!(
        address(&engine, a),
        object_a,
        "the unplaced survivor is the same object"
    );
    assert_eq!(
        address(&engine, b),
        object_b,
        "the placed survivor is the same object"
    );

    // 3. 구조 delta: 30이 매핑에서도 빠진다.
    apply_mirror_structural_delta(
        &mut navigation,
        &mut sess,
        &mut engine,
        7,
        &tree_with_leaf(31),
        &[markdown_descriptor(31)],
        None,
    )
    .expect("structural delta");
    assert_eq!(
        sess.state
            .remote_to_local
            .values()
            .copied()
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([b])
    );
    assert_eq!(
        object_sets(&engine, &local),
        (BTreeSet::from([b]), BTreeSet::new()),
        "a dropped id leaves with its object"
    );
    assert!(engine.surface_object(a).is_none());
}
