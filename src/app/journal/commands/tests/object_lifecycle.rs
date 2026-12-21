//! 저널 명령 열에서 단계마다 객체를 가진 surface id 집합과 트리 밖 보관 id 집합을 기대 집합과 비교한다.
//!
//! 기준은 이전 객체 맵이다. 그 맵은 살아 있는 surface마다 객체 하나를 들었고, 만들기는 설치 때 넣고 닫기는
//! 같은 batch의 포획이 뺐다. 그래서 단계마다 잎 칸의 객체 id 집합은 그 단계의 맵 키(앞 단계 집합에 그
//! 명령이 만든 id를 더하고 닫은 id를 뺀 것)와 같아야 하고, 트리 밖 보관(engine 고아·미배치 보관)은 로컬
//! 명령만으로는 비어 있어야 한다.
//!
//! 설치가 실패한 뒤에도 같은 기준이다. 이전 맵은 실패 갈래마다 키를 빼지 않았으므로 id 집합은 그대로이고,
//! 그 id 객체가 든 잎의 id가 객체 id이며, 대표 노드(`node_of_surface`)가 따로 남아 있어야 한다.
use super::*;
use crate::runtime::journaling::effect_runner::{INSTALL_FAULT, InstallFault, PreparedLeaf};
use crate::runtime::surfaces::surface_restorer::JournalPlaceholder;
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

/// 객체 주소와 대표 노드를 따로 본다. 그 id 객체가 든 잎의 id는 객체 id이고 그 id 조회가 그 객체를 낸다.
/// 대표 노드는 있다(객체가 든 잎과 같다고 단정하지 않는다).
fn assert_slot_and_index(session: &EngineSession, step: &str, id: u32) {
    let object = session
        .core_state
        .leaf_object(id)
        .unwrap_or_else(|| panic!("{step}: a leaf of {id} holds an object"));
    assert_eq!(object.surface_id(), Some(id), "{step}: object in leaf {id}");
    let looked_up = session.surface_object(id).expect("lookup");
    assert!(
        std::ptr::addr_eq(object, looked_up),
        "{step}: lookup of {id} is the leaf object"
    );
    assert!(
        session.core_state.node_of_surface(id).is_some(),
        "{step}: {id} keeps its index node"
    );
}

fn placeholder_of(session: &EngineSession, id: u32) -> Option<&JournalPlaceholder> {
    session.surface_object(id)?.as_any().downcast_ref()
}

/// 창의 완료 단계처럼 요청을 풀어 응답을 받는다.
fn run(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    method: &str,
    params: serde_json::Value,
    id: u64,
) -> serde_json::Value {
    let response = answer(journal, session, method, params, id);
    assert!(response.error.is_none(), "{method}: {response:?}");
    response.result.unwrap_or_default()
}

