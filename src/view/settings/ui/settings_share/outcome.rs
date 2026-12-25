//! 끝난 내보내기와 가져오기를 화면에 보일 말로 바꾼다. 화면과, 창이 닫힌 뒤 결과를 받는 App이 같은 분류를 쓴다.

use std::path::Path;

use serde_json::Value;
use tasty_ui_widgets::{
    HubResultKind, ShareCopy, ShareExportCause, ShareFileError, ShareImportCause, ShareNotice,
    ShareThemeFolder, ShareTone,
};

use crate::adapters::ui::ToastKind;
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::app::settings::settings_export::{ExportFailure, WriteCause};
use crate::app::settings::settings_import::{
    BUSY, NOT_ACCEPTED, NOT_READY, OUTCOME_UNKNOWN, PREVIEW_CHANGED,
};
use crate::i18n::{current_language, t, t_args, t_count, t_fmt_fit};
use tasty_utils::local_path::LocalPathExt as _;

fn text(key: &str, count: Option<u64>, args: &[&str]) -> String {
    match count {
        Some(n) => t_count(key, n, args),
        None => t_args(key, args),
    }
}

/// 앱 언어의 문구.
pub(crate) fn copy() -> ShareCopy<'static> {
    ShareCopy {
        text: &text,
        lang: current_language(),
    }
}

/// 화면에 보이는 경로. 홈 아래는 `~`로 줄인다.
pub(super) fn shown(path: &Path) -> String {
    crate::adapters::ui::surface::explorer::view::ops::home_tilde(path)
}

/// 토스트 하나.
pub(crate) type Toast = (String, ToastKind);

/// 알림의 제목과 볼 곳을 말하는 토스트.
pub(crate) fn details(notice: &ShareNotice) -> Toast {
    (copy().details(notice), tone_kind(notice.tone()))
}

pub(crate) fn tone_kind(tone: ShareTone) -> ToastKind {
    match tone {
        ShareTone::Danger => ToastKind::Error,
        ShareTone::Warning => ToastKind::Warning,
        ShareTone::Info => ToastKind::Info,
    }
}

/// 끝난 내보내기.
#[derive(Debug)]
pub(crate) enum ExportEnd {
    /// 썼다. 빠지거나 바뀐 것이 있으면 알림이 있다.
    Written(Toast, Option<ShareNotice>),
    /// 확인받지 않은 파일이 그 자리에 있어 쓰지 않았다.
    Exists,
    /// 썼는지 알 수 없다.
    Unsure,
    Failed(ShareExportCause),
}

pub(crate) fn export_end(path: &Path, result: Result<Value, ExportFailure>) -> ExportEnd {
    let error = match result {
        Ok(report) => {
            let toast = t_fmt_fit("settings.share.exported", &shown(path));
            return ExportEnd::Written((toast, ToastKind::Success), exported_notice(path, &report));
        }
        Err(error) => error,
    };
    tracing::warn!(reason = error.reason, message = %error.message, "a settings export did not finish");
    ExportEnd::Failed(match (error.reason, error.cause) {
        ("file_exists", _) => return ExportEnd::Exists,
        (OUTCOME_UNKNOWN, _) => return ExportEnd::Unsure,
        (NOT_READY | NOT_ACCEPTED, _) => ShareExportCause::NotStarted,
        ("themes_unreadable", _) => ShareExportCause::Themes(theme_folder(error.message)),
        ("not_exportable", _) => ShareExportCause::Nothing,
        (_, Some(WriteCause::ReadOnly)) => ShareExportCause::ReadOnly,
        (_, Some(WriteCause::PermissionDenied)) => ShareExportCause::Denied,
        (_, Some(WriteCause::DiskFull)) => ShareExportCause::DiskFull,
        (_, None) => ShareExportCause::Other(error.message),
    })
}

/// 내보내지 못한 결과의 알림. 쓴 결과는 `None`이다.
pub(crate) fn export_notice(path: &Path, end: &ExportEnd) -> Option<ShareNotice> {
    let path = shown(path);
    let cause = match end {
        ExportEnd::Written(_, notice) => return notice.clone(),
        ExportEnd::Unsure => return Some(ShareNotice::ExportUnsure { path }),
        ExportEnd::Exists => ShareExportCause::Exists,
        ExportEnd::Failed(cause) => cause.clone(),
    };
    Some(ShareNotice::ExportFailed { path, cause })
}

fn exported_notice(path: &Path, report: &Value) -> Option<ShareNotice> {
    let skipped = report["skipped"].as_array().into_iter().flatten();
    let left_out: Vec<String> = skipped
        .filter_map(|section| {
            let name = section["name"].as_str()?;
            tracing::warn!(section = name, error = %section["error"], "a section was left out of a settings export");
            Some(name.to_owned())
        })
        .collect();
    // 바꾼 값의 경로는 섹션 이름으로 시작한다.
    let repaired: Vec<String> = report["repaired"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| Some(path.as_str()?.split('.').next()?.to_owned()))
        .collect();
    (!left_out.is_empty() || !repaired.is_empty()).then(|| ShareNotice::Exported {
        path: shown(path),
        left_out,
        repaired,
    })
}

/// 끝난 가져오기.
#[derive(Debug)]
pub(crate) enum ImportEnd {
    /// 가져왔다. 적용하지 않은 값이 있으면 알림이 있다.
    Imported(Toast, Option<ShareNotice>),
    /// 끝났는지 알 수 없다.
    Unsure,
    /// 결과가 목록과 달라 가져오지 않았다. 새 목록을 담는다.
    Changed(Failure),
    /// 파일을 더는 읽을 수 없다.
    File(ShareFileError),
    Failed(ShareImportCause),
}

