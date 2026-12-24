//! 튜토리얼의 원격 확인과 연습 공간의 결과가 창의 튜토리얼에 닿는지 잰다. 창을 만들어 winit `EventLoop`를 쓰므로
//! 시험마다 새 프로세스에서 혼자 돈다.
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::Receiver;
use std::time::Instant;

use serde_json::{Value, json};
use tasty_remote::browser::BrowserUpdate;
use tasty_tutorial::{
    CheckFailure, CheckState, MarkerTarget, NetworkObservation, Reading, Requirement, Step, Topic,
    Track, TutorialRuntime,
};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by;

use super::*;
use crate::app::attach::auto_attach::attach_peer::{PeerAddress, refusing_peer, terminal_peer};
use crate::app::attach::auto_attach::test_rig::with_window;
use crate::app::files::file_writer::settle::HANG_LIMIT;
use crate::app::remote::remote_browser::BrowserRequest;
use crate::test_support::TastyHomeGuard;

const fn step(id: &'static str, requirement: Requirement) -> Step {
    Step {
        id,
        target: MarkerTarget::Summary,
        title_key: "",
        body_key: "",
        requirement,
        action: None,
        card: tasty_tutorial::Card::Callout,
    }
}

static TOPICS: [Topic; 1] = [Topic {
    track: Track::InDepth,
    id: "remote",
    revision: 1,
    title_key: "",
    desc_key: "",
    steps: &[
        step("confirm", Requirement::ConfirmMaster),
        step("prepare", Requirement::Prepare),
        step("done", Requirement::Read),
    ],
    branches: &[],
}];

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
    };
}

#[path = "tutorial_practice_tests.rs"]
mod practice;

fn tutorial(app: &mut App, window: WindowId) -> &mut TutorialRuntime {
    let view = app.view.views.get_mut(&window).expect("an open window");
    &mut view.as_main_mut().expect("a main window").state.tutorial
}

/// 창의 튜토리얼을 프로필 `desk`를 고른 확인 단계에 둔다.
fn choose_desk(app: &mut App, window: WindowId) {
    let tutorial = tutorial(app, window);
    *tutorial = TutorialRuntime::with_topics(&TOPICS);
    tutorial.request_start(0);
    tutorial.start_pending();
    tutorial.observe_network(NetworkObservation {
        profiles: Reading::Ready(vec![tasty_tutorial::AttachProfile {
            name: "desk".into(),
            ..Default::default()
        }]),
        ..Default::default()
    });
    tutorial.choose_profile("desk");
}

fn send(app: &mut App, window: WindowId, request: TutorialRequest) {
    let engine = app.engines.of_window(window).expect("a window engine");
    app.remote_browser_request(engine, BrowserRequest::Tutorial(request))
        .expect("the result goes to the tutorial");
}

fn check(app: &mut App, window: WindowId) {
    let ticket = tutorial(app, window).begin_check().expect("a check");
    let profile = "desk".to_owned();
    send(app, window, TutorialRequest::Check { ticket, profile });
}

fn wait(app: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let until = Instant::now() + HANG_LIMIT;
    let ended = holds_by(until, || {
        app.poll_remote_browsers();
        app.run_install_stage();
        done(app)
    });
    assert!(ended, "{what}");
}

fn checked(app: &mut App, window: WindowId) -> CheckState {
    check(app, window);
    wait(app, "the check never ended", |app| {
        *tutorial(app, window).check_state() != CheckState::Running
    });
    tutorial(app, window).check_state().clone()
}

/// 프로필 `desk`가 `port`를 가리키게 한다.
fn write_desk(home: &TastyHomeGuard, port: u16) {
    std::fs::write(
        home.path().join_local("remote-profiles.toml"),
        format!(
            "version = 1\n\n[[profile]]\nname = \"desk\"\nkind = \"tasty-attach\"\n\n\
             [profile.fields]\nhost = \"127.0.0.1:{port}\"\n"
        ),
    )
    .unwrap();
}

