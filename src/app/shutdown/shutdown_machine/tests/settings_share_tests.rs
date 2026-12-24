//! 설정 창의 저장이나 내보내기를 기다리는 동안 앱을 끌 때. 접수한 저장은 끝까지 기다리고, 시작하지 않은 다음 일은
//! 하지 않는다.

use super::*;
use crate::app::journal::settings_conform_pending_tests::parked_settings;
use crate::app::settings::settings_share::tests::{shortcut, with_window};
use crate::app::shutdown::writer_drain::WriterDrain;
use crate::test_support::rerun_alone;
use tasty_utils::local_path::LocalPathExt as _;

#[test]
fn quitting_keeps_the_accepted_saves_and_drops_the_next_step() {
    if rerun_alone(
        module_path!(),
        "quitting_keeps_the_accepted_saves_and_drops_the_next_step",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+9");
        let (path, write) = rig.export_to("out.toml");
        let config = rig.home.join_local("config.toml");
        let held = tasty_utils::file_replace::lock(&config).expect("lock");
        rig.save_then(write);
        assert_eq!(rig.app.state.window_saves.len(), 1);
        rig.app.hand_over_window_saves();
        rig.app.stop_plugin_file_producers();
        rig.app.state.shutdown = Some(super::settings_export_tests::state(WriterDrain::default()));
        assert!(rig.app.wait_for_file_writer_shutdown());
        drop(held);
        finish_files(rig.app);
        assert_eq!(rig.saved_language(), "ko");
        let plugins = std::fs::read_to_string(rig.home.join_local("plugins.toml"));
        assert!(plugins.expect("plugins").contains("ctrl+alt+9"));
        assert!(!path.exists());
    });
}

