//! 다른 client가 점유해 거절된 대상에 자동으로 다시 붙지 않는지를 실제 `App` 으로 잰다. 거절은 실제
//! handshake 뒤 첫 Control 로 받는다. 새 프로세스에서 혼자 돈다(`test_rig`).

use super::FailureOrigin;
use super::attach_peer::refusing_peer_as;
use super::force_detach_result_tests::{
    ROW_B, assert_stopped, push_other_row_session_unflagged, reconnecting_app,
};
use super::force_detach_round_tests::{marked, resyncing_app, run_json, ticket_of};
use super::reconnect_window_tests::{OTHER, assert_attempt_ended, hold_attempt};
use super::test_rig::{ROW, app_with_saved_row, binding, event_loop};
use crate::app::App;
use serde_json::json;
use std::time::{Duration, Instant};
use tasty_ipc::remote_link::ResumeClaim;
use tasty_model::RemoteBinding;
use tasty_remote::client_session::SessionState;
use tasty_remote::outbound::ReconnectSlot;
use tasty_remote::pending_connection::ConnectionTicket;
use tasty_remote::refusal::RowNoticeKind;
use tasty_utils::test_wait::holds_by;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 거절하는 서버의 인스턴스와, 재시작한 다른 실행의 인스턴스.
const SERVER: &str = "0000000000000000000000000000000a";
const RESTARTED: &str = "0000000000000000000000000000000b";
/// 직전 연결의 번호.
const OWN: u32 = 42;

fn remember_own_link(app: &mut App) {
    app.remember_link(
        ROW,
        ResumeClaim {
            client: OWN,
            instance: 0xa,
            explicit: false,
        },
    );
}

/// `ROW` 의 재연결을 `server` 가 `first` 로 거절하게 하고 그 회차를 적용한다.
pub(super) fn refuse_reconnect(
    app: &mut App,
    server: &'static str,
    first: serde_json::Value,
    explicit: bool,
) {
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .expect("a reconnect target")
        .explicit_connect(explicit);
    let (address, _peer) = refusing_peer_as(server, first);
    app.queue_direct_mirror_connection(target, address.port, 3, Some(address.record))
        .expect("queued");
    app.remote.active.insert(ROW);
    let (ticket, _) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    let until = Instant::now() + Duration::from_secs(10);
    assert!(
        holds_by(until, || {
            app.remote.collect_connections();
            app.remote.connection_error(ticket).is_some()
        }),
        "the connection never failed"
    );
    app.apply_attach_client_output();
}

fn occupied(holder: serde_json::Value) -> serde_json::Value {
    json!({"event": "attach_error", "reason": "already_attached", "holder": holder})
}

fn assert_blocked(app: &App) {
    assert_stopped(app);
    assert!(app.row_blocked(ROW));
    assert!(marked(app), "the block is saved");
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
}

pub(super) fn push_row(app: &mut App, id: u32, target: RemoteBinding) {
    let mut row = tasty_model::Workspace::new_with_terminal_marker(
        id,
        "another row".to_string(),
        id + 1,
        id + 2,
        id + 3,
    );
    row.mirror = true;
    row.remote_row = Some(target);
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(row);
}

/// Given 재연결 중인 행, When 서버가 다른 client 의 점유로 거절하면, Then 그 행을 다시 고르거나 창으로
/// 돌아와도, 예약된 재시도가 돌아도 붙지 않는다. 화면 이유는 점유다.
#[test]
fn another_holder_stops_the_row_until_an_explicit_connect() {
    alone!("another_holder_stops_the_row_until_an_explicit_connect");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    remember_own_link(&mut app);
    refuse_reconnect(&mut app, SERVER, occupied(json!(43)), false);
    assert_blocked(&app);
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(RowNoticeKind::Occupied)
    );
    for previous in [None, Some(1), Some(ROW)] {
        assert_eq!(app.visible_row_connect(Some(ROW), previous), None);
        app.maybe_trigger_reconnect(Some(ROW), previous);
    }
    assert_blocked(&app);
    assert!(app.reconnect_wakeups().is_empty(), "no retry is scheduled");
}

