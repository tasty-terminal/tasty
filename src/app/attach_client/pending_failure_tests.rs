//! 설치하지 못한 mirror 의 실패가 실제 `fail_pending_mirror` 를 지나 행 상태가 되는 것을 잰다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use super::*;
use crate::app::attach_client::tests::test_session;
use crate::model::RemoteBinding;
use std::collections::HashMap;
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
        explicit: false,
        manual: None,
        profile: Some("rv".to_string()),
        remote_workspace: Some(3),
        resolve_attempt: None,
        endpoint_port: None,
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