/// 종료가 모든 파일을 거둘 때까지 돈다.
pub(super) fn finish_files(app: &mut App) {
    let end = Instant::now() + Duration::from_secs(8);
    while app.wait_for_file_writer_shutdown() {
        assert!(Instant::now() < end, "the shutdown did not finish");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
}

/// 복원을 켜는 편집을 저장하고 바로 끄는 방법.
#[derive(Clone, Copy, PartialEq)]
enum Quit {
    /// 내보내기 전의 질문에서 저장했고 설정 파일을 쓰는 중이다.
    WhileWriting { categories_off: bool },
    /// 창 아래의 저장으로 카테고리도 함께 껐고, 그 초기화를 기다리는 중이다.
    AfterFooter,
}

/// 쓰고 있는 설정은 종료의 레이아웃 저장보다 먼저 적용한다. 복원을 켜고 저장하는 중에 꺼도 지금 레이아웃이 남는다.
#[test]
fn settings_being_written_decide_whether_the_layout_is_saved() {
    let name = "settings_being_written_decide_whether_the_layout_is_saved";
    if !rerun_alone(module_path!(), name) {
        quit_while_turning_restore_on(Quit::WhileWriting {
            categories_off: false,
        });
    }
}

/// 카테고리도 함께 끄면 그 값만 구조의 초기화를 기다린다. 복원은 기다리지 않고 적용한다.
#[test]
fn turning_categories_off_does_not_hold_back_the_layout_at_quit() {
    let name = "turning_categories_off_does_not_hold_back_the_layout_at_quit";
    if !rerun_alone(module_path!(), name) {
        quit_while_turning_restore_on(Quit::WhileWriting {
            categories_off: true,
        });
    }
}

/// 창 아래의 저장으로 둘을 함께 바꾸고 바로 꺼도 같다.
#[test]
fn a_footer_save_that_waits_for_categories_saves_the_layout_at_quit() {
    let name = "a_footer_save_that_waits_for_categories_saves_the_layout_at_quit";
    if !rerun_alone(module_path!(), name) {
        quit_while_turning_restore_on(Quit::AfterFooter);
    }
}

fn quit_while_turning_restore_on(quit: Quit) {
    with_window(|rig| {
        let mut off = parked_settings(rig.app);
        off.general.restore_layout = false;
        let origin = crate::intent::IntentOrigin::System;
        rig.app.cascade_settings_updated(off, &origin, None);
        rig.until("the first save", |app| {
            app.services.settings_saves_mut().pending() == 0
        });
        // 끈 값으로 연 창이어야 켜는 것이 편집이다.
        rig.close();
        rig.open();
        let categories_off = match quit {
            Quit::WhileWriting { categories_off } => categories_off,
            Quit::AfterFooter => true,
        };
        let draft = rig.view().draft_for_test();
        assert!(draft.general.workspace_categories_enabled);
        draft.general.restore_layout = true;
        draft.general.workspace_categories_enabled = !categories_off;
        let held = tasty_utils::file_replace::lock(&rig.home.join_local("config.toml"));
        if quit == Quit::AfterFooter {
            rig.view().press_footer_for_test(true);
            rig.app.close_active_modal();
            assert!(rig.app.journal.has_pending_settings());
        } else {
            let (_, write) = rig.export_to("out.toml");
            rig.save_then(write);
            rig.hold_on();
        }
        assert!(!parked_settings(rig.app).general.restore_layout);

        let before = rig.app.journal.latest_view_sequence();
        rig.app.hand_over_window_saves();
        rig.app.stop_plugin_file_producers();
        rig.app.state.shutdown = Some(ShutdownState::saving_layout());
        assert!(parked_settings(rig.app).general.restore_layout);
        let end = Instant::now() + Duration::from_secs(8);
        while matches!(
            rig.app.state.shutdown.as_ref().expect("shutdown").phase,
            ShutdownPhase::SavingLayout
        ) {
            assert!(Instant::now() < end, "the layout was not saved");
            rig.app.shutdown_step();
            assert!(!rig.app.journal.has_pending_retirements());
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
        assert!(rig.app.journal.latest_view_sequence() > before);
        drop(held);
        finish_files(rig.app);
        let saved = std::fs::read_to_string(rig.home.join_local("config.toml"));
        let saved: crate::settings::Settings =
            toml::from_str(&saved.expect("config")).expect("settings");
        assert!(saved.general.restore_layout);
        // 파일은 앱이 쓰던 값과 같다. 초기화가 끝났으면 끈 값이다.
        let now = parked_settings(rig.app)
            .general
            .workspace_categories_enabled;
        assert_eq!(saved.general.workspace_categories_enabled, now);
        assert_eq!(now, !categories_off);
    });
}

/// 이번 실행에만 적용한 단축키가 있어도 가져오기가 단축키 파일을 바꾸면 종료의 재저장은 옛 값을 되살리지 않는다. 가져온
/// 값이 파일에 이미 있던 값이어도 같다.
#[test]
fn an_import_leaves_no_older_shortcut_to_save_at_quit() {
    if rerun_alone(
        module_path!(),
        "an_import_leaves_no_older_shortcut_to_save_at_quit",
    ) {
        return;
    }
    with_window(|rig| {
        rig.save_shortcut("ctrl+alt+1");
        let imported = rig.home.join_local("imported.toml");
        rig.export_shortcuts(&imported);
        // 둘째는 파일에 이미 있는 값을 가져온다.
        for (saved, unsaved) in [("ctrl+alt+2", "ctrl+alt+5"), ("ctrl+alt+1", "ctrl+alt+6")] {
            rig.save_shortcut(saved);
            rig.apply_shortcut_unsaved(unsaved);
            rig.import_shortcuts(&imported);
            assert_eq!(rig.live_shortcut(), Some(shortcut("ctrl+alt+1")));
            assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+1")));
        }
        rig.app.hand_over_window_saves();
        rig.app.stop_plugin_file_producers();
        rig.app.state.shutdown = Some(super::settings_export_tests::state(WriterDrain::default()));
        finish_files(rig.app);
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+1")));
    });
}

/// 창의 설정을 쓰는 중에 다른 변경의 저장이 뒤따르고 바로 꺼도 둘 다 남는다.
#[test]
fn a_change_behind_the_write_does_not_drop_the_edits_at_quit() {
    if rerun_alone(
        module_path!(),
        "a_change_behind_the_write_does_not_drop_the_edits_at_quit",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        let held = tasty_utils::file_replace::lock(&rig.home.join_local("config.toml"));
        let (_, write) = rig.export_to("out.toml");
        rig.save_then(write);
        rig.hold_on();
        let mut other = parked_settings(rig.app);
        assert_ne!(other.general.language, "ko");
        other.overlay.toast_duration_ms = 4_321;
        let origin = crate::intent::IntentOrigin::System;
        rig.app.cascade_settings_updated(other, &origin, None);
        rig.app.hand_over_window_saves();
        rig.app.stop_plugin_file_producers();
        rig.app.state.shutdown = Some(super::settings_export_tests::state(WriterDrain::default()));
        drop(held);
        finish_files(rig.app);
        assert_eq!(rig.saved_language(), "ko");
        let saved = std::fs::read_to_string(rig.home.join_local("config.toml"));
        assert!(saved.expect("config").contains("toast_duration_ms = 4321"));
    });
}

/// 종료가 버린 부탁은 종류와 번호만 로그에 남긴다. 가져오기의 미리보기에는 설정 값이 들어 있다.
#[test]
fn a_dropped_request_is_logged_without_its_values() {
    if rerun_alone(
        module_path!(),
        "a_dropped_request_is_logged_without_its_values",
    ) {
        return;
    }
    use crate::app::settings::settings_change::test_support::capture_logs;
    with_window(|rig| {
        rig.hold_import(77, serde_json::json!({ "written": "PRIVATE" }));
        rig.app.state.shutdown = Some(super::settings_export_tests::state(WriterDrain::default()));
        let log = capture_logs(|| rig.app.finish_settings_share());
        assert!(
            log.contains("\"import\"") && log.contains("ticket=77"),
            "{log}"
        );
        assert!(!log.contains("PRIVATE"), "{log}");
        assert!(rig.app.state.settings_share.is_empty());
    });
}