/// Given 직전 연결 번호를 아는 행, When 거절한 점유자가 같은 서버의 그 번호면 백오프하고, 재시작한 서버의
/// 같은 번호나 번호 없는 점유면 남의 점유로 막는다.
#[test]
fn only_the_same_number_of_the_same_server_run_is_the_own_link() {
    alone!("only_the_same_number_of_the_same_server_run_is_the_own_link");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    remember_own_link(&mut app);
    refuse_reconnect(&mut app, SERVER, occupied(json!(OWN)), false);
    assert!(!app.row_blocked(ROW));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    assert_eq!(app.remote.reconnect[&ROW].attempts, 1);

    refuse_reconnect(&mut app, RESTARTED, occupied(json!(OWN)), false);
    assert_blocked(&app);

    app.forget_force_detached_row(ROW);
    assert!(!app.row_blocked(ROW));
    refuse_reconnect(&mut app, SERVER, occupied(json!(null)), true);
    assert_blocked(&app);
}

/// Given 같은 대상에 이 앱의 다른 행이 붙어 있을 때, When 그 연결의 점유로 거절되면, Then 재시도를 멈추고
/// 안내만 남긴다. 남의 점유가 아니라 대상은 막지 않는다.
#[test]
fn a_link_of_another_row_here_stops_the_row_without_blocking_the_target() {
    alone!("a_link_of_another_row_here_stops_the_row_without_blocking_the_target");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_row(&mut app, ROW_B, binding());
    app.remember_link(
        ROW_B,
        ResumeClaim {
            client: OWN,
            instance: 0xa,
            explicit: false,
        },
    );
    refuse_reconnect(&mut app, SERVER, occupied(json!(OWN)), false);
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(RowNoticeKind::Occupied)
    );
    for row in [ROW, ROW_B] {
        assert!(!app.row_blocked(row), "{row}");
    }
    assert!(!marked(&app));
    assert!(app.reconnect_wakeups().is_empty(), "no retry is scheduled");
}

/// Given 거절된 대상, When 명시적으로 연결하면 막힘이 풀리고, 그 연결이 다시 거절되면 다시 막힌다.
#[test]
fn an_explicit_connect_lifts_the_block_and_another_refusal_restores_it() {
    alone!("an_explicit_connect_lifts_the_block_and_another_refusal_restores_it");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    refuse_reconnect(&mut app, SERVER, occupied(json!(43)), false);
    assert_blocked(&app);

    app.connect_saved_row(ROW, true);
    assert!(!app.row_blocked(ROW));
    assert!(!marked(&app));
    app.abandon_row_attempts(ROW, "the test refuses this connect itself");
    app.remote.sessions[0].state.phase = SessionState::Reconnecting;
    refuse_reconnect(&mut app, SERVER, occupied(json!(43)), true);
    assert_blocked(&app);
}

/// Given 거절된 대상, Then 같은 대상의 다른 행도 막히고 다른 대상의 행은 막히지 않는다. 앱을 다시 시작해
/// 실행 중 기록이 없어도 저장 표지가 같은 답을 낸다.
#[test]
fn the_block_covers_the_target_only_and_survives_a_restart() {
    alone!("the_block_covers_the_target_only_and_survives_a_restart");
    const UNRELATED: u32 = 9_400;
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_row(&mut app, ROW_B, binding());
    push_row(
        &mut app,
        UNRELATED,
        RemoteBinding {
            remote_workspace: 4,
            ..binding()
        },
    );
    refuse_reconnect(&mut app, SERVER, occupied(json!(43)), false);
    let check = |app: &App| {
        for row in [ROW, ROW_B] {
            assert!(app.row_blocked(row), "{row}");
            assert_eq!(app.row_block_reason(row), Some("occupied"), "{row}");
        }
        assert!(!app.row_blocked(UNRELATED));
        assert_eq!(app.row_block_reason(UNRELATED), None);
    };
    check(&app);
    // 새 실행은 메모리의 보류 없이 저장 표지만 읽는다.
    app.remote.held.clear();
    app.remote.occupied_targets.clear();
    app.remote.last_links.clear();
    check(&app);
    app.hold_marked_targets();
    check(&app);
    // 한 행의 명시적 연결은 같은 대상의 다른 행을 풀지 않는다.
    app.forget_force_detached_row(ROW);
    assert!(!app.row_blocked(ROW));
    assert_eq!(app.row_block_reason(ROW_B), Some("occupied"));
}

