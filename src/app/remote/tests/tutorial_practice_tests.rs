//! 원격에 연습 workspace를 만들다 그만두거나 연결에 실패한 뒤 다시 누르는 경우. 만들기 요청이 몇 번 갔고 어느
//! workspace에 붙었는지는 가짜 마스터가 적은 것으로 본다.
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use tasty_remote::outbound::ShutdownObservation;

use super::*;
use crate::app::attach::auto_attach::master_peer::{
    FIRST_CREATED, MasterEvent, MasterPeer, MasterScript, serve_master,
};

/// `script`의 마스터를 띄우고 프로필 `desk`로 확인을 마친 뒤 연습 공간 단계에 둔다.
fn confirmed(
    app: &mut App,
    window: WindowId,
    home: &TastyHomeGuard,
    script: MasterScript,
) -> MasterPeer {
    let (_, engine) = app.engines_mut().window_pair(window).unwrap();
    crate::app::attach::attach_client::tests::supply_ids(&engine);
    let record =
        tasty_ipc::connection_record::record_path_for(&home.path().join_local("tasty.port"));
    let script = MasterScript {
        info: master_info(),
        graph: graph(json!([desk_node()])),
        ..script
    };
    let master = serve_master(&record, "peer", script);
    write_desk(home, master.port);
    choose_desk(app, window);
    assert!(matches!(checked(app, window), CheckState::Succeeded { .. }));
    tutorial(app, window).advance();
    master
}

fn press(app: &mut App, window: WindowId) {
    let ticket = tutorial(app, window).begin_preparation();
    send(app, window, TutorialRequest::Prepare { ticket });
}

fn settle(app: &mut App, window: WindowId) {
    wait(app, "the preparation never ended", |app| {
        !tutorial(app, window).preparing
    });
}

fn heard(app: &mut App, master: &MasterPeer, event: MasterEvent) {
    wait(app, "the master never got there", |_| {
        master.events.try_iter().any(|got| got == event)
    });
}

/// 연습 공간이 `attached`의 마지막에 붙어 준비됐고 만들기 요청은 `creations`번이다.
fn assert_ready(
    app: &mut App,
    window: WindowId,
    master: &MasterPeer,
    creations: u32,
    attached: &[u32],
) {
    assert_eq!(tutorial(app, window).setup_error, None);
    assert!(tutorial(app, window).practice.is_some());
    assert_eq!(master.creations(), creations);
    assert_eq!(master.attached(), attached);
}

fn gate() -> (Sender<()>, Option<std::sync::mpsc::Receiver<()>>) {
    let (open, gate) = channel();
    (open, Some(gate))
}

#[test]
fn pressing_again_after_a_cancel_waits_for_the_same_creation() {
    alone!("pressing_again_after_a_cancel_waits_for_the_same_creation");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (open, creation) = gate();
        let script = MasterScript {
            creation,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Creating);
        tutorial(app, window).cancel_preparation();
        app.poll_remote_browsers();
        press(app, window);
        assert!(tutorial(app, window).preparing);
        open.send(()).unwrap();
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED]);
    });
}

/// 답이 첫 대기(5초)를 넘겨도 같은 채널에서 다시 물어 처음 만든 workspace에 붙는다. 붙잡는 동안 채널에는 Ping만
/// 오가므로, 채널이 그 침묵에 끊기지 않는지도 함께 본다.
#[test]
fn a_creation_answered_late_is_asked_for_again_and_makes_one_workspace() {
    alone!("a_creation_answered_late_is_asked_for_again_and_makes_one_workspace");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (open, creation) = gate();
        let script = MasterScript {
            creation,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Creating);
        tasty_utils::time::sleep(tasty_remote::browse::PROBE_TIMEOUT * 2 + Duration::from_secs(1));
        app.poll_remote_browsers();
        assert!(tutorial(app, window).preparing);
        open.send(()).unwrap();
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED]);
    });
}

