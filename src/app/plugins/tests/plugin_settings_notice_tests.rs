//! 맞춤 경고(E-12): 기동마다 한 건, 본문은 바꾼 값마다 한 줄, 보류 목록은 상한·억제 없이 알림 저장소를 기다린다.

use tasty_plugin_manifest::{ConformedSetting, PluginPackage, SettingValue};

use super::*;

const PLUGIN: &str = "com.example.notice";

/// select `approval`(선택지 `inherit`·`never`)과 number `limit` 을 선언한 페이지.
fn pages() -> Vec<SettingsPageContribute> {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Notice"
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
kind = "select"
id = "approval"
label_key = "x.approval"
storage_key = "approval_policy"
default = "inherit"
options = [{{ value = "inherit", label_key = "x.inherit" }}, {{ value = "never", label_key = "x.never" }}]

[[contributes.settings_pages.items]]
kind = "number"
id = "limit"
label_key = "x.limit"
storage_key = "limit"
default = 3
min = 0
max = 10
integer = true
"#
    );
    let package = PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/notice"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    };
    package.manifest.contributes.settings_pages.clone()
}

fn change(item_id: &str, key: &str, before: SettingValue, after: SettingValue) -> ConformedSetting {
    ConformedSetting {
        page_id: "p".into(),
        item_id: item_id.into(),
        storage_key: key.into(),
        before,
        after,
    }
}

/// 승인 정책이 선택지 밖 `ask` 에서 `inherit` 로, 한도가 `12.5` 에서 `10` 으로 바뀐 기동 한 번.
fn one_start() -> ConformedPlugin {
    ConformedPlugin {
        plugin_id: PLUGIN.into(),
        pages: pages(),
        changes: vec![
            change(
                "approval",
                "approval_policy",
                SettingValue::String("ask".into()),
                SettingValue::String("inherit".into()),
            ),
            change(
                "limit",
                "limit",
                SettingValue::Float(12.5),
                SettingValue::Integer(10),
            ),
        ],
        mismatches: Vec::new(),
    }
}

fn warnings(engine: &EngineMut<'_>) -> Vec<(NotificationLevel, String, String)> {
    engine
        .live
        .notifications
        .all()
        .map(|n| (n.level, n.title.clone(), n.body.clone()))
        .collect()
}

/// 기동 한 번의 바꾼 값은 경고 한 건이다. 제목은 plugin id, 본문은 값마다 "항목 이름: 전 값 → 새 값" 한 줄이고,
/// select 의 선택지 값은 선택지 이름, 선택지 밖 값과 수는 값 그대로 보인다.
#[test]
fn one_start_is_one_warning_listing_each_replaced_value() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    notices.replaced(&[one_start()]);
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    assert_eq!(notices.deliver(&mut engine), 1);
    assert!(!notices.has_pending());

    let lines = [
        tasty_i18n::t_args(
            "plugin_notice.settings_changed_item",
            &[
                crate::i18n::t("x.approval"),
                "ask",
                crate::i18n::t("x.inherit"),
            ],
        ),
        tasty_i18n::t_args(
            "plugin_notice.settings_changed_item",
            &[crate::i18n::t("x.limit"), "12.5", "10"],
        ),
    ];
    assert_eq!(
        warnings(&engine),
        [(
            NotificationLevel::Warning,
            crate::i18n::t_fmt("plugin_notice.settings_changed_title", PLUGIN),
            tasty_i18n::t_args("plugin_notice.settings_changed_body", &[&lines.join("\n")]),
        )]
    );
    let created = engine
        .take_pending_host_events()
        .into_iter()
        .filter(|e| {
            matches!(e, crate::state::PendingHostEvent::NotificationCreated { source, .. } if source == "plugin")
        })
        .count();
    assert_eq!(created, 1);
}

/// 시작 때 많은 기동이 바뀌어도(시스템 알림 대기열 상한 32 를 넘는 40 건), 같은 문구의 경고가 이어져도 하나도
/// 버리거나 합치지 않는다.
#[test]
fn many_starts_with_the_same_text_are_all_kept() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    for _ in 0..40 {
        notices.replaced(&[one_start()]);
    }
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    assert_eq!(notices.deliver(&mut engine), 40);
    let found = warnings(&engine);
    assert_eq!(found.len(), 40);
    assert!(found.iter().all(|w| w == &found[0]), "{found:?}");
}

/// 경고는 플러그인 출처로 남긴다. 바꾼 값이 없는 기동은 경고가 없다.
#[test]
fn warnings_belong_to_the_plugin() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    let mut unchanged = one_start();
    unchanged.changes.clear();
    notices.replaced(&[unchanged]);
    assert!(!notices.has_pending());
    notices.replaced(&[one_start()]);
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    assert_eq!(notices.deliver(&mut engine), 1);
    assert_eq!(warnings(&engine).len(), 1);
    assert_eq!(
        engine
            .live
            .notifications
            .all()
            .next()
            .unwrap()
            .source
            .plugin_id(),
        Some(one_start().plugin_id.as_str())
    );
}

/// 바꾼 값의 경고는 알림 패널이 그리는 본문에만 전 값·새 값을 싣는다. 다른 플러그인이 읽는 IPC 두 곳(`notification.list`
/// 응답, `notification.created` 이벤트)의 본문에는 싣지 않는다.
#[test]
fn replaced_values_stay_out_of_the_ipc_list_and_event() {
    crate::i18n::init("en");
    let mut notices = PluginSettingsNotices::default();
    notices.replaced(&[one_start()]);
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    assert_eq!(notices.deliver(&mut engine), 1);

    let values = ["ask", "12.5"];
    let shown = &warnings(&engine)[0].2;
    for value in values {
        assert!(
            shown.contains(value),
            "the panel body shows {value}: {shown}"
        );
    }

    let list = crate::adapters::ipc::handler::observe::notification::handle_notification_list(
        &engine.as_ref(),
        serde_json::json!(1),
    )
    .result
    .expect("list result");
    let rows = list.as_array().expect("list rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["body"], "");
    assert_eq!(rows[0]["source_kind"], "plugin");
    assert_eq!(rows[0]["plugin_id"], one_start().plugin_id);
    assert_eq!(rows[0]["workspace_id"], serde_json::Value::Null);
    assert_eq!(rows[0]["surface_id"], serde_json::Value::Null);
    let listed = list.to_string();
    for value in values {
        assert!(
            !listed.contains(value),
            "notification.list leaks {value}: {listed}"
        );
    }

    let bodies: Vec<String> = engine
        .take_pending_host_events()
        .into_iter()
        .filter_map(|e| match e {
            crate::state::PendingHostEvent::NotificationCreated { body, .. } => Some(body),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [String::new()]);
}
