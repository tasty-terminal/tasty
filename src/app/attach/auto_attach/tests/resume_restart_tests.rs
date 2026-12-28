//! 저장된 원격 행의 직전 연결이 앱을 다시 시작한 뒤에도 요청에 실리는지 실제 `App` 으로 잰다. 재시작은 같은
//! 홈에서 앞의 `App` 을 버리고 새 `App` 을 만들어 재현한다(프로세스 재시작은 아니다). 새 프로세스에서 혼자
//! 돈다(`test_rig`).

use super::explicit_join_tests::{
    begin_run, only_endpoint, queue_a_reconnect, queue_an_automatic_reconnect,
};
use super::force_detach_result_tests::{
    ROW_B, assert_stopped, prepare_an_automatic_reconnect, push_other_row_session_unflagged,
    reconnecting_app,
};
use super::force_detach_round_tests::{marked, resyncing_app, run_json, ticket_of};
use super::occupied_block_tests::{push_row, refuse_reconnect};
use super::reconnect_window_tests::first_connect_target;
use super::test_rig::{ROW, app_with_saved_row, binding, event_loop};
use crate::app::App;
use crate::app::attach::attach_client::pending::PendingMirrorInstall;
use crate::core::remote_last_links::LastLinks;
use std::time::{Duration, Instant};
use tasty_ipc::remote_link::ResumeClaim;
use tasty_model::RemoteBinding;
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

type EventLoop = winit::event_loop::EventLoop<crate::AppEvent>;

const LINK: ResumeClaim = ResumeClaim {
    client: 42,
    instance: 0xa,
    explicit: false,
};

fn saved(app: &App, target: &RemoteBinding) -> Option<ResumeClaim> {
    app.services
        .registries
        .remote_last_links
        .read(|links| links.get(target))
}

/// `ROW` 가 `LINK` 를 기억한 `App` 을 버리고, 같은 홈에서 같은 대상의 행을 가진 새 `App` 을 만든다.
fn restarted(event_loop: &EventLoop, phase: Option<SessionState>) -> App {
    let path = LastLinks::config_path().expect("an isolated tasty home");
    let mut app = app_with_saved_row(event_loop, None);
    // 명시적 연결이었다는 사실은 저장하지 않는다.
    app.remember_link(
        ROW,
        ResumeClaim {
            explicit: true,
            ..LINK
        },
    );
    let until = Instant::now() + Duration::from_secs(10);
    assert!(
        holds_by(until, || {
            let list = &app.services.registries.remote_last_links;
            assert_eq!(list.poll(), Vec::<String>::new());
            list.save_status() == (1, 1, 0)
        }),
        "the link was never saved"
    );
    drop(app);
    assert_eq!(LastLinks::config_path().as_ref(), Some(&path));
    let app = app_with_saved_row(event_loop, phase);
    assert_eq!(saved(&app, &binding()), Some(LINK));
    app
}

/// Given 직전 연결을 기억한 행, When 앱을 다시 시작해 그 행이 보이면, Then 자동 연결은 저장된 번호와 인스턴스를
/// `explicit` 없이 싣는다. 명시적 연결은 `explicit` 을 싣는다.
#[test]
fn a_restored_row_resumes_its_saved_link() {
    alone!("a_restored_row_resumes_its_saved_link");
    let event_loop = event_loop();
    let mut app = restarted(&event_loop, None);

    // 시험에는 View 가 없어 첫 연결 시도는 시작되지 않는다. 그 앞에서 채운 직전 연결을 요청 옵션으로 본다.
    app.maybe_connect_visible_row(Some(ROW), None);
    let target = first_connect_target(&app);
    assert_eq!(app.attach_options(&target).resume, Some(LINK));

    app.connect_saved_row(ROW, true);
    let target = first_connect_target(&app).explicit_connect(true);
    assert_eq!(
        app.attach_options(&target).resume,
        Some(ResumeClaim {
            explicit: true,
            ..LINK
        })
    );
}

