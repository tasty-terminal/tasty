//! 재연결 시간 창이 진행 중인 시도에도 적용되는지 실제 `App` 으로 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).

use super::force_detach_result_tests::{ROW_B, push_other_row_session_unflagged};
use super::test_rig::{ROW, app_with_saved_row, binding, event_loop};
use std::time::{Duration, Instant};
use tasty_remote::client_session::SessionState;
use tasty_remote::outbound::ReconnectSlot;
use tasty_remote::pending_connection::ConnectionTicket;
use tasty_utils::test_wait::holds_by;

/// Given 재연결 중이며 endpoint 해석과 설치를 기다리는 연결이 진행 중인 행, When 재연결 시간이 지나면,
/// Then 깨울 시각에 그 끝이 들어 있고, 그때 두 시도를 취소하고 끊긴 행이 되며 늦게 온 결과는 낡은 것이다.
#[test]
fn an_expired_window_ends_the_attempt_in_progress() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_expired_window_ends_the_attempt_in_progress",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.ensure_row_token(ROW);
    let window = app.reconnect_window();
    let mut slot = ReconnectSlot::new();
    slot.started = tasty_utils::test_wait::ago(window + Duration::from_secs(1));
    let deadline = slot.started + window;
    app.remote.reconnect.insert(ROW, slot);
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    assert!(app.mirror_install_target_is_current(&target));
    app.state
        .mirror_attempts
        .register_endpoint(token.clone(), target.clone());
    app.state
        .mirror_attempts
        .register_connection(ConnectionTicket(1), target.clone());
    app.remote.active.insert(ROW);

    assert!(
        app.reconnect_wakeups().contains(&(ROW, deadline)),
        "the window end wakes the loop while the attempt runs"
    );
    app.maybe_trigger_reconnect(None, None);

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert!(!token.is_active(), "the endpoint attempt is cancelled");
    assert!(
        !app.mirror_install_target_is_current(&target),
        "a late success of the cancelled attempt is stale"
    );
}

/// 첫 연결 대상. 시험에는 View 가 없어 `mirror_install_target` 대신 행 토큰을 직접 싣는다.
pub(super) fn first_connect_target(
    app: &crate::app::App,
) -> crate::app::attach::attach_client::pending::PendingMirrorInstall {
    first_connect_target_of(app, ROW)
}

/// `first_connect_target` 과 같되 같은 대상의 저장 행 `row` 의 것이다.
pub(super) fn first_connect_target_of(
    app: &crate::app::App,
    row: u32,
) -> crate::app::attach::attach_client::pending::PendingMirrorInstall {
    let engine = app.saved_remote_row_engine(row).expect("the row engine");
    let token = app
        .engines
        .get(engine)
        .and_then(|session| session.remote.client.row_tokens.get(&row))
        .map(std::sync::Arc::downgrade);
    crate::app::attach::attach_client::pending::PendingMirrorInstall {
        engine,
        window: None,
        view: None,
        selection: None,
        activate: false,
        row: Some(row),
        binding: Some(binding()),
        row_token: token,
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
        tutorial: None,
        endpoint_port: None,
        sent_resume: None,
    }
}

/// Given 형상 없는 저장 행의 자동 첫 연결이 진행 중, When 원격 연결 팝업이 같은 프로필·원격 workspace 를
/// 고르면, Then 자동 시도는 취소되고 그 결과는 낡은 것이라 설치되지도 occupied 안내를 남기지도 않는다.
#[test]
fn a_popup_connection_takes_over_the_auto_attempt_of_the_same_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_popup_connection_takes_over_the_auto_attempt_of_the_same_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    app.ensure_row_token(ROW);
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    let auto = first_connect_target(&app);
    app.state
        .mirror_attempts
        .register_endpoint(token.clone(), auto.clone());
    app.remote.active.insert(ROW);

    app.take_over_saved_row(ROW);

    assert!(!token.is_active(), "the auto attempt is cancelled");
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert!(
        app.remote.active.contains(&ROW),
        "the popup connection is now the row attempt"
    );
    // 첫 연결 결과는 행 토큰으로 판정한다(`mirror_install_target_is_current`). 시험에는 View 가 없어 토큰만 본다.
    assert!(
        auto.row_token.as_ref().unwrap().upgrade().is_none(),
        "a late auto result is stale and is neither installed nor noted"
    );
    let popup = first_connect_target(&app);
    assert!(popup.row_token.as_ref().unwrap().upgrade().is_some());
    assert!(app.remote.refusals.notice(ROW).is_none());
}

pub(super) use super::attach_peer::ready_peer;

/// Given 재연결 중인 행의 연결이 준비돼 설치만 남았고 재연결 시간이 이미 지났지만 이번 루프의 만료 검사는
/// 아직 돌지 않았다, When 설치를 poll 하면, Then 설치하지 않고 시간 창을 끝내 끊긴 행이 된다.
#[test]
fn a_connection_ready_after_the_window_ran_out_is_not_installed() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_connection_ready_after_the_window_ran_out_is_not_installed",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    app.ensure_row_token(ROW);
    app.remote.reconnect.insert(ROW, ReconnectSlot::new());
    let (address, peer) = ready_peer();
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    app.queue_direct_mirror_connection(target, address.port, 3, Some(address.record))
        .unwrap();
    app.remote.active.insert(ROW);
    let (ticket, _) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    let until = Instant::now() + Duration::from_secs(10);
    let mut first = true;
    assert!(
        holds_by(until, || {
            if !std::mem::take(&mut first) {
                app.remote.collect_connections();
            }
            app.remote.prepared_connection(ticket).is_some()
        }),
        "the connection never got ready"
    );
    let _socket = peer.recv_timeout(Duration::from_secs(5)).unwrap();
    let window = app.reconnect_window();
    app.remote.reconnect.get_mut(&ROW).unwrap().started =
        tasty_utils::test_wait::ago(window + Duration::from_secs(1));

    app.run_install_stage();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert!(!app.remote.active.contains(&ROW));
}

