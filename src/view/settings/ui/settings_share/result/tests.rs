use serde_json::json;

use tasty_ui_widgets::ShareImportCause;

use super::*;

fn section(name: &str, state: &str, problem: Value) -> Value {
    json!({
        "name": name, "platform": "macos", "app_version": "0.14.0",
        "saved_at": "2026-12-20T18:04:30Z", "state": state, "problem": problem, "error": null,
    })
}

fn planned(name: &str, changed: &[&str]) -> Value {
    json!({
        "name": name, "changed": changed, "changes": changed.len(), "reset": 0,
        "default_taken": 0, "plugins_not_installed": [], "unusable": 0,
    })
}

fn ready_of(preview: &Preview, id: &str) -> ShareReady {
    let row = preview.rows.iter().find(|row| row.id == id).expect("row");
    match &row.kind {
        ShareImportKind::Ready(ready) => ready.clone(),
        other => panic!("{id}: {other:?}"),
    }
}

fn failure(details: Value) -> Failure {
    Failure {
        details,
        ..Failure::before("the system text")
    }
}

/// 파일의 순서와 관계없이 화면의 순서로 늘어놓고, 상태와 이유를 세 분류로 옮긴다.
#[test]
fn sections_come_in_the_screen_order_with_their_class() {
    let report = json!({
        "document_sections": [
            section("pane_groups", "unreadable", json!("unknown_section")),
            section("plugin_settings", "available", Value::Null),
            section("easy_controls", "not_on_this_platform", Value::Null),
            section("bars", "unreadable", json!("newer_schema")),
            section("overlay", "unreadable", json!("invalid_value")),
            section("language", "available", Value::Null),
        ],
        "sections": [planned("language", &[]), planned("plugin_settings", &[])],
    });
    let preview = read(file_name(Path::new("/tmp/a b.toml")), Ok(report)).expect("preview");
    assert_eq!(preview.name, "a b.toml");
    let kinds: Vec<(&str, &ShareImportKind)> = preview
        .rows
        .iter()
        .map(|row| (row.id.as_str(), &row.kind))
        .collect();
    let none = ShareReady {
        changes: Some(0),
        ..ShareReady::default()
    };
    assert_eq!(
        kinds,
        [
            ("language", &ShareImportKind::Ready(none.clone())),
            (
                "overlay",
                &ShareImportKind::Unreadable(ShareUnreadable::Value)
            ),
            ("bars", &ShareImportKind::Unreadable(ShareUnreadable::Newer)),
            ("plugin_settings", &ShareImportKind::Ready(none)),
            ("easy_controls", &ShareImportKind::Unused),
            (
                "pane_groups",
                &ShareImportKind::Unreadable(ShareUnreadable::Unknown)
            ),
        ]
    );
}

/// 버린 값과 맞춘 값은 그 섹션의 행에만 붙고, 재시작 표시는 다시 시작해야 바뀌는 값이 있는 섹션에만 붙는다.
#[test]
fn a_row_tells_what_its_own_section_drops_resets_and_restarts() {
    let mut keybindings = planned("keybindings", &["keybindings.copy", "keybindings.paste"]);
    // 화면에 말하는 수는 경로의 수가 아니다.
    keybindings["changes"] = json!(9);
    keybindings["reset"] = json!(6);
    keybindings["default_taken"] = json!(2);
    keybindings["plugins_not_installed"] =
        json!([{ "id": "com.a", "values": 2 }, { "id": "com.b", "values": 1 }]);
    keybindings["unusable"] = json!(4);
    let names = ["language", "keybindings", "theme", "plugin_settings"];
    let report = json!({
        "document_sections": names.map(|name| section(name, "available", Value::Null)),
        "sections": [
            planned("language", &["general.language"]),
            keybindings,
            planned("theme", &["theme.id", "theme.colors.blue"]),
            planned("plugin_settings", &["plugin_settings.x.on"]),
        ],
        "plugins_adjusted": [
            { "id": "com.x", "name": "Rules", "keys": ["safe", "fast"] },
            { "id": "com.y", "name": null, "keys": ["on"] },
        ],
        "theme": { "id": "harbor", "label": "Harbor", "new": true, "clears_edited_colors": true },
        "restart_required": ["general.language"],
    });
    let preview = read(file_name(Path::new("a.toml")), Ok(report)).expect("preview");
    let values = |values, plugins: &[&str]| {
        Some(SharePluginValues {
            values,
            plugins: plugins.iter().map(|&name| name.to_owned()).collect(),
        })
    };
    assert_eq!(
        ready_of(&preview, "language"),
        ShareReady {
            changes: Some(1),
            restart: true,
            ..ShareReady::default()
        }
    );
    assert_eq!(
        ready_of(&preview, "keybindings"),
        ShareReady {
            changes: Some(9),
            reset: 6,
            default_taken: 2,
            dropped: values(3, &["com.a", "com.b"]),
            unusable: 4,
            ..ShareReady::default()
        }
    );
    assert_eq!(
        ready_of(&preview, "theme"),
        ShareReady {
            theme: Some(ShareTheme {
                name: "Harbor".to_owned(),
                is_new: true,
                clears_edits: true,
            }),
            ..ShareReady::default()
        }
    );
    assert_eq!(
        ready_of(&preview, "plugin_settings"),
        ShareReady {
            changes: Some(1),
            adjusted: values(3, &["Rules", "com.y"]),
            ..ShareReady::default()
        }
    );
}

/// 쓸 섹션이 없는 파일도 무엇이 들었는지 보인다. 그 밖의 거절은 이유마다 다르다.
#[test]
fn a_refused_file_says_why() {
    let nothing = failure(json!({
        "reason": "nothing_to_import",
        "document_sections": [section("overlay", "unreadable", json!("newer_schema"))],
    }));
    let preview = read(file_name(Path::new("a.toml")), Err(nothing)).expect("preview");
    assert_eq!(preview.rows.len(), 1);

    let refused =
        |details| read(file_name(Path::new("a.toml")), Err(failure(details))).expect_err("refused");
    let not_settings = json!({ "reason": "not_a_settings_document" });
    let not_toml = json!({ "reason": "not_a_settings_document", "not_toml": true });
    assert_eq!(refused(not_settings), ShareFileError::NotSettings);
    assert_eq!(refused(not_toml), ShareFileError::NotToml);
    let words = || "the system text".to_owned();
    for (reason, error) in [
        ("newer_version", ShareFileError::Newer),
        ("too_large", ShareFileError::TooLarge),
        ("file_unreadable", ShareFileError::Open(words())),
        // 파일의 잘못이 아니면 목록을 만들지 못한 이유를 말한다.
        ("busy", ShareFileError::NotListed(ShareImportCause::Busy)),
        (
            "not_accepted",
            ShareFileError::NotListed(ShareImportCause::NotStarted),
        ),
        (
            "outcome_unknown",
            ShareFileError::NotListed(ShareImportCause::Other(Some(words()))),
        ),
    ] {
        assert_eq!(refused(json!({ "reason": reason })), error, "{reason}");
    }
}

#[test]
fn the_time_is_the_local_time_without_seconds() {
    let seoul = jiff::tz::TimeZone::fixed(jiff::tz::offset(9));
    assert_eq!(
        local_time("2026-12-20T18:04:30Z", &seoul),
        "2026-12-21 03:04"
    );
    assert_eq!(local_time("someday", &seoul), "someday");
}
