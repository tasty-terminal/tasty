//! 문서의 섹션 목록, 플러그인 관계 규칙, 내보낼 때의 이름 충돌, 단축키 변경의 판정.

use std::sync::Arc;

use serde_json::{Value, json};
use tasty_plugin_manifest::SettingsPageContribute;
use tasty_settings::PluginSettingValue;
use tasty_settings_share::doc::{Document, MAX_DOCUMENT_BYTES, SectionKind};
use tasty_settings_share::{PluginRules, Policy};

use super::*;
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::app::settings::settings_export::ExportJob;
use crate::app::settings::settings_import::job::{
    self, ImportFailure, ImportJob, Installed, InstalledPlugin,
};
use crate::app::settings::settings_import::{
    ImportSource, PreviewUse, shortcut_changes, with_reason,
};

const RULES: &str = "com.example.rules";

fn export(path: &Path, settings: Settings, sections: Vec<SectionKind>) -> ExportJob {
    ExportJob {
        path: path.to_owned(),
        overwrite: false,
        sections,
        device_name: None,
        settings,
        shortcuts: ShortcutOverrides::new(),
    }
}

/// `on`이 켜져 있으면 `safe`도 켜져 있어야 하고, `fast`가 켜져 있으면 `safe`가 꺼져 있어야 하는 플러그인. 둘을 함께
/// 켜면 앞 규칙을 고칠 때 뒤 규칙이 깨진다.
pub(super) fn rules_page() -> SettingsPageContribute {
    toml::from_str(
        r#"
id = "p"
title_key = "x.p"
category = "plugin"

[[items]]
kind = "toggle"
id = "on"
label_key = "x.on"
storage_key = "on"
default = false

[[items]]
kind = "toggle"
id = "safe"
label_key = "x.safe"
storage_key = "safe"
default = true

[[items]]
kind = "toggle"
id = "fast"
label_key = "x.fast"
storage_key = "fast"
default = false

[[rules]]
id = "fast-needs-unsafe"
message_key = "x.rule"
when = { item = "fast", equals = true }
require = [{ item = "safe", equals = false }]

[[rules]]
id = "on-needs-safe"
message_key = "x.rule"
when = { item = "on", equals = true }
require = [{ item = "safe", equals = true }]
"#,
    )
    .expect("page")
}

fn import_job(home: &Path, path: &Path, sections: Option<Vec<SectionKind>>) -> ImportJob {
    ImportJob {
        source: ImportSource::File(path.to_owned()),
        sections,
        dry_run: false,
        preview: Default::default(),
        home: home.to_owned(),
        settings: Settings::load(),
        shortcuts: ShortcutOverrides::new(),
        saved_shortcuts: ShortcutOverrides::new(),
        plugins: Installed(BTreeMap::from([(
            RULES.to_owned(),
            InstalledPlugin {
                name: "Rules".to_owned(),
                pages: vec![rules_page()],
                commands: BTreeMap::new(),
            },
        )])),
        policy: Policy::APP,
        announce: None,
    }
}

fn dry_run(
    home: &Path,
    path: &Path,
    sections: Option<Vec<SectionKind>>,
    rules: PluginRules,
) -> Result<Value, ImportFailure> {
    ImportJob {
        dry_run: true,
        policy: Policy {
            plugin_rules: rules,
            ..Policy::APP
        },
        ..import_job(home, path, sections)
    }
    .run()
    .map(|output| output.report)
}

fn section<'a>(sections: &'a Value, name: &str) -> &'a Value {
    sections
        .as_array()
        .expect("sections")
        .iter()
        .find(|section| section["name"] == name)
        .expect("the section is listed")
}