/// Given 연결된 저장 행의 전송이 끊김으로 확정된 뒤 앱이 아직 그 끝을 보지 않았다, When 앱이 그 끝을 처리하면,
/// Then 행은 재연결 중이 되고 재연결 시간은 전송이 끝난 때가 아니라 앱이 끊김을 판정한 그 처리 때부터 센다.
/// 읽기 실패·원격 EOF·쓰기 실패가 모두 같은 끊김 사유를 올린다는 것은 `tasty-remote` 의 transport 시험이 본다.
#[test]
fn the_reconnect_window_starts_when_the_app_judges_the_drop() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_reconnect_window_starts_when_the_app_judges_the_drop",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Connected));
    app.ensure_row_token(ROW);
    assert!(!app.remote.reconnect.contains_key(&ROW), "no window yet");
    crate::app::attach::attach_client::tests::settle_transport_end(
        &app.remote.sessions[0],
        tasty_remote::transport_end::EndReason::Lost,
    );
    let ended = Instant::now();
    // 전송이 끝난 때와 앱이 판정한 때를 가를 수 있게 사이를 둔다.
    tasty_utils::time::sleep(Duration::from_millis(200));

    let before = Instant::now();
    app.apply_attach_client_output();
    let after = Instant::now();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    let started = app
        .remote
        .reconnect
        .get(&ROW)
        .expect("the drop opened a reconnect window")
        .started;
    assert!(
        started >= before && started <= after,
        "the window starts at the app's judgement: {:?} after the end, judged {:?}..{:?} after it",
        started.saturating_duration_since(ended),
        before.saturating_duration_since(ended),
        after.saturating_duration_since(ended)
    );
}

#[test]
fn only_the_retiring_holder_keeps_the_reconnect_window_open() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "only_the_retiring_holder_keeps_the_reconnect_window_open",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Reconnecting));
    const SERVER: u128 = 5;
    app.remember_link(
        ROW,
        tasty_ipc::remote_link::ResumeClaim {
            client: 42,
            instance: SERVER,
            explicit: false,
        },
    );
    let refuse = |app: &mut crate::app::App, holder| {
        let error = anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
            holder: Some(holder),
            server: Some(SERVER),
        });
        app.on_reconnect_attempt_failed(ROW, &error);
    };
    refuse(&mut app, 42);
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    assert_eq!(app.remote.reconnect[&ROW].attempts, 1);
    assert!(
        !app.row_blocked(ROW),
        "a late cleanup is not another holder"
    );
    refuse(&mut app, 43);
    assert!(app.row_blocked(ROW));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
}

/// 재연결 중인 행의 시도가 `refusal` 로 실패했고 그 결과를 거두는 회차에 재연결 시간도 지난 `App`. 회차까지
/// 돌린다. 행의 직전 연결은 번호 42 다.
fn expire_with_a_refusal(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    refusal: anyhow::Error,
) -> crate::app::App {
    let mut app = app_with_saved_row(event_loop, Some(SessionState::Reconnecting));
    app.ensure_row_token(ROW);
    app.remember_link(
        ROW,
        tasty_ipc::remote_link::ResumeClaim {
            client: 42,
            instance: 5,
            explicit: false,
        },
    );
    let mut slot = ReconnectSlot::new();
    slot.started = tasty_utils::test_wait::ago(app.reconnect_window() + Duration::from_secs(1));
    app.remote.reconnect.insert(ROW, slot);
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_failed(ConnectionTicket(1), token, refusal);
    app.state
        .mirror_attempts
        .register_connection(ConnectionTicket(1), target);
    app.remote.active.insert(ROW);

    app.apply_attach_client_output();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert!(!app.remote.active.contains(&ROW));
    app
}

fn held_by(holder: u32) -> anyhow::Error {
    anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
        holder: Some(holder),
        server: Some(5),
    })
}

/// 저장 목록에서 이 행의 대상이 강제 끊김과 점유 거절 가운데 어디에 있는지.
fn saved_marks(app: &crate::app::App) -> (bool, bool) {
    app.services.registries.remote_force_detached.read(|marks| {
        (
            marks.items.contains(&binding()),
            marks.occupied.contains(&binding()),
        )
    })
}

/// Given 재연결 시간이 지난 행, When 같은 회차에 다른 client 의 점유 거절이 함께 거둬지면, Then 끊긴 행이
/// 되면서 대상이 막혀 그 행을 다시 골라도 시도가 시작되지 않는다.
#[test]
fn an_occupied_refusal_collected_with_the_expiry_still_blocks_the_target() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_occupied_refusal_collected_with_the_expiry_still_blocks_the_target",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_with_a_refusal(&event_loop, held_by(43));
    assert!(app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(tasty_remote::refusal::RowNoticeKind::Occupied)
    );
    assert_eq!(app.visible_row_connect(Some(ROW), Some(1)), None);
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// Given 재연결 시간이 지난 행, When 함께 거둬진 거절이 자기 직전 연결의 점유면, Then 정리가 늦은 것이라
/// 막지 않고, 그 행을 다시 고르면 평소처럼 붙는다.
#[test]
fn the_own_link_refusal_collected_with_the_expiry_blocks_nothing() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_own_link_refusal_collected_with_the_expiry_blocks_nothing",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let app = expire_with_a_refusal(&event_loop, held_by(42));
    assert!(!app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (false, false));
    assert!(app.remote.refusals.notice(ROW).is_none());
    assert_eq!(
        app.visible_row_connect(Some(ROW), Some(1)),
        Some((ROW, false))
    );
}

/// Given 재연결 시간이 지난 행, When 첫 Control 의 강제 끊김 거절이 함께 거둬지면, Then 강제 끊김 표지가 남는다.
#[test]
fn a_force_detached_refusal_collected_with_the_expiry_leaves_its_mark() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_force_detached_refusal_collected_with_the_expiry_leaves_its_mark",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let app = expire_with_a_refusal(
        &event_loop,
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    );
    assert!(app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (true, false));
    assert!(app.remote.force_detached.contains(&ROW));
    assert_eq!(app.visible_row_connect(Some(ROW), Some(1)), None);
}

/// 다시 고르거나 예약을 돌려도 이 행의 자동 연결이 시작되지 않는지.
fn assert_reselecting_starts_nothing(app: &mut crate::app::App) {
    assert!(app.row_blocked(ROW));
    assert_eq!(app.visible_row_connect(Some(ROW), Some(1)), None);
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
}

/// 재연결 중인 행의 시도를 `address` 의 상대로 큐에 넣은 `App`. 행의 직전 연결은 서버 인스턴스 5 의 번호 42 다.
fn reconnect_to(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    address: super::attach_peer::PeerAddress,
) -> (crate::app::App, ConnectionTicket) {
    let mut app = super::force_detach_result_tests::reconnecting_app(event_loop);
    app.remember_link(
        ROW,
        tasty_ipc::remote_link::ResumeClaim {
            client: 42,
            instance: 5,
            explicit: false,
        },
    );
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    app.queue_direct_mirror_connection(target, address.port, 3, Some(address.record))
        .unwrap();
    app.remote.active.insert(ROW);
    let (ticket, _) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    (app, ticket)
}

fn run_out_the_window(app: &mut crate::app::App) {
    let window = app.reconnect_window();
    app.remote.reconnect.get_mut(&ROW).unwrap().started =
        tasty_utils::test_wait::ago(window + Duration::from_secs(1));
}

