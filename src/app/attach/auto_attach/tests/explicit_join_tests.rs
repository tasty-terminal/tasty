//! 진행 중인 자동 시도를 만난 명시적 연결이 서버에 명시적 요청으로 닿는지 실제 `App` 으로 잰다. 요청이 싣는
//! 직전 연결은 큐에 넣을 때의 값(`sent_resume`)이나 `attach_options` 로 본다. 새 프로세스에서 혼자
//! 돈다(`test_rig`).

use super::attach_peer::{PeerGates, serve, serve_in_home};
use super::force_detach_result_tests::{prepare_an_automatic_reconnect, reconnecting_app};
use super::force_detach_round_tests::{marked, resyncing_app, run_json, ticket_of};
use super::test_rig::{ROW, app_with_saved_row, event_loop};
use crate::app::App;
use crate::app::attach::attach_client::pending::PendingMirrorInstall;
use std::sync::mpsc::Sender;
use tasty_ipc::remote_link::ResumeClaim;
use tasty_remote::client_session::SessionState;
use tasty_remote::outbound::AttemptToken;
use tasty_remote::pending_connection::ConnectionTicket;
use tasty_remote::transport_end::EndReason;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

const LINK: ResumeClaim = ResumeClaim {
    client: 42,
    instance: 0xa,
    explicit: false,
};

/// handshake 에 답하지 않는 상대로 `ROW` 의 자동 재연결을 큐에 넣는다. 돌려준 송신단을 버리면 상대가 끝난다.
pub(super) fn queue_an_automatic_reconnect(
    app: &mut App,
    run: Option<u64>,
) -> (ConnectionTicket, Sender<()>) {
    queue_a_reconnect(app, |target| target.with_run(run))
}

/// `queue_an_automatic_reconnect` 와 같되 큐에 넣기 전에 대상을 `adjust` 로 고친다.
pub(super) fn queue_a_reconnect(
    app: &mut App,
    adjust: impl FnOnce(PendingMirrorInstall) -> PendingMirrorInstall,
) -> (ConnectionTicket, Sender<()>) {
    let (gate, handshake) = std::sync::mpsc::channel();
    let (address, _peer) = serve(
        PeerGates {
            handshake: Some(handshake),
            notice: None,
        },
        |_| {},
    );
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .expect("a reconnect target");
    let target = adjust(target);
    app.queue_direct_mirror_connection(target, address.port, 3, Some(address.record))
        .expect("queued");
    app.remote.active.insert(ROW);
    (ticket_of(app, ROW).expect("the queued connection"), gate)
}

/// 행의 하나뿐인 endpoint 시도.
pub(super) fn only_endpoint(app: &App) -> (AttemptToken, PendingMirrorInstall) {
    let mut attempts = app.state.mirror_attempts.endpoint_snapshot();
    assert_eq!(attempts.len(), 1);
    attempts.remove(0)
}

pub(super) fn begin_run() -> u64 {
    crate::request_runs::begin("remote.connect", None, serde_json::Value::Null)
}

/// 자동 연결이 버려지고, 명시적 요청으로 나갈 시도 하나가 대신했는지.
fn assert_replaced_by_an_explicit_attempt(app: &App) {
    assert_eq!(ticket_of(app, ROW), None, "the automatic connection ended");
    let (token, target) = only_endpoint(app);
    assert!(token.is_active());
    assert!(target.explicit);
    assert!(!target.resync);
    assert_eq!(
        app.attach_options(&target).resume,
        Some(ResumeClaim {
            explicit: true,
            ..LINK
        })
    );
    assert!(app.remote.active.contains(&ROW));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
}

/// 버린 연결이 이미 읽은 강제 끊김 거절이 뒤늦게 와도 행이 막히지 않고 명시적 시도가 남는지.
fn assert_a_late_refusal_changes_nothing(app: &mut App, dropped: ConnectionTicket) {
    let (token, _) = only_endpoint(app);
    app.remote.send_failure(
        dropped,
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    );
    app.collect_connection_results();
    app.apply_attach_client_output();
    assert!(!app.row_blocked(ROW));
    assert!(!marked(app));
    assert!(token.is_active());
    assert_replaced_by_an_explicit_attempt(app);
}

/// Given 직전 연결을 자동 요청으로 이은 재연결이 서버의 답을 기다릴 때, When 사용자가 그 행을 연결하면, Then 그
/// 연결을 버리고 명시적 요청을 새로 시작한다. 버린 연결의 늦은 거절은 행을 다시 막지 않는다.
#[test]
fn an_explicit_connect_replaces_a_queued_automatic_resume() {
    alone!("an_explicit_connect_replaces_a_queued_automatic_resume");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    app.remember_link(ROW, LINK);
    let (automatic, _gate) = queue_an_automatic_reconnect(&mut app, None);
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert_eq!(target.sent_resume, Some(LINK));

    app.connect_saved_row(ROW, true);

    assert_replaced_by_an_explicit_attempt(&app);
    assert!(only_endpoint(&app).1.user_connect);
    assert_eq!(
        app.remote.sessions[0].state.resize_origin,
        tasty_model::banner_kind::BannerOrigin::User
    );
    assert_a_late_refusal_changes_nothing(&mut app, automatic);
}

