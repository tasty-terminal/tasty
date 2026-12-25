//! General › Import / Export. 설정 파일로 내보내고 가져온다. Keybindings › Import / Export는 이 페이지로 온다.
//!
//! 그림과 문구 배치는 `tasty_ui_widgets`의 `share_*`가 맡고, 문서와 파일은 `app::settings`의 `settings_export`와
//! `settings_import`가 맡는다. 여기에는 화면의 상태와 둘 사이의 연결만 둔다.
//!
//! 두 동작은 저장된 설정을 쓰고 창의 Save와 관계없이 바로 끝난다. 그래서 저장하지 않은 편집이 있으면 먼저 저장할지
//! 버릴지 묻는다([`SettingsUiState::settle_share`]).

mod kept;
pub(crate) mod outcome;
mod pane;
mod question;
pub(in crate::view::settings::ui) mod result;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use tasty_settings_share::doc::SectionKind;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ShareDirection, ShareExportAction, ShareExportCause, ShareExportPhase, ShareExportView,
    ShareFileError, ShareFileErrorView, ShareHomeAction, ShareHomeView, ShareImportAction,
    ShareNotice, SharePage, ShareUnsavedFor, ShareWait, share_export, share_file_error, share_home,
    share_sections, share_shortcuts_entry,
};

use super::file_chooser::{FileChooserMode, FileChooserOutcome, SaveTarget};
use super::{FileFormatRegistry, GeneralSubTab, SettingsTab, SettingsUiState, t};
use crate::app::hub_account::{Listed, SaveAsk};
use crate::app::plugins::plugin_file_lifecycle::Failure;
use crate::app::settings::settings_export::ExportFailure;
use crate::app::settings::settings_share::{ImportFrom, ShareRequest, ShareResult};
use crate::settings::Settings;
use outcome::shown;
use question::{Asking, ShareAnswer};

pub(crate) use kept::ShareNotices;
pub(crate) use outcome::{
    ExportEnd, ImportEnd, Toast, copy, details, export_end, export_notice, import_end,
    import_notice, slot_import_result,
};
pub(in crate::view::settings::ui) use pane::ImportPane;
pub(crate) use question::{EditPart, SaveFailure, UNSAVED_POPUP_ID, unsaved_popup_def};
pub(in crate::view::settings) use result::local_time;

/// 내보낼 자리를 고르는 파일 선택의 결과 키.
const EXPORT_CONSUMER: &str = "settings_share_export";
/// 가져올 파일을 고르는 파일 선택의 결과 키.
const IMPORT_CONSUMER: &str = "settings_share_import";

/// 저장하지 않은 편집을 정리한 뒤 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShareNext {
    /// 내보낼 자리를 고른다.
    ChooseTarget,
    /// 가져올 파일을 고른다.
    ChooseSource,
    /// 같은 파일을 다시 읽는다.
    Read(PathBuf),
    /// 같은 자리에 다시 쓴다.
    Write(SaveTarget),
    /// 미리보기에서 고른 섹션을 가져온다.
    Import,
    /// 이 목록의 저장 칸을 받는다.
    Get(Listed, u8),
    /// 받은 저장 칸에서 고른 섹션을 가져온다.
    ImportSlot,
    /// 고른 섹션을 저장 칸에 저장한다.
    SaveSlot(SaveAsk),
}