/// 서버의 거절이 결과 채널에만 있고 아직 거두지 않은 채 재연결 시간이 지난 행을, 회차 밖의 결과 소비가 만료로
/// 끝낸 `App`. 연결 worker 는 결과를 채널에 보낸 뒤 깨우므로 깨움을 본 때에는 결과가 채널에 있다.
fn expire_with_an_uncollected_refusal(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    refusal: serde_json::Value,
) -> crate::app::App {
    let (address, _peer) =
        super::attach_peer::refusing_peer_as("00000000000000000000000000000005", refusal);
    let (mut app, ticket) = reconnect_to(event_loop, address);
    super::force_detach_round_tests::wait_for_and_lower_the_attach_wake(&app, "the refusal");
    assert!(
        app.remote.connection_error(ticket).is_none(),
        "the refusal is not collected yet"
    );
    run_out_the_window(&mut app);

    app.drain_auto_attach_results();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert!(!app.remote.active.contains(&ROW));
    app
}

fn occupied_by(holder: u32) -> serde_json::Value {
    serde_json::json!({"event": "attach_error", "reason": "already_attached", "holder": holder})
}

/// Given 다른 client 의 점유 거절이 도착했지만 아직 거두지 않은 행, When 결과 소비가 재연결 시간을 끝내면, Then
/// 대상이 막혀 그 행을 다시 골라도 시도가 시작되지 않는다.
#[test]
fn an_uncollected_occupied_refusal_still_blocks_the_expired_target() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_uncollected_occupied_refusal_still_blocks_the_expired_target",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_with_an_uncollected_refusal(&event_loop, occupied_by(43));
    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(tasty_remote::refusal::RowNoticeKind::Occupied)
    );
    assert_reselecting_starts_nothing(&mut app);
}

/// Given 자기 직전 연결의 점유 거절이 아직 거둬지지 않은 행, When 결과 소비가 재연결 시간을 끝내면, Then 막지 않고
/// 그 행을 다시 고르면 평소처럼 붙는다.
#[test]
fn an_uncollected_own_link_refusal_blocks_nothing_at_the_expiry() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_uncollected_own_link_refusal_blocks_nothing_at_the_expiry",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let app = expire_with_an_uncollected_refusal(&event_loop, occupied_by(42));
    assert!(!app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (false, false));
    assert_eq!(
        app.visible_row_connect(Some(ROW), Some(1)),
        Some((ROW, false))
    );
}

/// Given 첫 Control 의 강제 끊김 거절이 도착했지만 아직 거두지 않은 행, When 결과 소비가 재연결 시간을 끝내면, Then
/// 강제 끊김 표지가 남아 다시 골라도 붙지 않는다.
#[test]
fn an_uncollected_force_detached_refusal_leaves_its_mark_at_the_expiry() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_uncollected_force_detached_refusal_leaves_its_mark_at_the_expiry",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_with_an_uncollected_refusal(
        &event_loop,
        serde_json::json!({"event": "attach_error", "reason": "force_detached"}),
    );
    assert_eq!(saved_marks(&app), (true, false));
    assert!(app.remote.force_detached.contains(&ROW));
    assert_reselecting_starts_nothing(&mut app);
}

/// Given 준비된 연결이 설치 전에 양보 통지로 끊긴 행, When 관측 단계가 재연결 시간을 끝내면, Then 강제 끊김
/// 표지가 남아 다시 골라도 붙지 않는다.
#[test]
fn a_ready_connection_that_was_yielded_leaves_its_mark_at_the_expiry() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_ready_connection_that_was_yielded_leaves_its_mark_at_the_expiry",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let (address, _peer) =
        super::attach_peer::serve(super::attach_peer::PeerGates::default(), |peer| {
            peer.control(br#"{"event":"force_detached","reason":"yielded"}"#)
        });
    let (mut app, _) = reconnect_to(&event_loop, address);
    super::force_detach_round_tests::collect_until_forced(&mut app, ROW);
    run_out_the_window(&mut app);

    let intake = app.observe_round();

    assert!(intake.tickets.is_empty(), "the expiry ended the attempt");
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert_eq!(saved_marks(&app), (true, false));
    assert!(app.remote.force_detached.contains(&ROW));
    assert_reselecting_starts_nothing(&mut app);
}

/// 연결 중이던 시도를 재연결 시간이 끝낸 뒤의 `App`. worker 가 취소보다 먼저 읽은 거절은 `refuse_late` 가 결과
/// 채널에 직접 넣어, 만료 뒤에 도착하는 순서를 정한다. 행의 직전 연결은 서버 인스턴스 5 의 번호 42 다.
fn expire_while_connecting(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
) -> crate::app::App {
    let mut app = super::force_detach_result_tests::reconnecting_app(event_loop);
    app.remember_link(
        ROW,
        tasty_ipc::remote_link::ResumeClaim {
            client: 42,
            instance: 5,
            explicit: false,
        },
    );
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_connecting(LATE, token);
    app.state.mirror_attempts.register_connection(LATE, target);
    app.remote.active.insert(ROW);
    run_out_the_window(&mut app);

    app.drain_auto_attach_results();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert_eq!(saved_marks(&app), (false, false));
    app
}

const LATE: ConnectionTicket = ConnectionTicket(1);

fn refuse_late(app: &mut crate::app::App, refusal: anyhow::Error) {
    app.remote.send_failure(LATE, refusal);
    app.apply_attach_client_output();
}

/// Given 재연결 시간이 끝낸 시도, When 그 시도가 이미 읽은 다른 client 의 점유 거절이 뒤늦게 도착하면, Then
/// 대상이 막혀 그 행을 다시 골라도 시도가 시작되지 않는다.
#[test]
fn an_occupied_refusal_after_the_expiry_still_blocks_the_target() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_occupied_refusal_after_the_expiry_still_blocks_the_target",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    refuse_late(&mut app, held_by(43));
    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(
        app.remote.refusals.notice(ROW).map(|notice| notice.kind),
        Some(tasty_remote::refusal::RowNoticeKind::Occupied)
    );
    assert_reselecting_starts_nothing(&mut app);
}

/// Given 재연결 시간이 끝낸 시도, When 뒤늦게 온 거절이 자기 직전 연결의 점유면, Then 막지 않는다.
#[test]
fn an_own_link_refusal_after_the_expiry_blocks_nothing() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_own_link_refusal_after_the_expiry_blocks_nothing",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    refuse_late(&mut app, held_by(42));
    assert!(!app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (false, false));
    assert!(app.remote.refusals.notice(ROW).is_none());
    assert_eq!(
        app.visible_row_connect(Some(ROW), Some(1)),
        Some((ROW, false))
    );
}

/// Given 재연결 시간이 끝낸 시도, When 강제 끊김 거절이 뒤늦게 도착하면, Then 강제 끊김 표지가 남는다.
#[test]
fn a_force_detached_refusal_after_the_expiry_leaves_its_mark() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_force_detached_refusal_after_the_expiry_leaves_its_mark",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    refuse_late(
        &mut app,
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    );
    assert_eq!(saved_marks(&app), (true, false));
    assert!(app.remote.force_detached.contains(&ROW));
    assert_reselecting_starts_nothing(&mut app);
}