/// `answers`의 순서대로 답하는 상대. 프로필 `desk`가 이 상대를 가리킨다. 다 답하면 연결을 받지 않는다.
fn serve_desk(home: &TastyHomeGuard, answers: Vec<Value>) -> Receiver<()> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    tasty_ipc::connection_record::ConnectionRecord {
        port,
        token: tasty_ipc::connection_record::ConnectionToken::issue().unwrap(),
        instance_id: "peer".into(),
    }
    .publish(&tasty_ipc::connection_record::record_path_for(
        &home.path().join_local("tasty.port"),
    ))
    .map(std::mem::forget)
    .unwrap();
    write_desk(home, port);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for result in answers {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(socket.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let answer = json!({"jsonrpc": "2.0", "id": 1, "result": result});
            writeln!(socket, "{answer}").unwrap();
        }
        let _received = tx.send(());
    });
    rx
}

fn master_info() -> Value {
    json!({"network_role": "master", "instance_id": "peer"})
}

fn graph(others: Value) -> Value {
    let mut nodes = vec![
        json!({"device_id": "m", "depth": 0, "state": "connected", "labels": [],
        "names": []}),
    ];
    nodes.extend(others.as_array().unwrap().iter().cloned());
    json!({"config": null, "links": [], "nodes": nodes})
}

fn desk_node() -> Value {
    json!({"device_id": "d", "depth": 1, "state": "connected", "labels": [],
        "names": [{"hub": "m", "machine": "desk"}]})
}

fn confirm_master(app: &mut App, window: WindowId, home: &TastyHomeGuard) {
    choose_desk(app, window);
    let _peer = serve_desk(home, vec![master_info(), graph(json!([desk_node()]))]);
    let connected = vec!["desk".to_owned()];
    assert_eq!(checked(app, window), CheckState::Succeeded { connected });
    tutorial(app, window).advance();
    // 마스터가 스스로 맡은 실행을 가릴 기기 ID를 확인 답의 그래프에서 받아 둔다.
    assert_eq!(tutorial(app, window).remote_master_device(), Some("m"));
}

#[test]
fn a_check_reports_what_the_peer_is() {
    alone!("a_check_reports_what_the_peer_is");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        choose_desk(app, window);
        for (answers, expected) in [
            (
                vec![json!({"network_role": "leaf", "instance_id": "peer"})],
                CheckFailure::NotMaster,
            ),
            (
                vec![master_info(), graph(json!([]))],
                CheckFailure::NoConnectedNode,
            ),
            (
                vec![json!({"instance_id": "peer"})],
                CheckFailure::OldVersion,
            ),
        ] {
            let _peer = serve_desk(&home, answers);
            assert_eq!(checked(app, window), CheckState::Failed(expected));
            assert!(app.state.remote_browsers.is_empty());
        }
        let gone = serve_desk(&home, Vec::new());
        gone.recv().unwrap();
        assert!(matches!(
            checked(app, window),
            CheckState::Failed(CheckFailure::Unreachable(reason)) if !reason.is_empty()
        ));
        confirm_master(app, window, &home);
        assert_eq!(app.state.remote_browsers.len(), 1);
    });
}

fn only_lookup(app: &App) -> u64 {
    let ids: Vec<_> = app.state.remote_browsers.keys().copied().collect();
    assert_eq!(ids.len(), 1);
    ids[0]
}

#[test]
fn a_timeout_is_reported_and_a_cancelled_check_ignores_its_late_answer() {
    alone!("a_timeout_is_reported_and_a_cancelled_check_ignores_its_late_answer");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        choose_desk(app, window);
        // 연결은 받지만 답하지 않는 상대.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _peer = serve_desk(&home, Vec::new());
        write_desk(&home, silent.local_addr().unwrap().port());

        check(app, window);
        let id = only_lookup(app);
        app.apply_tutorial_update(
            id,
            BrowserUpdate::Failed {
                creating: false,
                cause: FailureCause::TimedOut,
                message: "late".into(),
            },
        );
        assert_eq!(
            *tutorial(app, window).check_state(),
            CheckState::Failed(CheckFailure::TimedOut {
                secs: BROWSE_DEADLINE.as_secs(),
            })
        );
        assert!(app.state.remote_browsers.is_empty());

        check(app, window);
        let id = only_lookup(app);
        tutorial(app, window).cancel_check();
        app.apply_tutorial_update(id, BrowserUpdate::Checked(CheckedPeer::default()));
        assert_eq!(*tutorial(app, window).check_state(), CheckState::Idle);

        // 결과가 오지 않아도 그만둔 확인의 조회는 다음 폴링에서 끝난다.
        check(app, window);
        tutorial(app, window).cancel_check();
        app.poll_remote_browsers();
        assert!(app.state.remote_browsers.is_empty());
    });
}