/// Given 같은 상황에서 자동 시도를 기다리던 run 이 있을 때, When run 을 가진 명시적 연결이 그 시도를 대신하면,
/// Then 새 run 은 새 시도가 갖고 앞의 run 도 끝나지 않고 그 행의 결과를 기다린다.
#[test]
fn a_replaced_attempt_hands_its_run_to_the_explicit_one() {
    alone!("a_replaced_attempt_hands_its_run_to_the_explicit_one");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    app.remember_link(ROW, LINK);
    let (waiting, run) = (begin_run(), begin_run());
    let (_, _gate) = queue_an_automatic_reconnect(&mut app, Some(waiting));

    app.connect_saved_row_with_run(ROW, true, Some(run));
    app.advance_row_waits();

    assert_replaced_by_an_explicit_attempt(&app);
    let target = only_endpoint(&app).1;
    assert_eq!(target.run.as_ref().map(|guard| guard.id()), Some(run));
    for run in [waiting, run] {
        assert_eq!(run_json(run)["state"], "running", "{}", run_json(run));
    }
    assert_eq!(app.row_waits.take_runs(ROW), [waiting]);
}

/// Given 손실 뒤 재동기화 연결이 직전 연결을 자동 요청으로 이을 때, When 사용자가 그 행을 연결하면, Then
/// 재동기화를 끝내고 명시적 재연결을 새로 시작한다.
#[test]
fn an_explicit_connect_replaces_a_queued_resync() {
    alone!("an_explicit_connect_replaces_a_queued_resync");
    let event_loop = event_loop();
    let home = crate::test_support::TastyHomeGuard::new();
    let (_gate, handshake) = std::sync::mpsc::channel();
    let (address, _peer) = serve_in_home(
        &home,
        PeerGates {
            handshake: Some(handshake),
            notice: None,
        },
        |_| {},
    );
    let mut app = resyncing_app(&event_loop, EndReason::Lost, address.port);
    app.remember_link(ROW, LINK);
    app.apply_attach_client_output();
    let resync = ticket_of(&app, ROW).expect("the resync queued a connection");
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert!(target.resync);
    assert_eq!(target.sent_resume, Some(LINK));

    app.connect_saved_row(ROW, true);

    assert_eq!(app.remote.sessions[0].state.resync_pending, None);
    assert_replaced_by_an_explicit_attempt(&app);
    assert_a_late_refusal_changes_nothing(&mut app, resync);
}

/// Given 아직 끝점을 해석하는 자동 시도, When 명시적 연결이 오면, Then 그 시도 하나가 명시적 출처로 이어진다.
#[test]
fn an_explicit_connect_joins_an_attempt_that_is_still_resolving() {
    alone!("an_explicit_connect_joins_an_attempt_that_is_still_resolving");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    app.remember_link(ROW, LINK);
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    let (before, target) = only_endpoint(&app);
    assert!(!target.explicit);

    app.connect_saved_row(ROW, true);

    assert_eq!(only_endpoint(&app).0.id(), before.id(), "the same attempt");
    assert_replaced_by_an_explicit_attempt(&app);
}

/// Given 이을 직전 연결 없이 나간 자동 연결이나, 서버가 이미 받아들여 설치만 남은 자동 연결, When 명시적 연결이
/// 오면, Then 그 연결을 버리지 않고 합류한다.
#[test]
fn an_explicit_connect_joins_a_connection_the_server_cannot_refuse_as_automatic() {
    alone!("an_explicit_connect_joins_a_connection_the_server_cannot_refuse_as_automatic");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    let assert_joined = |app: &App, ticket| {
        assert_eq!(ticket_of(app, ROW), Some(ticket));
        assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
        let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
        assert!(target.explicit && target.user_connect);
    };
    let (fresh, _gate) = queue_an_automatic_reconnect(&mut app, None);
    app.connect_saved_row(ROW, true);
    assert_joined(&app, fresh);

    app.abandon_row_attempts(ROW, "the test starts another connection");
    app.remember_link(ROW, LINK);
    let _socket = prepare_an_automatic_reconnect(&mut app);
    let accepted = ticket_of(&app, ROW).expect("the accepted connection");
    app.connect_saved_row(ROW, true);
    assert_joined(&app, accepted);
}

/// Given 연결이 살아 있는 행, When 명시적 연결이 와도 아무 시도도 시작하지 않으면, Then 그 연결에 명시적 출처가
/// 남지 않아, 나중에 일반 단절로 끝난 뒤의 자동 재연결은 직전 연결을 자동 요청으로 싣는다.
#[test]
fn an_explicit_connect_to_a_live_row_leaves_later_reconnects_automatic() {
    alone!("an_explicit_connect_to_a_live_row_leaves_later_reconnects_automatic");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Connected));
    app.ensure_row_token(ROW);
    app.remember_link(ROW, LINK);
    assert!(app.row_link_live(ROW));

    app.connect_saved_row(ROW, true);

    assert_eq!(app.remote.last_links.get(&ROW), Some(&LINK));
    assert!(!app.remote.active.contains(&ROW));
    crate::app::attach::attach_client::tests::settle_transport_end(
        &app.remote.sessions[0],
        EndReason::Lost,
    );
    app.apply_attach_client_output();
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    let (_, target) = only_endpoint(&app);
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(LINK));
}