/// Given 아직 붙은 적 없는 행, When 첫 연결이 점유로 거절되면 막고, 문구만 같은 다른 실패는 막지 않는다.
#[test]
fn a_first_connect_is_blocked_by_the_typed_refusal_only() {
    alone!("a_first_connect_is_blocked_by_the_typed_refusal_only");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.ensure_row_token(ROW);
    let text = anyhow::anyhow!("workspace attach rejected: already_attached (holder 43)");
    app.on_first_connect_failed(ROW, &binding(), &text, FailureOrigin::of(&text));
    assert!(!app.row_blocked(ROW));

    let refusal = anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
        holder: Some(43),
        server: Some(0xa),
    });
    app.on_first_connect_failed(ROW, &binding(), &refusal, FailureOrigin::of(&refusal));
    assert!(app.row_blocked(ROW));
    assert_eq!(app.visible_row_connect(Some(ROW), None), None);
}

/// Given 직전 연결을 아는 행, When 새 연결이 열린 뒤 서버의 답 없이 끊기고 다음 시도가 그 번호의 점유로
/// 거절되면, Then 자기 연결의 정리 지연이라 백오프한다.
#[test]
fn a_link_that_died_before_its_first_answer_is_still_the_own_link() {
    alone!("a_link_that_died_before_its_first_answer_is_still_the_own_link");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    remember_own_link(&mut app);
    // 모르는 첫 Control 은 거절이 아니다. 서버가 이 연결(번호 7)을 점유자로 볼 수 있다.
    refuse_reconnect(&mut app, SERVER, json!({"event": "unknown"}), false);
    assert_eq!(app.remote.last_links[&ROW].client, 7);
    refuse_reconnect(&mut app, SERVER, occupied(json!(7)), false);
    assert!(!app.row_blocked(ROW));
    assert_eq!(app.remote.reconnect[&ROW].attempts, 2);
}

/// 거절을 받는 행의 연결.
const REFUSED: ConnectionTicket = ConnectionTicket(1);

fn held_by_another() -> anyhow::Error {
    anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
        holder: Some(43),
        server: Some(0xa),
    })
}

/// `ROW` 의 거절이 처리되는 회차를 끝까지 돈다. 설치 단계가 다른 행의 시도를 이미 지나친 순서로 고정하려고 회차의
/// 목록에 `ROW` 의 시도만 남긴다. 등록된 시도는 그대로다.
fn refuse_after_the_other_row_was_passed(app: &mut App) {
    app.remote.send_failure(REFUSED, held_by_another());
    let mut intake = app.observe_round();
    assert_eq!(intake.tickets.len(), 2);
    intake.tickets.retain(|(ticket, _)| *ticket == REFUSED);
    app.finish_round(intake);
}