/// Given 다시 시작한 앱의 자동 연결, When 서버가 양보로 끊긴 연결을 잇는 요청이라 `force_detached` 로
/// 거절하면, Then 대상에 표지가 남고 그 행을 다시 골라도 시도가 시작되지 않는다.
#[test]
fn a_refused_resume_after_a_restart_stops_the_target() {
    alone!("a_refused_resume_after_a_restart_stops_the_target");
    let event_loop = event_loop();
    let mut app = restarted(&event_loop, Some(SessionState::Disconnected));
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    let (_, target) = app.state.mirror_attempts.endpoint_snapshot()[0].clone();
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(LINK));
    app.abandon_row_attempts(ROW, "the test refuses this connect itself");
    app.ensure_row_token(ROW);

    refuse_reconnect(
        &mut app,
        "0000000000000000000000000000000a",
        serde_json::json!({"event": "attach_error", "reason": "force_detached"}),
        false,
    );

    assert_stopped(&app);
    assert!(marked(&app));
    assert_eq!(app.visible_row_connect(Some(ROW), Some(1)), None);
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    assert_stopped(&app);
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// Given 같은 대상의 행 둘이 복원됐을 때, When 한 행이 새 연결을 설치하면, Then 다른 행은 옛 연결을 잇지 않는다.
/// 서버가 옛 번호를 거절하면 이 앱이 붙어 있는 대상이 막히기 때문이다.
#[test]
fn a_new_link_of_the_target_replaces_the_restored_one() {
    alone!("a_new_link_of_the_target_replaces_the_restored_one");
    let event_loop = event_loop();
    let mut app = restarted(&event_loop, None);
    push_row(&mut app, ROW_B, binding());
    let newer = ResumeClaim { client: 50, ..LINK };
    app.note_installed_link(ROW, Some(newer), false);
    app.maybe_connect_visible_row(Some(ROW_B), None);
    assert!(!app.remote.last_links.contains_key(&ROW_B));
    assert_eq!(saved(&app, &binding()), Some(newer));
}

/// Given 같은 대상의 행 둘 가운데 한 행이 붙은 뒤 양보로 끊겼지만 통지를 받지 못했을 때, When 다른 행이 자동으로
/// 연결하면, Then 앞 행의 연결을 `explicit` 없이 싣되 자기 직전 연결로 삼지 않는다. 서버가 그 요청을
/// `force_detached` 로 거절하면 두 행 모두 자동으로 붙지 않는다.
#[test]
fn another_row_of_the_target_resumes_the_link_that_missed_its_yield_notice() {
    alone!("another_row_of_the_target_resumes_the_link_that_missed_its_yield_notice");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Disconnected));
    push_row(&mut app, ROW_B, binding());
    app.note_installed_link(
        ROW_B,
        Some(ResumeClaim {
            explicit: true,
            ..LINK
        }),
        false,
    );

    app.maybe_connect_visible_row(Some(ROW), Some(1));
    let (_, target) = app.state.mirror_attempts.endpoint_snapshot()[0].clone();
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(LINK));
    assert!(!app.remote.last_links.contains_key(&ROW));
    // 사용자가 요청한 연결은 빌려 온 연결 없이 나가 서버가 새 연결로 받는다.
    let explicit = target.explicit_connect(true);
    assert_eq!(app.attach_options(&explicit).resume, None);
    app.abandon_row_attempts(ROW, "the test refuses this connect itself");
    app.ensure_row_token(ROW);

    refuse_reconnect(
        &mut app,
        "0000000000000000000000000000000a",
        serde_json::json!({"event": "attach_error", "reason": "force_detached"}),
        false,
    );

    assert_stopped(&app);
    assert!(marked(&app));
    for row in [ROW, ROW_B] {
        assert!(app.row_blocked(row), "{row}");
        assert_eq!(app.visible_row_connect(Some(row), Some(1)), None, "{row}");
        app.maybe_connect_visible_row(Some(row), Some(1));
        app.maybe_trigger_reconnect(Some(row), Some(1));
        assert!(!app.remote.active.contains(&row), "{row}");
    }
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// Given 붙었다가 끊긴 행과, 그 뒤 같은 대상에 더 새 연결을 설치하고 양보 통지를 놓친 행, When 앞 행이 자동으로
/// 연결하면, Then 자기의 옛 연결이 아니라 대상의 최신 연결을 `explicit` 없이 싣되 자기 것으로 삼지 않는다. 서버가
/// `force_detached` 로 거절하면 두 행 모두 자동으로 붙지 않는다.
#[test]
fn an_earlier_row_resumes_the_newer_link_of_its_target() {
    alone!("an_earlier_row_resumes_the_newer_link_of_its_target");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, Some(SessionState::Disconnected));
    push_row(&mut app, ROW_B, binding());
    let newer = ResumeClaim { client: 50, ..LINK };
    app.note_installed_link(ROW, Some(LINK), false);
    app.note_installed_link(ROW_B, Some(newer), false);

    app.maybe_connect_visible_row(Some(ROW), Some(1));
    let (_, target) = app.state.mirror_attempts.endpoint_snapshot()[0].clone();
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(newer));
    assert!(!app.remote.last_links.contains_key(&ROW));
    assert_eq!(app.remote.last_links.get(&ROW_B), Some(&newer));
    app.abandon_row_attempts(ROW, "the test refuses this connect itself");
    app.ensure_row_token(ROW);

    refuse_reconnect(
        &mut app,
        "0000000000000000000000000000000a",
        serde_json::json!({"event": "attach_error", "reason": "force_detached"}),
        false,
    );

    assert_stopped(&app);
    assert!(marked(&app));
    for row in [ROW, ROW_B] {
        assert!(app.row_blocked(row), "{row}");
        assert_eq!(app.visible_row_connect(Some(row), Some(1)), None, "{row}");
        app.maybe_connect_visible_row(Some(row), Some(1));
        app.maybe_trigger_reconnect(Some(row), Some(1));
        assert!(!app.remote.active.contains(&row), "{row}");
    }
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// 같은 대상의 다른 행이 나중에 설치하는 연결.
const NEWER: ResumeClaim = ResumeClaim { client: 50, ..LINK };

