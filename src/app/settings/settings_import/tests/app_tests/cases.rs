//! 가져오기와 함께 들어온 다른 변경, 이벤트로 온 복구 결과.

use tasty_host_plugin::manager::file_config::ConfigChange;
use tasty_host_plugin::registry_state::ShortcutOverride;

use super::*;
use crate::app::settings::settings_import::recovery::{Recovery, Restored};

/// 가져오기 뒤에 선 단축키 저장은 가져온 단축키를 기준으로 삼는다.
pub(super) fn a_shortcut_edit_behind_the_import_keeps_both(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let reply = rig.start(&path, false);
    let edited = Reply::default();
    let done = edited.clone();
    let key = ShortcutOverride::Key {
        value: vec!["f7".to_owned()],
    };
    let change = ConfigChange::Shortcuts(vec![(
        "com.example.a".to_owned(),
        "open".to_owned(),
        Some(key.clone()),
    )]);
    rig.app
        .plugin_files
        .enqueue_sized(0, move |app| {
            app.start_plugin_config_retained(change, 0, move |_, result| done.finish(result));
        })
        .expect("queued");
    rig.wait(&reply).expect("import");
    rig.wait(&edited).expect("the edit is saved on top");
    let manager = rig.app.plugin_manager.as_ref().expect("manager");
    let current = manager.config.shortcut_override("com.example.a", "open");
    assert_eq!(current, Some(&key));
    let saved = tasty_host_plugin::PluginsConfig::load();
    assert_eq!(saved.shortcut_override("com.example.a", "open"), Some(&key));
    assert_eq!(rig.settings().general.language, "ko");
}

/// 문서와 진행 중의 변경이 서로 견주는 값을 하나씩 바꿔도 적용하고 저장한 설정은 유효하다.
pub(super) fn a_change_during_the_import_cannot_make_it_invalid(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = home_dir().join_local("document.toml");
    let mut settings = rig.settings();
    settings.task_pipeline.report_block_bytes = 2048;
    export(&path, settings, ShortcutOverrides::new()).expect("export");
    let reply = rig.start(&path, false);
    rig.change(|settings| settings.task_pipeline.report_append_bytes = 4096);
    rig.wait(&reply).expect("import");
    rig.settle();
    for settings in [rig.settings(), saved(home_dir().as_path())] {
        assert_eq!(settings.validate_runtime(), Ok(()));
        assert_eq!(settings.task_pipeline.report_append_bytes, 4096);
    }
}

/// 앱이 쓰는 정책: 설치하지 않은 플러그인의 값은 버리고 수를 알리며, 이미 저장돼 있던 값은 남긴다. 관계 규칙에 어긋난
/// 값은 규칙이 모두 맞을 때까지 기본값으로 돌리고, 여기서는 한 규칙을 고치면 다른 규칙이 깨진다. `dry_run`의 응답도 같다.
pub(super) fn plugin_values_that_do_not_fit_this_device_are_reported(make: impl FnOnce() -> App) {
    use tasty_settings::PluginSettingValue::{Bool, Integer};
    const HERE: &str = "com.example.a";
    const MISSING: &str = "com.example.missing";
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    rig.change(|settings| settings.set_plugin_setting(MISSING, "own", Integer(42)));
    rig.settle();
    let own = rig.settings().plugin_settings[MISSING].clone();

    let path = home_dir().join_local("document.toml");
    let mut settings = rig.settings();
    settings.plugin_settings.clear();
    settings.set_plugin_setting(HERE, "on", Bool(true));
    settings.set_plugin_setting(HERE, "safe", Bool(false));
    settings.set_plugin_setting(HERE, "fast", Bool(true));
    settings.set_plugin_setting(HERE, "other", Integer(7));
    settings.set_plugin_setting(MISSING, "own", Integer(1));
    settings.set_plugin_setting(MISSING, "more", Integer(2));
    let mut keys = shortcuts("f6");
    keys.insert(MISSING.to_owned(), keys[HERE].clone());
    export(&path, settings, keys).expect("export");

    for dry_run in [true, false] {
        let reply = rig.start(&path, dry_run);
        let report = rig.wait(&reply).expect("import");
        assert_eq!(report["dry_run"], dry_run);
        assert_eq!(
            report["plugins_not_installed"],
            serde_json::json!([{ "id": MISSING, "values": 3 }])
        );
        assert_eq!(
            report["plugins_adjusted"],
            serde_json::json!([{ "id": HERE, "name": "A", "keys": ["fast", "safe"] }])
        );
    }
    rig.settle();
    for settings in [rig.settings(), saved(home_dir().as_path())] {
        assert_eq!(settings.plugin_settings[MISSING], own);
        let here = &settings.plugin_settings[HERE];
        assert_eq!(here["on"], Bool(true));
        assert_eq!(here["safe"], Bool(true));
        assert_eq!(here["fast"], Bool(false));
        assert_eq!(here["other"], Integer(7));
    }
    let manager = rig.app.plugin_manager.as_ref().expect("manager");
    assert_eq!(manager.config.shortcut_overrides(), &shortcuts("f6"));
}