/// Given 같은 대상의 세션 없는 두 행이 자동으로 첫 연결 중일 때, When 한 행이 남의 점유로 거절되면, Then 결과를
/// 기다리던 다른 행의 시도도 그 자리에서 끝나고 그 run 도 끝난다. 시험 장치에는 View 가 없어 설치 단계가 첫 연결을
/// 낡은 것으로 버리므로, 거절 처리를 직접 부른다.
#[test]
fn a_refused_first_connect_ends_the_first_connect_of_another_row() {
    alone!("a_refused_first_connect_ends_the_first_connect_of_another_row");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    push_row(&mut app, ROW_B, binding());
    let run = super::explicit_join_tests::begin_run();
    hold_attempt(&mut app, ROW, REFUSED, |target| target);
    let other = hold_attempt(&mut app, ROW_B, OTHER, |target| target.with_run(Some(run)));
    app.remote.send_failure(REFUSED, held_by_another());
    app.remote.collect_connections();
    let error = app.remote.connection_error(REFUSED).expect("the refusal");
    let snapshot = app.state.mirror_attempts.connection_snapshot();
    let (_, target) = snapshot
        .iter()
        .find(|(ticket, _)| *ticket == REFUSED)
        .expect("the refused attempt");

    app.fail_pending_mirror(REFUSED, target, error);

    assert_attempt_ended(&app, ROW_B, &other);
    assert_eq!(run_json(run)["state"], "cancelled", "{}", run_json(run));
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    for row in [ROW, ROW_B] {
        assert_eq!(app.row_block_reason(row), Some("occupied"), "{row}");
        assert_eq!(app.visible_row_connect(Some(row), Some(1)), None, "{row}");
    }
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(RowNoticeKind::Occupied)
    );
}

/// Given 같은 대상의 다른 행이 자동으로 연결 중이고 설치 단계가 그 시도를 이미 지나쳤을 때, When 같은 회차에 이 행이
/// 남의 점유로 거절되면, Then 그 회차 안에서 다른 행의 시도도 끝난다. 다른 행이 첫 연결이든 재연결이든 같다.
#[test]
fn a_refusal_ends_the_attempt_the_install_stage_already_passed() {
    alone!("a_refusal_ends_the_attempt_the_install_stage_already_passed");
    let event_loop = event_loop();
    // 앞의 `App` 이 저장한 표지를 읽지 않게 먼저 모두 만든다. `App` 은 커서 힙에 둔다.
    let apps: Vec<_> = (0..2)
        .map(|_| Box::new(reconnecting_app(&event_loop)))
        .collect();
    for (mut app, reconnecting) in apps.into_iter().zip([false, true]) {
        if reconnecting {
            push_other_row_session_unflagged(&mut app, SessionState::Reconnecting);
            app.remote.reconnect.insert(ROW_B, ReconnectSlot::new());
        } else {
            push_row(&mut app, ROW_B, binding());
        }
        hold_attempt(&mut app, ROW, REFUSED, |target| target);
        let other = hold_attempt(&mut app, ROW_B, OTHER, |target| target);

        refuse_after_the_other_row_was_passed(&mut app);

        assert_blocked(&app);
        assert_attempt_ended(&app, ROW_B, &other);
        assert!(app.reconnect_wakeups().is_empty(), "no retry is scheduled");
        if reconnecting {
            assert_eq!(
                app.remote.sessions[1].state.phase,
                SessionState::Disconnected
            );
            assert!(app.remote.reconnect[&ROW_B].given_up);
        }
    }
}

/// Given 같은 대상의 다른 행이 다음 재연결을 예약만 해 둔 때, When 이 행이 남의 점유로 거절되면, Then 그 예약도 그
/// 자리에서 끝난다.
#[test]
fn a_refusal_ends_the_scheduled_reconnect_of_another_row() {
    alone!("a_refusal_ends_the_scheduled_reconnect_of_another_row");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_other_row_session_unflagged(&mut app, SessionState::Reconnecting);
    app.remote.reconnect.insert(ROW_B, ReconnectSlot::new());
    assert!(!app.remote.active.contains(&ROW_B));

    app.on_reconnect_attempt_failed(ROW, &held_by_another());

    assert_blocked(&app);
    assert_eq!(
        app.remote.sessions[1].state.phase,
        SessionState::Disconnected
    );
    assert!(app.reconnect_wakeups().is_empty(), "no retry is scheduled");
}