impl ShareNext {
    /// 무엇을 하기 전에 묻는지.
    fn before(&self) -> ShareUnsavedFor {
        match self {
            Self::Get(..) | Self::ImportSlot | Self::SaveSlot(_) => ShareUnsavedFor::Slots,
            _ => ShareUnsavedFor::Files,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Screen {
    #[default]
    Home,
    Export,
    Import,
}

/// 기다리기 시작한 때. 처음 그린 프레임부터 세고, 잠깐 끝나는 일에는 기다린다는 표시를 하지 않는다.
#[derive(Debug, Default)]
pub(in crate::view::settings) struct Waiting(Option<f64>);

impl Waiting {
    /// 이제 표시할지. 아직이면 표시할 때 다시 그리게 한다.
    pub(in crate::view::settings) fn shown_late(&mut self, ui: &egui::Ui, th: &Theme) -> ShareWait {
        let now = ui.input(|input| input.time);
        let since = *self.0.get_or_insert(now);
        let left = th.pending_indicator_delay().to_secs_f64() - (now - since);
        if left > 0.0 {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left));
        }
        ShareWait { shown: left <= 0.0 }
    }
}

#[derive(Debug, Default)]
enum ExportPhase {
    #[default]
    Choose,
    Writing {
        ticket: u64,
        target: SaveTarget,
        since: Waiting,
    },
    Failed {
        target: SaveTarget,
        cause: ShareExportCause,
    },
    Unsure(SaveTarget),
}

#[derive(Debug)]
enum Opened {
    Preview {
        path: PathBuf,
        pane: ImportPane,
    },
    Error {
        path: PathBuf,
        error: ShareFileError,
    },
}

/// 읽고 있는 파일.
struct Reading {
    ticket: u64,
    path: PathBuf,
    since: Waiting,
}

/// 이 화면의 상태. 설정 창이 열려 있는 동안 남는다.
#[derive(Default)]
pub(crate) struct ShareState {
    screen: Screen,
    /// 첫 화면으로 돌아왔을 때 포커스를 받을 버튼의 방향.
    return_to: Option<ShareDirection>,
    session: u64,
    reveal: bool,
    /// App과 함께 보는 결과 알림.
    notices: ShareNotices,
    sections: BTreeSet<String>,
    export: ExportPhase,
    /// 마지막에 고른 파일만 받는다.
    reading: Option<Reading>,
    opened: Option<Opened>,
    tickets: u64,
    press: Option<ShareNext>,
    asking: Option<Asking>,
    answer: Option<ShareAnswer>,
    requests: Vec<ShareRequest>,
    toasts: Vec<Toast>,
}

fn kinds(ids: &BTreeSet<String>) -> Vec<SectionKind> {
    ids.iter()
        .filter_map(|id| SectionKind::from_name(id))
        .collect()
}

impl ShareState {
    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.session += 1;
        self.reveal = false;
    }

    fn go_home(&mut self, from: ShareDirection) {
        self.return_to = Some(from);
        self.go(Screen::Home);
    }

    /// 저장 칸에서 가져오는 부탁도 이 번호를 쓴다.
    pub(super) fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    pub(super) fn request(&mut self, request: ShareRequest) {
        self.requests.push(request);
    }

    pub(super) fn tell(&mut self, toast: Toast) {
        self.toasts.push(toast);
    }

    /// 저장 칸에서 가져온 것이 끝났는지 모른다. 알림은 이 페이지의 첫 화면에만 있다.
    pub(super) fn unsure(&mut self, elsewhere: bool) {
        self.notices.unsure(None);
        if elsewhere {
            self.toast_unfinished();
        } else {
            self.go(Screen::Home);
            self.reveal = true;
        }
    }

    fn pane(&mut self) -> Option<&mut ImportPane> {
        match &mut self.opened {
            Some(Opened::Preview { pane, .. }) => Some(pane),
            _ => None,
        }
    }

    fn is_importing(&self) -> bool {
        matches!(&self.opened, Some(Opened::Preview { pane, .. }) if pane.is_importing())
    }