/// 실제 선언의 관계 규칙으로 두 정책을 모두 잰다.
#[test]
fn a_broken_relation_follows_the_policy() {
    let home = TastyHomeGuard::new();
    let document = |name: &str, safe: bool| {
        let mut settings = Settings::default();
        for (key, value) in [("on", true), ("safe", safe)] {
            settings.set_plugin_setting(RULES, key, PluginSettingValue::Bool(value));
        }
        let path = home.path().join_local(name);
        let sections = vec![SectionKind::Language, SectionKind::PluginSettings];
        export(&path, settings, sections).run().expect("export");
        path
    };
    let (broken, sound) = (document("broken.toml", false), document("sound.toml", true));
    let names = |report: &Value| -> Vec<Value> {
        let sections = report["sections"].as_array().expect("sections");
        sections.iter().map(|s| s["name"].clone()).collect()
    };

    let fitted = dry_run(home.path(), &broken, None, Policy::APP.plugin_rules).expect("conform");
    assert_eq!(
        names(&fitted),
        [json!("language"), json!("plugin_settings")]
    );
    assert_eq!(
        fitted["plugins_adjusted"],
        json!([{ "id": RULES, "name": "Rules", "keys": ["safe"] }])
    );

    let refuse = PluginRules::RefuseSection;
    let report = dry_run(home.path(), &broken, None, refuse).expect("the other section");
    assert_eq!(names(&report), [json!("language")]);
    let listed = section(&report["document_sections"], "plugin_settings");
    assert_eq!(listed["state"], "unreadable");
    let error = listed["error"].as_str().expect("error");
    assert!(error.contains(RULES) && error.contains("safe"), "{error}");
    let chosen = Some(vec![SectionKind::PluginSettings]);
    let error = dry_run(home.path(), &broken, chosen, refuse).expect_err("chosen");
    assert_eq!(error.reason, "section_unreadable");

    let report = dry_run(home.path(), &sound, None, refuse).expect("sound");
    assert_eq!(names(&report).len(), 2);
}

/// 목록에는 섹션을 쓴 플랫폼이 있고, 쓸 섹션이 없을 때도 섹션마다의 이유가 남는다.
#[test]
fn the_list_says_where_a_section_comes_from_and_why_it_is_unusable() {
    let home = TastyHomeGuard::new();
    let path = home.path().join_local("document.toml");
    let sections = vec![SectionKind::Language, SectionKind::Overlay];
    let job = export(&path, Settings::default(), sections);
    job.run().expect("export");
    let platform = tasty_settings_share::current_platform().as_str();
    let text = std::fs::read_to_string(&path).expect("document");
    let from_phone = text.replacen(
        &format!("platform = \"{platform}\""),
        "platform = \"android\"",
        1,
    );
    std::fs::write(&path, &from_phone).expect("write");
    let report = dry_run(home.path(), &path, None, PluginRules::Conform).expect("dry run");
    let mut platforms: Vec<&str> = ["language", "overlay"]
        .iter()
        .map(|name| {
            let listed = section(&report["document_sections"], name);
            listed["platform"].as_str().expect("platform")
        })
        .collect();
    platforms.sort_unstable();
    let mut expected = ["android", platform];
    expected.sort_unstable();
    assert_eq!(platforms, expected);
    let listed = section(&report["document_sections"], "overlay");
    let saved_at = listed["saved_at"].as_str().expect("time");
    assert!(text.contains(saved_at), "{saved_at}");
    assert_eq!(listed["problem"], Value::Null);

    std::fs::write(&path, text.replace("schema = 1", "schema = 99")).expect("write");
    let error = dry_run(home.path(), &path, None, PluginRules::Conform).expect_err("nothing");
    assert_eq!(error.reason, "nothing_to_import");
    let details = super::super::import_failure(error).response_data();
    for name in ["language", "overlay"] {
        let listed = section(&details["document_sections"], name);
        assert_eq!(listed["state"], "unreadable");
        assert_eq!(listed["problem"], "newer_schema");
        assert!(listed["error"].as_str().expect("error").contains("99"));
    }
}

/// 읽을 수 없는 이유마다 분류가 다르다.
#[test]
fn an_unreadable_section_and_file_say_what_is_wrong() {
    let home = TastyHomeGuard::new();
    let path = home.path().join_local("document.toml");
    let job = export(&path, Settings::default(), vec![SectionKind::Overlay]);
    job.run().expect("export");
    let text = std::fs::read_to_string(&path).expect("document");
    let refused = |text: &str| {
        std::fs::write(&path, text).expect("write");
        dry_run(home.path(), &path, None, PluginRules::Conform).expect_err("refused")
    };
    let problem = |text: &str, name: &str| {
        let sections = Value::Array(refused(text).document_sections.expect("sections"));
        section(&sections, name)["problem"].clone()
    };
    assert_eq!(
        problem(&text.replace("overlay", "future"), "future"),
        "unknown_section"
    );
    assert_eq!(
        problem(&text.replace("schema = 1", "schema = 0"), "overlay"),
        "invalid_value"
    );
    for (text, not_toml) in [("= not toml", true), ("[theme]\nlabel = \"x\"\n", false)] {
        let error = refused(text);
        assert_eq!(error.reason, "not_a_settings_document");
        let details = super::super::import_failure(error).response_data();
        assert_eq!(details["not_toml"] == true, not_toml, "{text}");
    }
}