#[test]
fn a_failed_creation_gives_its_reason_and_keeps_the_checked_master() {
    alone!("a_failed_creation_gives_its_reason_and_keeps_the_checked_master");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        confirm_master(app, window, &home);
        for _ in 0..2 {
            let ticket = tutorial(app, window).begin_preparation();
            send(app, window, TutorialRequest::Prepare { ticket });
            wait(app, "the creation never failed", |app| {
                !tutorial(app, window).preparing
            });
            let error = tutorial(app, window)
                .setup_error
                .clone()
                .expect("a failure");
            assert!(matches!(error, SetupError::Other(Some(reason)) if !reason.is_empty()));
            only_lookup(app);
        }
        tutorial(app, window).back();
        tutorial(app, window).choose_profile("desk");
        check(app, window);
        tutorial(app, window).cancel_check();
        app.poll_remote_browsers();
        assert!(app.state.remote_browsers.is_empty());
    });
}

/// 만든 workspace에 붙는 시도를 `peer`로 보낸다.
fn connect(app: &mut App, window: WindowId, peer: PeerAddress) {
    let engine = app.engines.of_window(window).expect("a window engine");
    let ticket = tutorial(app, window).begin_preparation();
    let mut target = app
        .mirror_install_target(Some(engine), None, None, true)
        .unwrap();
    target.user = true;
    target.profile = Some("desk".into());
    target.tutorial = Some(ticket);
    app.queue_direct_mirror_connection(target, peer.port, 3, Some(peer.record))
        .unwrap();
}

#[test]
fn the_installed_workspace_becomes_the_practice_space() {
    alone!("the_installed_workspace_becomes_the_practice_space");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        confirm_master(app, window, &home);
        let (main, engine) = app.engines_mut().window_pair(window).unwrap();
        crate::app::attach::attach_client::tests::supply_ids(&engine);
        assert!(!main.state.tutorial.ready());
        let (peer, _side) = terminal_peer();
        connect(app, window, peer);
        wait(app, "the practice space never got ready", |app| {
            !tutorial(app, window).preparing
        });
        let (main, engine) = app.engines().window_pair(window).unwrap();
        assert_eq!(main.state.tutorial.setup_error, None);
        let practice = main.state.tutorial.practice.expect("a practice space");
        let index = main.state.active_workspace_index(engine.core);
        let shown = engine.workspace_at(index).unwrap();
        assert!(shown.mirror);
        assert_eq!(shown.id, practice.workspace);
        let pane = shown.pane_layout().find_pane(practice.pane).unwrap();
        assert_eq!(pane.tabs[0].id, practice.tab);
        assert!(main.state.tutorial.ready());
    });
}

#[test]
fn a_refused_connection_is_told_in_the_tutorial_instead_of_a_toast() {
    alone!("a_refused_connection_is_told_in_the_tutorial_instead_of_a_toast");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        confirm_master(app, window, &home);
        let refusal = json!({"event": "error", "reason": "already_attached"});
        let (peer, _side) = refusing_peer(refusal);
        connect(app, window, peer);
        wait(app, "the refusal never arrived", |app| {
            !tutorial(app, window).preparing
        });
        assert!(tutorial(app, window).practice.is_none());
        let error = tutorial(app, window)
            .setup_error
            .clone()
            .expect("a failure");
        assert!(matches!(error, SetupError::Other(Some(reason)) if !reason.is_empty()));
        let (main, _) = app.engines().window_pair(window).unwrap();
        assert_eq!(main.state.toasts.len(), 0);
    });
}

#[test]
fn leaving_the_tutorial_drops_the_connection_before_it_is_installed() {
    alone!("leaving_the_tutorial_drops_the_connection_before_it_is_installed");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        confirm_master(app, window, &home);
        let (peer, _side) = terminal_peer();
        connect(app, window, peer);
        tutorial(app, window).interrupt();
        app.run_install_stage();
        assert!(app.state.mirror_attempts.connection_snapshot().is_empty());
        let (_, engine) = app.engines().window_pair(window).unwrap();
        assert!(engine.workspaces().into_iter().all(|ws| !ws.mirror));
        app.poll_remote_browsers();
        assert!(app.state.remote_browsers.is_empty());
    });
}
