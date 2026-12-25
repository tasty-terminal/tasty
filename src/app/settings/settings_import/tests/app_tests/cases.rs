//! 가져오기와 함께 들어온 다른 변경, 이벤트로 온 복구 결과.

use tasty_host_plugin::manager::file_config::ConfigChange;
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::PluginSettingValue;

use super::*;
use crate::app::settings::settings_import::PreviewUse;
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

/// 보인 미리보기와 지금의 결과가 고른 섹션에서 다르면 아무것도 바꾸지 않고 새 미리보기로 답한다. 새 미리보기로 다시
/// 가져오면 진행한다.
pub(super) fn an_import_follows_the_preview_that_was_shown(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let home = home_dir();
    let path = home.join_local("document.toml");
    let write = |edit: &dyn Fn(&mut Settings)| {
        let mut settings = Settings::default();
        settings.general.language = "ko".to_owned();
        settings.set_plugin_setting("com.example.a", "on", PluginSettingValue::Bool(true));
        edit(&mut settings);
        if path.exists() {
            std::fs::remove_file(&path).expect("remove");
        }
        export(&path, settings, ShortcutOverrides::new()).expect("export");
    };
    write(&|_| {});
    let preview = |rig: &mut Rig| {
        let reply = rig.start_with(ImportOptions {
            source: ImportSource::File(path.clone()),
            sections: None,
            dry_run: true,
            preview: PreviewUse::Comparable,
        });
        rig.wait(&reply).expect("preview")
    };
    let import = |rig: &mut Rig, sections: &[SectionKind], shown: &Value| {
        let config = std::fs::read(home_dir().join_local("config.toml")).expect("config");
        let reply = rig.start_with(ImportOptions {
            source: ImportSource::File(path.clone()),
            sections: Some(sections.to_vec()),
            dry_run: false,
            preview: PreviewUse::Matches(shown.clone()),
        });
        let result = rig.wait(&reply);
        rig.settle();
        if result.is_err() {
            let now = std::fs::read(home_dir().join_local("config.toml")).expect("config");
            assert_eq!(now, config, "a refused import wrote the settings");
        }
        result
    };
    let changed = |result: Result<Value, Failure>| {
        let error = result.expect_err("the result differs from the preview");
        assert_eq!(error.details["reason"], "preview_changed");
        assert_eq!(error.response_data()["saved"], false);
        error.details
    };
    use SectionKind::{Language, Overlay, PluginSettings, Theme};

    // 고르지 않은 섹션의 결과만 달라지면 그대로 진행한다.
    let shown = preview(&mut rig);
    rig.change(|settings| settings.overlay.toast_duration_ms = 9_000);
    rig.settle();
    import(&mut rig, &[Language], &shown).expect("another section changed");
    changed(import(&mut rig, &[Overlay], &shown));
    assert_eq!(rig.settings().overlay.toast_duration_ms, 9_000);

    // 이미 같은 값이 되어 바뀌는 값과 재시작이 달라졌다.
    changed(import(&mut rig, &[Language], &shown));

    // 색을 고치면 테마를 가져올 때 지워진다.
    let shown = preview(&mut rig);
    rig.change(|settings| {
        settings.appearance.theme_overrides.blue =
            tasty_type_appearance::color::HexColor::from_hex("#123456");
    });
    rig.settle();
    let renewed = changed(import(&mut rig, &[Theme], &shown));
    assert_eq!(shown["theme"]["clears_edited_colors"], false);
    assert_eq!(renewed["theme"]["clears_edited_colors"], true);
    assert!(!rig.settings().appearance.theme_overrides.is_empty());

    // 플러그인을 지우면 그 플러그인의 값은 버린다.
    let shown = preview(&mut rig);
    let manager = rig.app.plugin_manager.as_mut().expect("manager");
    manager.install_packages_for_test(Vec::new());
    let renewed = changed(import(&mut rig, &[PluginSettings], &shown));
    assert_eq!(shown["plugins_not_installed"], serde_json::json!([]));
    assert_eq!(renewed["plugins_not_installed"][0]["id"], "com.example.a");

    // 파일의 값만 달라져 바뀌는 값의 목록이 같아도 다른 문서다.
    let shown = preview(&mut rig);
    write(&|settings| settings.overlay.toast_duration_ms = 4_000);
    let renewed = changed(import(&mut rig, &[Overlay], &shown));
    assert_eq!(rig.settings().overlay.toast_duration_ms, 9_000);
    import(&mut rig, &[Overlay], &renewed).expect("the renewed preview");
    assert_eq!(rig.settings().overlay.toast_duration_ms, 4_000);
}