/// 준비된 뒤 서버의 양보 통지로 끊긴 연결. 만료된 시도의 늦은 결과로 넣으려고 `App` 밖에서 연결한다. 함께
/// 돌려주는 값은 그 연결의 소유자와 상대라 시험이 끝날 때까지 쥔다.
fn a_yielded_connection() -> (tasty_remote::transport::PreparedConnection, impl Sized) {
    let (address, peer) =
        super::attach_peer::serve(super::attach_peer::PeerGates::default(), |peer| {
            peer.control(br#"{"event":"force_detached","reason":"yielded"}"#)
        });
    let (prepared, remote) = connect_outside_the_app(address, |prepared| {
        prepared.transport.end.settled() == Some(tasty_remote::transport_end::EndReason::Forced)
    });
    (prepared, (remote, peer))
}

/// `App` 밖에서 `address` 에 연결해 `ready` 가 될 때까지 기다린 연결과 그 소유자.
fn connect_outside_the_app(
    address: super::attach_peer::PeerAddress,
    ready: impl Fn(&tasty_remote::transport::PreparedConnection) -> bool,
) -> (
    tasty_remote::transport::PreparedConnection,
    tasty_remote::outbound::Remote,
) {
    let mut remote = tasty_remote::outbound::Remote::new();
    let target = tasty_remote::pending_connection::ConnectionTarget {
        port: address.port,
        workspace: 3,
        row: None,
        binding: None,
        record: Some(address.record),
        options: Default::default(),
    };
    let ticket = remote
        .queue_connection(
            target,
            None,
            std::sync::Arc::new(|| {}),
            |_| None,
            Duration::from_secs(30),
        )
        .unwrap();
    assert!(
        holds_by(Instant::now() + Duration::from_secs(10), || {
            remote.collect_connections();
            remote.prepared_connection(ticket).is_some_and(&ready)
        }),
        "the connection never got ready"
    );
    let prepared = remote.take_connection(ticket).expect("a ready connection");
    (prepared, remote)
}

/// Given 재연결 시간이 끝낸 시도, When 준비된 뒤 이미 양보로 끊긴 연결이 그 결과로 뒤늦게 도착하면, Then 강제
/// 끊김 표지가 저장돼 다시 고르거나 앱을 다시 시작해도 자동 연결이 시작되지 않는다. 재시작은 같은 홈에서 새
/// `App` 을 만들어 재현한다.
#[test]
fn a_yielded_connection_after_the_expiry_stops_the_target_across_a_restart() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_yielded_connection_after_the_expiry_stops_the_target_across_a_restart",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    let (prepared, _owner) = a_yielded_connection();
    app.remote.send_prepared(LATE, prepared);
    app.apply_attach_client_output();
    assert_eq!(saved_marks(&app), (true, false));
    assert!(app.remote.force_detached.contains(&ROW));
    assert_reselecting_starts_nothing(&mut app);

    assert!(
        holds_by(Instant::now() + Duration::from_secs(10), || {
            let list = &app.services.registries.remote_force_detached;
            assert_eq!(list.poll(), Vec::<String>::new());
            let (revision, committed, pending) = list.save_status();
            revision > 0 && revision == committed && pending == 0
        }),
        "the mark was never saved"
    );
    drop(app);
    let mut app = app_with_saved_row(&event_loop, None);
    assert_eq!(saved_marks(&app), (true, false));
    app.maybe_connect_visible_row(Some(ROW), None);
    assert_reselecting_starts_nothing(&mut app);
}

/// Given 재연결 시간이 끝낸 시도, When 사용자가 그 행을 명시적으로 연결한 뒤 옛 시도의 거절이 도착하면, Then
/// 그 연결이 푼 막힘을 다시 걸지 않는다.
#[test]
fn a_late_refusal_does_not_undo_an_explicit_connect() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_does_not_undo_an_explicit_connect",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    app.connect_saved_row(ROW, true);
    assert!(app.remote.active.contains(&ROW));
    refuse_late(&mut app, held_by(43));
    assert!(!app.row_blocked(ROW));
    assert_eq!(saved_marks(&app), (false, false));
    assert!(app.remote.refusals.notice(ROW).is_none());
}

/// Given 재연결 시간이 끝낸 시도, When 같은 대상의 다른 행이 명시적 연결을 설치한 뒤 옛 시도의 거절이 도착하면,
/// Then 대상을 다시 막지 않아 붙어 있던 행이 일반 단절 뒤 자동으로 재연결한다.
#[test]
fn a_late_refusal_does_not_block_a_target_another_row_attached_to() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_does_not_block_a_target_another_row_attached_to",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for refusal in [
        held_by(43),
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    ] {
        let mut app = expire_while_connecting(&event_loop);
        push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
        app.connect_saved_row(ROW_B, true);
        assert!(app.remote.active.contains(&ROW_B));
        install_on_the_other_row(&mut app);

        refuse_late(&mut app, refusal);

        assert_the_other_row_reconnects_by_itself(&mut app);
    }
}

/// `ROW_B` 의 명시적 연결을 설치한다. 시험 장치에는 설치할 View 가 없어 설치가 끝난 뒤의 상태를 직접 만든다.
fn install_on_the_other_row(app: &mut crate::app::App) {
    app.abandon_row_attempts(ROW_B, "the test installs this connection itself");
    app.remote.sessions[1].state.phase = SessionState::Connected;
    app.note_installed_link(ROW_B, Some(ANOTHER_LINK), true);
}

/// 붙어 있는 `ROW_B` 가 막히지 않았고, 일반 단절 뒤 자동으로 재연결하는지.
fn assert_the_other_row_reconnects_by_itself(app: &mut crate::app::App) {
    assert_an_attached_row_reconnects_by_itself(app, ROW_B);
}

/// 붙어 있는 `row` 가 막히지 않았고, 일반 단절 뒤 자동으로 재연결하는지.
fn assert_an_attached_row_reconnects_by_itself(app: &mut crate::app::App, row: u32) {
    assert!(!app.row_blocked(row));
    assert_eq!(saved_marks(app), (false, false));
    lose_the_connection_of(app, row);
    assert_eq!(app.row_session_phase(row), Some(SessionState::Reconnecting));
    app.maybe_trigger_reconnect(Some(row), Some(row));
    let attempts = app.state.mirror_attempts.endpoint_snapshot();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].1.row, Some(row));
    assert!(!attempts[0].1.explicit);
}

