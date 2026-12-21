//! attach 세션의 끊기 → 재연결 → 세션 정리 단계에서 객체를 가진 surface id 집합과 미배치 보관 id 집합을 본다.
//! 저장 행 끊기와 세션 정리를 실제 `App` 메서드로 재므로 새 프로세스에서 혼자 돈다(`test_rig`).
//!
//! 기준은 이전 객체 맵이다. 그 맵은 세션 매핑 id마다 객체 하나를 들었고, 끊기(세션 유지)와 재연결은 그
//! 객체를 두었고, 세션 정리는 매핑 id마다 객체를 뺐다. 그래서 끊기·재연결 뒤 "잎 칸 ∪ 미배치 보관"은
//! 매핑 id 집합 그대로이고 같은 객체이며, 세션 정리 뒤에는 둘 다 비어야 한다.

use super::projection::build_mirror_workspace;
use super::tests::{
    MARKDOWN_PLUGIN_ID, markdown_descriptor, merge_through_unplaced, place_through_unplaced,
    reconnect_through_unplaced, register_markdown_kind, single_leaf_tree, supply_ids, test_ids,
    test_session,
};
use crate::app::App;
use crate::app::attach::auto_attach::test_rig::{ROW, binding, event_loop};
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineId;
use std::collections::{BTreeSet, HashMap, HashSet};
use tasty_remote::client_session::{MirrorStructureIds, SessionState};
use winit::window::WindowId;

/// (잎 칸에 객체가 든 id, 미배치 보관의 id). 시험 engine이 처음부터 가진 로컬 잎 `local`은 뺀다.
fn object_sets(engine: &EngineMut<'_>, local: &BTreeSet<u32>) -> (BTreeSet<u32>, BTreeSet<u32>) {
    let leaves = engine
        .core
        .leaf_objects_by_id()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !local.contains(id))
        .collect();
    let unplaced = engine
        .runtime
        .unplaced_mirror_objects
        .iter()
        .filter_map(|object| object.surface_id())
        .collect();
    (leaves, unplaced)
}

fn address(engine: &EngineMut<'_>, id: u32) -> Option<*const ()> {
    engine
        .surface_object(id)
        .map(|object| object as *const dyn crate::model::Surface as *const ())
}

/// park한 행 engine의 (객체 집합, 두 id의 객체 주소).
type Observation = ((BTreeSet<u32>, BTreeSet<u32>), [Option<*const ()>; 2]);

fn observe(app: &mut App, engine: EngineId, local: &BTreeSet<u32>, ids: [u32; 2]) -> Observation {
    let (_, engine) = app
        .engines
        .parked_session_mut(engine)
        .expect("the parked row engine");
    (
        object_sets(&engine, local),
        [address(&engine, ids[0]), address(&engine, ids[1])],
    )
}

/// 새 연결(30은 잎, 31은 descriptor만) 뒤 저장 행 끊기(세션 유지) → 재연결 → 세션 정리(workspace 제거).
#[test]
fn mirror_objects_follow_the_map_through_disconnect_reconnect_and_cleanup() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "mirror_objects_follow_the_map_through_disconnect_reconnect_and_cleanup",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }

    let documents = [markdown_descriptor(30), markdown_descriptor(31)];
    let ids = test_ids();
    let (frame_tx, _frames) = tasty_remote::connection::channel();
    let (_, mut engine_session) = crate::state::tests::test_state();
    let (local, mut remote_to_local, _plugin) = {
        let mut engine = engine_session.borrow_mut();
        supply_ids(&engine);
        let plugin = register_markdown_kind(&engine, MARKDOWN_PLUGIN_ID);
        let local: BTreeSet<u32> = engine
            .core
            .leaf_objects_by_id()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let mut first =
            merge_through_unplaced(&HashMap::new(), &documents, &ids, &frame_tx, &mut engine)
                .expect("new connection");
        let mut navigation = crate::state::navigation::SelectionScratch::default();
        let mut ws = build_mirror_workspace(
            &mut MirrorStructureIds::default(),
            &mut navigation,
            ROW,
            "remote",
            &single_leaf_tree(30),
            &ids,
            &first.remote_to_local,
            &first.terminals,
            &first.mesh,
            &first.explorer,
            &mut first.markdown,
        )
        .expect("mirror workspace");
        ws.mirror = true;
        ws.remote_row = Some(binding());
        place_through_unplaced(&mut ws, &first.remote_to_local, &mut engine);
        engine.push_mirror_workspace(ws);
        (local, first.remote_to_local, plugin)
    };
    let id = app
        .engines
        .insert_pending(engine_session)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    app.engines.attach_window(
        WindowId::from(u64::MAX - 2),
        id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    // 창 View 없이 engine을 다루도록 park한다. 세션 정리는 제품의 parked 경로로 그 workspace를 찾는다.
    let (state, _) = crate::state::tests::test_state();
    let engine_id = app
        .engines
        .park(WindowId::from(u64::MAX - 2), state)
        .expect("the row window is parked");
    let (a, b) = (remote_to_local[&30], remote_to_local[&31]);
    let mut session = test_session(ROW, remote_to_local.clone());
    session.state.saved_row = Some(ROW);
    session.state.phase = SessionState::Connected;
    session.state.markdown_locals = HashSet::from([a, b]);
    app.remote.sessions.push(session);

    let (sets, connected) = observe(&mut app, engine_id, &local, [a, b]);
    assert_eq!(
        sets,
        (BTreeSet::from([a]), BTreeSet::from([b])),
        "new connection"
    );
    assert!(connected.iter().all(Option::is_some));

    // 1. 저장 행 끊기: 세션과 매핑은 남고 객체는 그대로다.
    app.enter_disconnected(ROW);
    assert_eq!(app.remote.sessions.len(), 1, "the session stays");
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert_eq!(
        observe(&mut app, engine_id, &local, [a, b]),
        (sets.clone(), connected),
        "disconnect keeps the objects where they were"
    );

    // 2. 재연결: 같은 매핑, 같은 kind라 같은 객체가 같은 자리에 남는다.
    let (new_tx, _new_frames) = tasty_remote::connection::channel();
    {
        let (_, mut engine) = app
            .engines
            .parked_session_mut(engine_id)
            .expect("the parked row engine");
        let mut resize = tasty_remote::resize_sync::ResizeSync::for_connection(false);
        reconnect_through_unplaced(
            &mut remote_to_local,
            &mut resize,
            false,
            &documents,
            &ids,
            &new_tx,
            &mut engine,
        )
        .expect("reconnect");
    }
    assert_eq!(
        remote_to_local.values().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([a, b]),
        "reconnect keeps the mapping"
    );
    app.remote.sessions[0].state.remote_to_local = remote_to_local;
    app.remote.sessions[0].state.phase = SessionState::Connected;
    assert_eq!(
        observe(&mut app, engine_id, &local, [a, b]),
        (sets, connected),
        "reconnect keeps the objects where they were"
    );

    // 3. 세션 정리: workspace와 함께 매핑 id의 객체가 모두 빠진다.
    let session = app.remote.sessions.remove(0);
    app.cleanup_mirror_workspace(&session, false);
    assert_eq!(
        observe(&mut app, engine_id, &local, [a, b]),
        ((BTreeSet::new(), BTreeSet::new()), [None, None]),
        "cleanup releases every mapped object"
    );
}