/// Given 붙었다가 끊긴 행의 자동 연결이 옛 연결을 싣고 큐에 있을 때, When 같은 대상의 다른 행이 새 연결을 설치하면,
/// Then 그 시도를 버리고 다음 예약 시도가 새 연결을 `explicit` 없이 싣는다. 버린 시도의 늦은 거절은 아무것도 막지
/// 않고, 새 시도가 `force_detached` 로 거절되면 두 행 모두 자동으로 붙지 않는다.
#[test]
fn a_newer_link_of_the_target_replaces_a_queued_older_resume() {
    alone!("a_newer_link_of_the_target_replaces_a_queued_older_resume");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_row(&mut app, ROW_B, binding());
    app.note_installed_link(ROW, Some(LINK), false);
    let (older, _gate) = queue_an_automatic_reconnect(&mut app, None);
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert_eq!(target.sent_resume, Some(LINK));

    app.note_installed_link(ROW_B, Some(NEWER), false);

    assert_eq!(ticket_of(&app, ROW), None, "the older resume is dropped");
    assert!(!app.remote.active.contains(&ROW));
    assert!(!app.mirror_install_target_is_current(&target));
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    let (token, target) = only_endpoint(&app);
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));

    app.remote.send_failure(
        older,
        anyhow::Error::new(tasty_remote::transport::ForceDetachedRefusal),
    );
    app.apply_attach_client_output();
    assert!(!marked(&app));
    assert!(token.is_active());
    app.abandon_row_attempts(ROW, "the test refuses this connect itself");

    refuse_reconnect(
        &mut app,
        "0000000000000000000000000000000a",
        serde_json::json!({"event": "attach_error", "reason": "force_detached"}),
        false,
    );

    assert_stopped(&app);
    assert!(marked(&app));
    for row in [ROW, ROW_B] {
        assert!(app.row_blocked(row), "{row}");
        app.maybe_connect_visible_row(Some(row), Some(1));
        app.maybe_trigger_reconnect(Some(row), Some(1));
        assert!(!app.remote.active.contains(&row), "{row}");
    }
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// `ROW` 의 자동 연결이 `LINK` 를 싣고 큐에 있다가 `holder` 의 점유로 거절된 회차에, 같은 대상의 다른 행이 먼저 새
/// 연결을 설치하고 설치 단계가 돈 `App`.
fn refused_in_the_round_another_row_attached(event_loop: &EventLoop, holder: u32) -> App {
    let mut app = reconnecting_app(event_loop);
    push_row(&mut app, ROW_B, binding());
    app.note_installed_link(ROW, Some(LINK), false);
    let (refused, _gate) = queue_an_automatic_reconnect(&mut app, None);
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert_eq!(target.sent_resume, Some(LINK));
    app.remote.send_failure(
        refused,
        anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
            holder: Some(holder),
            server: Some(LINK.instance),
        }),
    );
    let intake = app.observe_round();
    assert!(app.remote.connection_error(refused).is_some());

    app.note_installed_link(ROW_B, Some(NEWER), false);
    assert_eq!(ticket_of(&app, ROW), Some(refused), "the refusal is kept");
    app.finish_round(intake);

    assert_eq!(ticket_of(&app, ROW), None);
    assert!(!app.remote.last_links.contains_key(&ROW));
    assert_eq!(saved(&app, &binding()), Some(NEWER));
    app
}

