//! 끝난 내보내기와 가져오기가 남기는 말: 실패한 이유와 첫 화면의 결과 알림. 화면 안의 실패 안내와 창이 닫힌 뒤의
//! 알림, 토스트가 같은 정의를 쓴다.

use tasty_type_appearance::theme::Theme;

use super::parts::{Notice, NoticeDrawn};
use super::{ShareCopy, SharePage, share_section_rank};

/// 알림과 그 토스트의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareTone {
    Danger,
    Warning,
    Info,
}

/// 읽지 못한 테마 폴더와 시스템이 준 문구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareThemeFolder {
    pub folder: String,
    pub words: String,
}

/// 내보내지 못한 이유. 아무것도 쓰지 않았다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareExportCause {
    ReadOnly,
    Denied,
    DiskFull,
    /// 기동이 끝나지 않았거나 종료 중이거나 쓸 것이 밀려 있다.
    NotStarted,
    Themes(ShareThemeFolder),
    /// 고른 섹션을 하나도 내보낼 수 없다.
    Nothing,
    /// 같은 이름의 파일이 있고 덮어써도 되는지 물을 창이 없었다.
    Exists,
    /// 그 밖의 원인과 시스템이 준 문구.
    Other(String),
}

/// 가져오지 못한 이유. 이번 가져오기가 바꾼 것은 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareImportCause {
    /// 바꾸던 파일의 이름. 모든 변경을 되돌렸다.
    Write(String),
    /// 쓰기 전에 열거나 잠그지 못한 파일의 경로와 시스템이 준 문구.
    Locked {
        path: String,
        words: String,
    },
    Themes(ShareThemeFolder),
    /// 다른 가져오기가 끝나지 않았다.
    Busy,
    NotStarted,
    /// 목록과 달라졌고 새 목록을 보일 화면이 없었다.
    Changed,
    Other(Option<String>),
}

/// 파일에 든 것을 보일 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareFileError {
    /// 파일을 열거나 읽지 못했다.
    Open(String),
    NotToml,
    NotSettings,
    Newer,
    TooLarge,
    /// 파일의 잘못이 아니다. 목록을 만들지 못했다.
    NotListed(ShareImportCause),
}

/// 첫 화면의 결과 알림. 섹션은 id로, 경로는 보일 글로 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareNotice {
    /// 가져오기가 끝났는지 알 수 없다. 되돌릴 것이 없어질 때까지 남으므로 닫기가 없다.
    ImportUnsure {
        words: Option<String>,
    },
    /// 끝나지 않은 가져오기를 되돌릴 수 없다.
    ImportDamaged,
    /// 가져왔지만 적용하지 않은 설정의 라벨.
    NotApplied {
        labels: Vec<String>,
    },
    ImportFailed {
        path: String,
        cause: ShareImportCause,
    },
    /// 가져오기를 누른 뒤 파일을 읽을 수 없게 됐다.
    ImportFile {
        path: String,
        error: ShareFileError,
    },
    /// 내보냈지만 빠지거나 바뀐 것이 있다.
    Exported {
        path: String,
        left_out: Vec<String>,
        repaired: Vec<String>,
    },
    ExportUnsure {
        path: String,
    },
    ExportFailed {
        path: String,
        cause: ShareExportCause,
    },
}

/// 실패 안내의 문장과 시스템이 준 문구.
pub(in crate::settings) type Reason<'a> = (String, Option<&'a str>);

impl ShareExportCause {
    pub(super) fn reason(&self, copy: ShareCopy<'_>) -> Reason<'_> {
        let key = match self {
            Self::ReadOnly => "settings.share.export_readonly",
            Self::Denied => "settings.share.export_denied",
            Self::DiskFull => "settings.share.export_space",
            Self::NotStarted => "settings.share.export_not_started",
            Self::Nothing => "settings.share.export_none",
            Self::Exists => "settings.share.export_exists",
            Self::Themes(at) => {
                let words = copy.fill("settings.share.export_themes", &[&at.folder]);
                return (words, Some(&at.words));
            }
            Self::Other(words) => {
                return (copy.get("settings.share.export_other"), Some(words));
            }
        };
        (copy.get(key), None)
    }
}

impl ShareImportCause {
    pub(in crate::settings) fn reason(&self, copy: ShareCopy<'_>) -> Reason<'_> {
        let key = match self {
            Self::Busy => "settings.share.import_busy",
            Self::NotStarted => "settings.share.import_not_started",
            Self::Changed => "settings.share.import_changed",
            Self::Write(file) => {
                return (
                    copy.fill("settings.share.import_failed_desc", &[file]),
                    None,
                );
            }
            Self::Locked { path, words } => {
                let sentence = copy.fill("settings.share.import_locked", &[path]);
                return (sentence, Some(words));
            }
            Self::Themes(at) => {
                let words = copy.fill("settings.share.import_themes", &[&at.folder]);
                return (words, Some(&at.words));
            }
            Self::Other(words) => {
                return (copy.get("settings.share.import_other"), words.as_deref());
            }
        };
        (copy.get(key), None)
    }
}

impl ShareFileError {
    pub(super) fn title_key(&self) -> &'static str {
        match self {
            Self::Newer => "settings.share.file_newer",
            Self::NotListed(_) => "settings.share.import_failed",
            _ => "settings.share.file_unreadable",
        }
    }

