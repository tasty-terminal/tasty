//! 파일에 든 것을 바꾸기 전에 보여 주는 화면.

use std::collections::BTreeSet;

use tasty_type_appearance::theme::Theme;

use super::parts::{
    Face, Hidden, Lead, Notice, Screen, ScreenAction, ScreenFocus, SectionRow, ShareSource,
    ShareWait, head_line, select_all_box, text,
};
use super::{ShareCopy, ShareFileError, ShareImportCause, SharePage, ShareTone};
use crate::CenterState;

pub struct ShareImportView<'a> {
    /// 이 화면을 연 페이지.
    pub page: SharePage,
    pub title: &'a str,
    /// 어디서 온 것인지. 고른 파일이나 저장 칸의 이름이다.
    pub source: &'a str,
    /// 이 기기의 플랫폼 이름. 파일에 적는 이름과 같다.
    pub here: &'a str,
    /// 화면의 순서로 늘어놓은 섹션.
    pub rows: &'a [ShareImportRow],
    pub phase: ShareImportPhase<'a>,
    /// 화면을 새로 열 때마다 다른 값.
    pub session: u64,
    /// 방금 나온 결과가 보이도록 맨 위로 스크롤한다.
    pub reveal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareImportPhase<'a> {
    Choose,
    Importing(ShareWait),
    Failed(&'a ShareImportCause),
    /// 누른 뒤 결과가 목록과 달라져 가져오지 않고 목록을 새로 만들었다. 달라진 섹션의 id를 담는다.
    Updated(&'a [String]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareImportRow {
    /// 파일에 적힌 섹션 이름.
    pub id: String,
    pub from: ShareSource,
    pub kind: ShareImportKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareImportKind {
    Ready(ShareReady),
    Unreadable(ShareUnreadable),
    /// 다른 플랫폼의 Tasty만 쓰는 섹션.
    Unused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareUnreadable {
    /// 이 앱이 모르는 섹션.
    Unknown,
    /// 더 새로운 형식의 섹션.
    Newer,
    /// 유효하지 않은 값이 있다.
    Value,
}

/// 가져올 수 있는 섹션을 가져오면 생기는 일.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareReady {
    /// 바뀌는 값의 수. 테마 섹션은 `None`이고 `theme`이 대신 말한다.
    pub changes: Option<u64>,
    /// `changes` 가운데 섹션에 없어 기본값으로 돌아가는 값의 수.
    pub reset: u64,
    /// `changes` 가운데 섹션에 없는 동작이면서, 기본 단축키의 일부나 전부를 다른 동작이 쓰고 있어 할당되지 않는 것의 수.
    pub default_taken: u64,
    pub theme: Option<ShareTheme>,
    /// 설치되지 않은 플러그인의 값.
    pub dropped: Option<SharePluginValues>,
    /// 그 밖의 이유로 버리는 값의 수.
    pub unusable: u64,
    /// 플러그인의 규칙에 맞지 않아 기본값으로 돌아가는 값.
    pub adjusted: Option<SharePluginValues>,
    /// 다시 시작해야 적용되는 값이 있다.
    pub restart: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ShareTheme {
    pub name: String,
    pub is_new: bool,
    /// 이 기기에서 고친 색이 지워진다.
    pub clears_edits: bool,
}

/// 테마의 이름은 설정값이라 뺀다.
impl std::fmt::Debug for ShareTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareTheme")
            .field("name", &Hidden)
            .field("is_new", &self.is_new)
            .field("clears_edits", &self.clears_edits)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharePluginValues {
    pub values: u64,
    pub plugins: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareImportAction {
    Back,
    Import,
    ChooseAnother,
    /// 같은 파일을 다시 읽는다.
    ReadAgain,
}

impl ShareReady {
    pub(super) fn lines(&self, copy: ShareCopy<'_>) -> Vec<String> {
        let mut out = Vec::new();
        match self.changes {
            Some(0) => out.push(copy.get("settings.share.no_changes")),
            Some(n) => out.push(copy.count("settings.share.changes", n, &[])),
            None => {}
        }
        if self.reset > 0 {
            out.push(copy.count("settings.share.reset", self.reset, &[]));
        }
        if self.default_taken > 0 {
            out.push(copy.count("settings.share.default_taken", self.default_taken, &[]));
        }
        if let Some(theme) = &self.theme {
            let key = if theme.is_new {
                "settings.share.theme_new"
            } else {
                "settings.share.theme_existing"
            };
            out.push(copy.fill(key, &[&theme.name]));
            if theme.clears_edits {
                out.push(copy.get("settings.share.theme_edited"));
            }
        }
        if let Some(dropped) = &self.dropped {
            let plugins = dropped.plugins.join(", ");
            out.push(copy.count("settings.share.dropped", dropped.values, &[&plugins]));
        }
        if self.unusable > 0 {
            out.push(copy.count("settings.share.unusable", self.unusable, &[]));
        }
        if let Some(adjusted) = &self.adjusted {
            let plugins = adjusted.plugins.join(", ");
            out.push(copy.count("settings.share.adjusted", adjusted.values, &[&plugins]));
        }
        out
    }

    pub(super) fn tags(&self, copy: ShareCopy<'_>) -> Vec<String> {
        let adjusted = self
            .adjusted
            .as_ref()
            .map(|_| copy.get("settings.share.adjusted_tag"));
        let restart = self
            .restart
            .then(|| copy.get("settings.share.after_restart"));
        adjusted.into_iter().chain(restart).collect()
    }
}

impl ShareImportRow {
    fn ready(&self) -> Option<&ShareReady> {
        match &self.kind {
            ShareImportKind::Ready(ready) => Some(ready),
            _ => None,
        }
    }
}

/// 화면을 그리고 누른 것을 돌려준다. `selected`는 가져올 섹션의 id다.
pub fn share_import(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: ShareImportView<'_>,
    selected: &mut BTreeSet<String>,
) -> Option<ShareImportAction> {
    let ready: Vec<(&ShareImportRow, &ShareReady)> = view
        .rows
        .iter()
        .filter_map(|row| Some((row, row.ready()?)))
        .collect();
    let wait = match view.phase {
        ShareImportPhase::Importing(wait) => Some(wait),
        _ => None,
    };
    let busy = wait.is_some();
    let none = selected
        .is_empty()
        .then(|| copy.get("settings.share.none_selected"));
    let screen = Screen {
        page: view.page,
        id: "settings_share_import",
        session: view.session,
        title: view.title.to_owned(),
        action: (!ready.is_empty()).then(|| ScreenAction {
            label: copy.get("settings.share.import_action"),
            busy,
            working: wait
                .filter(|wait| wait.shown)
                .map(|_| copy.get("settings.share.importing")),
            refused: none.clone(),
        }),
        working: None,
        focus: match view.phase {
            ShareImportPhase::Updated(_) if view.reveal => ScreenFocus::BackAlways,
            _ => ScreenFocus::Back,
        },
        to_top: false,
    };
    let mut again = false;
    let pressed = screen.show(ui, theme, copy, |ui| {
        match view.phase {
            ShareImportPhase::Failed(cause) => {
                let (why, detail) = cause.reason(copy);
                again = Notice {
                    page: view.page,
                    tone: ShareTone::Danger,
                    title: &copy.get("settings.share.import_failed"),
                    path: None,
                    body: &[why],
                    detail,
                    buttons: &[&copy.get("settings.share.try_again")],
                    focus: None,
                    refused: none.as_deref(),
                    reveal: view.reveal,
                }
                .show(ui, theme)
                .pressed
                .is_some();
            }
            ShareImportPhase::Updated(ids) => {
                let names = copy.sections(ids);
                Notice {
                    page: view.page,
                    tone: ShareTone::Warning,
                    title: &copy.get("settings.share.list_updated"),
                    path: None,
                    body: &[copy.fill("settings.share.list_updated_desc", &[&names])],
                    detail: None,
                    buttons: &[],
                    focus: None,
                    refused: None,
                    reveal: view.reveal,
                }
                .show(ui, theme);
            }
            ShareImportPhase::Choose | ShareImportPhase::Importing(_) => {}
        }
        source_lines(ui, theme, copy, &view, &ready);
        if ready.is_empty() {
            let (title, sub) = (
                copy.get("settings.share.nothing_title"),
                copy.get("settings.share.nothing_desc"),
            );
            CenterState::empty(tasty_icons::FILE, &title)
                .sub_line(Some(&sub))
                .show(ui, theme, None);
        } else {
            ready_rows(ui, theme, copy, view.here, &ready, selected, !busy);
        }
        other_rows(ui, theme, copy, &view);
    });
    // 가져오는 동안에는 결과를 잃지 않도록 화면을 떠나지 않는다.
    if pressed.back && !busy {
        Some(ShareImportAction::Back)
    } else if (pressed.action || again) && !busy {
        Some(ShareImportAction::Import)
    } else {
        None
    }
}

fn source_lines(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: &ShareImportView<'_>,
    ready: &[(&ShareImportRow, &ShareReady)],
) {
    let secondary = theme.text_secondary().to_egui();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        text(
            ui,
            theme,
            view.source,
            Face::Body,
            theme.text_primary().to_egui(),
        );
        if !ready.is_empty() {
            let note = copy.get("settings.share.overwrite_note");
            text(ui, theme, &note, Face::Caption, secondary);
        }
    });
}

fn ready_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    here: &str,
    ready: &[(&ShareImportRow, &ShareReady)],
    selected: &mut BTreeSet<String>,
    enabled: bool,
) {
    let base = ui.scope_id().with("settings_share_ready");
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let ids: Vec<&str> = ready.iter().map(|(row, _)| row.id.as_str()).collect();
        let count = copy.fill(
            "settings.share.selected_count",
            &[&selected.len().to_string(), &ids.len().to_string()],
        );
        let label = copy.get("settings.share.class_ready");
        let lead = |ui: &mut egui::Ui| {
            select_all_box(ui, theme, &ids, selected, (&label, &label), enabled);
        };
        head_line(ui, theme, lead, &count, Face::Caption);
        for (row, ready) in ready {
            let mut checked = selected.contains(&row.id);
            SectionRow {
                lead: Lead::Pick {
                    id: base.with(&row.id),
                    checked: &mut checked,
                    enabled,
                },
                name: &copy.section(&row.id),
                tags: &ready.tags(copy),
                source: Some((&row.from, row.from.platform != here)),
                reason: None,
                lines: &ready.lines(copy),
            }
            .show(ui, theme);
            super::parts::select_all(&[&row.id], checked, selected);
        }
    });
}

