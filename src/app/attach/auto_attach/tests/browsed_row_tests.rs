//! 원격 팝업에서 형상이 남은 저장 행을 고르면 그 연결이 목록을 준 원격 인스턴스에만 붙는지 실제 `App` 으로 잰다.
//! 끝점의 기대 인스턴스는 worker 가 돌려준 결과에서 읽는다. 서버가 그 값으로 거절하는 판정은
//! `attach_activation` 의 `takeover_tests` 가 본다. 새 프로세스에서 혼자 돈다(`test_rig`).

use super::attach_peer::{PeerGates, serve_in_home};
use super::explicit_after_stop_tests::{blocked_resync_deferred, held, release_output};
use super::explicit_join_tests::{only_endpoint, queue_an_automatic_reconnect};
use super::force_detach_result_tests::{assert_stopped, reconnecting_app};
use super::force_detach_round_tests::ticket_of;
use super::test_rig::{ROW, binding, event_loop};
use crate::app::App;
use crate::test_support::TastyHomeGuard;
use std::time::{Duration, Instant};
use tasty_ipc::remote_link::ResumeClaim;
use tasty_remote::client_session::{SessionState, WorkspaceClose};
use tasty_remote::refusal::RowNoticeKind;
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 목록을 준 원격 인스턴스.
const BROWSED: &str = "0000000000000000000000000000000c";

type Events = winit::event_loop::EventLoop<crate::AppEvent>;

/// 저장 행의 프로필이 loopback `port` 를 가리키는 홈.
fn home_with_profile(port: u16) -> TastyHomeGuard {
    let home = TastyHomeGuard::new();
    point_profile_at(&home, port);
    home
}

fn point_profile_at(home: &TastyHomeGuard, port: u16) {
    let profile = binding().profile;
    std::fs::write(
        home.path().join_local("remote-profiles.toml"),
        format!(
            "version = 1\n\n[[profile]]\nname = \"{profile}\"\nkind = \"tasty-attach\"\n\n\
             [profile.fields]\nhost = \"127.0.0.1:{port}\"\n"
        ),
    )
    .unwrap();
}

/// 형상이 남은 행을 `phase` 로 둔 앱.
fn app_in(event_loop: &Events, phase: SessionState) -> Box<App> {
    let mut app = Box::new(reconnecting_app(event_loop));
    app.remote.sessions[0].state.phase = phase;
    app
}

/// `instance` 가 준 목록에서 저장 행의 대상을 고른다.
fn pick(app: &mut App, instance: Option<&str>) {
    let engine = app.saved_remote_row_engine(ROW).expect("the row engine");
    let target = binding();
    app.pick_browsed_workspace_for_test(
        5,
        engine,
        &target.profile,
        instance,
        target.remote_workspace,
    )
    .expect("the pick is accepted");
}

/// 행의 하나뿐인 시도가 연 끝점이 기대하는 인스턴스.
fn expected_by_the_attempt(app: &App) -> Option<String> {
    let (token, _) = only_endpoint(app);
    let outcome = app
        .remote
        .rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the endpoint worker reports");
    assert!(outcome.attempt == token, "the only attempt reports");
    let endpoint = outcome.result.expect("a loopback endpoint");
    endpoint.expected_instance().map(str::to_owned)
}

/// Given 형상이 남은 끊긴 행과 재연결 중인 행, When 원격 팝업에서 그 대상을 고르면, Then 시작한 시도의 끝점이
/// 목록을 준 인스턴스를 기대한다. 인스턴스를 모르는 조회면 기대하지 않는다.
#[test]
fn a_picked_row_that_kept_its_layout_expects_the_browsed_instance() {
    alone!("a_picked_row_that_kept_its_layout_expects_the_browsed_instance");
    let event_loop = event_loop();
    let _profile = home_with_profile(1);
    for phase in [SessionState::Disconnected, SessionState::Reconnecting] {
        for instance in [Some(BROWSED), None] {
            let mut app = app_in(&event_loop, phase);
            pick(&mut app, instance);
            assert!(only_endpoint(&app).1.explicit);
            assert_eq!(expected_by_the_attempt(&app).as_deref(), instance);
        }
    }
}

/// Given 같은 행, When 목록 없이 명시적으로 연결하거나 예약된 재연결이 돌면, Then 끝점은 프로필만 따른다.
#[test]
fn a_row_connect_without_a_listing_expects_no_instance() {
    alone!("a_row_connect_without_a_listing_expects_no_instance");
    let event_loop = event_loop();
    let _profile = home_with_profile(1);

    let mut app = app_in(&event_loop, SessionState::Disconnected);
    app.connect_saved_row(ROW, true);
    assert_eq!(expected_by_the_attempt(&app), None);

    let mut app = app_in(&event_loop, SessionState::Reconnecting);
    app.maybe_trigger_reconnect(None, None);
    assert!(!only_endpoint(&app).1.explicit);
    assert_eq!(expected_by_the_attempt(&app), None);
}