/// 설치된 플러그인을 `on`의 기본값과 `open`의 기본 단축키를 이렇게 선언한 판으로 바꾼다.
fn declare(rig: &mut Rig, on: bool, key: &str) {
    let manager = rig.app.plugin_manager.as_mut().expect("manager");
    let mut package = manager.packages()[0].clone();
    let mut page = super::super::job_tests::rules_page();
    let item = toml::from_str(&format!(
        "kind = \"toggle\"\nid = \"on\"\nlabel_key = \"x.on\"\nstorage_key = \"on\"\ndefault = {on}"
    ));
    page.items[0] = item.expect("item");
    package.manifest.contributes.settings_pages = vec![page];
    let command = toml::from_str(&format!(
        "id = \"open\"\ntitle_i18n_key = \"x.open\"\ndefault_keybinding = \"{key}\""
    ));
    package.manifest.contributes.commands = vec![command.expect("command")];
    manager.install_packages_for_test(vec![package]);
}

/// 플러그인의 값은 설치된 매니페스트의 기본값과 견준다. 꺼 두었어도 같고, 선언만 바뀌어 화면의 수가 달라지면 다시
/// 보여 준다.
pub(super) fn plugin_values_are_counted_by_the_installed_manifest(make: impl FnOnce() -> App) {
    const HERE: &str = "com.example.a";
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = home_dir().join_local("document.toml");
    let mut empty = rig.settings();
    empty.plugin_settings.clear();
    export(&path, empty, ShortcutOverrides::new()).expect("export");
    rig.change(|settings| {
        settings.set_plugin_setting(HERE, "on", PluginSettingValue::Bool(true));
    });
    rig.settle();
    let manager = rig.app.plugin_manager.as_mut().expect("manager");
    manager.config.replace_shortcut_overrides(shortcuts("f6"));
    let kinds = [SectionKind::Keybindings, SectionKind::PluginSettings];
    let run = |rig: &mut Rig, dry_run: bool, preview: PreviewUse| {
        let reply = rig.start_with(ImportOptions {
            source: ImportSource::File(path.clone()),
            sections: (!dry_run).then(|| kinds.to_vec()),
            dry_run,
            preview,
        });
        rig.wait(&reply)
    };
    let counts = |report: &Value| {
        ["keybindings", "plugin_settings"].map(|name| {
            let sections = report["sections"].as_array().expect("sections");
            let section = sections.iter().find(|section| section["name"] == name);
            let section = section.expect("the section");
            (section["changes"].clone(), section["reset"].clone())
        })
    };
    let one = || (Value::from(1), Value::from(1));
    let zero = || (Value::from(0), Value::from(0));

    declare(&mut rig, false, "f5");
    for disabled in [false, true] {
        let manager = rig.app.plugin_manager.as_mut().expect("manager");
        if disabled {
            manager.config.disable(HERE);
        }
        assert_eq!(manager.config.is_disabled(HERE), disabled);
        let shown = run(&mut rig, true, PreviewUse::Comparable).expect("preview");
        assert_eq!(counts(&shown), [one(), one()], "disabled: {disabled}");
    }
    let shown = run(&mut rig, true, PreviewUse::Comparable).expect("preview");
    declare(&mut rig, true, "f6");
    let error = run(&mut rig, false, PreviewUse::Matches(shown)).expect_err("counts changed");
    assert_eq!(error.details["reason"], "preview_changed");
    let mut names: Vec<_> = (error.details["changed_sections"].as_array())
        .expect("the sections")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["keybindings", "plugin_settings"]);
    assert_eq!(counts(&error.details), [zero(), zero()]);
    // 새 미리보기로 다시 하면 끝난다. 바뀐 것이 없다고 보여도 저장한 것은 지운다.
    run(&mut rig, false, PreviewUse::Matches(error.details)).expect("the renewed preview");
    assert!(!rig.settings().plugin_settings.contains_key(HERE));
    let manager = rig.app.plugin_manager.as_ref().expect("manager");
    assert_eq!(manager.config.shortcut_override(HERE, "open"), None);
}