/// Given 다른 client 의 점유 거절을 이미 받은 자동 연결, When 같은 회차에 같은 대상의 다른 행이 먼저 연결을 설치하면,
/// Then 거절을 버리지 않고 처리해 대상이 막히고 그 행의 자동 시도가 새로 시작되지 않는다.
#[test]
fn a_refusal_that_arrived_before_a_newer_link_still_blocks_the_target() {
    alone!("a_refusal_that_arrived_before_a_newer_link_still_blocks_the_target");
    let event_loop = event_loop();
    let mut app = refused_in_the_round_another_row_attached(&event_loop, 43);
    assert_stopped(&app);
    assert!(marked(&app));
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    assert_stopped(&app);
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// Given 그 거절이 이 행의 직전 연결의 정리 지연일 때, When 같은 순서로 처리하면, Then 남의 점유로 읽지 않아 막지 않고
/// 다음 시도는 대상의 최신 연결을 싣는다.
#[test]
fn an_own_link_refusal_that_arrived_before_a_newer_link_only_backs_off() {
    alone!("an_own_link_refusal_that_arrived_before_a_newer_link_only_backs_off");
    let event_loop = event_loop();
    let mut app = refused_in_the_round_another_row_attached(&event_loop, LINK.client);
    assert!(!app.row_blocked(ROW));
    assert!(!marked(&app));
    assert_eq!(
        app.remote.sessions[0].state.phase,
        SessionState::Reconnecting
    );
    assert_eq!(app.remote.reconnect[&ROW].attempts, 1);
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    let (_, target) = only_endpoint(&app);
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
}

fn occupied_by(holder: u32) -> anyhow::Error {
    anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
        holder: Some(holder),
        server: Some(LINK.instance),
    })
}

/// `row` 가 `LINK` 로 붙은 뒤, 같은 대상의 `ROW` 가 `LINK` 의 점유로 거절된 회차에 `newer_row` 가 먼저 새 연결을
/// 설치하고 설치 단계가 돈다.
fn refuse_by_a_replaced_link(app: &mut App, row: u32, newer_row: u32) {
    app.note_installed_link(row, Some(LINK), false);
    let (refused, _gate) = queue_an_automatic_reconnect(app, None);
    app.remote.send_failure(refused, occupied_by(LINK.client));
    let intake = app.observe_round();
    assert!(app.remote.connection_error(refused).is_some());
    app.note_installed_link(newer_row, Some(NEWER), false);
    assert!(!app.remote.last_links.values().any(|link| *link == LINK));
    app.finish_round(intake);
    assert_eq!(ticket_of(app, ROW), None, "the refusal is handled");
}

/// Given 같은 대상의 세 행 가운데 하나가 붙었고 다른 행이 그 연결의 점유로 거절됐을 때, When 같은 회차에 셋째 행이
/// 먼저 새 연결을 설치해 앞선 기록이 지워지면, Then 남의 점유로 읽지 않아 대상이 막히지 않고, 셋째 행은 일반 단절
/// 뒤 자동으로 재연결한다.
#[test]
fn a_refusal_by_a_forgotten_link_of_another_row_blocks_nothing() {
    alone!("a_refusal_by_a_forgotten_link_of_another_row_blocks_nothing");
    const ROW_C: u32 = 9_400;
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_other_row_session_unflagged(&mut app, SessionState::Connected);
    app.ensure_row_token(ROW_B);
    push_row(&mut app, ROW_C, binding());

    refuse_by_a_replaced_link(&mut app, ROW_C, ROW_B);

    for row in [ROW, ROW_B, ROW_C] {
        assert!(!app.row_blocked(row), "{row}");
    }
    assert!(!marked(&app));
    assert!(!app.remote.last_links.contains_key(&ROW));
    crate::app::attach::attach_client::tests::settle_transport_end(
        &app.remote.sessions[1],
        tasty_remote::transport_end::EndReason::Lost,
    );
    app.apply_attach_client_output();
    app.maybe_trigger_reconnect(Some(ROW_B), Some(ROW_B));
    let (_, target) = only_endpoint(&app);
    assert_eq!(target.row, Some(ROW_B));
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
}

/// Given 같은 대상의 두 행, When 한 행이 새 연결로 다시 붙은 회차에 그 행의 옛 연결을 점유자로 든 다른 행의 거절이
/// 뒤이어 처리되면, Then 대상이 막히지 않는다.
#[test]
fn a_refusal_by_an_overwritten_link_of_another_row_blocks_nothing() {
    alone!("a_refusal_by_an_overwritten_link_of_another_row_blocks_nothing");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_row(&mut app, ROW_B, binding());

    refuse_by_a_replaced_link(&mut app, ROW_B, ROW_B);

    for row in [ROW, ROW_B] {
        assert!(!app.row_blocked(row), "{row}");
    }
    assert!(!marked(&app));
}