/// Given 직전 연결을 자동 요청으로 이은 재연결이 큐에 있을 때, When 원격 팝업에서 그 행을 고르면, Then 그 연결을
/// 대신한 시도가 목록을 준 인스턴스를 기대한다. 끝점을 푸는 시도에 합류하면 새 시도를 만들지 않는다.
#[test]
fn a_pick_that_replaces_an_automatic_resume_expects_the_browsed_instance() {
    alone!("a_pick_that_replaces_an_automatic_resume_expects_the_browsed_instance");
    let event_loop = event_loop();
    let _profile = home_with_profile(1);

    let mut app = app_in(&event_loop, SessionState::Reconnecting);
    app.remember_link(
        ROW,
        ResumeClaim {
            client: 42,
            instance: 0xa,
            explicit: false,
        },
    );
    let (_, _gate) = queue_an_automatic_reconnect(&mut app, None);
    pick(&mut app, Some(BROWSED));
    assert_eq!(ticket_of(&app, ROW), None, "the automatic connection ended");
    assert_eq!(expected_by_the_attempt(&app).as_deref(), Some(BROWSED));

    let mut app = app_in(&event_loop, SessionState::Reconnecting);
    app.maybe_trigger_reconnect(None, None);
    let (joined, _) = only_endpoint(&app);
    pick(&mut app, Some(BROWSED));
    assert!(only_endpoint(&app).0 == joined, "the pick joins");
    assert_eq!(expected_by_the_attempt(&app), None);
}

/// Given 멈춤이 미뤄진 행, When 원격 팝업에서 그 행을 고르면, Then 멈춤 뒤에 시작한 시도가 목록을 준 인스턴스를
/// 기대한다. 그 뒤에 목록 없이 온 명시적 연결이 있으면 그 연결을 따라 기대하지 않는다.
#[test]
fn a_pick_during_a_deferred_stop_expects_the_browsed_instance() {
    alone!("a_pick_during_a_deferred_stop_expects_the_browsed_instance");
    let event_loop = event_loop();
    let _profile = home_with_profile(1);
    for (connected_again, expected) in [(false, Some(BROWSED)), (true, None)] {
        let mut app = Box::new(blocked_resync_deferred(
            &event_loop,
            held(),
            WorkspaceClose::Idle,
        ));
        pick(&mut app, Some(BROWSED));
        assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
        if connected_again {
            app.connect_saved_row(ROW, true);
        }

        release_output(&mut app);
        app.apply_attach_client_output();

        assert_eq!(expected_by_the_attempt(&app).as_deref(), expected);
    }
}

/// Given 목록을 받은 뒤 프로필이 다른 Tasty 를 가리킬 때, When 형상이 남은 행을 고르면, Then 연결은
/// `target_changed` 로 끝나고 행은 끊긴 채 남아 자동으로 다시 시도하지 않는다. 다음 명시적 연결에는 기대가 남지
/// 않는다.
#[test]
fn a_pick_that_reaches_another_instance_leaves_the_row_disconnected() {
    alone!("a_pick_that_reaches_another_instance_leaves_the_row_disconnected");
    let event_loop = event_loop();
    let home = TastyHomeGuard::new();
    let (address, _peer) = serve_in_home(&home, PeerGates::default(), |_| {});
    point_profile_at(&home, address.port);
    let mut app = app_in(&event_loop, SessionState::Disconnected);

    pick(&mut app, Some(BROWSED));
    let until = Instant::now() + Duration::from_secs(20);
    assert!(
        holds_by(until, || {
            app.drain_auto_attach_results();
            app.remote.collect_connections();
            ticket_of(&app, ROW).is_some_and(|ticket| app.remote.connection_error(ticket).is_some())
        }),
        "the connection never failed"
    );
    app.apply_attach_client_output();

    assert_stopped(&app);
    let notice = app.remote.refusals.notice(ROW).expect("the row notice");
    assert_eq!(notice.kind, RowNoticeKind::TargetChanged);
    assert!(app.reconnect_wakeups().is_empty(), "nothing is scheduled");
    app.maybe_trigger_reconnect(Some(ROW), Some(ROW));
    app.maybe_connect_visible_row(Some(ROW), Some(ROW));
    assert!(app.state.mirror_attempts.endpoint_snapshot().is_empty());
    assert_stopped(&app);

    app.connect_saved_row(ROW, true);
    assert_eq!(expected_by_the_attempt(&app), None);
}
