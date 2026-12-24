//! 가져오기의 결과를 미리보기 화면의 행으로 바꾼다.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tasty_ui_widgets::{
    ShareFileError, ShareImportKind, ShareImportRow, SharePluginValues, ShareReady, ShareSource,
    ShareTheme, ShareUnreadable, share_section_rank,
};

use super::outcome::{NOTHING, file_error};
use crate::app::plugins::plugin_file_lifecycle::Failure;

/// 읽은 파일의 미리보기.
#[derive(Debug)]
pub(super) struct Preview {
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) rows: Vec<ShareImportRow>,
    /// 미리보기를 만든 결과. 가져올 때 함께 보내 그사이 달라졌는지 견준다.
    pub(super) report: Value,
}

/// 바꾸지 않고 실행한 가져오기의 결과. 쓸 섹션이 하나도 없어도 파일에 든 것은 보인다.
pub(super) fn read(path: &Path, result: Result<Value, Failure>) -> Result<Preview, ShareFileError> {
    let report = match result {
        Ok(report) => report,
        Err(error) if error.details["reason"] == NOTHING => error.details,
        Err(error) => return Err(file_error(error)),
    };
    Ok(Preview::of(path, report))
}

impl Preview {
    pub(super) fn of(path: &Path, report: Value) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self {
            path: path.to_owned(),
            name,
            rows: rows(&report),
            report,
        }
    }
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn rows(report: &Value) -> Vec<ShareImportRow> {
    let mut rows: Vec<ShareImportRow> = items(&report["document_sections"])
        .iter()
        .map(|listed| ShareImportRow {
            id: string(&listed["name"]),
            from: ShareSource {
                platform: string(&listed["platform"]),
                version: string(&listed["app_version"]),
                at: local_time(&string(&listed["saved_at"]), &crate::clock::local_zone()),
            },
            kind: kind(report, listed),
        })
        .collect();
    // 이 앱이 이름을 모르는 섹션은 파일의 순서대로 끝에 둔다.
    rows.sort_by_key(|row| share_section_rank(&row.id).unwrap_or(usize::MAX));
    rows
}

fn kind(report: &Value, listed: &Value) -> ShareImportKind {
    match listed["state"].as_str() {
        Some("available") => {
            let planned = items(&report["sections"])
                .iter()
                .find(|section| section["name"] == listed["name"]);
            ShareImportKind::Ready(
                planned
                    .map(|section| ready(report, section))
                    .unwrap_or_default(),
            )
        }
        Some("not_on_this_platform") => ShareImportKind::Unused,
        _ => ShareImportKind::Unreadable(match listed["problem"].as_str() {
            Some("unknown_section") => ShareUnreadable::Unknown,
            Some("newer_schema") => ShareUnreadable::Newer,
            _ => ShareUnreadable::Value,
        }),
    }
}

fn ready(report: &Value, section: &Value) -> ShareReady {
    let changed = items(&section["changed"]);
    let theme = (section["name"] == "theme")
        .then(|| &report["theme"])
        .filter(|theme| theme.is_object());
    let adjusted = if section["name"] == "plugin_settings" {
        items(&report["plugins_adjusted"])
    } else {
        Default::default()
    };
    ShareReady {
        changes: theme.is_none().then_some(changed.len() as u64),
        theme: theme.map(|theme| ShareTheme {
            name: string(&theme["label"]),
            is_new: theme["new"] == true,
            clears_edits: theme["clears_edited_colors"] == true,
        }),
        dropped: plugin_values(items(&section["plugins_not_installed"]), |plugin| {
            (plugin["values"].as_u64().unwrap_or(0), &plugin["id"])
        }),
        unusable: section["unusable"].as_u64().unwrap_or(0),
        adjusted: plugin_values(adjusted, |plugin| {
            let name = Some(&plugin["name"]).filter(|name| name.is_string());
            (
                items(&plugin["keys"]).len() as u64,
                name.unwrap_or(&plugin["id"]),
            )
        }),
        restart: items(&report["restart_required"])
            .iter()
            .any(|path| changed.contains(path)),
    }
}

/// 플러그인마다의 값 수를 더하고 이름을 모은다. 플러그인이 없으면 `None`이다.
fn plugin_values<'a>(
    plugins: &'a [Value],
    of: impl Fn(&'a Value) -> (u64, &'a Value),
) -> Option<SharePluginValues> {
    let (values, names): (Vec<u64>, Vec<String>) = plugins
        .iter()
        .map(of)
        .map(|(count, name)| (count, string(name)))
        .unzip();
    (!names.is_empty()).then(|| SharePluginValues {
        values: values.iter().sum(),
        plugins: names,
    })
}

/// 문서의 UTC 시각을 `zone`의 `YYYY-MM-DD HH:MM`으로 적는다. 읽을 수 없으면 문서의 글자 그대로다.
fn local_time(at: &str, zone: &jiff::tz::TimeZone) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(time) => crate::clock::format_in(time, zone, "%Y-%m-%d %H:%M"),
        Err(_) => at.to_owned(),
    }
}

#[cfg(test)]
mod tests;
