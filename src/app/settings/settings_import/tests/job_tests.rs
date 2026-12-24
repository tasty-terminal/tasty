//! 문서의 섹션 목록, 플러그인 관계 규칙, 내보낼 때의 이름 충돌, 단축키 변경의 판정.

use serde_json::{Value, json};
use tasty_plugin_manifest::SettingsPageContribute;
use tasty_settings::PluginSettingValue;
use tasty_settings_share::doc::{MAX_DOCUMENT_BYTES, SectionKind};
use tasty_settings_share::{PluginRules, Policy};

use super::*;
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::app::settings::settings_export::ExportJob;
use crate::app::settings::settings_import::job::{
    self, ImportFailure, ImportJob, Installed, InstalledPlugin,
};
use crate::app::settings::settings_import::{shortcut_changes, with_reason};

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

fn dry_run(
    home: &Path,
    path: &Path,
    sections: Option<Vec<SectionKind>>,
    rules: PluginRules,
) -> Result<Value, ImportFailure> {
    ImportJob {
        path: path.to_owned(),
        sections,
        dry_run: true,
        home: home.to_owned(),
        settings: Settings::load(),
        shortcuts: ShortcutOverrides::new(),
        plugins: Installed(BTreeMap::from([(
            RULES.to_owned(),
            InstalledPlugin {
                name: "Rules".to_owned(),
                pages: vec![rules_page()],
            },
        )])),
        policy: Policy {
            plugin_rules: rules,
            ..Policy::APP
        },
        announce: None,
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

    std::fs::write(&path, text.replace("schema = 1", "schema = 99")).expect("write");
    let error = dry_run(home.path(), &path, None, PluginRules::Conform).expect_err("nothing");
    assert_eq!(error.reason, "nothing_to_import");
    let details = super::super::import_failure(error).response_data();
    for name in ["language", "overlay"] {
        let listed = section(&details["document_sections"], name);
        assert_eq!(listed["state"], "unreadable");
        assert!(listed["error"].as_str().expect("error").contains("99"));
    }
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