/// [`run`]과 같지만 실패 응답도 돌려준다.
fn answer(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
    method: &str,
    params: serde_json::Value,
    id: u64,
) -> JsonRpcResponse {
    let rx = send(journal, request(method, params, None, id));
    let mut stall = StallBudget::new(journal);
    loop {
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
    }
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

/// 실제 저널 펌프의 터미널 교체에서 설치가 실패한다. 미적용(검증 뒤, 주인 바꾸기 전)은 객체를 그대로 두고,
/// 적용(후보가 주인을 바꾼 뒤)은 그 잎 칸에 복구 차단 자리표시를 넣는다. 두 갈래 모두 id 집합과 색인이
/// 실패 전과 같고 트리 밖 보관은 비었다(이전 맵도 키를 빼지 않았다).
#[test]
fn failed_installation_keeps_leaf_slots_and_index_consistent() {
    let (mut session, mut journal) = boot();
    let mut expected = object_sets(&session).0;
    let body = run(
        &mut journal,
        &mut session,
        "workspace.create",
        serde_json::json!({"name":"failed-install"}),
        1201,
    );
    let first = new_surface(&body);
    let body = run(
        &mut journal,
        &mut session,
        "split",
        serde_json::json!({"target_surface":first,"level":"surface","type":"terminal"}),
        1202,
    );
    let other = new_surface(&body);
    expected.extend([first, other]);
    assert_step(&session, "before failures", &expected);

    for (fault, id) in [
        (InstallFault::BeforeChange, 1203),
        (InstallFault::AfterSwap, 1204),
    ] {
        let step = format!("{fault:?}");
        INSTALL_FAULT.with(|slot| slot.set(Some(fault)));
        let response = answer(
            &mut journal,
            &mut session,
            "surface.respawn_terminal",
            serde_json::json!({"surface_id":first}),
            id,
        );
        assert_eq!(
            INSTALL_FAULT.with(|slot| slot.get()),
            None,
            "{step}: the production installation reached the fault"
        );
        let error = response.error.expect("the installation failed");
        assert!(error.message.contains("injected"), "{step}: {error:?}");
        assert_step(&session, &step, &expected);
        for surface in &expected {
            assert_slot_and_index(&session, &step, *surface);
        }
        let blocked = placeholder_of(&session, first).is_some_and(|p| p.recovery_blocked);
        assert_eq!(
            blocked,
            fault == InstallFault::AfterSwap,
            "{step}: only an applied failure leaves the unavailable placeholder"
        );
        assert!(
            placeholder_of(&session, other).is_none(),
            "{step}: other untouched"
        );
    }
}

/// 정상 publication에서는 닿지 않는 방어 분기다(투영과 어긋난 `predecessor`·`domain`을 직접 준다).
/// (i) 넣기 전 검증 오류는 객체를 넣지 않고, (ii) 넣은 뒤 지연 객체 오류는 자리표시를 칸에 남긴다(이전
/// 맵도 넣은 뒤 같은 오류를 냈다). 두 갈래 모두 id 집합과 색인이 그대로다.
#[test]
fn failed_published_leaf_installation_keeps_leaf_slots_and_index_consistent() {
    let (mut session, mut journal) = boot();
    let body = run(
        &mut journal,
        &mut session,
        "workspace.create",
        serde_json::json!({"name":"published-leaf"}),
        1301,
    );
    let target = new_surface(&body);
    let expected = object_sets(&session).0;
    assert!(expected.contains(&target));
    let kind = session
        .core_state
        .find_surface_by_id(target)
        .unwrap()
        .kind
        .clone();
    let absent = expected.last().unwrap() + 1000;
    let placeholder = |id: u32, kind: &str| JournalPlaceholder {
        id,
        kind: kind.to_owned(),
        data: None,
        creation_seed: None,
        activation: None,
        attempts: 0,
        failure: None,
        recovery_blocked: false,
    };
    let leaf = |id: u32, logical_kind: &str| PreparedLeaf {
        logical_kind: logical_kind.to_owned(),
        surface: Box::new(placeholder(id, &kind)),
    };
    let predecessor = tasty_core::JournalModel::default();
    let domain = tasty_core::DomainBatch {
        batch_id: 1,
        events: Vec::new(),
    };
    let before = std::ptr::from_ref(session.surface_object(target).unwrap()).cast::<()>();

    for (step, id, logical_kind, message) in [
        (
            "no descriptor",
            absent,
            kind.as_str(),
            "no committed descriptor",
        ),
        ("kind differs", target, "not-a-kind", "kind differs"),
    ] {
        let error = journal
            .install_published_leaf(&mut session, &predecessor, &domain, leaf(id, logical_kind))
            .expect_err(step);
        assert!(error.contains(message), "{step}: {error}");
        assert_step(&session, step, &expected);
        assert!(
            session.surface_object(absent).is_none(),
            "{step}: nothing placed"
        );
        assert!(
            std::ptr::addr_eq(session.surface_object(target).unwrap(), before),
            "{step}: the leaf keeps its object"
        );
        for surface in &expected {
            assert_slot_and_index(&session, step, *surface);
        }
    }

    let step = "deferred assembly leaf missing";
    let error = journal
        .install_published_leaf(&mut session, &predecessor, &domain, leaf(target, &kind))
        .expect_err(step);
    assert!(error.contains(step), "{error}");
    assert_step(&session, step, &expected);
    for surface in &expected {
        assert_slot_and_index(&session, step, *surface);
    }
    assert!(
        placeholder_of(&session, target).is_some(),
        "the placeholder put before the error stays in the leaf"
    );
}

/// 큐에 쌓인 프로세스 시작을 꺼낸다.
#[cfg(feature = "gui")]
fn started(session: &mut EngineSession) -> Vec<(u32, u32, String)> {
    std::mem::take(&mut session.runtime.pending_host_events)
        .into_iter()
        .filter_map(|event| match event {
            crate::core::host_event::PendingHostEvent::ProcessStarted {
                surface_id,
                pid,
                command,
                ..
            } => Some((surface_id, pid, command.0)),
            _ => None,
        })
        .collect()
}

/// 생성·분할·respawn은 새 프로세스마다 시작을 한 번 남기고, 프로세스를 띄우지 않는 이름 변경은 남기지 않는다.
/// 설치가 실패해 거둔 프로세스의 시작은 남지 않는다.
#[cfg(feature = "gui")]
#[test]
fn every_started_process_is_queued_once_and_a_withdrawn_one_is_not() {
    let (mut session, mut journal) = boot();
    started(&mut session);
    let body = run(
        &mut journal,
        &mut session,
        "workspace.create",
        serde_json::json!({"name":"started"}),
        1401,
    );
    let first = new_surface(&body);
    let workspace = body["id"].as_u64().expect("workspace id");
    let live = |session: &EngineSession, id: u32| {
        let pty = session.runtime.terminals.pty(id).expect("pty");
        (
            id,
            pty.process_id().expect("live pid"),
            pty.launch_command().to_owned(),
        )
    };
    let queued = started(&mut session);
    assert_eq!(queued, [live(&session, first)]);
    assert!(!queued[0].2.is_empty());

    let body = run(
        &mut journal,
        &mut session,
        "split",
        serde_json::json!({"target_surface":first,"level":"surface","type":"terminal"}),
        1402,
    );
    let other = new_surface(&body);
    assert_eq!(started(&mut session), [live(&session, other)]);

    run(
        &mut journal,
        &mut session,
        "workspace.update",
        serde_json::json!({"id":workspace,"name":"renamed"}),
        1403,
    );
    assert_eq!(started(&mut session), []);

    let before = live(&session, first);
    run(
        &mut journal,
        &mut session,
        "surface.respawn_terminal",
        serde_json::json!({"surface_id":first}),
        1404,
    );
    let after = live(&session, first);
    assert_ne!(before.1, after.1, "respawn runs another process");
    assert_eq!(started(&mut session), [after]);

    INSTALL_FAULT.with(|slot| slot.set(Some(InstallFault::AfterSwap)));
    let failed = answer(
        &mut journal,
        &mut session,
        "surface.respawn_terminal",
        serde_json::json!({"surface_id":other}),
        1405,
    );
    assert!(failed.error.is_some());
    assert_eq!(started(&mut session), []);
}
