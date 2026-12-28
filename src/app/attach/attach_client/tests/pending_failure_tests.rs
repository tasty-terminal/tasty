//! 설치하지 못한 mirror 의 실패가 실제 `fail_pending_mirror` 를 지나 행 상태가 되는 것을 잰다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use super::*;
use crate::app::attach::attach_client::tests::test_session;
use std::collections::HashMap;
use tasty_model::RemoteBinding;
use tasty_remote::client_session::SessionState;
use tasty_remote::refusal::RowNoticeKind;
use winit::event_loop::EventLoop;

const ROW: u32 = 7;
const CHAIN: &str = "workspace attach rejected: mirror_workspace";

fn app_on(event_loop: &EventLoop<crate::AppEvent>) -> App {
    crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy())
}

fn event_loop() -> EventLoop<crate::AppEvent> {
    crate::x11_test_loop::x11_event_loop()
}

fn binding() -> RemoteBinding {
    RemoteBinding {
        profile: "rv".to_string(),
        remote_workspace: 3,
    }
}

fn target() -> PendingMirrorInstall {
    let (_, engine) = crate::state::tests::test_state();
    PendingMirrorInstall {
        engine: engine.id,
        row: Some(ROW),
        window: None,
        view: None,
        selection: None,
        activate: false,
        binding: Some(binding()),
        row_token: None,
        reconnect: None,
        resync: false,
        run: None,
        user: false,
        user_connect: false,
        explicit: false,
        manual: None,
        profile: Some("rv".to_string()),
        remote_workspace: Some(3),
        resolve_attempt: None,
        graph_surface: None,
        endpoint_port: None,
        sent_resume: None,
        tutorial: None,
    }
}

/// Given 저장 행의 첫 연결, When 서버가 mirror 체인으로 거절하면, Then 행 안내는 MirrorChain 이다.
#[test]
fn a_first_connect_refused_as_a_chain_notes_mirror_chain() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_first_connect_refused_as_a_chain_notes_mirror_chain",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let target = target();
    app.fail_pending_mirror(ConnectionTicket(1), &target, CHAIN.to_string());
    let notice = app
        .remote
        .refusals
        .notice(ROW)
        .expect("a notice for the row");
    assert_eq!(notice.kind, RowNoticeKind::MirrorChain);
}

/// Given 재연결 중인 저장 행, When 재연결이 mirror 체인으로 거절되면, Then 백오프 없이 바로 끊긴 행이 된다.
#[test]
fn a_reconnect_refused_as_a_chain_disconnects_at_once() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_reconnect_refused_as_a_chain_disconnects_at_once",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let mut session = test_session(ROW, HashMap::new());
    session.state.saved_row = Some(ROW);
    session.state.phase = SessionState::Reconnecting;
    let epoch = session.transport.frame_tx.epoch();
    app.remote.sessions.push(session);
    let target = PendingMirrorInstall {
        reconnect: Some((ROW, epoch)),
        ..target()
    };
    app.fail_pending_mirror(ConnectionTicket(1), &target, CHAIN.to_string());
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert!(slot.given_up, "the chain refusal ends the reconnect");
    assert_eq!(slot.attempts, 0, "no backoff attempt is counted");
}

/// Given 저장 행의 연결 대기, When handshake가 상대를 이 인스턴스 자신으로 판정해 실패하면, Then
/// `remote.refusals`에 그 시도의 SSH 너머 거절이 남는다(큐에 넣은 끝점이 SSH 경로). 체인 거절은 기록을
/// 남기지 않는 것이 대조다.
#[test]
fn a_self_attach_failure_is_recorded_as_a_refusal_over_ssh() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_self_attach_failure_is_recorded_as_a_refusal_over_ssh",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let target = PendingMirrorInstall {
        graph_surface: None,
        endpoint_port: Some(tasty_remote::transport::SSH_ENDPOINT_PORT),
        ..target()
    };
    let itself = anyhow::anyhow!("the peer is this instance");
    let self_error = tasty_remote::transport::self_attach_message(&itself);
    let mut attempts = Vec::new();
    for (ticket, error) in [(1, self_error.as_str()), (2, CHAIN)] {
        let token = app
            .remote
            .begin_attempt(Some(ROW), Some(binding()))
            .expect("an attempt");
        attempts.push(token.id());
        app.remote.hold_connecting(ConnectionTicket(ticket), token);
        app.fail_pending_mirror(ConnectionTicket(ticket), &target, error.to_string());
    }
    let recorded: Vec<_> = app.remote.refusals.recent().cloned().collect();
    assert_eq!(
        recorded,
        vec![tasty_remote::refusal::AttachRefusal {
            attempt: attempts[0],
            row_workspace: Some(ROW),
            remote_workspace: 3,
            port: tasty_remote::transport::SSH_ENDPOINT_PORT,
            via_ssh: true,
            reconnect: false,
        }]
    );
}