/// 붙어 있는 `row` 가 일반 단절 뒤 끊긴 행이 되고, 재연결 예약이나 행 재선택으로 다시 붙지 않는지.
fn assert_a_blocked_attached_row_stays_disconnected(app: &mut crate::app::App, row: u32) {
    assert_eq!(app.row_session_phase(row), Some(SessionState::Connected));
    lose_the_connection_of(app, row);
    app.maybe_trigger_reconnect(Some(row), Some(row));
    assert_eq!(app.row_session_phase(row), Some(SessionState::Disconnected));
    assert_eq!(app.visible_row_connect(Some(row), Some(1)), None);
    app.maybe_connect_visible_row(Some(row), Some(1));
    assert!(!app.remote.active.contains(&row));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
}

fn lose_the_connection_of(app: &mut crate::app::App, row: u32) {
    let session = app
        .remote
        .sessions
        .iter()
        .find(|session| session.state.saved_row == Some(row))
        .expect("the row's session");
    crate::app::attach::attach_client::tests::settle_transport_end(
        session,
        tasty_remote::transport_end::EndReason::Lost,
    );
    app.apply_attach_client_output();
}

/// Given 재연결 시간이 끝낸 시도와, 그 뒤 같은 대상의 다른 행이 시작한 명시적 연결, When 옛 시도의 거절이 그 연결의
/// 설치보다 먼저 도착하면, Then 거절이 명시적 연결보다 먼저 왔을 때처럼 거절된 행만 막힌다. 명시적으로 붙은 행은
/// 일반 단절 뒤 자동으로 재연결한다.
#[test]
fn a_late_refusal_before_the_install_spares_the_row_connected_explicitly() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_before_the_install_spares_the_row_connected_explicitly",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for (refusal, reason) in [
        (held_by(43), "occupied"),
        (
            anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
            "server_detached",
        ),
    ] {
        let mut app = expire_while_connecting(&event_loop);
        push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
        app.connect_saved_row(ROW_B, true);
        assert!(app.remote.active.contains(&ROW_B));

        refuse_late(&mut app, refusal);

        assert!(app.remote.active.contains(&ROW_B), "the connect goes on");
        assert!(!app.row_blocked(ROW_B));
        assert!(app.row_blocked(ROW), "the refused row stays stopped");
        assert_eq!(app.row_block_reason(ROW), Some(reason));
        install_on_the_other_row(&mut app);
        assert_the_other_row_reconnects_by_itself(&mut app);
    }
}

/// Given 같은 상황에서 명시적 연결 자체가 다른 client 의 점유로 거절돼 대상이 다시 막혔을 때, When 옛 시도의 거절이
/// 도착하면, Then 그 막힘과 저장 표지를 풀지 않는다.
#[test]
fn a_late_refusal_does_not_lift_the_block_of_a_refused_explicit_connect() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_does_not_lift_the_block_of_a_refused_explicit_connect",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
    app.connect_saved_row(ROW_B, true);
    app.abandon_row_attempts(ROW_B, "the test refuses this connect itself");
    app.on_reconnect_attempt_failed(ROW_B, &held_by(43));
    assert!(app.row_blocked(ROW_B));
    assert_eq!(saved_marks(&app), (false, true));

    refuse_late(
        &mut app,
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    );

    for row in [ROW, ROW_B] {
        assert!(app.row_blocked(row), "{row}");
    }
    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(app.row_block_reason(ROW_B), Some("occupied"));
}

/// 재연결 시간이 끝낸 `ROW` 의 시도가 결과를 내기 전에 같은 대상의 `ROW_B` 가 자동 연결을 설치한 `App`.
fn expire_then_attach_the_other_row_automatically(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
) -> crate::app::App {
    let mut app = expire_while_connecting(event_loop);
    push_other_row_session_unflagged(&mut app, SessionState::Connected);
    app.ensure_row_token(ROW_B);
    app.note_installed_link(ROW_B, Some(ANOTHER_LINK), false);
    app
}

/// Given 재연결 시간이 끝낸 시도와 그 뒤 같은 대상의 다른 행이 자동으로 설치한 연결, When 옛 시도가 받은 남의 점유
/// 거절이 도착하면, Then 대상이 막힌다. 붙어 있던 행은 연결을 유지하지만 일반 단절 뒤 스스로 다시 붙지 않는다.
#[test]
fn a_late_occupied_refusal_blocks_a_target_another_row_attached_to_automatically() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_occupied_refusal_blocks_a_target_another_row_attached_to_automatically",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_then_attach_the_other_row_automatically(&event_loop);

    refuse_late(&mut app, held_by(43));

    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
    assert_reselecting_starts_nothing(&mut app);
    assert_a_blocked_attached_row_stays_disconnected(&mut app, ROW_B);
}

/// Given 같은 상황, When 늦은 거절의 점유자가 방금 설치한 이 앱의 연결이거나 거절이 강제 끊김이면, Then 대상을 막지
/// 않아 붙어 있던 행이 일반 단절 뒤 스스로 재연결한다.
#[test]
fn a_late_refusal_that_is_not_another_holder_spares_an_automatic_install() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_that_is_not_another_holder_spares_an_automatic_install",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for refusal in [
        held_by(ANOTHER_LINK.client),
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    ] {
        let mut app = expire_then_attach_the_other_row_automatically(&event_loop);

        refuse_late(&mut app, refusal);

        assert!(!app.row_blocked(ROW));
        assert_the_other_row_reconnects_by_itself(&mut app);
    }
}

/// 재연결 시간이 끝낸 `ROW` 의 시도가 결과를 내기 전에 같은 `ROW` 가 연결을 설치한 `App`. 시험 장치에는 설치할 View 가
/// 없어 설치가 끝난 뒤의 상태를 직접 만든다.
fn expire_then_attach_the_same_row(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    explicit: bool,
) -> crate::app::App {
    let mut app = expire_while_connecting(event_loop);
    app.ensure_row_token(ROW);
    app.remote.sessions[0].state.phase = SessionState::Connected;
    app.note_installed_link(ROW, Some(ANOTHER_LINK), explicit);
    super::forget_row_backoff(&mut app.remote, ROW);
    app
}

/// Given 재연결 시간이 끝낸 시도와 그 뒤 같은 행이 자동으로 설치한 연결, When 옛 시도가 받은 남의 점유 거절이 도착하면,
/// Then 대상이 막힌다. 연결은 유지되고 연결된 행에 안내를 남기지 않지만, 일반 단절 뒤 스스로 다시 붙지 않는다.
#[test]
fn a_late_occupied_refusal_blocks_a_target_the_same_row_attached_to_automatically() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_occupied_refusal_blocks_a_target_the_same_row_attached_to_automatically",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_then_attach_the_same_row(&event_loop, false);

    refuse_late(&mut app, held_by(43));

    assert_eq!(saved_marks(&app), (false, true));
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
    assert!(app.remote.refusals.notice(ROW).is_none());
    assert_eq!(app.remote.last_links.get(&ROW), Some(&ANOTHER_LINK));
    assert_a_blocked_attached_row_stays_disconnected(&mut app, ROW);
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
}

