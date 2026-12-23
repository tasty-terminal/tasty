//! 지금 설정을 설정 문서 파일로 내보낸다. 문서를 만들고 쓰는 일은 file writer 스레드가 한다.

use std::io::ErrorKind;
use std::path::PathBuf;

use serde_json::{Value, json};
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_settings::Settings;
use tasty_settings_share::doc::{Platform, SaveInfo, SectionKind, Timestamp};
use tasty_settings_share::{Source, current_platform};
use tasty_utils::file_replace;

/// 이 앱이 내보내는 섹션 전부.
pub(crate) fn all_sections() -> Vec<SectionKind> {
    SectionKind::ALL
        .iter()
        .copied()
        .filter(|kind| kind.readers().includes(current_platform()))
        .collect()
}

pub(crate) struct ExportJob {
    pub(crate) path: PathBuf,
    /// 이미 있는 파일을 바꾼다. 아니면 거절한다.
    pub(crate) overwrite: bool,
    pub(crate) sections: Vec<SectionKind>,
    pub(crate) device_name: Option<String>,
    pub(crate) settings: Settings,
    pub(crate) shortcuts: ShortcutOverrides,
}

/// 내보내지 못한 이유. `reason`은 호출자가 구별하는 값이고 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExportFailure {
    pub(crate) reason: &'static str,
    pub(crate) message: String,
}

impl ExportFailure {
    fn new(reason: &'static str, message: impl ToString) -> Self {
        Self {
            reason,
            message: message.to_string(),
        }
    }
}

impl ExportJob {
    /// `overwrite`가 아니면 이름을 붙이는 순간에 다른 파일이 있어도 거절한다. 이동식
    /// 디스크로도 내보내므로 이름을 한 번에 붙이지 못하는 파일 시스템에는 직접 쓴다.
    fn publish(&self, bytes: &[u8]) -> Result<(), ExportFailure> {
        let written = if self.overwrite {
            file_replace::replace(&self.path, bytes)
        } else {
            file_replace::create_new_or_in_place(&self.path, bytes)
        };
        written.map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists if !self.overwrite => self.exists(),
            _ => ExportFailure::new("not_saved", error),
        })
    }

    fn exists(&self) -> ExportFailure {
        let message = format!("{} already exists", self.path.display());
        ExportFailure::new("file_exists", message)
    }

    pub(crate) fn run(mut self) -> Result<Value, ExportFailure> {
        // 문서를 만들기 전에 알 수 있으면 바로 거절한다.
        if !self.overwrite && std::fs::symlink_metadata(&self.path).is_ok() {
            return Err(self.exists());
        }
        let themes = tasty_themes::rescan()
            .map_err(|error| ExportFailure::new("themes_unreadable", error))?;
        let platform = current_platform();
        let exported = tasty_settings_share::export(
            &Source {
                platform,
                settings: &self.settings,
                shortcuts: &self.shortcuts,
                themes: &themes,
            },
            &self.sections,
            &save_info(platform, self.device_name.take())?,
        )
        .map_err(|error| ExportFailure::new("not_exportable", error))?;
        let skipped: Vec<Value> = exported
            .skipped
            .iter()
            .map(|section| {
                json!({ "name": section.kind.name(), "error": section.error.to_string() })
            })
            .collect();
        let Some(document) = exported.document else {
            return Err(ExportFailure::new(
                "not_exportable",
                format!(
                    "no chosen section can be exported: {}",
                    Value::from(skipped)
                ),
            ));
        };
        self.publish(document.as_str().as_bytes())?;
        Ok(json!({
            "path": self.path.display().to_string(),
            "sections": exported.sections.iter().map(|kind| kind.name()).collect::<Vec<_>>(),
            "repaired": exported.repaired,
            "skipped": skipped,
        }))
    }
}

fn save_info(platform: Platform, device_name: Option<String>) -> Result<SaveInfo, ExportFailure> {
    let seconds = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .map_err(|error| ExportFailure::new("clock", error))?
        .as_secs();
    let time = Timestamp::from_unix_seconds(seconds)
        .map_err(|_| ExportFailure::new("clock", "the system clock is out of range"))?;
    Ok(SaveInfo {
        platform,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        time,
        device_name,
        slot_name: None,
    })
}
