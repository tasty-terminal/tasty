//! 설정 문서를 내보내는 중에 앱을 끌 때. 창이 닫혔어도 접수한 내보내기의 결과를 종료가 거둔다.

use super::*;
use crate::app::files::file_writer::command;
use crate::app::settings::settings_share::tests::with_window;
use crate::app::shutdown::writer_drain::{WRITER_DRAIN_TIMEOUT, WriterDrain};
use crate::test_support::rerun_alone;
use std::sync::mpsc;

pub(super) fn state(file_drain: WriterDrain) -> ShutdownState {
    ShutdownState {
        phase: ShutdownPhase::StoppingPlugins,
        final_view_sequence: None,
        port_scan_deadline: None,
        profile_detection_deadline: None,
        screenshot_deadline: None,
        explorer_files_deadline: None,
        runner_stop_deadline: Instant::now(),
        observer_drain: Default::default(),
        observer_started: None,
        observer_reported: false,
        memory_drain: Default::default(),
        state_drain: Default::default(),
        file_drain,
        journal_deadline: None,
    }
}

#[test]
fn an_accepted_export_is_collected_when_the_writer_ends() {
    if !rerun_alone(
        module_path!(),
        "an_accepted_export_is_collected_when_the_writer_ends",
    ) {
        quit_while_exporting(false);
    }
}

#[test]
fn an_accepted_export_is_collected_when_the_writer_is_given_up() {
    if !rerun_alone(
        module_path!(),
        "an_accepted_export_is_collected_when_the_writer_is_given_up",
    ) {
        quit_while_exporting(true);
    }
}

/// file writer를 붙잡는 명령. 돌려준 첫 채널은 명령이 시작됐음을 알리고, 둘째 채널로 놓아준다.
fn hold_writer(app: &App) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let queue = app.services.file_command_queue();
    command::submit(
        queue.as_ref(),
        128,
        move || {
            entered.send(()).expect("the test waits");
            // 시험이 먼저 끝나면 채널이 닫혀 여기서 풀린다.
            let _released = released.recv_timeout(Duration::from_secs(15));
        },
        |_| 0,
    )
    .expect("accepted");
    (started, release)
}

/// `gives_up`이면 내보내기는 끝났지만 뒤의 명령이 남아 file writer를 기다리는 기한이 지났다.
fn quit_while_exporting(gives_up: bool) {
    let patience = Duration::from_secs(8);
    with_window(|rig| {
        let (started, release) = hold_writer(rig.app);
        started.recv_timeout(patience).expect("held");
        rig.view().share_for_test().select_every_section_for_test();
        let (path, write) = rig.export_to("out.toml");
        rig.share(write);
        assert_eq!(rig.app.state.settings_share.len(), 1);
        rig.close();
        rig.app.hand_over_window_saves();
        rig.app.stop_plugin_file_producers();
        let mut drain = WriterDrain::default();
        let later = gives_up.then(|| {
            // 같은 묶음의 결과는 함께 나온다. 뒤의 명령을 다음 묶음으로 나눈다.
            let queue = rig.app.services.file_command_queue().expect("file writer");
            let cut = queue.flush(tasty_utils::batch_writer::FlushPoint::START);
            cut.expect("the next batch");
            hold_writer(rig.app)
        });
        if gives_up {
            let now = Instant::now();
            assert!(drain.keep_waiting(1, now, "test timeout"));
            assert!(!drain.keep_waiting(1, now + WRITER_DRAIN_TIMEOUT, "test timeout"));
        } else {
            rig.app.state.shutdown = Some(state(WriterDrain::default()));
            assert!(rig.app.wait_for_file_writer_shutdown());
        }
        assert_eq!(rig.app.state.settings_share.len(), 1);
        assert!(!path.exists());
        release.send(()).expect("the writer waits");
        if let Some((started, _)) = &later {
            started.recv_timeout(patience).expect("the export ended");
            assert_eq!(rig.app.state.settings_share.len(), 1, "only the app has it");
            rig.app.state.shutdown = Some(state(drain));
            assert!(!rig.app.wait_for_file_writer_shutdown());
        } else {
            super::settings_share_tests::finish_files(rig.app);
        }
        assert!(rig.app.state.settings_share.is_empty());
        let text = std::fs::read_to_string(&path).expect("the export");
        assert!(
            text.contains("[tasty_export.sections.keybindings"),
            "{text}"
        );
        drop(later);
        // 끝난 writer 스레드를 거둘 뿐 새 작업을 만들지 않는다.
        let end = Instant::now() + patience;
        while rig.app.services.poll_file_writer_shutdown() != 0 {
            assert!(Instant::now() < end, "the writer did not end");
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
    });
}