/// Given 같은 상황, When 늦은 거절의 점유자가 이 앱의 연결(방금 설치한 연결이나 그 앞의 연결)이거나 거절이 강제
/// 끊김이면, Then 막지 않고 안내도 남기지 않으며, 행은 일반 단절 뒤 스스로 재연결한다.
#[test]
fn a_late_refusal_that_is_not_another_holder_spares_an_automatic_install_of_the_same_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_that_is_not_another_holder_spares_an_automatic_install_of_the_same_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for refusal in [
        held_by(ANOTHER_LINK.client),
        held_by(42),
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    ] {
        let mut app = expire_then_attach_the_same_row(&event_loop, false);

        refuse_late(&mut app, refusal);

        assert!(app.remote.refusals.notice(ROW).is_none());
        assert_an_attached_row_reconnects_by_itself(&mut app, ROW);
    }
}

/// Given 재연결 시간이 끝낸 시도와 그 뒤 같은 행이 명시적으로 설치한 연결, When 옛 시도의 거절이 도착하면, Then 아무것도
/// 바뀌지 않아 행은 일반 단절 뒤 스스로 재연결한다.
#[test]
fn a_late_refusal_changes_nothing_after_an_explicit_install_of_the_same_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_changes_nothing_after_an_explicit_install_of_the_same_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for refusal in [
        held_by(43),
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    ] {
        let mut app = expire_then_attach_the_same_row(&event_loop, true);

        refuse_late(&mut app, refusal);

        assert!(app.remote.refusals.notice(ROW).is_none());
        assert_an_attached_row_reconnects_by_itself(&mut app, ROW);
    }
}

/// Given 같은 행의 자동 설치, When 옛 시도의 링크가 뒤늦게 도착하면, Then 이 앱의 연결로만 기억하고 직전 연결은 설치한
/// 연결 그대로다. 번호를 견줄 수 없는 다른 서버 인스턴스의 링크도 같다.
#[test]
fn a_late_link_does_not_replace_the_link_the_same_row_installed_automatically() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_link_does_not_replace_the_link_the_same_row_installed_automatically",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for late in [ABANDONED, PREPARED] {
        let mut app = expire_then_attach_the_same_row(&event_loop, false);

        app.remote
            .send_failure(LATE, tasty_remote::transport::UnansweredLink::dropped(late));
        app.collect_connection_results();

        assert_eq!(app.remote.last_links.get(&ROW), Some(&ANOTHER_LINK));
        assert_eq!(saved_link(&app), Some(ANOTHER_LINK));
        assert!(app.remote.own_links.contains(&(late.client, late.instance)));
        assert!(!app.row_blocked(ROW));
    }
}

/// Given 자동으로 붙은 행의 재동기화 연결이 큐에 있을 때, When 그 행이 앞서 버린 시도의 남의 점유 거절이 도착하면, Then
/// 재동기화 연결을 거두고 끊긴 행이 된다.
#[test]
fn a_late_occupied_refusal_ends_the_queued_resync_of_the_same_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_occupied_refusal_ends_the_queued_resync_of_the_same_row",
    ) {
        return;
    }
    let event_loop = event_loop();
    let home = crate::test_support::TastyHomeGuard::new();
    let (_gate, handshake) = std::sync::mpsc::channel();
    let gates = super::attach_peer::PeerGates {
        handshake: Some(handshake),
        notice: None,
    };
    let (address, _peer) = super::attach_peer::serve_in_home(&home, gates, |_| {});
    let mut app = super::force_detach_round_tests::resyncing_app(
        &event_loop,
        tasty_remote::transport_end::EndReason::Lost,
        address.port,
    );
    app.apply_attach_client_output();
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert!(target.resync);
    // 큐에 든 재동기화 연결의 번호와 겹치지 않게 한다.
    let late = ConnectionTicket(9_000);
    let token = app.remote.begin_attempt(None, None).unwrap();
    app.remote.hold_connecting(late, token);
    app.remote.expect_late_refusal(late, ROW, binding());
    app.remote.cancel_connection(late);
    app.note_installed_link(ROW, Some(ANOTHER_LINK), false);
    app.remote.send_failure(late, held_by(43));

    app.apply_attach_client_output();

    assert_eq!(saved_marks(&app), (false, true));
    assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
    assert_eq!(app.row_session_phase(ROW), Some(SessionState::Disconnected));
    assert_eq!(app.remote.sessions[0].state.resync_pending, None);
    assert_reselecting_starts_nothing(&mut app);
}

/// Given 재연결 시간이 끝낸 시도, When 다른 대상의 행이 연결을 설치한 뒤 옛 시도의 거절이 도착하면, Then 그 시도의
/// 대상은 막힌다.
#[test]
fn a_late_refusal_still_blocks_its_target_after_another_target_attached() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_still_blocks_its_target_after_another_target_attached",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    let other = tasty_model::RemoteBinding {
        remote_workspace: binding().remote_workspace + 1,
        ..binding()
    };
    super::occupied_block_tests::push_row(&mut app, ROW_B, other);
    app.note_installed_link(ROW_B, Some(ANOTHER_LINK), false);

    refuse_late(&mut app, held_by(43));

    assert_eq!(saved_marks(&app), (false, true));
    assert!(!app.row_blocked(ROW_B));
    assert_reselecting_starts_nothing(&mut app);
}

/// 다른 행이 설치한 연결.
const ANOTHER_LINK: tasty_ipc::remote_link::ResumeClaim = tasty_ipc::remote_link::ResumeClaim {
    client: 50,
    instance: 5,
    explicit: false,
};

/// 대상을 막는 두 거절과 그때 저장되는 표지.
fn blocking_refusals() -> [(anyhow::Error, (bool, bool)); 2] {
    [
        (held_by(43), (false, true)),
        (
            anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
            (true, false),
        ),
    ]
}

/// Given 같은 대상의 다른 행이 자동으로 연결 중일 때, When 회차 밖의 결과 소비가 이 행을 만료시키며 거둔 거절로 대상을
/// 막으면, Then 다음 회차를 기다리지 않고 그 자리에서 다른 행의 시도도 끝난다.
#[test]
fn a_refusal_kept_at_the_expiry_ends_the_attempt_of_another_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_refusal_kept_at_the_expiry_ends_the_attempt_of_another_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    // 앞의 `App` 이 저장한 표지를 읽지 않게 먼저 모두 만든다. `App` 은 커서 힙에 둔다.
    let apps: Vec<_> = (0..2)
        .map(|_| {
            Box::new(super::force_detach_result_tests::reconnecting_app(
                &event_loop,
            ))
        })
        .collect();
    for (mut app, (refusal, marks)) in apps.into_iter().zip(blocking_refusals()) {
        super::occupied_block_tests::push_row(&mut app, ROW_B, binding());
        hold_attempt(&mut app, ROW, LATE, |target| target);
        let other = hold_attempt(&mut app, ROW_B, OTHER, |target| target);
        app.remote.send_failure(LATE, refusal);
        run_out_the_window(&mut app);

        app.drain_auto_attach_results();

        assert_eq!(saved_marks(&app), marks);
        assert_attempt_ended(&app, ROW_B, &other);
        assert_reselecting_starts_nothing(&mut app);
    }
}