pub(crate) fn import_end(result: Result<Value, Failure>) -> ImportEnd {
    let error = match result {
        Ok(report) => {
            let count = report["sections"].as_array().map_or(0, Vec::len);
            let restart = report["restart_required"]
                .as_array()
                .is_some_and(|paths| !paths.is_empty());
            let toast = copy().imported(count as u64, restart);
            return ImportEnd::Imported((toast, ToastKind::Success), not_applied(&report));
        }
        Err(error) => error,
    };
    tracing::warn!(message = %error.message, reason = %error.details["reason"], "a settings import did not finish");
    match reason(&error) {
        OUTCOME_UNKNOWN => ImportEnd::Unsure,
        PREVIEW_CHANGED | NOTHING => ImportEnd::Changed(error),
        _ => match document_error(&error) {
            Some(file) => ImportEnd::File(file),
            None => ImportEnd::Failed(import_cause(error)),
        },
    }
}

/// 가져오지 못한 결과의 알림. 결과를 모르는 가져오기는 자리가 따로 있어 `None`이다.
pub(crate) fn import_notice(path: &Path, end: &ImportEnd) -> Option<ShareNotice> {
    let path = shown(path);
    let cause = match end {
        ImportEnd::Imported(_, notice) => return notice.clone(),
        ImportEnd::Unsure => return None,
        ImportEnd::File(error) => {
            return Some(ShareNotice::ImportFile {
                path,
                error: error.clone(),
            });
        }
        ImportEnd::Changed(_) => ShareImportCause::Changed,
        ImportEnd::Failed(cause) => cause.clone(),
    };
    Some(ShareNotice::ImportFailed { path, cause })
}

/// 저장 칸에서 가져온 결과 가운데 Tasty Hub 페이지에 남길 것. 결과를 모르는 가져오기는 자리가 따로 있어 `None`이다.
pub(crate) fn slot_import_result(end: &ImportEnd) -> Option<HubResultKind> {
    let cause = match end {
        ImportEnd::Imported(_, Some(ShareNotice::NotApplied { labels })) => {
            return Some(HubResultKind::NotApplied(labels.clone()));
        }
        ImportEnd::Imported(..) | ImportEnd::Unsure => return None,
        ImportEnd::Changed(_) => ShareImportCause::Changed,
        ImportEnd::File(error) => super::result::slot_cause(error.clone()),
        ImportEnd::Failed(cause) => cause.clone(),
    };
    Some(HubResultKind::ImportFailed(cause))
}

/// 워크스페이스 카테고리 설정의 이름. 라벨에서 끝의 콜론을 뗀다.
pub(super) fn categories_name() -> String {
    t("settings.general.workspace_categories_label")
        .trim_end_matches([':', '：'])
        .to_owned()
}

fn not_applied(report: &Value) -> Option<ShareNotice> {
    let labels: Vec<String> = report["not_applied"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value["path"].as_str())
        .map(|path| match path {
            "general.workspace_categories_enabled" => categories_name(),
            other => other.to_owned(),
        })
        .collect();
    (!labels.is_empty()).then_some(ShareNotice::NotApplied { labels })
}

/// 이 앱이 가져올 섹션이 파일에 하나도 없다.
pub(super) const NOTHING: &str = "nothing_to_import";

fn reason(error: &Failure) -> &str {
    error.details["reason"].as_str().unwrap_or_default()
}

/// 파일 자체의 잘못이면 그 이유.
fn document_error(error: &Failure) -> Option<ShareFileError> {
    Some(match reason(error) {
        "file_unreadable" => ShareFileError::Open(error.message.clone()),
        "not_a_settings_document" if error.details["not_toml"] == true => ShareFileError::NotToml,
        "not_a_settings_document" => ShareFileError::NotSettings,
        "newer_version" => ShareFileError::Newer,
        "too_large" => ShareFileError::TooLarge,
        _ => return None,
    })
}

/// 파일에 든 것을 보일 수 없는 이유. 파일을 읽기만 했으므로 결과를 모르는 실패도 바꾼 것이 없다.
pub(super) fn file_error(error: Failure) -> ShareFileError {
    document_error(&error).unwrap_or_else(|| ShareFileError::NotListed(import_cause(error)))
}

fn import_cause(error: Failure) -> ShareImportCause {
    match reason(&error) {
        BUSY => ShareImportCause::Busy,
        NOT_READY | NOT_ACCEPTED => ShareImportCause::NotStarted,
        "themes_unreadable" => ShareImportCause::Themes(theme_folder(error.message)),
        _ => {
            if let Some(path) = error.details["not_opened"].as_str() {
                return ShareImportCause::Locked {
                    path: shown(Path::new(path)),
                    words: error.message,
                };
            }
            match error.details["file"].as_str() {
                Some(name) => ShareImportCause::Write(name.to_owned()),
                None => ShareImportCause::Other(Some(error.message)),
            }
        }
    }
}

fn theme_folder(words: String) -> ShareThemeFolder {
    let folder = tasty_utils::path::tasty_home()
        .map(|home| shown(&home.join_local("themes")))
        .unwrap_or_default();
    ShareThemeFolder { folder, words }
}

#[cfg(test)]
mod tests;
