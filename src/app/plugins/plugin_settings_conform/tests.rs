//! 기동 기록으로 맞춘 키를 합치는 규칙(대기 중인 설정 사본은 사용자가 바꾸지 않은 키만)을 잰다.

use std::collections::BTreeMap;

use tasty_plugin_manifest::PluginPackage;
use tasty_settings::PluginSettingValue;

use super::*;
use crate::app::files::file_writer::PluginSettingsAll;

const PLUGIN: &str = "com.example.conform";
const P53: i64 = 1 << 53;

/// 정수 선언 number `n`(`max = 9007199254740993`, `default = 9007199254740993`)과 select `s` 를 선언한 패키지.
fn package() -> PluginPackage {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Conform"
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
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 9007199254740993
max = 9007199254740993
integer = true

[[contributes.settings_pages.items]]
kind = "select"
id = "s"
label_key = "x.s"
storage_key = "s"
default = "a"
options = [{{ value = "a", label_key = "x.a" }}, {{ value = "b", label_key = "x.b" }}]
"#
    );
    PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/conform"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

fn record(pkg: &PluginPackage) -> crate::plugin::manager::PluginStartRecord {
    let mut mgr = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let _stub = mgr.start_caller_stub_for_test(pkg);
    let mut records = mgr.take_start_records();
    assert_eq!(records.len(), 1);
    records.remove(0)
}

fn settings(pairs: &[(&str, PluginSettingValue)]) -> PluginSettingsAll {
    let values: BTreeMap<String, PluginSettingValue> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    BTreeMap::from([(PLUGIN.to_string(), values)])
}

#[test]
fn conformed_keys_are_merged_without_touching_other_keys() {
    let stored = settings(&[
        ("n", PluginSettingValue::Number(12.7)),
        ("s", PluginSettingValue::Text("z".into())),
        ("other", PluginSettingValue::Text("kept".into())),
    ]);
    let conformed = conform_records(vec![record(&package())], &stored);
    assert_eq!(conformed.len(), 1);
    let mut merged = stored.clone();
    apply(&mut merged, &conformed);
    assert_eq!(
        merged,
        settings(&[
            ("n", PluginSettingValue::Integer(12)),
            ("s", PluginSettingValue::Text("a".into())),
            ("other", PluginSettingValue::Text("kept".into())),
        ])
    );
    // 맞춘 값으로는 바뀐 것이 없다.
    assert!(conform_records(vec![record(&package())], &merged).is_empty());
}

/// 형이 맞지 않는 저장값은 2^53 밖 정수 `default` 로 정확히 바뀐다. 이미 맞는 큰 정수는 바뀌지 않는다.
#[test]
fn a_large_integer_default_and_a_fitting_large_integer_stay_exact() {
    let stored = settings(&[("n", PluginSettingValue::Text("x".into()))]);
    let conformed = conform_records(vec![record(&package())], &stored);
    let mut merged = stored;
    apply(&mut merged, &conformed);
    assert_eq!(
        merged[PLUGIN]["n"],
        PluginSettingValue::Integer(P53 + 1),
        "{conformed:?}"
    );
    let fitting = settings(&[("n", PluginSettingValue::Integer(P53 + 1))]);
    assert!(conform_records(vec![record(&package())], &fitting).is_empty());
}

/// 적용을 기다리는 설정 사본에는 사용자가 바꾸지 않은 키에만 맞춘 값을 잇는다.
#[test]
fn a_pending_copy_keeps_the_keys_the_user_changed() {
    let current = settings(&[
        ("n", PluginSettingValue::Integer(i64::MAX)),
        ("s", PluginSettingValue::Text("z".into())),
    ]);
    let conformed = conform_records(vec![record(&package())], &current);
    assert_eq!(conformed[0].changes.len(), 2);
    // 사용자는 `n` 을 유효한 값으로 바꿔 저장했고 `s` 는 건드리지 않았다.
    let mut pending = settings(&[
        ("n", PluginSettingValue::Integer(25)),
        ("s", PluginSettingValue::Text("z".into())),
    ]);
    let edited = edited_plugin_keys(&current, &pending);
    apply_where_untouched(&mut pending, &edited, &conformed);
    assert_eq!(
        pending,
        settings(&[
            ("n", PluginSettingValue::Integer(25)),
            ("s", PluginSettingValue::Text("a".into())),
        ])
    );
}

