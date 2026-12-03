//! attach mirror 객체가 기점 맵과 같은 때에 다시 쓰이고 바뀌는지 본다.
//!
//! 이 시험은 객체가 engine 맵에 있던 단계에서 쓰였고, 객체가 트리 잎·세션 미배치 보관으로 옮겨 간 뒤에도
//! 기대값을 바꾸지 않고 통과해야 한다. 객체는 세션 범위 조회(트리 칸 → 미배치 보관)로 찾는다.

use super::*;
use crate::app::attach_client::mirror_objects::session_object;
use crate::app::attach_client::tests::{
    MARKDOWN_PLUGIN_ID, markdown_descriptor, merge_through_unplaced, reconnect_through_unplaced,
    register_markdown_kind, supply_ids, test_ids,
};
use crate::model::Surface;
use std::collections::HashMap;

const TERMINAL: u32 = 1;
const MESH: u32 = 2;
const EXPLORER: u32 = 3;
const DOCUMENT: u32 = 4;
const EMPTY: u32 = 5;

fn descriptors() -> Vec<Value> {
    vec![
        serde_json::json!({"remote_id": TERMINAL, "role": "terminal", "cols": 80, "rows": 24}),
        serde_json::json!({
            "remote_id": MESH, "role": "mesh", "kind": "mesh", "plugin_id": "com.example.graph",
        }),
        serde_json::json!({"remote_id": EXPLORER, "role": "explorer", "root": "/remote/a"}),
        markdown_descriptor(DOCUMENT),
        serde_json::json!({"remote_id": EMPTY, "role": "unsupported"}),
    ]
}

/// 원격 id마다 지금 객체의 주소. 객체가 없으면 시험 실패다.
fn addresses(
    unplaced: &[Box<dyn Surface>],
    engine: &EngineMut<'_>,
    remote_to_local: &HashMap<u32, u32>,
) -> HashMap<u32, *const ()> {
    remote_to_local
        .iter()
        .map(|(&remote, &local)| {
            let object = session_object(unplaced, engine, local)
                .unwrap_or_else(|| panic!("remote {remote} has an object"));
            (remote, object as *const dyn Surface as *const ())
        })
        .collect()
}

/// 종류별 재사용 조건(같은 연결의 구조 delta와 재연결 각각). 바꿔 끼우는 새 객체는 옛 객체가 살아 있는 동안
/// 만들어지므로 주소 비교가 같은 자리 재사용에 속지 않는다.
#[test]
fn mirror_reuse_follows_kind_rules() {
    let mut unplaced = Vec::new();
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    supply_ids(&engine);
    let _plugin = register_markdown_kind(&engine, MARKDOWN_PLUGIN_ID);
    let ids = test_ids();
    let (old_tx, _old_frames) = tasty_remote::connection::channel();
    let first = merge_through_unplaced(
        &mut unplaced,
        &HashMap::new(),
        &descriptors(),
        &ids,
        &old_tx,
        &mut engine,
    )
    .expect("new connection");
    let mut remote_to_local = first.remote_to_local;
    let before = addresses(&unplaced, &engine, &remote_to_local);

    let delta = merge_through_unplaced(
        &mut unplaced,
        &remote_to_local,
        &descriptors(),
        &ids,
        &old_tx,
        &mut engine,
    )
    .expect("structural delta");
    assert_eq!(delta.remote_to_local, remote_to_local, "same local ids");
    let after_delta = addresses(&unplaced, &engine, &remote_to_local);
    assert_eq!(after_delta[&TERMINAL], before[&TERMINAL], "terminal kept");
    assert_ne!(after_delta[&MESH], before[&MESH], "mesh replaced");
    assert_eq!(
        after_delta[&EXPLORER], before[&EXPLORER],
        "explorer kept within one connection"
    );
    assert_eq!(
        after_delta[&DOCUMENT], before[&DOCUMENT],
        "document of the same kind kept"
    );
    assert_ne!(after_delta[&EMPTY], before[&EMPTY], "empty replaced");

    old_tx.retire();
    let (new_tx, _new_frames) = tasty_remote::connection::channel();
    let mut resize = tasty_remote::resize_sync::ResizeSync::for_connection(false);
    reconnect_through_unplaced(
        &mut unplaced,
        &mut remote_to_local,
        &mut resize,
        false,
        &descriptors(),
        &ids,
        &new_tx,
        &mut engine,
    )
    .expect("reconnect");
    let after_reconnect = addresses(&unplaced, &engine, &remote_to_local);
    assert_eq!(
        after_reconnect[&TERMINAL], before[&TERMINAL],
        "terminal kept"
    );
    assert_ne!(after_reconnect[&MESH], after_delta[&MESH], "mesh replaced");
    assert_ne!(
        after_reconnect[&EXPLORER], after_delta[&EXPLORER],
        "a new connection makes a new explorer panel"
    );
    assert_eq!(
        after_reconnect[&DOCUMENT], before[&DOCUMENT],
        "document of the same kind kept"
    );
    assert_ne!(
        after_reconnect[&EMPTY], after_delta[&EMPTY],
        "empty replaced"
    );
}

/// 매핑에서 빠진 id의 객체는 그 호출에서 해제되고, kind가 바뀐 생존자는 새 kind 객체 하나만 남는다.
#[test]
fn mirror_objects_leave_with_their_mapping() {
    let mut unplaced = Vec::new();
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    supply_ids(&engine);
    let ids = test_ids();
    let (tx, _frames) = tasty_remote::connection::channel();
    let first = merge_through_unplaced(
        &mut unplaced,
        &HashMap::new(),
        &descriptors(),
        &ids,
        &tx,
        &mut engine,
    )
    .expect("new connection");
    let terminal = first.remote_to_local[&TERMINAL];
    let mesh = first.remote_to_local[&MESH];

    // 터미널은 mesh로 바뀌고 mesh는 사라진다.
    let changed = vec![serde_json::json!({
        "remote_id": TERMINAL, "role": "mesh", "kind": "mesh", "plugin_id": "com.example.graph",
    })];
    let second = merge_through_unplaced(
        &mut unplaced,
        &first.remote_to_local,
        &changed,
        &ids,
        &tx,
        &mut engine,
    )
    .expect("structural delta");
    assert_eq!(second.remote_to_local.len(), 1);
    assert_eq!(
        session_object(&unplaced, &engine, terminal).map(|object| object.kind()),
        Some("mesh"),
        "the changed survivor holds only its new kind"
    );
    assert!(
        session_object(&unplaced, &engine, mesh).is_none(),
        "a dropped id leaves with its object"
    );
    assert!(
        unplaced
            .iter()
            .all(|object| object.surface_id() == Some(terminal)),
        "no other object stays unplaced"
    );
}