/// `ROW` 의 자동 연결이 `LINK` 를 싣고 큐에 있고, 관측을 마친 회차에 `holder` 의 점유 거절이 결과 채널에 도착한 뒤
/// 같은 대상의 다른 행이 새 연결을 설치한 `App`. 그 회차의 설치 단계까지 돌았다.
fn refused_after_the_observation(event_loop: &EventLoop, holder: u32) -> App {
    let mut app = reconnecting_app(event_loop);
    push_row(&mut app, ROW_B, binding());
    app.note_installed_link(ROW, Some(LINK), false);
    let (refused, _gate) = queue_an_automatic_reconnect(&mut app, None);
    let intake = app.observe_round();
    assert_eq!(app.remote.connection_error(refused), None);
    app.remote.send_failure(refused, occupied_by(holder));

    app.note_installed_link(ROW_B, Some(NEWER), false);
    assert_eq!(ticket_of(&app, ROW), None, "the older resume is dropped");
    app.finish_round(intake);
    assert!(!marked(&app), "the refusal is not collected mid-round");
    app
}

/// 다음 회차가 버린 연결의 점유 거절을 거두면 대상이 막히고 `ROW` 의 자동 요청이 더 나가지 않는지.
fn assert_the_late_refusal_stops_the_row(app: &mut App) {
    app.apply_attach_client_output();
    assert_stopped(app);
    assert!(marked(app));
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    app.maybe_connect_visible_row(Some(ROW), Some(1));
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
}

/// Given 새 연결에 밀려 버린 자동 연결의 점유 거절이 아직 결과 채널에 있을 때, When 다음 회차가 그것을 거두면, Then
/// 대상이 막히고 재연결 예약이 멈춘다.
#[test]
fn a_late_refusal_of_a_dropped_older_resume_still_blocks_the_target() {
    alone!("a_late_refusal_of_a_dropped_older_resume_still_blocks_the_target");
    let event_loop = event_loop();
    let mut app = refused_after_the_observation(&event_loop, 43);
    assert_the_late_refusal_stops_the_row(&mut app);
}

/// Given 같은 순서에서 그 행이 다음 자동 시도를 이미 시작했을 때, When 거절을 거두면, Then 그 시도도 끝난다.
#[test]
fn a_late_refusal_of_a_dropped_older_resume_ends_the_next_attempt() {
    alone!("a_late_refusal_of_a_dropped_older_resume_ends_the_next_attempt");
    let event_loop = event_loop();
    let mut app = refused_after_the_observation(&event_loop, 43);
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    let (next, _) = only_endpoint(&app);
    assert_the_late_refusal_stops_the_row(&mut app);
    assert!(!next.is_active());
}

/// Given 같은 순서에서 점유자가 이 앱의 앞선 연결일 때, When 다음 회차가 거절을 거두면, Then 막지 않고 다음 시도가
/// 대상의 최신 연결을 `explicit` 없이 싣는다.
#[test]
fn a_late_own_link_refusal_of_a_dropped_older_resume_blocks_nothing() {
    alone!("a_late_own_link_refusal_of_a_dropped_older_resume_blocks_nothing");
    let event_loop = event_loop();
    let mut app = refused_after_the_observation(&event_loop, LINK.client);

    app.apply_attach_client_output();

    assert!(!app.row_blocked(ROW));
    assert!(!marked(&app));
    assert!(app.remote.refusals.notice(ROW).is_none());
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    let (_, target) = only_endpoint(&app);
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
}

const NEWEST: ResumeClaim = ResumeClaim { client: 51, ..LINK };

/// `ROW` 의 자동 연결이 `LINK` 를 싣고 큐에 있다가 같은 대상의 `ROW_B` 가 설치한 새 연결에 밀려 버려지고, `newer_row`
/// 가 연결을 한 번 더 설치한 뒤에야 `holder` 의 점유 거절이 결과 채널에 도착한 `App`.
/// 버려진 worker 의 취소 결과가 거절보다 먼저 오지 않도록 worker 없이 등록한다.
fn refused_after_a_second_install(event_loop: &EventLoop, newer_row: u32, holder: u32) -> App {
    let mut app = reconnecting_app(event_loop);
    push_row(&mut app, ROW_B, binding());
    if newer_row != ROW_B {
        push_row(&mut app, newer_row, binding());
    }
    app.note_installed_link(ROW, Some(LINK), false);
    let refused = tasty_remote::pending_connection::ConnectionTicket(1);
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_connecting(refused, token);
    let mut target = app
        .mirror_install_target(None, Some(ROW), Some(0), false)
        .expect("a reconnect target");
    target.sent_resume = app.attach_options(&target).resume;
    assert_eq!(target.sent_resume, Some(LINK));
    app.state
        .mirror_attempts
        .register_connection(refused, target);
    app.remote.active.insert(ROW);

    app.note_installed_link(ROW_B, Some(NEWER), false);
    assert_eq!(ticket_of(&app, ROW), None, "the older resume is dropped");
    app.note_installed_link(newer_row, Some(NEWEST), false);

    app.remote.send_failure(refused, occupied_by(holder));
    assert!(!marked(&app), "the refusal is not collected yet");
    app
}