/// 가져올 수 없는 두 분류. 비어 있는 분류는 그리지 않는다.
fn other_rows(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, view: &ShareImportView<'_>) {
    let unreadable: Vec<_> = view
        .rows
        .iter()
        .filter_map(|row| match row.kind {
            ShareImportKind::Unreadable(why) => Some((row, why)),
            _ => None,
        })
        .collect();
    let unused: Vec<_> = view
        .rows
        .iter()
        .filter(|row| row.kind == ShareImportKind::Unused)
        .collect();
    if !unreadable.is_empty() {
        class(
            ui,
            theme,
            (
                &copy.get("settings.share.class_unreadable"),
                theme.text_primary().to_egui(),
            ),
            unreadable.len(),
            |ui| {
                for (row, why) in &unreadable {
                    let reason = copy.get(match why {
                        ShareUnreadable::Unknown => "settings.share.reason_unknown",
                        ShareUnreadable::Newer => "settings.share.reason_newer",
                        ShareUnreadable::Value => "settings.share.reason_value",
                    });
                    SectionRow {
                        lead: Lead::Unreadable,
                        name: &copy.section(&row.id),
                        tags: &[],
                        source: Some((&row.from, row.from.platform != view.here)),
                        reason: Some(&reason),
                        lines: &[],
                    }
                    .show(ui, theme);
                }
            },
        );
    }
    if !unused.is_empty() {
        class(
            ui,
            theme,
            (
                &copy.get("settings.share.class_unused"),
                theme.text_secondary().to_egui(),
            ),
            unused.len(),
            |ui| {
                ui.add_space(theme.spacing_xs.value());
                let desc = copy.get("settings.share.class_unused_desc");
                text(
                    ui,
                    theme,
                    &desc,
                    Face::Caption,
                    theme.text_muted().to_egui(),
                );
                for row in &unused {
                    SectionRow {
                        lead: Lead::Unused,
                        name: &copy.section(&row.id),
                        tags: &[],
                        source: Some((&row.from, false)),
                        reason: None,
                        lines: &[],
                    }
                    .show(ui, theme);
                }
            },
        );
    }
}

