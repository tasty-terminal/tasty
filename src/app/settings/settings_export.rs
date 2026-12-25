//! 지금 설정을 설정 문서 파일로 내보낸다. 문서를 만들고 쓰는 일은 file writer 스레드가 한다.

use std::io::ErrorKind;
use std::path::PathBuf;

use serde_json::{Value, json};
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_settings::Settings;
use tasty_settings_share::doc::{Document, Platform, SaveInfo, SectionKind, Timestamp};
use tasty_settings_share::{MadeSections, SkippedSection, Source, current_platform};
use tasty_utils::file_replace;

use crate::app::App;
use crate::app::files::file_writer::command::{
    self, CommandDisposition, CommandOutcome, Ticket, value_bytes,
};
use crate::app::settings::settings_import::{NOT_ACCEPTED, NOT_READY, OUTCOME_UNKNOWN};

/// 고른 섹션으로 문서를 만들 수 없다.
const NOT_EXPORTABLE: &str = "not_exportable";

/// 내보내기 요청.
pub(crate) struct ExportOptions {
    pub(crate) path: PathBuf,
    pub(crate) overwrite: bool,
    pub(crate) sections: Vec<SectionKind>,
    pub(crate) device_name: Option<String>,
}

/// 접수한 내보내기.
pub(crate) struct PendingExport(Ticket<Result<Value, ExportFailure>>);

impl PendingExport {
    pub(crate) fn poll(&self) -> Option<Result<Value, ExportFailure>> {
        self.0.poll().map(|result| {
            result.unwrap_or_else(|error| {
                let reason = if error.unknown {
                    OUTCOME_UNKNOWN
                } else {
                    NOT_ACCEPTED
                };
                Err(ExportFailure::new(reason, error.message))
            })
        })
    }
}

impl App {
    /// 내보내기를 접수한다. `settings`는 지금 적용 중인 설정이다.
    pub(crate) fn start_settings_document_export(
        &self,
        settings: Settings,
        options: ExportOptions,
    ) -> Result<PendingExport, ExportFailure> {
        let manager = self
            .plugin_manager
            .as_ref()
            .ok_or_else(|| ExportFailure::new(NOT_READY, "plugin manager not initialized"))?;
        let job = ExportJob {
            path: options.path,
            overwrite: options.overwrite,
            sections: options.sections,
            device_name: options.device_name,
            shortcuts: manager.config.shortcut_overrides().clone(),
            settings,
        };
        let bytes = value_bytes(&job.settings).saturating_add(value_bytes(&job.shortcuts));
        command::submit_classified(
            self.services.file_command_queue().as_ref(),
            bytes,
            move || job.run(),
            |result: &Result<Value, ExportFailure>| match result {
                Ok(report) => value_bytes(report),
                Err(error) => error.message.len(),
            },
            |result| CommandDisposition {
                outcome: if result.is_ok() {
                    CommandOutcome::KnownSuccess
                } else {
                    CommandOutcome::KnownFailure
                },
                partial: false,
            },
        )
        .map(PendingExport)
        .map_err(|error| ExportFailure::new(NOT_ACCEPTED, error.message))
    }
}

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
    /// 파일을 쓰지 못한 원인. `reason`이 `not_saved`이고 아는 원인일 때만 있다.
    pub(crate) cause: Option<WriteCause>,
}

/// 파일을 쓰지 못한 원인 가운데 사용자가 고칠 수 있는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteCause {
    ReadOnly,
    PermissionDenied,
    DiskFull,
}

impl WriteCause {
    fn of(error: &std::io::Error) -> Option<Self> {
        match error.kind() {
            ErrorKind::ReadOnlyFilesystem => Some(Self::ReadOnly),
            ErrorKind::PermissionDenied => Some(Self::PermissionDenied),
            ErrorKind::StorageFull => Some(Self::DiskFull),
            _ => (error.raw_os_error() == Some(crate::db::disk_full_os_error()))
                .then_some(Self::DiskFull),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::PermissionDenied => "permission_denied",
            Self::DiskFull => "disk_full",
        }
    }
}

impl ExportFailure {
    pub(crate) fn new(reason: &'static str, message: impl ToString) -> Self {
        Self {
            reason,
            message: message.to_string(),
            cause: None,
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
            file_replace::create_new_or_in_place(&self.path, bytes, file_replace::Access::Folder)
        };
        written.map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists if !self.overwrite => self.exists(),
            _ => ExportFailure {
                cause: WriteCause::of(&error),
                ..ExportFailure::new("not_saved", error)
            },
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
        let made = make_sections(&self.settings, &self.shortcuts, &self.sections)?;
        let info = save_info(current_platform(), self.device_name.take(), None)?;
        let document = Document::create(&info, &made.sections)
            .map_err(|error| ExportFailure::new(NOT_EXPORTABLE, error))?;
        self.publish(document.as_str().as_bytes())?;
        Ok(json!({
            "path": self.path.display().to_string(),
            "sections": made.sections.iter().map(|section| section.kind().name()).collect::<Vec<_>>(),
            "repaired": made.repaired,
            "skipped": skipped_report(&made.skipped),
        }))
    }
}

/// 고른 섹션을 만든다. 하나도 만들지 못하면 실패다.
fn make_sections(
    settings: &Settings,
    shortcuts: &ShortcutOverrides,
    chosen: &[SectionKind],
) -> Result<MadeSections, ExportFailure> {
    let made = read_sections(settings, shortcuts, chosen)?;
    if made.sections.is_empty() {
        let skipped = Value::from(skipped_report(&made.skipped));
        return Err(ExportFailure::new(
            NOT_EXPORTABLE,
            format!("no chosen section can be exported: {skipped}"),
        ));
    }
    Ok(made)
}

/// 고른 섹션을 만든다. 테마를 폴더에서 다시 읽으므로 작업 스레드에서 부른다. 만들지 못한 섹션은 까닭과 함께 준다.
pub(super) fn read_sections(
    settings: &Settings,
    shortcuts: &ShortcutOverrides,
    chosen: &[SectionKind],
) -> Result<MadeSections, ExportFailure> {
    let themes =
        tasty_themes::rescan().map_err(|error| ExportFailure::new("themes_unreadable", error))?;
    let source = Source {
        platform: current_platform(),
        settings,
        shortcuts,
        themes: &themes,
    };
    Ok(tasty_settings_share::make_sections(&source, chosen))
}

fn skipped_report(skipped: &[SkippedSection]) -> Vec<Value> {
    let report = |section: &SkippedSection| json!({ "name": section.kind.name(), "error": section.error.to_string() });
    skipped.iter().map(report).collect()
}

pub(super) fn save_info(
    platform: Platform,
    device_name: Option<String>,
    slot_name: Option<String>,
) -> Result<SaveInfo, ExportFailure> {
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
        slot_name,
    })
}