/// 테마 섹션을 가져오면 고르는 테마를 알린다.
#[test]
fn the_report_names_the_theme_that_is_selected() {
    let home = TastyHomeGuard::new();
    let path = home.path().join_local("document.toml");
    let mut settings = Settings::default();
    settings.appearance.theme_overrides.blue =
        tasty_type_appearance::color::HexColor::from_hex("#123456");
    let sections = vec![SectionKind::Overlay, SectionKind::Theme];
    export(&path, settings, sections).run().expect("export");
    let report = dry_run(home.path(), &path, None, PluginRules::Conform).expect("dry run");
    assert_eq!(report["theme"]["new"], true);
    assert_eq!(report["theme"]["id"], report["new_theme"]);
    assert_eq!(report["theme"]["clears_edited_colors"], false);
    assert!(!report["theme"]["label"].as_str().expect("label").is_empty());
    let chosen = Some(vec![SectionKind::Overlay]);
    let report = dry_run(home.path(), &path, chosen, PluginRules::Conform).expect("dry run");
    assert_eq!(report["theme"], Value::Null);
}

/// 화면이 파일을 읽고 보이는 미리보기.
fn preview(home: &Path, path: &Path) -> Value {
    let job = ImportJob {
        dry_run: true,
        preview: PreviewUse::Comparable,
        ..import_job(home, path, None)
    };
    job.run().expect("preview").report
}

/// `shown`을 보고 `sections`를 가져온다.
fn import_shown(
    home: &Path,
    path: &Path,
    sections: Vec<SectionKind>,
    shown: Value,
) -> Result<Value, ImportFailure> {
    let job = ImportJob {
        preview: PreviewUse::Matches(shown),
        ..import_job(home, path, Some(sections))
    };
    job.run().map(|output| output.report)
}

/// 새 테마를 만드는 테마 섹션과 알림 섹션이 있는 문서.
fn themed_document(home: &Path) -> std::path::PathBuf {
    let path = home.join_local("document.toml");
    let mut settings = Settings::default();
    settings.overlay.toast_duration_ms = 4_000;
    settings.appearance.theme_overrides.blue =
        tasty_type_appearance::color::HexColor::from_hex("#123456");
    let sections = vec![SectionKind::Overlay, SectionKind::Theme];
    export(&path, settings, sections).run().expect("export");
    path
}

/// 앞선 가져오기의 복구가 계획을 바꾸면 아무것도 쓰지 않고 새 미리보기를 돌려준다. 앞선 가져오기가 남긴 새 테마
/// 이미 받은 문서는 같은 내용의 파일과 같은 미리보기를 내고 같은 것을 쓴다. 결과에 경로만 없다.
#[test]
fn a_document_in_memory_is_imported_like_its_file() {
    let mut text = Vec::new();
    let mut seen = Vec::new();
    for in_memory in [false, true] {
        let home = TastyHomeGuard::new();
        seed(home.path());
        let path = home.path().join_local("document.toml");
        if in_memory {
            std::fs::write(&path, &text).expect("the same document");
        } else {
            text = std::fs::read(themed_document(home.path())).expect("document");
        }
        let source = if in_memory {
            std::fs::remove_file(&path).expect("no file is needed");
            ImportSource::Document(Arc::new(Document::parse(&text).expect("a document")))
        } else {
            ImportSource::File(path.clone())
        };
        let run = |dry_run: bool, preview: PreviewUse| {
            let job = ImportJob {
                source: source.clone(),
                dry_run,
                preview,
                ..import_job(home.path(), &path, None)
            };
            let mut report = job.run().expect("import").report;
            let from = report["path"].take();
            assert_eq!(from.is_null(), in_memory, "{from}");
            report
        };
        let shown = run(true, PreviewUse::Comparable);
        let done = run(false, PreviewUse::Matches(shown.clone()));
        assert_eq!(done["theme"]["new"], true);
        let theme = Target::Theme(done["new_theme"].as_str().expect("id").to_owned());
        let written = [Target::Config, theme].map(|file| read(&file.path(home.path())));
        assert!(written.iter().all(Option::is_some));
        assert_eq!(Settings::load().overlay.toast_duration_ms, 4_000);
        seen.push((shown, done, written));
    }
    assert_eq!(seen[0], seen[1]);
}