fn class(
    ui: &mut egui::Ui,
    theme: &Theme,
    (heading, ink): (&str, egui::Color32),
    count: usize,
    rows: impl FnOnce(&mut egui::Ui),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let lead = |ui: &mut egui::Ui| {
            text(ui, theme, heading, Face::Body, ink);
        };
        head_line(ui, theme, lead, &count.to_string(), Face::Mono);
        rows(ui);
    });
}

/// 읽을 수 없는 파일의 화면.
pub struct ShareFileErrorView<'a> {
    pub path: &'a str,
    pub error: &'a ShareFileError,
    /// 다른 파일을 읽고 있다는 문구를 보인다.
    pub reading: bool,
    /// 화면을 새로 열 때마다 다른 값.
    pub session: u64,
}

pub fn share_file_error(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: ShareFileErrorView<'_>,
) -> Option<ShareImportAction> {
    let screen = Screen {
        page: SharePage::Files,
        id: "settings_share_file_error",
        session: view.session,
        title: copy.get("settings.share.import_screen"),
        action: None,
        working: view.reading.then(|| copy.get("settings.share.reading")),
        focus: ScreenFocus::Back,
        to_top: false,
    };
    let again = copy.get("settings.share.try_again");
    let another = copy.get("settings.share.choose_another");
    // 파일의 잘못이 아니면 같은 파일을 다시 읽어 볼 수 있다.
    let (buttons, actions): (&[&str], &[ShareImportAction]) = match view.error {
        ShareFileError::NotListed(_) => (
            &[&again, &another],
            &[
                ShareImportAction::ReadAgain,
                ShareImportAction::ChooseAnother,
            ],
        ),
        _ => (&[&another], &[ShareImportAction::ChooseAnother]),
    };
    let mut from_notice = None;
    let pressed = screen.show(ui, theme, copy, |ui| {
        let (why, detail) = view.error.reason(copy);
        from_notice = Notice {
            page: SharePage::Files,
            tone: ShareTone::Danger,
            title: &copy.get(view.error.title_key()),
            path: Some(view.path),
            body: &[why],
            detail,
            buttons,
            focus: None,
            refused: None,
            reveal: false,
        }
        .show(ui, theme)
        .pressed
        .map(|at| actions[at]);
    });
    if pressed.back {
        Some(ShareImportAction::Back)
    } else {
        from_notice
    }
}