    /// 화면을 그린다. `covered`는 팝업이나 파일 선택 창이 이 화면을 덮고 있는지다.
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, th: &Theme, covered: bool) {
        match self.screen {
            Screen::Home => self.draw_home(ui, th, covered),
            Screen::Export => self.draw_export(ui, th),
            Screen::Import => self.draw_import(ui, th),
        }
    }

    fn draw_home(&mut self, ui: &mut egui::Ui, th: &Theme, covered: bool) {
        let reading = self.shows_reading(ui, th);
        let kept = self.notices.list();
        let notices: Vec<_> = kept.iter().map(|(id, notice)| (*id, notice)).collect();
        let view = ShareHomeView {
            notices: &notices,
            reading,
            return_to: self.return_to.take(),
            reveal: std::mem::take(&mut self.reveal),
        };
        let drawn = share_home(ui, th, copy(), view);
        // 포커스가 없는 창이나 다른 것이 덮은 화면에 그려진 알림은 본 것이 아니다.
        if !covered && ui.input(|input| input.focused) {
            self.notices.saw(&drawn.shown);
        }
        match drawn.action {
            Some(ShareHomeAction::Open(ShareDirection::Export)) => self.open_export(),
            Some(ShareHomeAction::Open(ShareDirection::Import)) => {
                self.press = Some(ShareNext::ChooseSource);
            }
            Some(ShareHomeAction::Dismiss(id)) => {
                self.return_to = Some(self.notices.dismiss(id));
                // 알림이 있던 자리에 다음 내용이 올라온다.
                ui.ctx().request_repaint();
            }
            None => {}
        }
    }

    /// 파일을 읽고 있다는 표시를 할 때인지.
    fn shows_reading(&mut self, ui: &egui::Ui, th: &Theme) -> bool {
        self.reading
            .as_mut()
            .is_some_and(|reading| reading.since.shown_late(ui, th).shown)
    }

    /// 쓰는 중이면 고른 섹션과 함께 그대로 보인다.
    fn open_export(&mut self) {
        self.reading = None;
        if matches!(self.export, ExportPhase::Choose) {
            self.sections = share_sections().map(str::to_owned).collect();
        }
        self.go(Screen::Export);
    }

    /// 단축키 탭에서 왔다. 내보내기는 단축키만 고른 채로, 가져오기는 첫 화면에서 시작한다. 쓰거나 가져오는 중이면 그
    /// 화면을 그대로 보인다.
    fn arrive(&mut self, direction: ShareDirection) {
        if self.is_importing() {
            return self.go(Screen::Import);
        }
        if matches!(self.export, ExportPhase::Writing { .. }) {
            return self.go(Screen::Export);
        }
        self.reading = None;
        self.opened = None;
        self.export = ExportPhase::Choose;
        match direction {
            ShareDirection::Export => {
                self.sections = BTreeSet::from([SectionKind::Keybindings.name().to_owned()]);
                self.go(Screen::Export);
            }
            ShareDirection::Import => self.go(Screen::Home),
        }
    }

    fn draw_export(&mut self, ui: &mut egui::Ui, th: &Theme) {
        let path = match &self.export {
            ExportPhase::Failed { target, .. } | ExportPhase::Unsure(target) => shown(&target.path),
            _ => String::new(),
        };
        let phase = match &mut self.export {
            ExportPhase::Choose => ShareExportPhase::Choose,
            ExportPhase::Writing { since, .. } => {
                ShareExportPhase::Writing(since.shown_late(ui, th))
            }
            ExportPhase::Failed { cause, .. } => ShareExportPhase::Failed { path: &path, cause },
            ExportPhase::Unsure(_) => ShareExportPhase::Unsure { path: &path },
        };
        let view = ShareExportView {
            phase,
            session: self.session,
            reveal: std::mem::take(&mut self.reveal),
        };
        match share_export(ui, th, copy(), view, &mut self.sections) {
            Some(ShareExportAction::Back) => {
                if !matches!(self.export, ExportPhase::Writing { .. }) {
                    self.export = ExportPhase::Choose;
                }
                self.go_home(ShareDirection::Export);
            }
            Some(ShareExportAction::Export) => self.press = Some(ShareNext::ChooseTarget),
            Some(ShareExportAction::Retry) => {
                if let ExportPhase::Failed { target, .. } | ExportPhase::Unsure(target) =
                    &self.export
                {
                    self.press = Some(ShareNext::Write(target.clone()));
                }
            }
            None => {}
        }
    }

    fn draw_import(&mut self, ui: &mut egui::Ui, th: &Theme) {
        let reading = self.shows_reading(ui, th);
        let session = self.session;
        let action = match &mut self.opened {
            Some(Opened::Preview { pane, .. }) => {
                let title = t("settings.share.import_screen");
                pane.draw(ui, th, SharePage::Files, title, session)
            }
            Some(Opened::Error { path, error }) => {
                let view = ShareFileErrorView {
                    path: &shown(path),
                    error,
                    reading,
                    session: self.session,
                };
                share_file_error(ui, th, copy(), view)
            }
            None => Some(ShareImportAction::Back),
        };
        match action {
            Some(ShareImportAction::Back) => {
                self.reading = None;
                self.leave_import();
            }
            Some(ShareImportAction::Import) => self.press = Some(ShareNext::Import),
            Some(ShareImportAction::ChooseAnother) => self.press = Some(ShareNext::ChooseSource),
            Some(ShareImportAction::ReadAgain) => {
                if let Some(Opened::Error { path, .. }) = &self.opened {
                    self.press = Some(ShareNext::Read(path.clone()));
                }
            }
            None => {}
        }
    }

    /// 가져오기 화면을 닫고 첫 화면으로 간다.
    fn leave_import(&mut self) {
        self.opened = None;
        self.go_home(ShareDirection::Import);
    }

    fn start_import(&mut self) {
        if !self.pane().is_some_and(|pane| pane.can_start()) {
            return;
        }
        let ticket = self.ticket();
        let Some(Opened::Preview { path, pane }) = &mut self.opened else {
            return;
        };
        let from = ImportFrom::File(path.clone());
        let (sections, preview) = pane.start(ticket);
        self.notices.start(ShareDirection::Import);
        self.requests.push(ShareRequest::Import {
            ticket,
            from,
            sections,
            preview,
        });
    }

    fn write(&mut self, target: SaveTarget) {
        if matches!(self.export, ExportPhase::Writing { .. }) || self.sections.is_empty() {
            return;
        }
        let ticket = self.ticket();
        self.export = ExportPhase::Writing {
            ticket,
            target: target.clone(),
            since: Waiting::default(),
        };
        self.notices.start(ShareDirection::Export);
        self.requests.push(ShareRequest::Export {
            ticket,
            target,
            sections: kinds(&self.sections),
        });
    }

    fn read(&mut self, path: PathBuf) {
        let ticket = self.ticket();
        self.reading = Some(Reading {
            ticket,
            path: path.clone(),
            since: Waiting::default(),
        });
        let from = ImportFrom::File(path);
        self.requests.push(ShareRequest::Read { ticket, from });
    }

    /// App과 함께 볼 알림을 넘겨받는다.
    pub(in crate::view::settings) fn set_notices(&mut self, notices: ShareNotices) {
        self.notices = notices;
    }

    pub(in crate::view::settings) fn take_requests(&mut self) -> Vec<ShareRequest> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn take_toasts(&mut self) -> Vec<Toast> {
        std::mem::take(&mut self.toasts)
    }

    /// 읽은 파일을 보인다.
    fn accept_read(&mut self, path: PathBuf, result: Result<Value, Failure>) {
        self.opened = Some(match result::read(result::file_name(&path), result) {
            Ok(preview) => Opened::Preview {
                path,
                pane: ImportPane::new(preview),
            },
            Err(error) => Opened::Error { path, error },
        });
        self.go(Screen::Import);
    }

    /// 첫 화면에 알림을 둔다. 첫 화면이 보이고 있지 않으면 토스트로도 알린다.
    fn leave_notice(&mut self, direction: ShareDirection, notice: ShareNotice, visible: bool) {
        if visible {
            self.reveal = true;
        } else {
            self.toasts.push(details(&notice));
        }
        self.notices.put(direction, notice);
    }

    /// `visible`은 이 페이지가 보이는지다.
    fn accept_import(&mut self, result: Result<Value, Failure>, visible: bool) {
        let path = match &self.opened {
            Some(Opened::Preview { path, .. }) => path.clone(),
            _ => PathBuf::new(),
        };
        let end = import_end(result);
        if !visible && let Some(notice) = import_notice(&path, &end) {
            self.leave_import();
            return self.leave_notice(ShareDirection::Import, notice, false);
        }
        match end {
            ImportEnd::Imported(toast, notice) => {
                self.leave_import();
                self.toasts.push(toast);
                if let Some(notice) = notice {
                    self.leave_notice(ShareDirection::Import, notice, true);
                }
            }
            ImportEnd::Unsure => {
                self.leave_import();
                self.notices.unsure(None);
                self.reveal = true;
                if !visible {
                    self.toast_unfinished();
                }
            }
            ImportEnd::Changed(error) => {
                if let Some(pane) = self.pane() {
                    pane.renew(error);
                }
            }
            ImportEnd::File(error) => {
                self.opened = Some(Opened::Error { path, error });
                self.go(Screen::Import);
            }
            ImportEnd::Failed(cause) => {
                if let Some(pane) = self.pane() {
                    pane.fail(cause);
                }
            }
        }
    }

    fn toast_unfinished(&mut self) {
        self.toasts
            .extend(self.notices.unfinished().as_ref().map(details));
    }
}

