//! 서버가 연결을 준비하는 동안(첫 Control 전) 점유를 강제로 풀어 보낸 거절을, 실제 `App` 의 출력 회차가
//! 연결된 뒤의 강제 끊김과 같이 다루는지 잰다. 새 프로세스에서 혼자 돈다(`test_rig`).
//! 시험 장치에는 View 가 없어 첫 연결 대상은 낡은 것이 되므로 재연결 대상으로 잰다.

use super::attach_peer::{PeerSide, refusing_peer};
use super::force_detach_result_tests::{assert_stopped, reconnecting_app};
use super::force_detach_round_tests::{marked, run_json};
use super::test_rig::{ROW, event_loop};
use crate::app::App;
use crate::app::attach::auto_attach::row_use::server_detached_message;
use std::time::{Duration, Instant};
use tasty_remote::client_session::SessionState;
use tasty_utils::test_wait::holds_by;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 저장 행 `ROW` 의 재연결을 첫 Control 로 `first` 를 보내는 상대에게 큐에 넣고, 그 실패를 거둘 때까지
/// 기다린다. 원 run 과 합류 run 을 단다.
fn queue_a_refused_reconnect(
    app: &mut App,
    first: serde_json::Value,
) -> (std::sync::mpsc::Receiver<PeerSide>, u64, u64) {
    let run = crate::request_runs::begin("remote.connect", None, serde_json::json!({}));
    let joined = crate::request_runs::begin("remote.connect", None, serde_json::json!({}));
    let mut target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .expect("a reconnect target");
    target.run = Some(crate::request_runs::RunGuard::new(run, "dropped"));
    app.row_waits.join_run(ROW, Some(joined));
    let (address, peer) = refusing_peer(first);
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
    (peer, run, joined)
}

/// 재연결 중인 저장 행의 연결이 첫 Control `first` 로 거절된 회차가 연결된 뒤의 강제 끊김처럼 끝났는지
/// 본다. 연결 대상에 표지를 남기고 행을 백오프 없이 끊긴 행으로 두며, run 과 합류 run 은 그 행을 쓰는
/// 요청의 `server_detached` 거절과 같은 문장으로 끝난다. 일반 실패의 행 안내는 남기지 않는다.
fn assert_a_refused_reconnect_ends_as_force_detached(first: serde_json::Value) {
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    let (_peer, run, joined) = queue_a_refused_reconnect(&mut app, first);

    app.apply_attach_client_output();

    assert_stopped(&app);
    assert!(marked(&app), "the target is marked");
    assert!(app.remote.force_detached.contains(&ROW));
    assert!(
        app.remote.refusals.notice(ROW).is_none(),
        "no failure notice"
    );
    for id in [run, joined] {
        let json = run_json(id);
        assert_eq!(json["state"], "failed", "{json}");
        assert_eq!(json["result"], server_detached_message(ROW), "{json}");
    }
}

/// Given 재연결 중인 저장 행, When 서버가 연결을 준비하는 동안 점유를 강제로 풀어 첫 Control 로 강제
/// 해제 사유의 `attach_error` 를 보내면, Then 연결된 뒤의 강제 끊김과 같이 끝난다.
#[test]
fn a_reconnect_refused_as_force_detached_stops_and_marks_the_target() {
    alone!("a_reconnect_refused_as_force_detached_stops_and_marks_the_target");
    assert_a_refused_reconnect_ends_as_force_detached(serde_json::json!({
        "event": "attach_error", "reason": "force_detached", "holder": null,
    }));
}

/// Given 재연결 중인 저장 행, When 옛 서버가 연결을 준비하는 동안의 강제 끊기를 첫 Control
/// `force_detached` 로 알리면, Then 지금 서버의 거절과 같이 끝난다.
#[test]
fn an_old_server_force_detached_first_control_stops_and_marks_the_target() {
    alone!("an_old_server_force_detached_first_control_stops_and_marks_the_target");
    assert_a_refused_reconnect_ends_as_force_detached(serde_json::json!({
        "event": "force_detached", "reason": "force_detach_workspace",
    }));
}

/// Given 재연결 중인 저장 행, When 서버가 다른 사유(`busy`)로 거절하면, Then 지금처럼 백오프로 다시 걸고
/// 강제 끊김 표지를 남기지 않는다. 강제 해제 사유만 강제 끊김으로 다룬다는 대조다.
#[test]
fn a_reconnect_refused_for_another_reason_still_backs_off() {
    alone!("a_reconnect_refused_for_another_reason_still_backs_off");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    let (_peer, _run, _joined) = queue_a_refused_reconnect(
        &mut app,
        serde_json::json!({"event": "attach_error", "reason": "busy", "holder": null}),
    );

    app.apply_attach_client_output();

    assert!(!marked(&app));
    assert!(!app.remote.force_detached.contains(&ROW));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert_eq!(slot.attempts, 1, "one backoff attempt");
    assert!(!slot.given_up);
}

/// Given 재연결 중인 저장 행, When 서버가 첫 Control 로 모르는 이벤트를 보내고 그 이벤트 이름에 강제 해제
/// 거절 문구가 들어 있으면, Then 강제 해제가 아니라 지금처럼 일반 실패로 백오프하고 표지를 남기지 않는다.
/// 거절 사유는 문구가 아니라 와이어에서 읽은 거절로만 정한다.
#[test]
fn an_unknown_first_control_naming_the_refusal_is_not_a_force_detach() {
    alone!("an_unknown_first_control_naming_the_refusal_is_not_a_force_detach");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    let (_peer, _run, _joined) = queue_a_refused_reconnect(
        &mut app,
        serde_json::json!({"event": "x workspace attach rejected: force_detached"}),
    );

    app.apply_attach_client_output();

    assert!(!marked(&app));
    assert!(!app.remote.force_detached.contains(&ROW));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    let slot = app.remote.reconnect.get(&ROW).expect("a reconnect slot");
    assert_eq!(slot.attempts, 1, "one backoff attempt");
}