/// Given 새 연결에 밀려 버린 자동 연결의 결과가 아직 없을 때, When 같은 행이 더 새 연결을 또 설치한 뒤 남의 점유
/// 거절이 도착하면, Then 대상이 막히고 재연결 예약이 멈춘다.
#[test]
fn a_late_refusal_outlives_a_second_install_of_the_same_row() {
    alone!("a_late_refusal_outlives_a_second_install_of_the_same_row");
    let event_loop = event_loop();
    let mut app = refused_after_a_second_install(&event_loop, ROW_B, 43);
    assert_the_late_refusal_stops_the_row(&mut app);
}

/// Given 같은 순서에서 두 번째 연결을 셋째 행이 설치했을 때, When 남의 점유 거절이 도착하면, Then 똑같이 막힌다.
#[test]
fn a_late_refusal_outlives_an_install_of_a_third_row() {
    alone!("a_late_refusal_outlives_an_install_of_a_third_row");
    const ROW_C: u32 = 9_400;
    let event_loop = event_loop();
    let mut app = refused_after_a_second_install(&event_loop, ROW_C, 43);
    assert_the_late_refusal_stops_the_row(&mut app);
}

/// Given 같은 순서에서 점유자가 이 앱의 연결일 때, When 거절을 거두면, Then 막지 않고 다음 시도가 대상의 최신 연결을
/// `explicit` 없이 싣는다.
#[test]
fn a_late_own_link_refusal_after_a_second_install_blocks_nothing() {
    alone!("a_late_own_link_refusal_after_a_second_install_blocks_nothing");
    let event_loop = event_loop();
    let mut app = refused_after_a_second_install(&event_loop, ROW_B, NEWER.client);

    app.apply_attach_client_output();

    for row in [ROW, ROW_B] {
        assert!(!app.row_blocked(row), "{row}");
    }
    assert!(!marked(&app));
    assert!(app.remote.refusals.notice(ROW).is_none());
    app.maybe_trigger_reconnect(Some(ROW), Some(1));
    let (_, target) = only_endpoint(&app);
    assert!(!target.explicit);
    assert_eq!(app.attach_options(&target).resume, Some(NEWEST));
}

