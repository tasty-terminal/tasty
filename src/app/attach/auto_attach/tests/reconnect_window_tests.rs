//! 재연결 시간 창이 진행 중인 시도에도 적용되는지 실제 `App` 으로 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).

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
fn first_connect_target(
    app: &crate::app::App,
) -> crate::app::attach::attach_client::pending::PendingMirrorInstall {
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    let token = app
        .engines
        .get(engine)
        .and_then(|session| session.remote.client.row_tokens.get(&ROW))
        .map(std::sync::Arc::downgrade);
    crate::app::attach::attach_client::pending::PendingMirrorInstall {
        engine,
        window: None,
        view: None,
        selection: None,
        activate: false,
        row: Some(ROW),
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
    app.remote.sessions[0].state.client_id = 42;
    let rejection = |holder| {
        tasty_remote::transport::parse_attach_descriptor(&serde_json::json!({
            "event":"attach_error","reason":"already_attached","holder":holder
        }))
        .unwrap_err()
    };
    app.on_reconnect_failure(ROW, &rejection(42), super::FailureOrigin::Message);
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    assert_eq!(app.remote.reconnect[&ROW].attempts, 1);
    app.on_reconnect_failure(ROW, &rejection(43), super::FailureOrigin::Message);
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Disconnected
    );
}