/// 파일은 복구가 지우므로, 그 파일을 기존 테마로 보고 만든 계획으로 쓰면 없는 테마를 고르게 된다.
#[test]
fn a_rollback_that_changes_the_plan_is_shown_before_anything_is_written() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let path = themed_document(home.path());
    let theme = vec![SectionKind::Theme];
    let clean = preview(home.path(), &path);
    assert_eq!(clean["theme"]["new"], true);
    let id = clean["new_theme"].as_str().expect("id").to_owned();
    let earlier = Commit {
        theme: Some(NewTheme {
            id: id.clone(),
            toml: clean["new_theme_file"].as_str().expect("toml").to_owned(),
        }),
        ..commit(home.path())
    };
    let file = Target::Theme(id);
    interrupt_at(&earlier, &Step::After(file.clone()));
    let file = file.path(home.path());
    assert!(file.exists());
    let before = files(home.path());

    let shown = preview(home.path(), &path);
    assert_eq!(shown["theme"]["new"], false, "the left file is a theme");
    let error = import_shown(home.path(), &path, theme.clone(), shown)
        .expect_err("the rollback removed the theme");
    assert_eq!(error.reason, "preview_changed");
    let now = error.preview.expect("a new preview");
    assert_eq!(now["changed_sections"], json!(["theme"]));
    assert_eq!(now["theme"]["new"], true);
    assert!(!file.exists() && !recovery::journal_path(home.path()).exists());
    assert_eq!(files(home.path()), before);

    let done = import_shown(home.path(), &path, theme, now).expect("import");
    assert_eq!(done["theme"]["new"], true);
    assert!(file.exists());
    let selected = Settings::load().appearance.theme;
    assert_eq!(Some(selected.as_str()), done["theme"]["id"].as_str());
}

/// 고르지 않은 섹션의 계획을 만들 수 없어도 고른 섹션은 가져온다.
#[test]
fn a_section_that_is_not_chosen_does_not_stop_the_import() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let path = themed_document(home.path());
    let shown = preview(home.path(), &path);
    let folder = recovery::themes_dir(home.path());
    std::fs::create_dir_all(&folder).expect("folder");
    // 새 테마가 쓸 수 있는 이름을 모두 차지한다.
    while let Ok(taken) = dry_run(home.path(), &path, None, PluginRules::Conform) {
        let id = taken["new_theme"].as_str().expect("id");
        let stem = id.trim_end_matches(|c: char| c.is_ascii_digit());
        let stem = stem.strip_suffix('-').unwrap_or(stem);
        let numbered = (2..1000).map(|number| format!("{stem}-{number}"));
        for name in numbered.chain([stem.to_owned()]) {
            std::fs::write(folder.join_local(format!("{name}.toml")), "").expect("file");
        }
    }
    let refused = import_shown(home.path(), &path, vec![SectionKind::Theme], shown.clone());
    assert_eq!(
        refused.expect_err("no name is left").reason,
        "no_theme_name"
    );
    import_shown(home.path(), &path, vec![SectionKind::Overlay], shown).expect("import");
    assert_eq!(Settings::load().overlay.toast_duration_ms, 4_000);
}

/// 권한이 없어 쓰지 못한 것과 원인을 모르는 것을 구별한다.
#[cfg(unix)]
#[test]
fn an_export_that_cannot_be_written_says_why() {
    use crate::app::settings::settings_export::WriteCause;
    use std::os::unix::fs::PermissionsExt as _;
    let home = TastyHomeGuard::new();
    let folder = home.path().join_local("locked");
    std::fs::create_dir(&folder).expect("folder");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("lock");
    if std::fs::write(folder.join_local("probe"), "").is_ok() {
        return; // root는 권한과 관계없이 쓴다.
    }
    let cause = |path: std::path::PathBuf| {
        let mut job = export(&path, Settings::default(), vec![SectionKind::Language]);
        job.overwrite = true;
        let error = job.run().expect_err("not written");
        assert_eq!(error.reason, "not_saved");
        error.cause
    };
    let denied = cause(folder.join_local("document.toml"));
    assert_eq!(denied, Some(WriteCause::PermissionDenied));
    let missing = cause(home.path().join_local("missing/document.toml"));
    assert_eq!(missing, None);
}

