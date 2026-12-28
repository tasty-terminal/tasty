use super::*;
use crate::app::attach::attach_client::pending::PendingMirrorInstall;
use crate::app::attach::attach_client::tests::test_session;
use std::collections::HashMap;
use tasty_remote::outbound::Remote;
use tasty_remote::pending_connection::ConnectionTicket;

fn mirror(
    engine: crate::runtime::engine::engine_session::EngineId,
    reconnect: Option<(u32, tasty_remote::connection::ConnectionEpoch)>,
) -> PendingMirrorInstall {
    PendingMirrorInstall {
        engine,
        row: Some(5),
        window: None,
        view: None,
        selection: None,
        activate: false,
        binding: None,
        row_token: None,
        reconnect,
        resync: false,
        run: None,
        user: false,
        user_connect: false,
        explicit: false,
        manual: None,
        profile: None,
        remote_workspace: None,
        resolve_attempt: None,
        graph_surface: None,
        tutorial: None,
        endpoint_port: None,
        sent_resume: None,
    }
}

/// 연결이 살아 있고 서버가 기능을 알린 mirror에서만 닫기를 보낸다. 기다리는 닫기나 닫힌 연결은 다시 보내지 않는다.
#[test]
fn a_close_is_sent_only_over_a_live_capable_idle_connection() {
    let mut session = test_session(1, HashMap::from([(10, 100)]));
    assert_eq!(refusal_of(&session), None);

    session.transport.workspace_close = false;
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Unsupported));
    session.transport.workspace_close = true;

    session.state.workspace_close = WorkspaceClose::Pending(4);
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Pending));
    session.state.workspace_close = WorkspaceClose::Unanswered(4);
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Pending));
    assert_eq!(send_refusal(&session), Some(CloseRefusal::Pending));
    session.state.workspace_close = WorkspaceClose::Closed;
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Pending));
    session.state.workspace_close = WorkspaceClose::Idle;

    session.state.phase = SessionState::Reconnecting;
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Reconnecting));
    session.state.phase = SessionState::Connected;
    session.transport.frame_tx.retire();
    assert_eq!(refusal_of(&session), Some(CloseRefusal::Reconnecting));
}

/// 기다리던 op의 성공 회신만 닫힘으로 바꾼다. 다른 op의 회신이나 실패는 mirror를 닫지 않는다.
#[test]
fn only_the_awaited_success_marks_the_mirror_closed() {
    let mut close = WorkspaceClose::Pending(3);
    close.settle(2, true);
    assert_eq!(close, WorkspaceClose::Pending(3));
    close.settle(3, false);
    assert_eq!(close, WorkspaceClose::Idle);

    let mut close = WorkspaceClose::Pending(3);
    close.settle(3, true);
    assert_eq!(close, WorkspaceClose::Closed);

    let mut idle = WorkspaceClose::Idle;
    idle.settle(3, true);
    assert_eq!(idle, WorkspaceClose::Idle);

    // 결과 불명을 알린 뒤 늦게 적용되는 그 op의 회신도 같다.
    let mut told = WorkspaceClose::Unanswered(3);
    told.settle(2, true);
    assert_eq!(told, WorkspaceClose::Unanswered(3));
    told.settle(3, true);
    assert_eq!(told, WorkspaceClose::Closed);
    let mut told = WorkspaceClose::Unanswered(3);
    told.settle(3, false);
    assert_eq!(told, WorkspaceClose::Idle);
}

/// 결과 불명 안내는 회신을 기다리던 요청마다 한 번이다. 알린 기록은 그 요청의 op를 유지한다.
#[test]
fn an_unknown_close_is_told_once_per_request() {
    let mut session = test_session(1, HashMap::from([(10, 100)]));
    for close in [WorkspaceClose::Idle, WorkspaceClose::Closed] {
        session.state.workspace_close = close;
        assert!(!take_unknown_close_notice(&mut session));
        assert_eq!(session.state.workspace_close, close);
    }
    session.state.workspace_close = WorkspaceClose::Pending(4);
    assert!(take_unknown_close_notice(&mut session));
    assert_eq!(session.state.workspace_close, WorkspaceClose::Unanswered(4));
    assert!(!take_unknown_close_notice(&mut session), "told once");
    assert_eq!(session.state.workspace_close, WorkspaceClose::Unanswered(4));
}