/// Given 재연결 시간이 끝낸 시도와 같은 대상의 다른 행이 진행 중인 자동 연결, When 옛 시도의 거절이 뒤늦게 도착해
/// 대상을 막으면, Then 다른 행의 시도도 그 자리에서 끝난다.
#[test]
fn a_late_refusal_ends_the_attempt_of_another_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_ends_the_attempt_of_another_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    // 앞의 `App` 이 저장한 표지를 읽지 않게 먼저 모두 만든다. `App` 은 커서 힙에 둔다.
    let apps: Vec<_> = (0..2)
        .map(|_| Box::new(expire_while_connecting(&event_loop)))
        .collect();
    for (mut app, (refusal, marks)) in apps.into_iter().zip(blocking_refusals()) {
        super::occupied_block_tests::push_row(&mut app, ROW_B, binding());
        let other = hold_attempt(&mut app, ROW_B, OTHER, |target| target);
        app.remote.send_failure(LATE, refusal);

        app.collect_connection_results();

        assert_eq!(saved_marks(&app), marks);
        assert_attempt_ended(&app, ROW_B, &other);
        assert_reselecting_starts_nothing(&mut app);
    }
}

/// Given 같은 상황에서 한 행은 명시적으로, 셋째 행은 자동으로 연결 중일 때, When 옛 시도의 거절이 도착하면, Then 셋째
/// 행의 시도만 끝나고 명시적 연결은 이어진다.
#[test]
fn a_late_refusal_ends_only_the_automatic_attempts_of_its_target() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_ends_only_the_automatic_attempts_of_its_target",
    ) {
        return;
    }
    const ROW_C: u32 = 9_400;
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for (refusal, _) in blocking_refusals() {
        let mut app = expire_while_connecting(&event_loop);
        push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
        super::occupied_block_tests::push_row(&mut app, ROW_C, binding());
        let automatic = hold_attempt(&mut app, ROW_C, OTHER, |target| target);
        app.connect_saved_row(ROW_B, true);
        app.remote.send_failure(LATE, refusal);

        app.collect_connection_results();

        assert_eq!(saved_marks(&app), (false, false));
        assert_attempt_ended(&app, ROW_C, &automatic);
        assert!(app.row_blocked(ROW_C));
        assert!(!app.row_blocked(ROW_B));
        assert!(app.remote.active.contains(&ROW_B), "the connect goes on");
        let attempts = app.state.mirror_attempts.endpoint_snapshot();
        assert!(matches!(
            attempts.as_slice(),
            [(token, target)] if token.is_active() && target.row == Some(ROW_B)
        ));
    }
}

/// 다른 행이 결과를 기다리는 연결.
pub(super) const OTHER: ConnectionTicket = ConnectionTicket(2);

/// 같은 대상의 `row` 의 연결을 결과 없이 대기시킨다. 세션이 있는 행은 재연결, 없는 행은 첫 연결이다.
pub(super) fn hold_attempt(
    app: &mut crate::app::App,
    row: u32,
    ticket: ConnectionTicket,
    adjust: impl FnOnce(
        crate::app::attach::attach_client::pending::PendingMirrorInstall,
    ) -> crate::app::attach::attach_client::pending::PendingMirrorInstall,
) -> tasty_remote::outbound::AttemptToken {
    app.ensure_row_token(row);
    let session = app
        .remote
        .sessions
        .iter()
        .position(|session| session.state.saved_row == Some(row));
    let target = match session {
        Some(index) => app
            .mirror_install_target(None, Some(row), Some(index), false)
            .expect("a reconnect target"),
        None => first_connect_target_of(app, row),
    };
    let token = app
        .remote
        .begin_attempt(Some(row), Some(binding()))
        .expect("an attempt");
    app.remote.hold_connecting(ticket, token.clone());
    app.state
        .mirror_attempts
        .register_connection(ticket, adjust(target));
    app.remote.active.insert(row);
    token
}

/// `row` 의 시도가 취소되고 대기와 진행 표지가 남지 않았는지.
pub(super) fn assert_attempt_ended(
    app: &crate::app::App,
    row: u32,
    token: &tasty_remote::outbound::AttemptToken,
) {
    assert!(!token.is_active(), "the worker is told to stop");
    assert_eq!(
        super::force_detach_round_tests::ticket_of(app, row),
        None,
        "nothing waits for a result"
    );
    assert!(!app.remote.active.contains(&row));
}

/// Given 사용자가 끊어 버린 시도, When 그 시도의 점유 거절이 뒤늦게 도착하면, Then 대상에 표지를 남기지 않는다.
#[test]
fn a_late_refusal_of_a_user_disconnect_marks_nothing() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_refusal_of_a_user_disconnect_marks_nothing",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = super::force_detach_result_tests::reconnecting_app(&event_loop);
    let target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .unwrap();
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_connecting(LATE, token);
    app.state.mirror_attempts.register_connection(LATE, target);
    app.remote.active.insert(ROW);
    app.disconnect_mirror_workspace(ROW);
    refuse_late(&mut app, held_by(43));
    assert_eq!(saved_marks(&app), (false, false));
}

/// 버린 시도가 연 링크. 행의 직전 연결(번호 42)보다 뒤에 같은 서버가 발급한 번호다.
const ABANDONED: tasty_ipc::remote_link::ResumeClaim = tasty_ipc::remote_link::ResumeClaim {
    client: 44,
    ..ANOTHER_LINK
};

/// 준비된 연결을 주는 상대([`ready_server`])의 링크. 번호는 가짜 상대가 정한다.
const PREPARED: tasty_ipc::remote_link::ResumeClaim = tasty_ipc::remote_link::ResumeClaim {
    client: 7,
    instance: 6,
    explicit: false,
};

/// 다시 시작해 인스턴스가 바뀐 서버. 연결을 받아들이고 workspace 를 보낸다.
fn ready_server() -> (
    super::attach_peer::PeerAddress,
    std::sync::mpsc::Receiver<super::attach_peer::PeerSide>,
) {
    super::attach_peer::refusing_peer_as(
        "00000000000000000000000000000006",
        super::attach_peer::terminal_workspace(),
    )
}

