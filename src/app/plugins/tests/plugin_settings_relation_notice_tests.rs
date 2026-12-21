//! 관계 어긋남의 경고(E-5): 값은 그대로, 경고는 한 번, 같은 값의 재기동은 경고 없음, 값이 바뀌면 다시, 규칙이
//! 성립했다가 다시 어긋나면 다시, 같은 문장을 쓰는 다른 규칙은 따로. 판정은 맞춘 뒤의 값으로 한다.

use tasty_plugin_manifest::PluginPackage;
use tasty_settings::PluginSettingValue;

use super::*;
use crate::app::plugins::plugin_settings_conform::{any_change, conform_records};
use crate::settings::Settings;

const PLUGIN: &str = "com.example.relation-notice";
const SENTENCE: &str = "x.rule.inherit";

/// 우회 toggle 이 켜지면 승인 정책과 샌드박스가 각각 `inherit` 이어야 하는 두 규칙. 두 규칙은 같은 문장을 쓴다.
fn package() -> PluginPackage {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Relation"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"

[[contributes.settings_pages]]
id = "p"
title_key = "x.p"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "toggle"
id = "bypass"
label_key = "x.bypass"
storage_key = "bypass"
default = false

[[contributes.settings_pages.items]]
kind = "select"
id = "approval"
label_key = "x.approval"
storage_key = "approval"
default = "inherit"
options = [{{ value = "inherit", label_key = "x.inherit" }}, {{ value = "never", label_key = "x.never" }}, {{ value = "on_request", label_key = "x.on_request" }}]

[[contributes.settings_pages.items]]
kind = "select"
id = "sandbox"
label_key = "x.sandbox"
storage_key = "sandbox"
default = "inherit"
options = [{{ value = "inherit", label_key = "x.inherit" }}, {{ value = "read_only", label_key = "x.read_only" }}]

[[contributes.settings_pages.rules]]
id = "bypass-needs-approval-inherit"
message_key = "{SENTENCE}"
when = {{ item = "bypass", equals = true }}
require = [{{ item = "approval", equals = "inherit" }}]

[[contributes.settings_pages.rules]]
id = "bypass-needs-sandbox-inherit"
message_key = "{SENTENCE}"
when = {{ item = "bypass", equals = true }}
require = [{{ item = "sandbox", equals = "inherit" }}]
"#
    );
    let package = PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/relation-notice"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    };
    package.manifest.validate().expect("valid fixture");
    package
}

fn settings(pairs: &[(&str, PluginSettingValue)]) -> Settings {
    let mut s = Settings::default();
    for (k, v) in pairs {
        s.set_plugin_setting(PLUGIN, k, v.clone());
    }
    s
}

fn text(v: &str) -> PluginSettingValue {
    PluginSettingValue::Text(v.into())
}

/// 그 값으로 플러그인이 한 번 기동한 것처럼 기록을 맞추고 경고를 쌓아, 이번 기동이 낸 경고의 (제목, 본문)을
/// 돌려준다. 맞춤이 바꾼 값이 있는지도 함께 돌려준다.
fn start(notices: &mut PluginSettingsNotices, values: &Settings) -> (Vec<(String, String)>, bool) {
    let mut mgr = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let _stub = mgr.start_caller_stub_for_test(&package());
    let conformed = conform_records(mgr.take_start_records(), &values.plugin_settings);
    notices.started(&conformed);
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    notices.deliver(&mut engine);
    let found = engine
        .live
        .notifications
        .all()
        .map(|n| (n.title.clone(), n.body.clone()))
        .collect();
    (found, any_change(&conformed))
}

fn mismatch_notice(sentences: usize) -> (String, String) {
    let lines = vec![crate::i18n::t(SENTENCE).to_string(); sentences];
    (
        crate::i18n::t_fmt("plugin_notice.settings_mismatch_title", PLUGIN),
        tasty_i18n::t_args("plugin_notice.settings_mismatch_body", &[&lines.join("\n")]),
    )
}

/// 어긋난 값은 바꾸지 않고 경고 한 건을 낸다. 같은 값으로 다시 기동하면 경고가 없고, 어긋남에 든 값이 바뀌면 다시
/// 경고한다.
#[test]
fn a_broken_rule_is_warned_once_until_its_values_change() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let broken = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("never")),
    ]);
    let (found, changed) = start(&mut notices, &broken);
    assert!(!changed, "a broken rule keeps the values");
    assert_eq!(found, [mismatch_notice(1)]);
    assert_eq!(start(&mut notices, &broken).0, []);
    let other = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("on_request")),
    ]);
    assert_eq!(start(&mut notices, &other).0, [mismatch_notice(1)]);
}

/// 규칙이 성립한 기동이 그 기록을 지운다. 값이 A→B→A 로 돌아와 다시 어긋나면 다시 경고한다.
#[test]
fn a_rule_that_held_in_between_is_warned_again() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let broken = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("never")),
    ]);
    assert_eq!(start(&mut notices, &broken).0, [mismatch_notice(1)]);
    let held = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("inherit")),
    ]);
    assert_eq!(start(&mut notices, &held).0, []);
    assert_eq!(start(&mut notices, &broken).0, [mismatch_notice(1)]);
}

/// 같은 문장을 쓰는 두 규칙은 서로 다른 어긋남이다. 둘 다 어긋나면 문장이 두 줄이고, 한쪽이 성립한 뒤 다른 쪽이
/// 같은 값으로 남으면 경고가 없다.
#[test]
fn rules_with_the_same_sentence_are_separate() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let both = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("never")),
        ("sandbox", text("read_only")),
    ]);
    assert_eq!(start(&mut notices, &both).0, [mismatch_notice(2)]);
    let sandbox_only = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("inherit")),
        ("sandbox", text("read_only")),
    ]);
    assert_eq!(start(&mut notices, &sandbox_only).0, []);
}

/// 판정은 맞춘 뒤의 값으로 한다: 선택지 밖 승인 정책이 `default`(`inherit`)로 바뀌면 그 규칙은 성립하고 바꾼 값의
/// 경고만 남는다.
#[test]
fn rules_are_judged_on_the_conformed_values() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let outside = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("ask")),
    ]);
    let (found, changed) = start(&mut notices, &outside);
    assert!(changed);
    let titles: Vec<&str> = found.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        titles,
        [crate::i18n::t_fmt(
            "plugin_notice.settings_changed_title",
            PLUGIN
        )]
    );
}

/// 한 기동에서 두 경고가 함께 생기면 목록(최신이 위, 알림 패널과 `notification.list` 가 같은 순서)에서 바꾼 값의
/// 경고가 관계 경고 위에 온다(정본 표본의 순서).
#[test]
fn the_replaced_values_warning_is_listed_above_the_rule_warning() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let both = settings(&[
        ("bypass", PluginSettingValue::Bool(true)),
        ("approval", text("ask")),
        ("sandbox", text("read_only")),
    ]);
    let (found, changed) = start(&mut notices, &both);
    assert!(changed);
    let newest_first: Vec<&str> = found.iter().rev().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        newest_first,
        [
            crate::i18n::t_fmt("plugin_notice.settings_changed_title", PLUGIN),
            crate::i18n::t_fmt("plugin_notice.settings_mismatch_title", PLUGIN),
        ]
    );
}