/// 맞추기 전 값이 NaN 이어도 사용자가 바꾸지 않은 키로 알아본다.
#[test]
fn an_untouched_nan_in_a_pending_copy_takes_the_conformed_value() {
    let current = settings(&[("n", PluginSettingValue::Number(f64::NAN))]);
    let conformed = conform_records(vec![record(&package())], &current);
    let mut pending = current.clone();
    let edited = edited_plugin_keys(&current, &pending);
    assert!(edited.is_empty(), "{edited:?}");
    apply_where_untouched(&mut pending, &edited, &conformed);
    assert_eq!(pending[PLUGIN]["n"], PluginSettingValue::Integer(P53 + 1));
}

/// 정수 선언 number `n`(`max` 만 다름) 하나를 선언한 패키지.
fn package_with_max(max: i64) -> PluginPackage {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Conform"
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
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 0
max = {max}
integer = true
"#
    );
    PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/conform"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

/// 사용자가 접수 때 바꾼 키는 맞춘 엔진 값이 우연히 사용자 값과 같아진 뒤의 맞춤에서도 덮지 않는다. 저장값 `80`,
/// 사용자 `50` 을 접수한 대기 사본에 `max=50`, `max=40` 기동의 맞춤이 차례로 와도 사본은 `50` 이다.
#[test]
fn a_pending_copy_keeps_the_users_key_through_later_conforms() {
    let mut current = settings(&[("n", PluginSettingValue::Integer(80))]);
    let mut pending = settings(&[("n", PluginSettingValue::Integer(50))]);
    let edited = edited_plugin_keys(&current, &pending);
    for max in [50, 40] {
        let conformed = conform_records(vec![record(&package_with_max(max))], &current);
        assert_eq!(conformed.len(), 1, "max={max}");
        apply(&mut current, &conformed);
        apply_where_untouched(&mut pending, &edited, &conformed);
    }
    assert_eq!(current[PLUGIN]["n"], PluginSettingValue::Integer(40));
    assert_eq!(pending[PLUGIN]["n"], PluginSettingValue::Integer(50));
}

/// 접수 때 바뀐 키는 값이 다르거나 새로 생기거나 없어진 키다. 같은 NaN 은 바뀌지 않은 값이다.
#[test]
fn edited_keys_are_the_values_that_differ_from_the_base() {
    let base = settings(&[
        ("same", PluginSettingValue::Integer(1)),
        ("nan", PluginSettingValue::Number(f64::NAN)),
        ("changed", PluginSettingValue::Integer(1)),
        ("retyped", PluginSettingValue::Integer(1)),
        ("removed", PluginSettingValue::Bool(true)),
    ]);
    let submitted = settings(&[
        ("same", PluginSettingValue::Integer(1)),
        ("nan", PluginSettingValue::Number(f64::NAN)),
        ("changed", PluginSettingValue::Integer(2)),
        ("retyped", PluginSettingValue::Number(1.0)),
        ("added", PluginSettingValue::Bool(true)),
    ]);
    let edited: Vec<String> = edited_plugin_keys(&base, &submitted)
        .into_iter()
        .map(|(plugin, key)| {
            assert_eq!(plugin, PLUGIN);
            key
        })
        .collect();
    assert_eq!(edited, ["added", "changed", "removed", "retyped"]);
}

/// 관계 규칙만 선언하고 저장값이 없던 플러그인 B 는 판정 결과에 남지만, 같은 배치에서 값이 바뀐 플러그인 A 때문에
/// 합칠 때도 B 의 빈 표를 만들지 않는다.
#[test]
fn a_start_with_rules_but_no_change_adds_no_table() {
    const RULES_ONLY: &str = "com.example.rules-only";
    let manifest = format!(
        r#"
manifest_version = 1
id = "{RULES_ONLY}"
name = "Rules only"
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
id = "on"
label_key = "x.on"
storage_key = "on"
default = false

[[contributes.settings_pages.items]]
kind = "toggle"
id = "safe"
label_key = "x.safe"
storage_key = "safe"
default = true

[[contributes.settings_pages.rules]]
id = "on-needs-safe"
message_key = "x.rule"
when = {{ item = "on", equals = true }}
require = [{{ item = "safe", equals = true }}]
"#
    );
    let rules_only = PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/rules-only"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    };
    rules_only.manifest.validate().expect("valid fixture");

    let stored = settings(&[("s", PluginSettingValue::Text("z".into()))]);
    let conformed = conform_records(vec![record(&package()), record(&rules_only)], &stored);
    assert!(
        conformed
            .iter()
            .any(|p| p.plugin_id == RULES_ONLY && p.changes.is_empty()),
        "the rules-only start stays for the relation judgement"
    );
    let mut merged = stored.clone();
    apply(&mut merged, &conformed);
    assert_eq!(
        merged,
        settings(&[("s", PluginSettingValue::Text("a".into()))])
    );
}