/// 선언의 기본값만 바뀌어 바뀌는 값의 수만 달라져도 다시 보여 준다. 쓸 값을 비롯한 나머지는 모두 같다.
pub(super) fn a_preview_that_differs_only_in_its_count_is_shown_again(make: impl FnOnce() -> App) {
    const HERE: &str = "com.example.a";
    const ON: PluginSettingValue = PluginSettingValue::Bool(true);
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = home_dir().join_local("document.toml");
    let mut settings = rig.settings();
    settings.set_plugin_setting(HERE, "on", ON);
    export(&path, settings, ShortcutOverrides::new()).expect("export");
    let run = |rig: &mut Rig, dry_run: bool, preview: PreviewUse| {
        let reply = rig.start_with(ImportOptions {
            source: ImportSource::File(path.clone()),
            sections: (!dry_run).then(|| vec![SectionKind::PluginSettings]),
            dry_run,
            preview,
        });
        rig.wait(&reply)
    };
    // 바뀌는 값의 수와, 그것을 뺀 나머지.
    let split = |report: &Value| {
        let sections = report["sections"].as_array().expect("sections");
        let section = (sections.iter()).find(|section| section["name"] == "plugin_settings");
        let mut rest = section.expect("the section").clone();
        let changes = rest["changes"].take();
        (changes, rest, report["plugins_adjusted"].clone())
    };

    declare(&mut rig, false, "f5");
    let shown = run(&mut rig, true, PreviewUse::Comparable).expect("preview");
    declare(&mut rig, true, "f5");
    let error = run(&mut rig, false, PreviewUse::Matches(shown.clone()))
        .expect_err("only the count changed");
    assert_eq!(error.details["reason"], "preview_changed");
    assert_eq!(
        error.details["changed_sections"],
        serde_json::json!(["plugin_settings"])
    );
    let (before, rest, adjusted) = split(&shown);
    let (after, rest_now, adjusted_now) = split(&error.details);
    assert_eq!((before, after), (Value::from(1), Value::from(0)));
    assert_eq!((rest, adjusted), (rest_now, adjusted_now));
    assert!(!rig.settings().plugin_settings.contains_key(HERE));

    run(&mut rig, false, PreviewUse::Matches(error.details)).expect("the renewed preview");
    assert_eq!(rig.settings().plugin_settings[HERE]["on"], ON);
}

/// 기다리는 작업이 든 문서도 큐의 크기에 든다. 파일은 작업이 시작한 뒤에 읽으므로 들지 않는다.
pub(super) fn a_waiting_document_counts_towards_the_queue(make: impl FnOnce() -> App) {
    use tasty_settings_share::doc::Document;
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let mut text = std::fs::read(&path).expect("document");
    text.push(b'#');
    text.resize(MAX_DOCUMENT_BYTES, b'-');
    let large = Arc::new(Document::parse(&text).expect("a large document"));
    let limit = tasty_utils::batch_writer::Limits::default().queue_bytes;
    let most = limit / MAX_DOCUMENT_BYTES;
    for (source, all) in [
        (ImportSource::File(path), true),
        (ImportSource::Document(large), false),
    ] {
        let replies: Vec<_> = (0..=most)
            .map(|_| {
                rig.start_with(ImportOptions {
                    source: source.clone(),
                    sections: None,
                    dry_run: true,
                    preview: Default::default(),
                })
            })
            .collect();
        let refused = replies.iter().filter(|reply| {
            matches!(rig.wait(reply), Err(error) if error.response_data()["reason"] == "not_accepted")
        });
        assert_eq!(refused.count() == 0, all, "{most}");
    }
}