fn filters() -> Vec<String> {
    vec!["toml".to_owned()]
}

/// 파일 창이 처음 보여 주는 이름. 날짜는 현지 날짜다.
fn default_name() -> String {
    let date =
        crate::clock::format_in(crate::clock::now(), &crate::clock::local_zone(), "%Y-%m-%d");
    format!("tasty-settings-{date}.toml")
}

#[cfg(all(test, target_os = "linux"))]
use question::AskPhase;

#[cfg(all(test, target_os = "linux"))]
impl ShareState {
    pub(in crate::view::settings) fn answer_save_for_test(&mut self, next: ShareNext) {
        self.asking = Some(Asking {
            phase: AskPhase::Saving(Waiting::default()),
            focused: true,
            ..Asking::new(next)
        });
        self.answer = Some(ShareAnswer::Save);
    }

    /// 떠 있는 질문에 버리기로 답한다.
    pub(crate) fn discard_for_test(&mut self) {
        let next = self.asking.take().map(|asking| asking.next);
        self.answer = next.map(ShareAnswer::Discard);
    }

    pub(in crate::view::settings) fn press_for_test(&mut self, next: ShareNext) {
        self.press = Some(next);
    }

    pub(crate) fn select_every_section_for_test(&mut self) {
        self.sections = share_sections().map(str::to_owned).collect();
    }