/// Given 재연결 중인 저장 행, When 연결 대기가 handshake 일시 거절(busy)로 실패하면 백오프로 다시 걸고,
/// 이어서 영구 거절(틀린 토큰)로 실패하면, Then 문구로 평탄화된 뒤에도 라이브러리 분류대로 백오프 없이
/// 바로 끊긴 행이 된다.
#[test]
fn a_reconnect_keeps_the_handshake_retry_class_through_the_queue() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_reconnect_keeps_the_handshake_retry_class_through_the_queue",
    ) {
        return;
    }
    use tasty_ipc::remote_link::{HandshakeError, LinkError, RejectReason};
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let mut session = test_session(ROW, HashMap::new());
    session.state.saved_row = Some(ROW);
    session.state.phase = SessionState::Reconnecting;
    let epoch = session.transport.frame_tx.epoch();
    app.remote.sessions.push(session);
    let target = PendingMirrorInstall {
        reconnect: Some((ROW, epoch)),
        ..target()
    };
    let refused = |reason| {
        anyhow::Error::new(LinkError::from(HandshakeError::Rejected {
            reason,
            error: String::new(),
            ext: None,
        }))
    };
    let fail = |app: &mut App, ticket: u64, error: anyhow::Error| {
        let token = app
            .remote
            .begin_attempt(Some(ROW), Some(binding()))
            .expect("an attempt");
        let ticket = ConnectionTicket(ticket);
        app.remote.hold_failed(ticket, token, error);
        let message = app.remote.connection_error(ticket).expect("a failure");
        app.fail_pending_mirror(ticket, &target, message);
    };

    fail(&mut app, 1, refused(RejectReason::Busy));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting,
        "a busy peer is tried again"
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert_eq!(
        slot.attempts, 1,
        "the busy refusal counts one backoff attempt"
    );
    assert!(!slot.given_up);

    fail(&mut app, 2, refused(RejectReason::TokenInvalid));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert!(slot.given_up, "the invalid token ends the reconnect");
    assert_eq!(slot.attempts, 1, "no backoff attempt is added");
}

/// Given 재연결 중인 저장 행, When 연결 대기가 handshake 일시 거절(busy)로 실패하고 상대가 보낸 거절
/// 설명에 서버의 workspace 거절 문구("workspace attach rejected: already_attached")가 들어 있으면, Then
/// 행은 그 문구가 아니라 라이브러리 분류대로 백오프로 다시 걸고 점유 안내를 남기지 않는다.
#[test]
fn a_passing_refusal_is_not_read_from_the_peer_text() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_passing_refusal_is_not_read_from_the_peer_text",
    ) {
        return;
    }
    use tasty_ipc::remote_link::{HandshakeError, LinkError, RejectReason};
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let mut session = test_session(ROW, HashMap::new());
    session.state.saved_row = Some(ROW);
    session.state.phase = SessionState::Reconnecting;
    let epoch = session.transport.frame_tx.epoch();
    app.remote.sessions.push(session);
    let target = PendingMirrorInstall {
        reconnect: Some((ROW, epoch)),
        ..target()
    };
    let busy = anyhow::Error::new(LinkError::from(HandshakeError::Rejected {
        reason: RejectReason::Busy,
        error: "workspace attach rejected: already_attached".to_string(),
        ext: None,
    }));
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .expect("an attempt");
    let ticket = ConnectionTicket(1);
    app.remote.hold_failed(ticket, token, busy);
    let message = app.remote.connection_error(ticket).expect("a failure");
    assert!(
        message.contains("workspace attach rejected: already_attached"),
        "the peer text reaches the message: {message}"
    );
    app.fail_pending_mirror(ticket, &target, message);
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting,
        "a busy peer is tried again"
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert_eq!(slot.attempts, 1);
    assert!(!slot.given_up);
    assert!(
        app.remote.refusals.notice(ROW).is_none(),
        "no occupied notice"
    );
}

/// Given 팝업이 넘겨받은 형상 없는 저장 행의 첫 연결(목록을 받은 상대와 대조한다), When 연결 대기가 handshake
/// 상대가 목록의 상대와 달라(`TargetChanged`) 실패하면, Then 행 안내 이유는 대상 변경(IPC `data.reason`
/// 이름 `target_changed`)이고 행은 사용자가 다시 옮길 때까지 다시 시도하지 않는다.
#[test]
fn a_taken_over_row_refused_for_a_changed_target_names_the_target_change() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_taken_over_row_refused_for_a_changed_target_names_the_target_change",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_on(&event_loop);
    let target = target();
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .expect("an attempt");
    let ticket = ConnectionTicket(1);
    app.remote.hold_failed(
        ticket,
        token,
        anyhow::Error::new(tasty_remote::transport::TargetChanged).context("attach handshake"),
    );
    let message = app.remote.connection_error(ticket).expect("a failure");
    app.fail_pending_mirror(ticket, &target, message);
    let notice = app
        .remote
        .refusals
        .notice(ROW)
        .expect("a notice for the row");
    // 행 팝업 문장은 `adapters::ui::sidebar::remote_row`의 시험이 이 이유로 잰다.
    assert_eq!(
        serde_json::to_value(notice.kind).expect("a reason name"),
        "target_changed",
        "{:?}",
        notice.kind
    );
    assert!(app.remote.pending_reactivation.contains(&ROW));
}