/// 문서를 만드는 동안 생긴 파일을 덮지 않는다. 테마 폴더의 FIFO가 그 순간을 고정한다.
#[cfg(unix)]
#[test]
fn an_export_does_not_replace_a_file_that_appears_while_it_runs() {
    let home = TastyHomeGuard::new();
    let themes = recovery::themes_dir(home.path());
    std::fs::create_dir_all(&themes).expect("folder");
    let block = themes.join_local("block.toml");
    let made = std::process::Command::new("mkfifo")
        .arg(&block)
        .status()
        .expect("mkfifo");
    assert!(made.success());
    let path = home.path().join_local("document.toml");
    let target = path.clone();
    let other = std::thread::spawn(move || {
        // 내보내기가 테마를 읽기 시작할 때까지 열리지 않는다.
        let writer = std::fs::OpenOptions::new().write(true).open(&block);
        std::fs::write(&target, "KEEP").expect("write");
        std::fs::remove_file(&block).expect("remove");
        drop(writer.expect("fifo"));
    });
    let error = export(&path, Settings::default(), vec![SectionKind::Language])
        .run()
        .expect_err("the name is taken");
    other.join().expect("writer");
    assert_eq!(error.reason, "file_exists");
    assert_eq!(std::fs::read_to_string(&path).expect("file"), "KEEP");
}

/// 바꾸지 않은 단축키와 쓰지 않게 한 단축키는 표시가 같지만 실행 키가 다르다.
#[test]
fn turning_a_shortcut_off_is_a_change() {
    let unset = ShortcutOverrides::new();
    let commands = BTreeMap::from([("open".to_owned(), ShortcutOverride::None)]);
    let off = BTreeMap::from([("com.example.a".to_owned(), commands)]);
    let change = ("com.example.a".to_owned(), "open".to_owned(), None, None);
    assert_eq!(
        shortcut_changes(&unset, &off),
        std::slice::from_ref(&change)
    );
    assert_eq!(shortcut_changes(&off, &unset), [change]);
    assert_eq!(shortcut_changes(&off, &off), []);
}

/// 작업에 들어가기 전의 거절과 잃은 결과에도 이유가 있고, 이미 있는 이유는 그대로다.
#[test]
fn every_failure_gets_a_reason() {
    let reason = |error| with_reason(error).response_data()["reason"].clone();
    assert_eq!(reason(Failure::before("full")), "not_accepted");
    let mut lost = Failure::before("lost");
    lost.saved = None;
    assert_eq!(reason(lost.clone()), "outcome_unknown");
    lost.details = json!({ "outcome": "unknown" });
    let data = with_reason(lost).response_data();
    assert_eq!(data["reason"], "outcome_unknown");
    assert_eq!(data["outcome"], "unknown");
    let mut known = Failure::before("known");
    known.details = json!({ "reason": "busy" });
    assert_eq!(reason(known), "busy");
}

struct Counted(usize);
impl std::io::Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        buffer.fill(b'#');
        self.0 += buffer.len();
        Ok(buffer.len())
    }
}

/// 끝나지 않는 입력도 상한을 넘는 만큼만 읽는다.
#[test]
fn a_document_over_the_limit_is_not_read_to_the_end() {
    let mut source = Counted(0);
    let error = job::read_limited(&mut source).expect_err("too large");
    assert_eq!(error.reason, "too_large");
    assert_eq!(source.0, MAX_DOCUMENT_BYTES + 1);
    let folder = tempfile::tempdir().expect("tempdir");
    let error = job::read_document(folder.path()).expect_err("a folder");
    assert_eq!(error.reason, "file_unreadable");
}

/// 설정값은 로그에 남길 수 있는 글에 나오지 않는다.
#[test]
fn a_failure_keeps_the_values_out_of_debug() {
    let failure = ImportFailure {
        reason: "preview_changed",
        message: "changed".to_owned(),
        document_sections: Some(vec![json!({ "name": "VALUE-JOB-29" })]),
        not_toml: false,
        file: None,
        preview: Some(json!({ "written": "VALUE-JOB-29" })),
    };
    let text = format!("{failure:?}");
    assert!(
        text.contains("preview_changed") && !text.contains("VALUE-JOB-29"),
        "{text}"
    );
}