/// 연결 끊기는 그 mirror의 재연결 endpoint·connection 시도만 취소하고 다른 mirror의 시도는 남긴다.
#[test]
fn disconnect_cancels_only_that_mirrors_reconnect_attempts() {
    let (_, engine) = crate::state::tests::test_state();
    let mut remote = Remote::new();
    let mut attempts = MirrorAttempts::default();
    let (sender, _queue) = tasty_remote::connection::channel();
    let (other_sender, _other_queue) = tasty_remote::connection::channel();

    let own = remote.begin_attempt(Some(5), None).unwrap();
    attempts.register_endpoint(own.clone(), mirror(engine.id, Some((20, sender.epoch()))));
    let other = remote.begin_attempt(Some(6), None).unwrap();
    attempts.register_endpoint(
        other.clone(),
        mirror(engine.id, Some((21, other_sender.epoch()))),
    );
    attempts.register_connection(
        ConnectionTicket(1),
        mirror(engine.id, Some((20, sender.epoch()))),
    );
    attempts.register_connection(
        ConnectionTicket(2),
        mirror(engine.id, Some((21, other_sender.epoch()))),
    );

    assert_eq!(cancel_mirror_attempts(&mut attempts, &mut remote, 20), 2);
    assert!(!own.is_active());
    assert!(other.is_active());
    assert!(!reconnect_pending(&attempts, 20, &sender.epoch()));
    assert!(reconnect_pending(&attempts, 21, &other_sender.epoch()));
    let endpoints = attempts.endpoint_snapshot();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(
        endpoints[0].1.reconnect.as_ref().map(|(id, _)| *id),
        Some(21)
    );

    assert_eq!(cancel_mirror_attempts(&mut attempts, &mut remote, 20), 0);
    remote.finish_attempt(&other);
}

fn saved_row_workspace(id: u32, saved: bool) -> tasty_model::Workspace {
    let mut workspace = tasty_model::Workspace::new_with_terminal_marker(
        id,
        "remote".into(),
        id + 1,
        id + 2,
        id + 3,
    );
    workspace.mirror = true;
    if saved {
        workspace.remote_row = Some(tasty_model::RemoteBinding {
            profile: "host".into(),
            remote_workspace: 4,
        });
    }
    workspace
}

/// 저장 행과 에이전트 mirror의 workspace ID. 시험 엔진의 로컬 workspace·pane·tab·surface는 모두 같은 ID 하나를 쓰고,
/// 그 값은 같은 시험 바이너리의 다른 시험이 fixture를 몇 번 불렀는지에 따라 달라진다. 고정 ID는 그 값과 겹치면
/// 조회가 로컬 항목으로 풀리므로, 두 mirror의 ID 네 개씩(`saved_row_workspace`)이 로컬 ID와 겹치지 않게 그 값에서 띄운다.
fn mirror_ids_beside_local(
    session: &crate::runtime::engine::engine_session::EngineSession,
) -> (u32, u32) {
    let local = session.core_state.local_workspaces()[0].id;
    (local + 100, local + 200)
}

/// 저장된 원격 행을 비우는 사용자 닫기만 확인 대상이다. 마지막 탭·pane·surface 닫기는 그 한 줄을 더한다.
#[test]
fn closing_what_empties_a_saved_row_asks_and_a_partial_close_does_not() {
    use crate::app::command::DomainIntent as D;
    let (_, mut session) = crate::state::tests::test_state();
    let (row, agent) = mirror_ids_beside_local(&session);
    session
        .core_state
        .push_mirror_workspace(saved_row_workspace(row, true));
    session
        .core_state
        .push_mirror_workspace(saved_row_workspace(agent, false));
    let core = &session.core_state;
    let ask = |intent: D| saved_row_close(core, &intent);
    let closed = |last| Some(SavedRowClose { row, last });
    assert_eq!(ask(D::CloseWorkspace { workspace_id: row }), closed(false));
    assert_eq!(ask(D::ClosePane { pane_id: row + 1 }), closed(true));
    assert_eq!(ask(D::CloseTab { tab_id: row + 2 }), closed(true));
    assert_eq!(
        ask(D::CloseSurface {
            surface_id: row + 3,
            presentation: None,
        }),
        closed(true)
    );
    // 에이전트 mirror와 로컬 workspace는 묻지 않는다.
    assert_eq!(
        ask(D::CloseWorkspace {
            workspace_id: agent
        }),
        None
    );
    let local = core.local_workspaces()[0].id;
    assert_eq!(
        ask(D::CloseWorkspace {
            workspace_id: local
        }),
        None
    );
}