/// Given 세션 없는 행의 자동 첫 연결이 같은 대상의 새 연결에 밀려 버려진 뒤 새 시도가 시작됐을 때, When 버린 연결의
/// 점유 거절이 도착하면, Then 대상이 막히고 새 시도도 끝난다.
#[test]
fn a_late_refusal_of_a_dropped_first_connect_ends_its_next_attempt() {
    alone!("a_late_refusal_of_a_dropped_first_connect_ends_its_next_attempt");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    push_row(&mut app, ROW_B, binding());
    app.ensure_row_token(ROW);
    let ticket = tasty_remote::pending_connection::ConnectionTicket(1);
    let first = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_connecting(ticket, first);
    let target = first_connect_target(&app);
    app.state
        .mirror_attempts
        .register_connection(ticket, target);
    app.remote.active.insert(ROW);
    app.remote.send_failure(ticket, occupied_by(43));
    app.note_installed_link(ROW_B, Some(NEWER), false);
    // 시험 장치에는 View 가 없어 이어지는 첫 연결을 직접 등록한다.
    let next = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    let target = first_connect_target(&app);
    app.state
        .mirror_attempts
        .register_endpoint(next.clone(), target);
    app.remote.active.insert(ROW);

    app.apply_attach_client_output();

    assert!(marked(&app));
    assert_eq!(app.row_block_reason(ROW), Some("occupied"));
    assert!(!next.is_active());
    assert!(!app.remote.active.contains(&ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert_eq!(app.visible_row_connect(Some(ROW), Some(1)), None);
}

/// Given 이을 연결 없이 큐에 든 자동 연결과 그 결과를 기다리는 run, When 관측을 마친 회차에서 같은 대상의 다른 행이
/// 연결을 설치하면, Then 그 시도를 버리되 run 은 끝나지 않고 그 연결을 잇는 다음 시도를 기다린다.
#[test]
fn a_new_link_of_the_target_replaces_a_queued_connect_without_a_resume() {
    alone!("a_new_link_of_the_target_replaces_a_queued_connect_without_a_resume");
    let event_loop = event_loop();
    let mut app = reconnecting_app(&event_loop);
    push_row(&mut app, ROW_B, binding());
    let run = begin_run();
    let (_, _gate) = queue_an_automatic_reconnect(&mut app, Some(run));
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert_eq!(target.sent_resume, None);

    let intake = app.observe_round();
    assert_eq!(intake.tickets.len(), 1);
    app.note_installed_link(ROW_B, Some(NEWER), false);
    app.finish_round(intake);
    app.advance_row_waits();

    assert_eq!(ticket_of(&app, ROW), None);
    assert_eq!(run_json(run)["state"], "running", "{}", run_json(run));
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    let (_, target) = only_endpoint(&app);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
    assert_eq!(app.row_waits.take_runs(ROW), [run]);
}

/// Given 세션 없는 행의 자동 첫 연결이 큐에 있을 때, When 같은 대상의 다른 행이 연결을 설치하면, Then 그 시도를
/// 버리고 진행 표지를 남기지 않아 행이 다시 연결할 수 있다. 시험 장치에는 View 가 없어 바로 이어지는 첫 연결은
/// 시작되지 않는다.
#[test]
fn a_dropped_first_connect_leaves_the_row_free_to_connect() {
    alone!("a_dropped_first_connect_leaves_the_row_free_to_connect");
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    push_row(&mut app, ROW_B, binding());
    app.ensure_row_token(ROW);
    let ticket = tasty_remote::pending_connection::ConnectionTicket(1);
    let token = app
        .remote
        .begin_attempt(Some(ROW), Some(binding()))
        .unwrap();
    app.remote.hold_connecting(ticket, token.clone());
    let target = first_connect_target(&app);
    app.state
        .mirror_attempts
        .register_connection(ticket, target);
    app.remote.active.insert(ROW);

    app.note_installed_link(ROW_B, Some(NEWER), false);

    assert_eq!(ticket_of(&app, ROW), None);
    assert!(!token.is_active());
    assert!(!app.remote.active.contains(&ROW));
    assert_eq!(
        app.visible_row_connect(Some(ROW), Some(ROW)),
        Some((ROW, false))
    );
}

/// Given 옛 연결을 잇는 재동기화 연결이 큐에 있을 때, When 관측을 마친 회차에서 같은 대상의 다른 행이 새 연결을
/// 설치하면, Then 그 연결을 버리고 같은 회차에 재연결 중이 되며 다음 시도가 새 연결을 싣는다.
#[test]
fn a_newer_link_of_the_target_ends_a_queued_resync() {
    alone!("a_newer_link_of_the_target_ends_a_queued_resync");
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
    app.note_installed_link(ROW, Some(LINK), false);
    app.apply_attach_client_output();
    let (_, target) = app.state.mirror_attempts.connection_snapshot()[0].clone();
    assert!(target.resync);
    assert_eq!(target.sent_resume, Some(LINK));

    let intake = app.observe_round();
    app.note_installed_link(ROW_B, Some(NEWER), false);
    app.finish_round(intake);

    assert_eq!(ticket_of(&app, ROW), None);
    let state = &app.remote.sessions[0].state;
    assert_eq!(state.phase, SessionState::Reconnecting);
    assert_eq!(state.resync_pending, None);
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    let (_, target) = only_endpoint(&app);
    assert!(!target.explicit && !target.resync);
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
}

/// Given 사용자가 요청한 연결, 서버가 이미 받아들인 자동 연결, 끝점을 해석하는 자동 시도, When 같은 대상의 다른 행이
/// 새 연결을 설치하면, Then 모두 남는다. 다른 대상의 행이 설치하면 큐에 든 자동 연결도 남는다.
#[test]
fn a_newer_link_of_the_target_keeps_the_attempts_it_does_not_outdate() {
    alone!("a_newer_link_of_the_target_keeps_the_attempts_it_does_not_outdate");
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
    let by_user: [fn(PendingMirrorInstall) -> PendingMirrorInstall; 2] = [
        |target| target.explicit_connect(true),
        |target| PendingMirrorInstall {
            user: true,
            ..target
        },
    ];
    for adjust in by_user {
        app.note_installed_link(ROW, Some(LINK), false);
        let (ticket, _gate) = queue_a_reconnect(&mut app, adjust);
        app.note_installed_link(ROW_B, Some(NEWER), false);
        assert_eq!(ticket_of(&app, ROW), Some(ticket));
        assert!(app.remote.active.contains(&ROW));
        app.abandon_row_attempts(ROW, "the test starts another connection");
    }

    app.note_installed_link(ROW, Some(LINK), false);
    let (ticket, _gate) = queue_an_automatic_reconnect(&mut app, None);
    app.note_installed_link(UNRELATED, Some(NEWER), false);
    assert_eq!(ticket_of(&app, ROW), Some(ticket), "another target");
    app.abandon_row_attempts(ROW, "the test starts another connection");

    let _socket = prepare_an_automatic_reconnect(&mut app);
    let accepted = ticket_of(&app, ROW).expect("the accepted connection");
    app.note_installed_link(ROW_B, Some(NEWER), false);
    assert_eq!(ticket_of(&app, ROW), Some(accepted));
    app.abandon_row_attempts(ROW, "the test starts another connection");

    app.note_installed_link(ROW, Some(LINK), false);
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    let (before, _) = only_endpoint(&app);
    app.note_installed_link(ROW_B, Some(NEWER), false);
    let (after, target) = only_endpoint(&app);
    assert_eq!(after.id(), before.id());
    assert!(after.is_active());
    assert_eq!(app.attach_options(&target).resume, Some(NEWER));
}

/// Given 연결 대상마다 저장한 직전 연결, Then 값이 바뀔 때만 쓰고, 저장 행이 아닌 mirror 의 연결은 저장하지
/// 않으며, 서버 인스턴스를 모르는 연결을 설치하거나 대상의 마지막 행을 없애면 지운다.
#[test]
fn a_saved_link_lives_as_long_as_a_row_of_its_target() {
    alone!("a_saved_link_lives_as_long_as_a_row_of_its_target");
    const AGENT_MIRROR: u32 = 9_400;
    let event_loop = event_loop();
    let mut app = app_with_saved_row(&event_loop, None);
    let revision = |app: &App| app.services.registries.remote_last_links.save_status().0;
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    let mut mirror = tasty_model::Workspace::new_with_terminal_marker(
        AGENT_MIRROR,
        "agent".to_string(),
        AGENT_MIRROR + 1,
        AGENT_MIRROR + 2,
        AGENT_MIRROR + 3,
    );
    mirror.mirror = true;
    app.engines
        .get_mut(engine)
        .expect("the row engine")
        .push_mirror_workspace(mirror);
    app.remember_link(AGENT_MIRROR, LINK);
    assert_eq!(app.remote.last_links.get(&AGENT_MIRROR), Some(&LINK));
    assert_eq!(revision(&app), 0, "a mirror without a row is not saved");

    app.remember_link(ROW, LINK);
    app.remember_link(ROW, LINK);
    assert_eq!(revision(&app), 1, "the same link is written once");
    app.note_installed_link(ROW, None, false);
    assert_eq!(saved(&app, &binding()), None);
    assert!(!app.remote.last_links.contains_key(&ROW));

    app.remember_link(ROW, LINK);
    push_row(&mut app, ROW_B, binding());
    // 시험 장치의 창에는 화면이 없어 창 쪽 정리는 workspace 를 찾지 못한다. parked engine 에서 지운다.
    let (state, _) = crate::state::tests::test_state();
    app.engines
        .park(winit::window::WindowId::from(u64::MAX - 2), state)
        .expect("the row's window is parked");
    app.apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);
    assert_eq!(
        saved(&app, &binding()),
        Some(LINK),
        "a row of the target is left"
    );
    app.apply_saved_row_action(ROW_B, crate::intent::SavedRowAction::CloseLocally);
    assert_eq!(saved(&app, &binding()), None);
}

/// Given 비어 있거나 일부 키가 빠진 저장 파일, When 앱을 시작하면, Then 읽을 수 있는 대상의 연결만 채우고 나머지
/// 대상은 직전 연결이 없는 것으로 본다.
#[test]
fn an_incomplete_link_file_restores_only_its_readable_links() {
    alone!("an_incomplete_link_file_restores_only_its_readable_links");
    let event_loop = event_loop();
    let path = LastLinks::config_path().expect("an isolated tasty home");
    std::fs::write(&path, "").expect("write the empty file");
    let app = app_with_saved_row(&event_loop, None);
    assert!(app.remote.restored_links.is_empty());
    drop(app);

    let RemoteBinding {
        profile,
        remote_workspace,
    } = binding();
    std::fs::write(
        &path,
        format!(
            "[[link]]\nprofile = \"other\"\nremote_workspace = 7\n\n\
             [[link]]\nprofile = \"{profile}\"\nremote_workspace = {remote_workspace}\nclient = 42\n\
             instance = \"0000000000000000000000000000000a\"\n"
        ),
    )
    .expect("write the partial file");
    let mut app = app_with_saved_row(&event_loop, None);
    assert_eq!(app.remote.restored_links.len(), 1);
    app.maybe_connect_visible_row(Some(ROW), None);
    assert_eq!(app.remote.last_links.get(&ROW), Some(&LINK));
}
