//! `approval.*` IPC 단위 테스트.

use super::*;
use crate::app::approval::approval_grant::elevation_grant_decision;
use tasty_approval::ApprovalState;

/// host 가 발행한 권한 상승 요청과 같은 모양의 기록. metadata 는 공개 조회용 사본이다.
fn elevation_record() -> ApprovalRecord {
    ApprovalRecord {
        request: ApprovalRequest {
            id: ApprovalId::generate(),
            requester: Requester::Plugin {
                id: "child:1".into(),
            },
            workspace_id: None,
            surface_id: None,
            title: "t".into(),
            body: None,
            choices: vec![],
            default_choice: None,
            timeout_ms: None,
            severity: Severity::Warn,
            created_at: 0,
            metadata: json!({
                "kind": "capability_elevation",
                "agent_id": "child:1",
                "permission": "fs.write",
                "grant_ttl_secs": 3600u64,
            }),
            host_elevation: Some(tasty_approval::HostElevation {
                agent_id: "child:1".into(),
                permission: "fs.write".into(),
                grant_ttl_secs: Some(3600),
            }),
        },
        state: ApprovalState::Pending,
        history: vec![],
    }
}

#[test]
fn approve_yields_the_host_ttl() {
    let rec = elevation_record();
    let (aid, perm, ttl) = elevation_grant_decision(&rec, "approve").expect("decision");
    assert_eq!(aid, "child:1");
    assert_eq!(perm, "fs.write");
    assert_eq!(ttl, Some(3_600_000));
}

#[test]
fn approve_permanently_yields_no_ttl() {
    let rec = elevation_record();
    let (_, _, ttl) = elevation_grant_decision(&rec, "approve_permanently").expect("decision");
    assert_eq!(ttl, None);
}

#[test]
fn deny_yields_no_grant() {
    let rec = elevation_record();
    assert!(elevation_grant_decision(&rec, "deny").is_none());
}

/// metadata 가 권한 상승과 같아도 host 표지가 없으면 grant 하지 않는다.
#[test]
fn elevation_metadata_without_the_host_marker_is_skipped() {
    let mut rec = elevation_record();
    rec.request.host_elevation = None;
    assert!(elevation_grant_decision(&rec, "approve").is_none());
    assert!(elevation_grant_decision(&rec, "approve_permanently").is_none());
}

/// grant 대상은 host 표지에서만 읽는다. metadata 를 바꿔도 대상이 바뀌지 않는다.
#[test]
fn the_grant_target_ignores_metadata() {
    let mut rec = elevation_record();
    rec.request.metadata = json!({
        "kind": "capability_elevation",
        "agent_id": "someone:else",
        "permission": "memory.secret",
    });
    let (aid, perm, _) = elevation_grant_decision(&rec, "approve").expect("decision");
    assert_eq!((aid.as_str(), perm.as_str()), ("child:1", "fs.write"));
}

#[test]
fn approve_without_a_host_ttl_is_indefinite() {
    let mut rec = elevation_record();
    if let Some(e) = rec.request.host_elevation.as_mut() {
        e.grant_ttl_secs = None;
    }
    let (_, _, ttl) = elevation_grant_decision(&rec, "approve").expect("decision");
    assert_eq!(ttl, None);
}

/// 공통 권한 요청 오류에 조회 가능한 approval_id와 대상 권한·메서드가 포함된다.
#[test]
fn the_elevation_envelope_carries_what_the_agent_needs_to_recover() {
    let rec = elevation_record();
    let data = elevation_error_data(&rec, "fs.write", "file.write");

    assert_eq!(data["kind"], "capability_elevation");
    assert_eq!(data["permission"], "fs.write");
    assert_eq!(data["method"], "file.write");
    assert_eq!(
        data["approval_id"],
        serde_json::to_value(&rec.request.id).unwrap(),
        "승인 요청 기록의 ID가 응답에 포함되어야 한다"
    );
}