/// 탭이 둘인 저장 행에서 한 탭을 닫는 것은 workspace를 비우지 않아 묻지 않는다.
#[test]
fn closing_one_of_two_tabs_of_a_saved_row_does_not_ask() {
    use crate::app::command::DomainIntent as D;
    let (_, mut session) = crate::state::tests::test_state();
    let (row, _) = mirror_ids_beside_local(&session);
    let mut workspace = saved_row_workspace(row, true);
    let extra = tasty_model::Pane::new_with_terminal_marker(1, row + 12, row + 13);
    let tab = extra.tabs.into_iter().next().expect("one tab");
    workspace
        .pane_layout_mut()
        .find_pane_mut(row + 1)
        .expect("the row's pane")
        .tabs
        .push(tab);
    session.core_state.push_mirror_workspace(workspace);
    assert_eq!(
        saved_row_close(&session.core_state, &D::CloseTab { tab_id: row + 2 }),
        None
    );
}

/// 화면이 바로 보내는 mirror 요청은 저장 행의 마지막 surface 닫기만 묻는다. 마지막 탭·pane 닫기는 서버가
/// 적용하지 않아 묻지 않고, 에이전트 mirror와 surface가 남는 닫기도 묻지 않는다.
#[test]
fn a_forwarded_close_asks_only_for_the_last_surface_of_a_saved_row() {
    let (_, mut session) = crate::state::tests::test_state();
    let (row, agent) = mirror_ids_beside_local(&session);
    session
        .core_state
        .push_mirror_workspace(saved_row_workspace(row, true));
    session
        .core_state
        .push_mirror_workspace(saved_row_workspace(agent, false));
    let core = &session.core_state;
    let ask = |op: StructuralOp| forwarded_saved_row_close(core, &op);
    assert_eq!(
        ask(StructuralOp::CloseSurface {
            surface_id: row + 3
        }),
        Some(SavedRowClose { row, last: true })
    );
    for op in [
        StructuralOp::CloseTab {
            anchor_surface_id: row + 3,
        },
        StructuralOp::ClosePane {
            anchor_surface_id: row + 3,
        },
        StructuralOp::CloseWorkspace {
            anchor_surface_id: row + 3,
        },
        StructuralOp::CloseSurface {
            surface_id: agent + 3,
        },
    ] {
        assert_eq!(ask(op.clone()), None, "{op:?}");
    }

    let (_, mut session) = crate::state::tests::test_state();
    let (row, _) = mirror_ids_beside_local(&session);
    let mut workspace = saved_row_workspace(row, true);
    let extra = tasty_model::Pane::new_with_terminal_marker(1, row + 12, row + 13);
    let tab = extra.tabs.into_iter().next().expect("one tab");
    workspace
        .pane_layout_mut()
        .find_pane_mut(row + 1)
        .expect("the row's pane")
        .tabs
        .push(tab);
    session.core_state.push_mirror_workspace(workspace);
    assert_eq!(
        forwarded_saved_row_close(
            &session.core_state,
            &StructuralOp::CloseSurface {
                surface_id: row + 3
            }
        ),
        None,
        "a surface close that leaves another tab does not ask"
    );
}

/// 시험 보조: 이 workspace·epoch를 재연결 대상으로 삼은 설치 대기가 등록돼 있는지.
fn reconnect_pending(
    attempts: &MirrorAttempts,
    workspace: u32,
    epoch: &tasty_remote::connection::ConnectionEpoch,
) -> bool {
    attempts.connection_snapshot().iter().any(|(_, target)| {
        target
            .reconnect
            .as_ref()
            .is_some_and(|(id, pending)| *id == workspace && epoch.same(pending))
    })
}
