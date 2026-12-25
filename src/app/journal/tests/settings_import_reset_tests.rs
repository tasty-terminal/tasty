//! 워크스페이스 카테고리를 끄는 설정 문서를 가져올 때, 구조 초기화의 결과가 나온 뒤에 답하는지 잰다. 초기화가 거절되는
//! 경우는 가져오기 시험에 있다. 조건은 `settings_conform_pending_tests.rs` 머리말과 같다.

use std::path::PathBuf;

use serde_json::json;
use tasty_settings_share::doc::SectionKind;
use tasty_utils::local_path::LocalPathExt as _;

use super::settings_conform_pending_tests::{parked_app, parked_settings, saved_settings};
use super::stall_budget::StallBudget;
use crate::app::App;
use crate::app::plugins::plugin_file_lifecycle::Reply;
use crate::app::plugins::plugin_settings_conform::test_support::gui;
use crate::app::settings::settings_export::ExportJob;
use crate::app::settings::settings_import::{ImportOptions, ImportSource};

/// 카테고리를 끄고 알림 시간을 바꾸는 문서를 가져와, 파일을 바꾸고 초기화만 기다리는 데까지 간다.
fn waiting_import(app: &mut App, home: &std::path::Path) -> Reply {
    app.plugin_manager = Some(gui::manager(app));
    let current = parked_settings(app);
    let mut settings = current.clone();
    settings.general.workspace_categories_enabled = false;
    settings.overlay.toast_duration_ms = 4_000;
    let path: PathBuf = home.join_local("document.toml");
    ExportJob {
        path: path.clone(),
        overwrite: false,
        sections: vec![SectionKind::General, SectionKind::Overlay],
        device_name: None,
        settings,
        shortcuts: Default::default(),
    }
    .run()
    .expect("export");
    let options = ImportOptions {
        source: ImportSource::File(path),
        sections: None,
        dry_run: false,
        preview: Default::default(),
    };
    let reply = app.start_settings_document_import(&current, options);
    let mut stall = StallBudget::new(&app.journal);
    while !app.category_reset_pending() {
        app.collect_plugin_file_shutdown();
        stall.nap("import");
    }
    assert!(reply.poll().is_none(), "답이 초기화보다 먼저 나왔다");
    let now = parked_settings(app);
    assert!(now.general.workspace_categories_enabled);
    assert_eq!(now.overlay.toast_duration_ms, 4_000);
    reply
}

fn answer(app: &mut App, reply: &Reply) -> serde_json::Value {
    let mut stall = StallBudget::new(&app.journal);
    loop {
        app.poll_journal_application();
        app.collect_plugin_file_shutdown();
        if let Some(result) = reply.poll() {
            return result.expect("the import succeeded");
        }
        stall.nap("category reset");
    }
}

fn with_app(case: impl FnOnce(&mut App, &std::path::Path)) {
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app(&event_loop);
    // 엔진이 이 스레드에 세운 홈 대신 설정을 저장하는 홈에서 가져온다.
    tasty_utils::path::push_home_override(home.clone());
    case(&mut app, &home);
    tasty_utils::path::pop_home_override();
}

#[test]
fn an_import_that_turns_categories_off_answers_after_the_reset() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_import_that_turns_categories_off_answers_after_the_reset",
    ) {
        return;
    }
    with_app(|app, home| {
        let reply = waiting_import(app, home);
        let busy = app.start_settings_document_import(
            &parked_settings(app),
            ImportOptions {
                source: ImportSource::File(home.join_local("document.toml")),
                sections: None,
                dry_run: false,
                preview: Default::default(),
            },
        );
        let busy = busy.poll().expect("answered at once").expect_err("busy");
        assert_eq!(busy.details["reason"], "busy");
        let report = answer(app, &reply);
        assert_eq!(report["not_applied"], json!([]));
        for settings in [parked_settings(app), saved_settings(home)] {
            assert!(!settings.general.workspace_categories_enabled);
            assert_eq!(settings.overlay.toast_duration_ms, 4_000);
        }
    });
}

#[test]
fn an_import_says_when_a_newer_change_replaced_the_reset() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_import_says_when_a_newer_change_replaced_the_reset",
    ) {
        return;
    }
    with_app(|app, home| {
        let reply = waiting_import(app, home);
        let mut newer = parked_settings(app);
        newer.remote_transfer.max_mb = 91;
        app.cascade_settings_updated(newer, &crate::intent::IntentOrigin::System, None);
        let report = answer(app, &reply);
        let left = &report["not_applied"][0];
        assert_eq!(left["path"], "general.workspace_categories_enabled");
        assert_eq!(left["reason"], "superseded");
        let now = parked_settings(app);
        assert!(now.general.workspace_categories_enabled);
        assert_eq!(now.remote_transfer.max_mb, 91);
        assert_eq!(now.overlay.toast_duration_ms, 4_000);
    });
}
