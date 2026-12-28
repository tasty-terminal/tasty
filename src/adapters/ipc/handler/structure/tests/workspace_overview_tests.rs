//! `workspace.overview` 가 워크스페이스·서피스·점유를 한 번의 상태 읽기로 답하는지 본다.
//! 장면: workspace 1(터미널 11·12, client 7 이 워크스페이스째 점유), workspace 2(터미널 21·22, client 5 가
//! 21 만 점유). 12·22 가 busy 다.

use serde_json::json;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_ipc::workspace_overview::{OverviewSurface, OverviewWorkspace, WorkspaceOverview};

const WS_HOLDER: u32 = 7;
const SURFACE_HOLDER: u32 = 5;

fn scene() -> (
    crate::state::RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let mut events = vec![E::CategoryCreated {
        id: 0,
        name: "normal".into(),
        index: 0,
    }];
    for (ws, pane, tabs) in [(1, 1, [11, 12]), (2, 2, [21, 22])] {
        events.push(E::WorkspaceCreated {
            id: ws,
            name: format!("w{ws}"),
            category: 0,
            index: (ws - 1) as usize,
            pane,
        });
        for (index, id) in tabs.into_iter().enumerate() {
            events.push(E::TabCreated {
                id,
                pane,
                index,
                name: "t".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
    }
    let (state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    {
        let engine = session.borrow_mut();
        engine.live.busy_surfaces.insert(12);
        engine.live.busy_surfaces.insert(22);
        engine
            .live
            .occupancy
            .acquire_workspace(1, &[11, 12], &[11, 12], WS_HOLDER)
            .expect("workspace 1 은 비어 있다");
        engine
            .live
            .occupancy
            .acquire(21, SURFACE_HOLDER)
            .expect("surface 21 은 비어 있다");
    }
    (state, session)
}

fn call(
    state: &mut crate::state::RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    method: &str,
) -> JsonRpcResponse {
    let mut core = super::super::super::cli_entry_tests::test_core_builder()
        .build()
        .expect("core");
    let mut engine = session.borrow_mut();
    let req = JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: None,
        session_token: None,
        jsonrpc: "2.0".into(),
        id: Some(json!(1)),
        method: method.into(),
        params: json!({}),
    };
    super::super::super::handle_with_caller(
        &mut core,
        state,
        &mut engine,
        &req,
        &CallerContext::local(),
    )
}

fn overview(
    state: &mut crate::state::RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
) -> WorkspaceOverview {
    let resp = call(state, session, "workspace.overview");
    let result = resp
        .result
        .unwrap_or_else(|| panic!("성공 응답이어야 한다: {:?}", resp.error));
    serde_json::from_value(result).expect("WorkspaceOverview 형식")
}

fn terminal(id: u32, busy: bool, lock: Option<crate::core::attach::AttachLock>) -> OverviewSurface {
    OverviewSurface {
        id,
        kind: "terminal".into(),
        title: "Terminal".into(),
        busy,
        holder: lock.map(|l| l.holder),
        granted_seq: lock.map(|l| l.granted_seq),
    }
}

/// Given 위 장면 When `workspace.overview` Then 워크스페이스·서피스·두 종류 점유가 기대 구조와 같고,
/// capability 이름은 system.info 선언과 같으며 이 메서드의 이름을 담는다.
#[test]
fn the_overview_carries_workspaces_surfaces_and_both_kinds_of_occupancy() {
    let (mut state, mut session) = scene();
    let got = overview(&mut state, &mut session);

    let engine = session.borrow_mut();
    let lock = |sid| engine.live.occupancy.surface_lock(sid);
    assert!(lock(11).is_some() && lock(12).is_some() && lock(21).is_some());
    let expected = vec![
        OverviewWorkspace {
            id: 1,
            name: "w1".into(),
            subtitle: String::new(),
            description: Some(String::new()),
            pane_count: Some(1),
            busy_count: 1,
            mirror: false,
            ws_holder: Some(WS_HOLDER),
            ws_yields: false,
            surfaces: vec![terminal(11, false, lock(11)), terminal(12, true, lock(12))],
        },
        OverviewWorkspace {
            id: 2,
            name: "w2".into(),
            subtitle: String::new(),
            description: Some(String::new()),
            pane_count: Some(1),
            busy_count: 1,
            mirror: false,
            ws_holder: None,
            ws_yields: false,
            surfaces: vec![terminal(21, false, lock(21)), terminal(22, true, None)],
        },
    ];
    assert_eq!(got.workspaces, expected);

    // 점유자가 양보를 밝히면 그 workspace만 알린다. 조회는 점유를 바꾸지 않는다.
    let grant = session
        .live
        .occupancy
        .workspaces_snapshot()
        .into_iter()
        .find(|(id, _)| *id == 1)
        .expect("workspace 1 is held")
        .1;
    session
        .live
        .occupancy
        .set_workspace_yield(1, grant.granted_seq, true);
    let yields: Vec<bool> = overview(&mut state, &mut session)
        .workspaces
        .iter()
        .map(|workspace| workspace.ws_yields)
        .collect();
    assert_eq!(yields, [true, false]);
    assert_eq!(session.live.occupancy.workspace_holder(1), Some(WS_HOLDER));

    let declared: Vec<String> = super::super::super::host_capabilities()
        .as_array()
        .expect("배열")
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(got.capabilities, declared);
    assert!(
        got.capabilities
            .iter()
            .any(|n| n == tasty_ipc::workspace_overview::CAPABILITY),
        "{:?}",
        got.capabilities
    );
}

/// 한 응답 안의 값은 같은 시점의 것이다. 워크스페이스의 busy_count 는 그 응답의 서피스 busy 수와 같고,
/// 워크스페이스 점유자는 그 응답에서 멤버 서피스의 holder 와 같다. 상태를 바꾼 뒤 다시 읽어도 같다.
/// 같은 상태에서 따로 부른 `attach.list` 와도 점유가 일치한다(대조: 세 메서드를 따로 부르면 사이에
/// 상태가 바뀔 수 있다).
#[test]
fn every_field_of_one_answer_comes_from_the_same_state() {
    let (mut state, mut session) = scene();
    let check = |o: &WorkspaceOverview| {
        for ws in &o.workspaces {
            let busy = ws.surfaces.iter().filter(|s| s.busy).count();
            assert_eq!(ws.busy_count, busy, "workspace {}", ws.id);
            if let Some(holder) = ws.ws_holder {
                for s in &ws.surfaces {
                    assert_eq!(
                        s.holder,
                        Some(holder),
                        "workspace {} surface {}",
                        ws.id,
                        s.id
                    );
                }
            }
        }
    };
    let before = overview(&mut state, &mut session);
    check(&before);

    let attach = call(&mut state, &mut session, "attach.list")
        .result
        .expect("attach.list");
    let mut held: Vec<(u64, u64)> = attach["attached"]
        .as_array()
        .expect("attached")
        .iter()
        .map(|a| {
            (
                a["surface_id"].as_u64().unwrap(),
                a["holder"].as_u64().unwrap(),
            )
        })
        .collect();
    held.sort_unstable();
    let mut overview_held: Vec<(u64, u64)> = before
        .workspaces
        .iter()
        .flat_map(|w| &w.surfaces)
        .filter_map(|s| Some((u64::from(s.id), u64::from(s.holder?))))
        .collect();
    overview_held.sort_unstable();
    assert_eq!(overview_held, held);

    {
        let engine = session.borrow_mut();
        engine.live.busy_surfaces.remove(&12);
        engine.live.busy_surfaces.insert(11);
        engine.live.busy_surfaces.insert(21);
        engine
            .live
            .occupancy
            .force_detach_workspace(1)
            .expect("workspace 1 의 점유");
    }
    let after = overview(&mut state, &mut session);
    check(&after);
    assert_eq!(after.workspaces[0].ws_holder, None);
    assert_eq!(after.workspaces[0].busy_count, 1);
    assert_eq!(after.workspaces[1].busy_count, 2);
    assert!(
        after.workspaces[0]
            .surfaces
            .iter()
            .all(|s| s.holder.is_none())
    );
}

/// 기존 목록 메서드의 모양은 그대로다(`workspace.list` 는 배열, `attach.list` 는 두 배열).
#[test]
fn the_existing_list_methods_keep_their_shape() {
    let (mut state, mut session) = scene();
    let list = call(&mut state, &mut session, "workspace.list")
        .result
        .expect("workspace.list");
    assert_eq!(list.as_array().map(Vec::len), Some(2));
    assert!(list[0].get("surfaces").is_none());
    let attach = call(&mut state, &mut session, "attach.list")
        .result
        .expect("attach.list");
    assert!(attach["attached"].is_array() && attach["workspaces"].is_array());
}