/// 이벤트로 온 결과가 조회에 나온다.
pub(super) fn a_recovery_event_is_kept_for_queries(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    assert_eq!(rig.app.settings_import.recovery(), None);
    let recovery = Recovery::RolledBack(Restored {
        restored: vec!["config.toml".to_owned()],
        kept: Vec::new(),
    });
    rig.app.settings_import.note_recovery(recovery.clone());
    assert_eq!(rig.app.settings_import.recovery(), Some(&recovery));
}

/// 앱이 아직 준비되지 않았으면 두 메서드 모두 그 이유로 답한다.
pub(super) fn a_request_before_the_app_is_ready_says_so(make: impl FnOnce() -> App) {
    use crate::adapters::ipc::handler::settings_document::dispatch;
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let settings = rig.settings();
    let path = home_dir().join_local("document.toml");
    let params = serde_json::json!({ "path": path });
    let mut reason = |settings: Option<Settings>, method: &str| {
        let answer = dispatch(&mut rig.app, |_| settings, method, 1.into(), &params);
        let error = answer.expect("handled").error.expect("refused");
        error.data.expect("data")["reason"].clone()
    };
    for method in ["settings.export_document", "settings.import_document"] {
        assert_eq!(reason(None, method), "not_ready", "{method}");
    }
    rig.app.plugin_manager = None;
    let ready = |_: &App| Some(settings.clone());
    let export = "settings.export_document";
    let answer = dispatch(&mut rig.app, ready, export, 1.into(), &params);
    let export = answer.expect("handled");
    let error = export.error.expect("no plugin manager");
    assert_eq!(error.data.expect("data")["reason"], "not_ready");
    let error = rig.import(&path).expect_err("no plugin manager");
    assert_eq!(error.response_data()["reason"], "not_ready");
}

/// 카테고리를 끌 수 없으면 다른 값은 적용하고, 끄지 못했다고 답하며, 파일에도 켠 채로 둔다. 이 시험의 엔진은 구조
/// 저널에 이어져 있지 않아 초기화가 거절된다.
#[cfg(feature = "gui")]
pub(super) fn a_refused_category_reset_is_reported(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    rig.change(|settings| settings.general.workspace_categories_enabled = true);
    rig.settle();
    let path = home_dir().join_local("document.toml");
    let mut settings = rig.settings();
    settings.general.workspace_categories_enabled = false;
    settings.overlay.toast_duration_ms = 4_000;
    export(&path, settings, ShortcutOverrides::new()).expect("export");
    let report = rig.import(&path).expect("the other values are imported");
    let left = &report["not_applied"][0];
    assert_eq!(left["path"], "general.workspace_categories_enabled");
    assert_eq!(left["reason"], "rejected");
    rig.settle();
    for settings in [rig.settings(), saved(home_dir().as_path())] {
        assert!(settings.general.workspace_categories_enabled);
        assert_eq!(settings.overlay.toast_duration_ms, 4_000);
    }
}
