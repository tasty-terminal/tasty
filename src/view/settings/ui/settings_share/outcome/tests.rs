use serde_json::json;

use super::*;

fn import_failure(details: Value) -> Failure {
    Failure {
        details,
        ..Failure::before("the system text")
    }
}

/// 이유마다 원인 하나로 간다. 이유를 모르면 시스템이 준 문구를 들고 간다.
#[test]
fn an_import_failure_keeps_its_cause() {
    let words = || "the system text".to_owned();
    for (details, cause) in [
        (json!({ "reason": BUSY }), ShareImportCause::Busy),
        (json!({ "reason": NOT_READY }), ShareImportCause::NotStarted),
        (
            json!({ "reason": NOT_ACCEPTED }),
            ShareImportCause::NotStarted,
        ),
        (
            json!({ "reason": "not_saved", "file": "plugins.toml" }),
            ShareImportCause::Write("plugins.toml".to_owned()),
        ),
        (
            json!({ "reason": "not_saved", "not_opened": "/tmp/config.toml" }),
            ShareImportCause::Locked {
                path: "/tmp/config.toml".to_owned(),
                words: words(),
            },
        ),
        (
            json!({ "reason": "not_saved" }),
            ShareImportCause::Other(Some(words())),
        ),
    ] {
        let ImportEnd::Failed(found) = import_end(Err(import_failure(details.clone()))) else {
            panic!("{details}");
        };
        assert_eq!(found, cause, "{details}");
    }
    let themes = import_end(Err(import_failure(
        json!({ "reason": "themes_unreadable" }),
    )));
    let ImportEnd::Failed(ShareImportCause::Themes(at)) = themes else {
        panic!("{themes:?}");
    };
    assert!(at.folder.ends_with("themes"), "{at:?}");
    assert_eq!(at.words, words());
}

/// 문구가 이름을 빼고 원인만 말하던 원인도 화면까지 온다.
#[test]
fn an_export_failure_keeps_its_cause() {
    let path = Path::new("/tmp/out.toml");
    let end = |reason| export_end(path, Err(ExportFailure::new(reason, "the system text")));
    assert!(matches!(end("file_exists"), ExportEnd::Exists));
    assert!(matches!(end(OUTCOME_UNKNOWN), ExportEnd::Unsure));
    let cause = |reason| match end(reason) {
        ExportEnd::Failed(cause) => cause,
        other => panic!("{reason}: {other:?}"),
    };
    assert_eq!(cause(NOT_READY), ShareExportCause::NotStarted);
    assert_eq!(cause(NOT_ACCEPTED), ShareExportCause::NotStarted);
    assert_eq!(cause("not_exportable"), ShareExportCause::Nothing);
    assert!(matches!(
        cause("themes_unreadable"),
        ShareExportCause::Themes(_)
    ));
    let other = ShareExportCause::Other("the system text".to_owned());
    assert_eq!(cause("not_saved"), other);
}

/// 바꾼 값은 섹션으로 모으고, 끝 콜론이 붙은 라벨은 콜론 없이 쓴다.
#[test]
fn a_success_lists_what_was_left_out_changed_or_kept() {
    crate::i18n::init("en");
    let report = json!({
        "skipped": [{ "name": "overlay", "error": "bad" }],
        "repaired": ["language.a", "bars.b.c"],
    });
    let ExportEnd::Written(_, notice) = export_end(Path::new("/tmp/out.toml"), Ok(report)) else {
        panic!("written");
    };
    let expected = ShareNotice::Exported {
        path: "/tmp/out.toml".to_owned(),
        left_out: vec!["overlay".to_owned()],
        repaired: vec!["language".to_owned(), "bars".to_owned()],
    };
    assert_eq!(notice, Some(expected));
    let report = json!({
        "not_applied": [{ "path": "general.workspace_categories_enabled" }],
    });
    let ImportEnd::Imported(_, Some(ShareNotice::NotApplied { labels })) = import_end(Ok(report))
    else {
        panic!("imported");
    };
    let label = t("settings.general.workspace_categories_label");
    assert!(!labels[0].ends_with(':') && label.starts_with(&labels[0]));
}