/// 승인 레코드의 workspace, 엔진의 workspace ID들, 승인 알림의 소속(GUI 빌드만 알림이 생긴다).
fn requested_workspace(
    params: Value,
    active: usize,
) -> (
    Option<u64>,
    Vec<u32>,
    Option<crate::app::command::NotificationBelonging>,
) {
    let _home = crate::test_support::TastyHomeGuard::new();
    let mut core = crate::adapters::ipc::handler::cli_entry_tests::test_core();
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let mut events = vec![E::CategoryCreated {
        id: 0,
        name: "normal".into(),
        index: 0,
    }];
    for id in 1..=2 {
        events.push(E::WorkspaceCreated {
            id,
            name: format!("workspace {id}"),
            category: 0,
            index: (id - 1) as usize,
            pane: id,
        });
        events.push(E::TabCreated {
            id,
            pane: id,
            index: 0,
            name: "terminal".into(),
            surface: SurfaceSpec {
                id,
                kind: "terminal".into(),
                data: None,
            },
        });
    }
    let (mut state, mut engine_session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    let mut engine = engine_session.borrow_mut();
    let ids: Vec<u32> = engine.workspaces().into_iter().map(|w| w.id).collect();
    state.set_active_workspace_index(&engine, active);
    let mut params = params;
    if params.get("surface_id").and_then(Value::as_str) == Some("ws1") {
        params["surface_id"] = json!(
            engine
                .workspace_at(1)
                .expect("workspace index is valid")
                .all_surface_ids()[0]
        );
    }
    params["title"] = json!("t");
    let mut scope = crate::ipc::request_scope::RequestScope::capture(
        &state,
        engine.core,
        #[cfg(feature = "gui")]
        None,
    );
    let res = handle_request(
        &mut core,
        &mut scope,
        &mut engine,
        &CallerContext::local(),
        json!(1),
        &params,
    );
    assert!(res.error.is_none(), "성공해야 한다: {:?}", res.error);
    let result = res.result.expect("result");
    scope.finish().apply(&mut state, engine.core);
    let belongings: Vec<_> = state
        .pending_intents
        .iter()
        .filter_map(|intent| match &intent.body {
            crate::intent::Intent::Domain(
                crate::app::command::DomainIntent::PushNotification { belonging, .. },
            ) => Some(*belonging),
            _ => None,
        })
        .collect();
    assert!(belongings.len() <= 1, "{belongings:?}");
    #[cfg(not(feature = "gui"))]
    assert!(
        belongings.is_empty(),
        "headless 빌드는 승인 알림을 만들지 않는다"
    );
    (
        result["record"]["request"]["workspace_id"].as_u64(),
        ids,
        belongings.first().copied(),
    )
}

/// GUI 빌드에서 승인 알림이 기대한 소속으로 만들어졌는지 본다. headless 빌드는 알림이 없다.
fn assert_belonging(
    actual: Option<crate::app::command::NotificationBelonging>,
    expected: crate::app::command::NotificationBelonging,
) {
    let expected = cfg!(feature = "gui").then_some(expected);
    assert_eq!(actual, expected);
}

/// surface가 지정되면 사용자의 활성 workspace 대신 그 surface 소속을 사용한다(docs/design/policies/focus.md).
#[test]
fn a_named_surface_decides_the_workspace_whatever_the_user_is_viewing() {
    for active in [0, 1] {
        let (ws, ids, belonging) = requested_workspace(json!({ "surface_id": "ws1" }), active);
        assert_eq!(
            ws,
            Some(u64::from(ids[1])),
            "활성 {active} 에서 surface 의 워크스페이스가 아닌 곳에 귀속됐다"
        );
        assert_belonging(
            belonging,
            crate::app::command::NotificationBelonging::Workspace,
        );
    }
}

#[test]
fn an_explicit_workspace_wins_over_the_surface() {
    let (ws, ids, belonging) =
        requested_workspace(json!({ "surface_id": "ws1", "workspace_id": 999 }), 1);
    assert_eq!(ws, Some(999), "명시 workspace_id 를 무시했다 (ids {ids:?})");
    assert_belonging(
        belonging,
        crate::app::command::NotificationBelonging::Workspace,
    );
}

/// 대상이 없는 요청의 활성 workspace 기본값은 호환을 위해 유지한다.
#[test]
fn without_a_target_the_active_workspace_is_kept_for_compatibility() {
    for active in [0, 1] {
        let (ws, ids, belonging) = requested_workspace(json!({}), active);
        assert_eq!(ws, Some(u64::from(ids[active])));
        // 활성 workspace 기본값으로 놓인 승인의 알림은 그 workspace에 속하지 않는다.
        assert_belonging(
            belonging,
            crate::app::command::NotificationBelonging::Placed,
        );
    }
}