    pub(crate) fn asks_for_test(&self) -> bool {
        self.asking.is_some()
    }

    /// 떠 있는 질문이 저장하지 못했다고 말하면 일부만 저장했을 때의 남은 편집의 이름.
    pub(crate) fn left_for_test(&self) -> Option<&[String]> {
        match &self.asking.as_ref()?.phase {
            AskPhase::Failed { left, .. } => Some(left),
            _ => None,
        }
    }

    /// 그 질문의 원문 줄.
    pub(crate) fn failure_words_for_test(&self) -> Option<&str> {
        match &self.asking.as_ref()?.phase {
            AskPhase::Failed { words, .. } => words.as_deref(),
            _ => None,
        }
    }
}

impl SettingsUiState {
    /// 이 프레임에 누른 것을 이어 간다. 저장하지 않은 편집이 있으면 먼저 묻고, 답을 받으면 편집을 버리거나 App에 저장을
    /// 부탁한다. `opened`는 창의 기준 설정이고 `settings`는 창이 돌려줄 설정이다. 다시 그릴 것이 있으면 참이다.
    pub(in crate::view::settings) fn settle_share(
        &mut self,
        opened: &Settings,
        settings: &mut Settings,
        file_format: &FileFormatRegistry,
    ) -> bool {
        if !self.shows_share_page() {
            self.share.reading = None;
        }
        self.leave_hub_page();
        if !self.hub.has_preview() {
            self.share.withdraw_slot_import();
        }
        let hub = &self.hub;
        self.share
            .withdraw_slot_save(|screen| hub.has_save_screen(screen));
        if self.share.asking.is_none() {
            // intent-exempt: 설정 창 내부 sub-popup close.
            self.popups.close(UNSAVED_POPUP_ID);
        }
        let press = self.hub.take_press();
        let press = self.share.press.take().or(press);
        // 질문이 떠 있는 동안의 누름은 받지 않는다.
        let press = press.filter(|_| self.share.asking.is_none());
        let answer = self.take_share_answer();
        let changed = press.is_some() || answer.is_some();
        match press {
            Some(next) if self.has_unsaved_edits(opened, file_format) => {
                self.share.asking = Some(Asking::new(next));
            }
            Some(next) => self.share_proceed(next),
            None => {}
        }
        match answer {
            Some(ShareAnswer::Discard(next)) => {
                self.discard_edits();
                self.reset_draft(opened);
                *settings = opened.clone();
                self.share_proceed(next);
            }
            Some(ShareAnswer::Save) => self.share.requests.push(ShareRequest::Save),
            None => {}
        }
        changed
    }