    pub(super) fn reason(&self, copy: ShareCopy<'_>) -> Reason<'_> {
        let key = match self {
            Self::Open(words) => return (copy.get("settings.share.file_open"), Some(words)),
            Self::NotListed(cause) => return cause.reason(copy),
            Self::NotToml => "settings.share.file_not_toml",
            Self::NotSettings => "settings.share.file_not_settings",
            Self::Newer => "settings.share.file_newer_desc",
            Self::TooLarge => "settings.share.file_too_large",
        };
        (copy.get(key), None)
    }
}

impl ShareNotice {
    pub fn tone(&self) -> ShareTone {
        match self {
            Self::ImportFailed { .. } | Self::ImportFile { .. } | Self::ExportFailed { .. } => {
                ShareTone::Danger
            }
            Self::Exported { left_out, .. } if left_out.is_empty() => ShareTone::Info,
            _ => ShareTone::Warning,
        }
    }

    fn title_key(&self) -> &'static str {
        match self {
            Self::ImportUnsure { .. } => "settings.share.import_unsure",
            Self::ImportDamaged => "settings.share.import_damaged",
            Self::NotApplied { .. } => "settings.share.not_applied",
            Self::ImportFailed { .. } => "settings.share.import_failed",
            Self::ImportFile { error, .. } => error.title_key(),
            Self::Exported { left_out, .. } if left_out.is_empty() => "settings.share.repaired",
            Self::Exported { .. } => "settings.share.left_out",
            Self::ExportUnsure { .. } => "settings.share.export_unsure",
            Self::ExportFailed { .. } => "settings.share.export_failed",
        }
    }

    fn path(&self) -> Option<&str> {
        match self {
            Self::ImportUnsure { .. } | Self::ImportDamaged | Self::NotApplied { .. } => None,
            Self::ImportFailed { path, .. }
            | Self::ImportFile { path, .. }
            | Self::Exported { path, .. }
            | Self::ExportUnsure { path }
            | Self::ExportFailed { path, .. } => Some(path),
        }
    }

    /// 본문 문장과 시스템이 준 문구.
    pub(super) fn body(&self, copy: ShareCopy<'_>) -> (Vec<String>, Option<&str>) {
        let one = |(sentence, words)| (vec![sentence], words);
        match self {
            Self::ImportUnsure { words } => (
                vec![copy.get("settings.share.import_unsure_desc")],
                words.as_deref(),
            ),
            Self::ImportDamaged => (vec![copy.get("settings.share.import_damaged_desc")], None),
            Self::NotApplied { labels } => {
                let names = copy.list(labels);
                let sentence = copy.fill("settings.share.not_applied_desc", &[&names]);
                (vec![sentence], None)
            }
            Self::ImportFailed { cause, .. } => one(cause.reason(copy)),
            Self::ImportFile { error, .. } => one(error.reason(copy)),
            Self::Exported {
                left_out, repaired, ..
            } => {
                let sentences = [
                    ("settings.share.left_out_desc", left_out),
                    ("settings.share.repaired_desc", repaired),
                ]
                .into_iter()
                .filter(|(_, ids)| !ids.is_empty())
                .map(|(key, ids)| copy.fill(key, &[&copy.sections(ids)]))
                .collect();
                (sentences, None)
            }
            Self::ExportUnsure { .. } => {
                (vec![copy.get("settings.share.export_unsure_desc")], None)
            }
            Self::ExportFailed { cause, .. } => one(cause.reason(copy)),
        }
    }

    /// 첫 화면에 그린다. 버튼은 닫기 하나다.
    pub(super) fn show(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        copy: ShareCopy<'_>,
    ) -> NoticeDrawn {
        let close = copy.get("settings.share.close");
        let (body, detail) = self.body(copy);
        let buttons: &[&str] = match self {
            Self::ImportUnsure { .. } => &[],
            _ => &[&close],
        };
        Notice {
            page: SharePage::Files,
            tone: self.tone(),
            title: &copy.get(self.title_key()),
            path: self.path(),
            body: &body,
            detail,
            buttons,
            focus: None,
            refused: None,
            reveal: false,
        }
        .show(ui, theme)
    }
}

impl ShareCopy<'_> {
    /// 이름의 목록.
    pub(in crate::settings) fn list(&self, names: &[String]) -> String {
        let between = match self.lang {
            "ja" | "zh-Hans" => "\u{3001}",
            _ => ", ",
        };
        names.join(between)
    }

    /// 섹션 이름의 목록. 화면의 순서로 한 번씩 적고, 이 앱이 모르는 섹션은 받은 순서대로 끝에 둔다.
    pub(in crate::settings) fn sections(&self, ids: &[String]) -> String {
        let mut ordered: Vec<&String> = Vec::new();
        for id in ids {
            if !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        ordered.sort_by_key(|id| share_section_rank(id).unwrap_or(usize::MAX));
        let names: Vec<String> = ordered.into_iter().map(|id| self.section(id)).collect();
        self.list(&names)
    }

    /// 알림이 보이지 않는 자리에서 알림의 제목과 볼 곳을 말하는 토스트.
    pub fn details(&self, notice: &ShareNotice) -> String {
        let page = self.get("settings.share.l2");
        self.fill(
            "settings.share.toast_details",
            &[&self.get(notice.title_key()), &page],
        )
    }
}