/// Given 같은 대상의 다른 행이 사용자가 요청한 연결을 기다릴 때, When 이 행이 남의 점유로 거절되면, Then 그 연결은
/// 그대로 이어진다. 다른 대상의 자동 연결도 남는다.
#[test]
fn a_refusal_keeps_the_attempt_the_user_asked_for() {
    alone!("a_refusal_keeps_the_attempt_the_user_asked_for");
    const UNRELATED: u32 = 9_400;
    type Adjust = fn(
        crate::app::attach::attach_client::pending::PendingMirrorInstall,
    ) -> crate::app::attach::attach_client::pending::PendingMirrorInstall;
    let event_loop = event_loop();
    let by_user: [Adjust; 2] = [
        |target| target.explicit_connect(true),
        |mut target| {
            target.user = true;
            target
        },
    ];
    // 앞의 `App` 이 저장한 표지를 읽지 않게 먼저 모두 만든다. `App` 은 커서 힙에 둔다.
    let apps: Vec<_> = (0..2)
        .map(|_| Box::new(reconnecting_app(&event_loop)))
        .collect();
    for (mut app, adjust) in apps.into_iter().zip(by_user) {
        push_row(&mut app, ROW_B, binding());
        let elsewhere = RemoteBinding {
            remote_workspace: 4,
            ..binding()
        };
        push_row(&mut app, UNRELATED, elsewhere.clone());
        let chosen = hold_attempt(&mut app, ROW_B, OTHER, adjust);
        let unrelated = hold_attempt(&mut app, UNRELATED, ConnectionTicket(3), |mut target| {
            target.binding = Some(elsewhere);
            target
        });

        app.on_reconnect_attempt_failed(ROW, &held_by_another());

        assert!(app.row_blocked(ROW));
        for (row, ticket, token) in [
            (ROW_B, OTHER, chosen),
            (UNRELATED, ConnectionTicket(3), unrelated),
        ] {
            assert_eq!(ticket_of(&app, row), Some(ticket), "{row}");
            assert!(token.is_active(), "{row}");
            assert!(app.remote.active.contains(&row), "{row}");
        }
    }
}

/// Given 손실 뒤 자동으로 재동기화 연결 중인 행, When 같은 회차에 같은 대상의 다른 행이 남의 점유로 거절되면, Then
/// 재동기화 연결도 거두고 그 회차의 처리 단계가 행을 멈춘다.
#[test]
fn a_refusal_ends_the_queued_resync_of_another_row() {
    alone!("a_refusal_ends_the_queued_resync_of_another_row");
    let event_loop = event_loop();
    let home = crate::test_support::TastyHomeGuard::new();
    let (_gate, handshake) = std::sync::mpsc::channel();
    let (address, _peer) = super::attach_peer::serve_in_home(
        &home,
        super::attach_peer::PeerGates {
            handshake: Some(handshake),
            notice: None,
        },
        |_| {},
    );
    let mut app = resyncing_app(
        &event_loop,
        tasty_remote::transport_end::EndReason::Lost,
        address.port,
    );
    push_row(&mut app, ROW_B, binding());
    app.apply_attach_client_output();
    let (ticket, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert!(target.resync);
    let token = app.remote.connection_token(ticket).expect("the attempt");

    let intake = app.observe_round();
    let refusal = held_by_another();
    app.on_first_connect_failed(ROW_B, &binding(), &refusal, FailureOrigin::of(&refusal));
    assert_eq!(ticket_of(&app, ROW), None);
    assert!(!token.is_active());
    app.finish_round(intake);

    assert_blocked(&app);
    assert_eq!(app.remote.sessions[0].state.resync_pending, None);
}