    /// 저장하지 않은 편집이 정리됐으므로 누른 동작을 이어 간다.
    pub(in crate::view::settings) fn share_proceed(&mut self, next: ShareNext) {
        match next {
            ShareNext::ChooseTarget => self.choose_target(default_name(), None),
            ShareNext::ChooseSource => {
                let title = t("settings.share.import_screen");
                self.open_file_chooser(
                    IMPORT_CONSUMER,
                    FileChooserMode::Open,
                    filters(),
                    Some(title),
                );
            }
            ShareNext::Read(path) => self.share.read(path),
            ShareNext::Write(target) => self.share.write(target),
            ShareNext::Import => self.share.start_import(),
            ShareNext::Get(listed, n) => self.hub.proceed_get(listed, n),
            ShareNext::ImportSlot => self.proceed_slot_import(),
            ShareNext::SaveSlot(ask) => self.hub.proceed_save(ask),
        }
    }

    fn choose_target(&mut self, default_name: String, start: Option<PathBuf>) {
        let title = t("settings.share.export_screen");
        let mode = FileChooserMode::Save { default_name };
        self.open_file_chooser_at(EXPORT_CONSUMER, mode, filters(), Some(title), start);
    }

    /// Keybindings › Import / Export. 누르면 일반의 같은 이름 페이지로 옮겨 간다.
    pub(super) fn draw_share_entry(&mut self, ui: &mut egui::Ui, th: &Theme) {
        let Some(direction) = share_shortcuts_entry(ui, th, copy()) else {
            return;
        };
        self.active_tab = SettingsTab::General;
        self.general_sub_tab = GeneralSubTab::ImportExport;
        self.l2_filter.clear();
        self.share.arrive(direction);
        ui.ctx().request_repaint();
    }

    /// 설정 창 안의 팝업이나 파일 선택 창이 페이지를 덮고 있거나 곧 덮는지.
    pub(super) fn covers_page(&self) -> bool {
        self.share.asking.is_some()
            || self.pending_binding.is_some()
            || self.file_chooser.is_pending()
            || [
                UNSAVED_POPUP_ID,
                super::KEYBINDING_CONFLICT_POPUP_ID,
                super::FILE_PICKER_POPUP_ID,
            ]
            .into_iter()
            .any(|id| self.popups.is_open(id))
            || self.hub.is_asking()
    }