/// `platform`이 저장한, 섹션 하나만 든 문서.
fn written_by(path: &Path, platform: &str, section: &str, body: &str) {
    let saved = "app_version = \"0.1.0\"\n";
    let text = format!(
        "[tasty_export]\nformat = \"tasty-settings\"\nversion = 1\n\
         created_at = \"2026-12-23T00:00:00Z\"\n{saved}platform = \"{platform}\"\n\n\
         [tasty_export.sections.{section}]\nplatform = \"{platform}\"\n{saved}\
         saved_at = \"2026-12-23T00:00:00Z\"\nschema = 1\n\n{body}"
    );
    std::fs::write(path, text).expect("document");
}

/// 쓸 값이 같아도 섹션에 없어서 바뀌는 값의 수가 다르면 화면의 줄이 다르다.
#[test]
fn a_count_that_differs_from_the_preview_is_shown_first() {
    let platform = tasty_settings_share::current_platform().as_str();
    let cases = [
        (
            SectionKind::Notification,
            "reset",
            "[notification]\n",
            "[notification]\ncoalesce_ms = 500\n",
        ),
        (
            SectionKind::Keybindings,
            "default_taken",
            "[keybindings.actions]\nnew_tab = [\"alt+n\"]\n",
            "[keybindings.actions]\nnew_tab = [\"alt+n\"]\nnew_workspace = []\n",
        ),
    ];
    for (kind, count, lacks, holds) in cases {
        let home = TastyHomeGuard::new();
        let mut settings = Settings::default();
        assert_eq!(settings.notification.coalesce_ms, 500);
        settings.notification.coalesce_ms = 5;
        settings.save().expect("save");
        let path = home.path().join_local("document.toml");
        written_by(&path, platform, kind.name(), lacks);
        let shown = preview(home.path(), &path);
        assert_eq!(shown["sections"][0][count], 1, "{shown}");

        written_by(&path, platform, kind.name(), holds);
        let error = import_shown(home.path(), &path, vec![kind], shown.clone())
            .expect_err("the count changed");
        assert_eq!(error.reason, "preview_changed");
        let now = error.preview.expect("a new preview");
        assert_eq!(now["changed_sections"], json!([kind.name()]));
        let (before, after) = (&shown["sections"][0], &now["sections"][0]);
        assert_eq!(after[count], 0, "{now}");
        assert_eq!(before["written"], after["written"]);
        assert_eq!(before["changes"], after["changes"]);
        import_shown(home.path(), &path, vec![kind], now).expect("import");
    }
}

/// 섹션에 없어 지워지는 값을 실제 선언의 기본값과 견준다.
#[test]
fn a_lost_plugin_value_is_a_reset_unless_it_is_the_declared_default() {
    let home = TastyHomeGuard::new();
    let path = home.path().join_local("document.toml");
    written_by(&path, "macos", "plugin_settings", "[plugin_settings]\n");
    // `on`의 기본값은 거짓, `safe`의 기본값은 참이다.
    for (on, count) in [(true, 1), (false, 0)] {
        let mut settings = Settings::default();
        for (key, value) in [("on", on), ("safe", true)] {
            settings.set_plugin_setting(RULES, key, PluginSettingValue::Bool(value));
        }
        let job = ImportJob {
            dry_run: true,
            settings,
            ..import_job(home.path(), &path, None)
        };
        let report = job.run().expect("dry run").report;
        let section = &report["sections"][0];
        assert_eq!(section["reset"], count, "{section}");
        assert_eq!(section["changes"], count, "{section}");
        assert_eq!(section["changed"].as_array().map(Vec::len), Some(2));
    }
}

/// 언어 코드가 없는 섹션은 지금 언어를 남기므로 다시 시작할 것도 없다.
#[test]
fn a_language_section_without_a_code_changes_nothing() {
    let home = TastyHomeGuard::new();
    let path = home.path().join_local("document.toml");
    for (body, language, count, restart) in [
        ("[language]\n", "ko", 0, json!([])),
        (
            "[language]\ncode = \"en\"\n",
            "en",
            1,
            json!(["general.language"]),
        ),
    ] {
        let mut settings = Settings::default();
        settings.general.language = "ko".to_owned();
        settings.save().expect("save");
        written_by(&path, "android", "language", body);
        let shown = preview(home.path(), &path);
        let section = &shown["sections"][0];
        assert_eq!(section["changes"], count, "{section}");
        assert_eq!(section["reset"], 0, "{section}");
        assert_eq!(shown["restart_required"], restart);
        import_shown(home.path(), &path, vec![SectionKind::Language], shown).expect("import");
        assert_eq!(Settings::load().general.language, language);
    }
}
