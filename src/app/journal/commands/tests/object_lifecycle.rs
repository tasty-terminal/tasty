//! 저널 명령 열에서 단계마다 객체를 가진 surface id 집합과 트리 밖 보관 id 집합을 기대 집합과 비교한다.
//!
//! 기준은 이전 객체 맵이다. 그 맵은 살아 있는 surface마다 객체 하나를 들었고, 만들기는 설치 때 넣고 닫기는
//! 같은 batch의 포획이 뺐다. 그래서 단계마다 잎 칸의 객체 id 집합은 그 단계의 맵 키(앞 단계 집합에 그
//! 명령이 만든 id를 더하고 닫은 id를 뺀 것)와 같아야 하고, 트리 밖 보관(engine 고아·미배치 보관)은 로컬
//! 명령만으로는 비어 있어야 한다.
use super::*;
use std::collections::BTreeSet;

/// (잎 칸에 객체가 든 id, 트리의 잎 id, 트리 밖 보관의 id).
fn object_sets(session: &EngineSession) -> (BTreeSet<u32>, BTreeSet<u32>, BTreeSet<u32>) {
    let held = session
        .core_state
        .leaf_objects_by_id()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let leaves = session
        .core_state
        .workspaces()
        .iter()
        .flat_map(|workspace| workspace.all_surface_ids())
        .collect();
    let outside = session
        .runtime
        .orphan_objects
        .iter()
        .chain(&session.runtime.unplaced_mirror_objects)
        .map(|object| object.surface_id().unwrap_or(u32::MAX))
        .collect();
    (held, leaves, outside)
}

/// 단계 `step`의 객체 id 집합이 `expected`이고, 그 집합이 트리의 잎 id와 같으며, 트리 밖 보관이 비었다.
fn assert_step(session: &EngineSession, step: &str, expected: &BTreeSet<u32>) {
    let (held, leaves, outside) = object_sets(session);
    assert_eq!(&held, expected, "{step}: objects held by leaves");
    assert_eq!(held, leaves, "{step}: every leaf holds its object");
    assert_eq!(outside, BTreeSet::new(), "{step}: nothing outside the tree");
    for id in expected {
        let object = session
            .surface_object(*id)
            .unwrap_or_else(|| panic!("{step}: surface {id} has an object"));
        assert_eq!(object.surface_id(), Some(*id), "{step}: lookup of {id}");
    }
}

/// 창의 완료 단계처럼 요청을 풀어 응답을 받는다.
fn run(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    method: &str,
    params: serde_json::Value,
    id: u64,
) -> serde_json::Value {
    let rx = send(journal, request(method, params, None, id));
    let mut stall = StallBudget::new(journal);
    let response = loop {
        journal.poll_bootstrap(&mut [&mut *session], None).unwrap();
        for (ticket, request) in journal.requests_needing_resolution() {
            match request.method.as_str() {
                "workspace.create" => journal.resolve_workspace_creation(ticket, session, None),
                "tab.create" | "split" | "surface.respawn_terminal" => {
                    journal.resolve_public_creation(ticket, session)
                }
                _ => journal.resolve_ipc_for_engine(ticket, session),
            }
        }
        if let Ok(response) = rx.try_recv() {
            break response;
        }
        stall.nap(method);
    };
    assert!(response.error.is_none(), "{method}: {response:?}");
    response.result.unwrap_or_default()
}

fn new_surface(body: &serde_json::Value) -> u32 {
    body["surface_id"]
        .as_u64()
        .or_else(|| body["new_surface_id"].as_u64())
        .expect("created surface id") as u32
}

/// 만들기 → 분할 → 탭 만들기 → 탭 이동 → 교체(respawn) → surface 닫기 → 탭 닫기 → workspace 닫기.
#[test]
fn surface_objects_enter_and_leave_the_engine_when_the_map_did() {
    let (mut session, mut journal) = boot();
    let mut expected = object_sets(&session).0;
    assert_step(&session, "boot", &expected);

    let body = run(
        &mut journal,
        &mut session,
        "workspace.create",
        serde_json::json!({"name":"lifecycle"}),
        1101,
    );
    let workspace = body["id"].as_u64().unwrap() as u32;
    let first = new_surface(&body);
    assert!(expected.insert(first), "a new id");
    assert_step(&session, "workspace.create", &expected);

    let body = run(
        &mut journal,
        &mut session,
        "split",
        serde_json::json!({"target_surface":first,"level":"surface","type":"terminal"}),
        1102,
    );
    let split = new_surface(&body);
    assert!(expected.insert(split), "a new id");
    assert_step(&session, "split", &expected);

    let pane = session.core_state.find_pane_for_surface(first).unwrap();
    let body = run(
        &mut journal,
        &mut session,
        "tab.create",
        serde_json::json!({"pane_id":pane,"type":"terminal"}),
        1103,
    );
    let tabbed = new_surface(&body);
    assert!(expected.insert(tabbed), "a new id");
    assert_step(&session, "tab.create", &expected);

    run(
        &mut journal,
        &mut session,
        "tab.move",
        serde_json::json!({"pane_id":pane,"from_index":1,"to_index":0}),
        1104,
    );
    assert_step(&session, "tab.move", &expected);

    let cwd = tempfile::tempdir().unwrap();
    run(
        &mut journal,
        &mut session,
        "surface.respawn_terminal",
        serde_json::json!({"surface_id":first,"cwd":cwd.path().to_string_lossy()}),
        1105,
    );
    assert_step(&session, "surface.respawn_terminal", &expected);

    run(
        &mut journal,
        &mut session,
        "surface.close",
        serde_json::json!({"surface_id":split}),
        1106,
    );
    assert!(expected.remove(&split));
    assert_step(&session, "surface.close", &expected);

    let tab = session.core_state.find_tab_for_surface(tabbed).unwrap();
    run(
        &mut journal,
        &mut session,
        "tab.close",
        serde_json::json!({"tab_id":tab}),
        1107,
    );
    assert!(expected.remove(&tabbed));
    assert_step(&session, "tab.close", &expected);

    run(
        &mut journal,
        &mut session,
        "workspace.close",
        serde_json::json!({"id":workspace}),
        1108,
    );
    assert!(expected.remove(&first));
    assert_step(&session, "workspace.close", &expected);
}