fn saved_link(app: &crate::app::App) -> Option<tasty_ipc::remote_link::ResumeClaim> {
    app.services
        .registries
        .remote_last_links
        .read(|links| links.get(&binding()))
}

/// `link` 가 행의 직전 연결로 남고 저장됐으며, 행을 다시 골라 시작한 자동 연결이 그 링크를 싣는지.
fn assert_the_next_automatic_connect_resumes(
    app: &mut crate::app::App,
    link: tasty_ipc::remote_link::ResumeClaim,
) {
    assert_eq!(app.remote.last_links.get(&ROW), Some(&link));
    assert_eq!(saved_link(app), Some(link));
    assert!(!app.row_blocked(ROW));
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    let (_, target) = super::explicit_join_tests::only_endpoint(app);
    assert!(!target.explicit);
    let (_gate, handshake) = std::sync::mpsc::channel();
    let gates = super::attach_peer::PeerGates {
        handshake: Some(handshake),
        notice: None,
    };
    let (address, _peer) = super::attach_peer::serve(gates, |_| {});
    app.queue_direct_mirror_connection(target, address.port, 3, Some(address.record))
        .expect("queued");
    let (_, sent) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert_eq!(sent.sent_resume, Some(link));
}

/// Given 답을 받지 못하고 끝난 링크의 실패가 도착한 행, When 재연결 시간이 끝나면, Then 그 링크가 직전 연결로 남아
/// 다음 자동 연결이 잇는다. 서버가 그 링크를 양보로 넘겼으면 이 번호로 알아보고 거절한다.
#[test]
fn an_unanswered_link_collected_with_the_expiry_is_resumed_next() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_unanswered_link_collected_with_the_expiry_is_resumed_next",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let failure = tasty_remote::transport::UnansweredLink::dropped(ABANDONED);
    let mut app = expire_with_a_refusal(&event_loop, failure);
    assert_the_next_automatic_connect_resumes(&mut app, ABANDONED);
}

/// Given 준비됐지만 설치 전에 전송이 끊긴 연결을 가진 행, When 재연결 시간이 끝나면, Then 그 연결이 직전 연결로
/// 남아 다음 자동 연결이 잇는다.
#[test]
fn a_ready_connection_lost_before_the_expiry_is_resumed_next() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_ready_connection_lost_before_the_expiry_is_resumed_next",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let (address, peer) = ready_server();
    let (mut app, ticket) = reconnect_to(&event_loop, address);
    drop(peer.recv_timeout(Duration::from_secs(10)).expect("a link"));
    assert!(
        holds_by(Instant::now() + Duration::from_secs(10), || {
            app.remote.collect_connections();
            app.remote
                .prepared_connection(ticket)
                .is_some_and(|prepared| {
                    prepared.transport.end.settled()
                        == Some(tasty_remote::transport_end::EndReason::Lost)
                })
        }),
        "the connection never got lost"
    );
    run_out_the_window(&mut app);

    app.apply_attach_client_output();

    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert_the_next_automatic_connect_resumes(&mut app, PREPARED);
}

/// Given 재연결 시간이 끝낸 시도, When 그 시도가 답 없이 끊긴 링크를 뒤늦게 알리면, Then 그 링크가 직전 연결로
/// 남아 다음 자동 연결이 잇는다.
#[test]
fn an_unanswered_link_after_the_expiry_is_resumed_next() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_unanswered_link_after_the_expiry_is_resumed_next",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    app.remote.send_failure(
        LATE,
        tasty_remote::transport::UnansweredLink::dropped(ABANDONED),
    );
    app.collect_connection_results();
    assert_the_next_automatic_connect_resumes(&mut app, ABANDONED);
}

/// Given 재연결 시간이 끝낸 시도, When 그 시도가 준비한 연결이 뒤늦게 도착하면, Then 설치하지 않지만 그 연결이 직전
/// 연결로 남아 다음 자동 연결이 잇는다.
#[test]
fn a_prepared_connection_after_the_expiry_is_resumed_next() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_prepared_connection_after_the_expiry_is_resumed_next",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    let (address, _peer) = ready_server();
    let (prepared, _owner) = connect_outside_the_app(address, |_| true);
    app.remote.send_prepared(LATE, prepared);
    app.collect_connection_results();
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
    assert_the_next_automatic_connect_resumes(&mut app, PREPARED);
}

/// Given 재연결 시간이 끝낸 시도와 그 뒤 같은 대상의 다른 행이 자동으로 또는 명시적으로 설치한 연결, When 옛 시도의
/// 링크가 뒤늦게 도착하면, Then 이 앱의 연결로만 기억하고 대상의 직전 연결은 새 연결 그대로다.
#[test]
fn a_late_link_does_not_replace_the_newer_link_of_another_row() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_link_does_not_replace_the_newer_link_of_another_row",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    // 새 연결과 번호의 크기를 견줄 수 없는 다른 서버 인스턴스의 링크도 본다.
    for late in [ABANDONED, PREPARED] {
        for explicit in [false, true] {
            let mut app = Box::new(if explicit {
                let mut app = expire_while_connecting(&event_loop);
                push_other_row_session_unflagged(&mut app, SessionState::Disconnected);
                app.connect_saved_row(ROW_B, true);
                install_on_the_other_row(&mut app);
                app
            } else {
                expire_then_attach_the_other_row_automatically(&event_loop)
            });

            app.remote
                .send_failure(LATE, tasty_remote::transport::UnansweredLink::dropped(late));
            app.collect_connection_results();

            assert_eq!(saved_link(&app), Some(ANOTHER_LINK), "{explicit}");
            assert_eq!(app.remote.last_links.get(&ROW_B), Some(&ANOTHER_LINK));
            assert!(!app.remote.last_links.contains_key(&ROW));
            assert!(app.remote.own_links.contains(&(late.client, late.instance)));
            assert!(!app.row_blocked(ROW));
        }
    }
}

/// Given 재연결 시간이 끝낸 시도와 그 뒤 같은 행이 더 새로 연 링크, When 옛 시도의 링크가 뒤늦게 도착하면, Then
/// 같은 서버가 앞서 발급한 번호이므로 직전 연결을 덮지 않는다.
#[test]
fn a_late_link_does_not_replace_a_newer_number_of_the_same_server() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_late_link_does_not_replace_a_newer_number_of_the_same_server",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut app = expire_while_connecting(&event_loop);
    app.remember_link(ROW, ANOTHER_LINK);
    app.remote.send_failure(
        LATE,
        tasty_remote::transport::UnansweredLink::dropped(ABANDONED),
    );
    app.collect_connection_results();
    assert_eq!(app.remote.last_links.get(&ROW), Some(&ANOTHER_LINK));
    assert_eq!(saved_link(&app), Some(ANOTHER_LINK));
    assert!(
        app.remote
            .own_links
            .contains(&(ABANDONED.client, ABANDONED.instance))
    );
}