/// 만들기의 답을 기다리는 동안 조회를 취소하면 채널이 닫혀 작업자가 남은 대기 시간을 채우지 않고 끝난다.
#[test]
fn cancelling_while_the_creation_is_unanswered_ends_its_worker() {
    alone!("cancelling_while_the_creation_is_unanswered_ends_its_worker");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (_open, creation) = gate();
        let script = MasterScript {
            creation,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Creating);
        let cancelled = std::time::Instant::now();
        let id = only_lookup(app);
        app.remote.cancel_browser(id);
        app.remote.begin_shutdown();
        wait(app, "the worker never ended", |app| {
            app.remote.shutdown_observation() == ShutdownObservation::Joined
        });
        assert!(cancelled.elapsed() < tasty_remote::create::CREATE_REASK_TIMEOUT);
    });
}

#[test]
fn a_workspace_reported_after_the_cancel_is_used_by_the_next_press() {
    alone!("a_workspace_reported_after_the_cancel_is_used_by_the_next_press");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (open, creation) = gate();
        let script = MasterScript {
            creation,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Creating);
        tutorial(app, window).cancel_preparation();
        open.send(()).unwrap();
        wait(app, "the late answer never arrived", |app| {
            let id = only_lookup(app);
            matches!(
                app.state.remote_browsers[&id].tutorial,
                Some(TutorialStage::Checked)
            )
        });
        assert!(tutorial(app, window).practice.is_none());
        assert_eq!(master.attached(), [0; 0]);
        press(app, window);
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED]);
    });
}

#[test]
fn a_retry_after_a_failed_connection_uses_the_created_workspace() {
    alone!("a_retry_after_a_failed_connection_uses_the_created_workspace");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let script = MasterScript {
            refusals: vec!["already_attached"],
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        settle(app, window);
        assert!(tutorial(app, window).setup_error.is_some());
        press(app, window);
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED; 2]);
    });
}

#[test]
fn a_workspace_gone_from_the_master_is_replaced_by_a_new_one() {
    alone!("a_workspace_gone_from_the_master_is_replaced_by_a_new_one");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let script = MasterScript {
            refusals: vec!["already_attached", "workspace_not_found"],
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        settle(app, window);
        press(app, window);
        settle(app, window);
        let attached = [FIRST_CREATED, FIRST_CREATED, FIRST_CREATED + 1];
        assert_ready(app, window, &master, 2, &attached);
    });
}

#[test]
fn cancelling_before_the_request_is_sent_creates_nothing() {
    alone!("cancelling_before_the_request_is_sent_creates_nothing");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (open, handshake) = gate();
        let script = MasterScript {
            handshake,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Asked);
        tutorial(app, window).cancel_preparation();
        app.poll_remote_browsers();
        open.send(()).unwrap();
        heard(app, &master, MasterEvent::AskEnded);
        assert_eq!(master.creations(), 0);
        press(app, window);
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED]);
    });
}

/// 만드는 중에 튜토리얼을 닫아도 보낸 만들기의 결과를 기억한다. 다시 확인한 뒤 누르면 그것을 쓴다.
#[test]
fn leaving_the_tutorial_while_creating_keeps_the_workspace_for_later() {
    alone!("leaving_the_tutorial_while_creating_keeps_the_workspace_for_later");
    let home = TastyHomeGuard::new();
    with_window(|app, window, _| {
        let (open, creation) = gate();
        let script = MasterScript {
            creation,
            ..Default::default()
        };
        let master = confirmed(app, window, &home, script);
        press(app, window);
        heard(app, &master, MasterEvent::Creating);
        tutorial(app, window).interrupt();
        app.poll_remote_browsers();
        only_lookup(app);
        let tutorial_now = tutorial(app, window);
        tutorial_now.progress[0].resume = 0;
        tutorial_now.request_start(0);
        tutorial_now.start_pending();
        tutorial_now.choose_profile("desk");
        assert!(matches!(checked(app, window), CheckState::Succeeded { .. }));
        tutorial(app, window).advance();
        press(app, window);
        open.send(()).unwrap();
        settle(app, window);
        assert_ready(app, window, &master, 1, &[FIRST_CREATED]);
        app.poll_remote_browsers();
        only_lookup(app);
    });
}