    /// 가져오기 / 내보내기 페이지가 보이는지.
    fn shows_share_page(&self) -> bool {
        self.setup.is_none()
            && self.active_tab == SettingsTab::General
            && self.general_sub_tab == GeneralSubTab::ImportExport
    }

    /// 부탁의 결과를 받는다.
    pub(in crate::view::settings) fn accept_share(&mut self, ticket: u64, result: ShareResult) {
        let mut result = Some(result);
        if self.accept_slot_share(ticket, &mut result) {
            return;
        }
        let Some(result) = result else {
            return;
        };
        let visible = self.shows_share_page();
        match result {
            ShareResult::Exported(result) => {
                if let ExportPhase::Writing {
                    ticket: at, target, ..
                } = &self.share.export
                    && *at == ticket
                {
                    let target = target.clone();
                    self.accept_export(target, result, visible);
                }
            }
            ShareResult::Imported(result) => {
                if (self.share.pane()).is_some_and(|pane| pane.waits_for(ticket)) {
                    self.share.accept_import(result, visible);
                } else if let Some(reading) = self
                    .share
                    .reading
                    .take_if(|reading| reading.ticket == ticket)
                {
                    self.share.accept_read(reading.path, result);
                }
            }
        }
    }

    fn accept_export(
        &mut self,
        target: SaveTarget,
        result: Result<Value, ExportFailure>,
        visible: bool,
    ) {
        let end = export_end(&target.path, result);
        self.share.export = ExportPhase::Choose;
        let was_on_export = self.share.screen == Screen::Export;
        // 확인받지 않은 파일이 있으면 같은 자리에서 덮어쓸지 정하게 한다. 다른 선택이나 질문이 떠 있으면 알림으로 남긴다.
        if matches!(end, ExportEnd::Exists)
            && !self.file_chooser.is_pending()
            && self.share.asking.is_none()
            && self.setup.is_none()
        {
            if self.share.screen == Screen::Home {
                self.share.go(Screen::Export);
            }
            let name = target.path.file_name().unwrap_or_default();
            let folder = target.path.parent().map(PathBuf::from);
            self.choose_target(name.to_string_lossy().into_owned(), folder);
            self.file_chooser.warn_existing();
            return;
        }
        let share = &mut self.share;
        let on_screen = visible && share.screen != Screen::Import;
        match end {
            ExportEnd::Failed(cause) if on_screen => {
                share.export = ExportPhase::Failed { target, cause };
            }
            ExportEnd::Unsure if on_screen => share.export = ExportPhase::Unsure(target),
            end => {
                if was_on_export {
                    share.go_home(ShareDirection::Export);
                }
                let notice = export_notice(&target.path, &end);
                if let ExportEnd::Written(toast, _) = end
                    && (on_screen || notice.is_none())
                {
                    share.toasts.push(toast);
                }
                if let Some(notice) = notice {
                    share.leave_notice(ShareDirection::Export, notice, on_screen);
                }
                return;
            }
        }
        // 쓰는 동안 첫 화면으로 돌아갔어도 실패가 보이게 한다.
        if share.screen == Screen::Home {
            share.go(Screen::Export);
        }
        share.reveal = true;
    }

    /// 결과를 모르는 가져오기의 경고가 새로 생겼다. 첫 화면이 보이지 않으면 토스트로 알린다.
    pub(in crate::view::settings) fn unfinished_changed(&mut self) {
        if self.shows_share_page() && self.share.screen == Screen::Home {
            self.share.reveal = true;
        } else {
            self.share.toast_unfinished();
        }
    }

    pub(super) fn apply_share_files(&mut self) {
        let source = self
            .file_chooser
            .take_outcome(IMPORT_CONSUMER)
            .and_then(FileChooserOutcome::into_first_path);
        if let Some(target) = self.file_chooser.take_save_target(EXPORT_CONSUMER) {
            self.share.write(target);
        }
        if let Some(path) = source {
            self.share.read(path);
        }
    }
}

#[cfg(test)]
pub(in crate::view::settings::ui) mod tests;
