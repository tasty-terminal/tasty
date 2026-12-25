//! 설정 창의 가져오기 / 내보내기 화면이 부탁한 일을 맡고 결과를 돌려준다.
//!
//! 문서를 만들고 읽고 적용하는 일은 IPC와 같은 접수 함수([`App::start_settings_document_export`],
//! [`App::start_settings_document_import`])가 한다.

mod window_save;

use std::path::{Path, PathBuf};

use serde_json::Value;
use tasty_settings_share::doc::SectionKind;
use tasty_ui_widgets::ShareDirection;
use winit::window::WindowId;

use crate::app::App;
use crate::app::hub_account::{SlotDocument, SlotOrigin};
use crate::app::plugins::plugin_file_lifecycle::{Failure, Reply};
use crate::app::settings::settings_export::{ExportFailure, ExportOptions, PendingExport};
use crate::app::settings::settings_import::recovery::Recovery;
use crate::app::settings::settings_import::{ImportOptions, ImportSource, NOT_READY, PreviewUse};
use crate::settings_ui::{self, ExportEnd, ImportEnd};
use crate::view::SettingsView;
use crate::view::file_chooser::SaveTarget;

pub(crate) use window_save::WindowSave;

/// 가져올 것이 온 곳.
#[derive(Debug, Clone)]
pub(crate) enum ImportFrom {
    File(PathBuf),
    /// Tasty Hub의 저장 칸에서 받은 문서.
    Slot(SlotDocument),
}

impl ImportFrom {
    fn origin(&self) -> Origin {
        match self {
            Self::File(path) => Origin::File(path.clone()),
            Self::Slot(document) => Origin::Slot(document.origin.clone()),
        }
    }

    fn into_source(self) -> ImportSource {
        match self {
            Self::File(path) => ImportSource::File(path),
            Self::Slot(document) => ImportSource::Document(document.document),
        }
    }
}

/// 가져오기의 결과를 알릴 때 쓰는 출처. 문서는 들지 않는다.
#[derive(Debug, Clone)]
enum Origin {
    File(PathBuf),
    Slot(SlotOrigin),
}

/// 화면의 부탁. `ticket`은 결과가 어느 부탁의 것인지 화면이 가리는 번호다.
pub(crate) enum ShareRequest {
    /// 창의 편집을 저장한다. 창은 닫지 않고 결과를 돌려받는다.
    Save,
    Export {
        ticket: u64,
        target: SaveTarget,
        sections: Vec<SectionKind>,
    },
    /// 문서에 든 것과 바뀔 것을 알아본다. 아무것도 바꾸지 않는다.
    Read { ticket: u64, from: ImportFrom },
    Import {
        ticket: u64,
        from: ImportFrom,
        sections: Vec<SectionKind>,
        /// 화면이 보이고 있는 미리보기의 결과. 지금의 결과가 이와 다르면 가져오지 않는다.
        preview: Value,
    },
}

/// 로그에 적을 종류. 미리보기에는 설정값이 들어 있어 내용은 적지 않는다.
impl std::fmt::Debug for ShareRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ShareRequest({} #{})", self.name(), self.ticket())
    }
}

pub(crate) enum ShareResult {
    Exported(Result<Value, ExportFailure>),
    Imported(Result<Value, Failure>),
}

/// 결과에는 설정값이 들어 있어 뺀다.
impl std::fmt::Debug for ShareResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, error): (_, Option<&dyn std::fmt::Debug>) = match self {
            Self::Exported(result) => ("Exported", result.as_ref().err().map(|e| e as _)),
            Self::Imported(result) => ("Imported", result.as_ref().err().map(|e| e as _)),
        };
        f.debug_tuple(kind).field(&error).finish()
    }
}

enum Pending {
    /// 앞선 설정 변경이 구조 변경과 함께 적용되기를 기다리는 부탁. 먼저 시작하면 옛 값을 쓴다.
    Held(ShareRequest),
    Export(PendingExport),
    Import(Reply),
}

/// 부탁한 일. 창이 닫힌 뒤 끝나면 그 결과를 알릴 때 쓴다.
#[derive(Debug, Clone)]
enum Work {
    Export(PathBuf),
    /// 볼 화면이 없으면 결과를 버린다.
    Read,
    Import(Origin),
}

/// 결과를 기다리는 부탁.
pub(crate) struct ShareJob {
    window: WindowId,
    ticket: u64,
    work: Work,
    pending: Pending,
}

impl ShareJob {
    fn poll(&self) -> Option<ShareResult> {
        match &self.pending {
            Pending::Held(_) => None,
            Pending::Export(pending) => pending.poll().map(ShareResult::Exported),
            Pending::Import(reply) => reply.poll().map(ShareResult::Imported),
        }
    }
}

impl ShareRequest {
    /// 로그에 적을 종류. 가져오기에는 미리보기의 설정 값이 들어 있어 내용은 적지 않는다.
    fn name(&self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Export { .. } => "export",
            Self::Read { .. } => "read",
            Self::Import { .. } => "import",
        }
    }

    fn ticket(&self) -> u64 {
        match self {
            // 저장의 결과는 번호 대신 창으로 찾는다.
            Self::Save => 0,
            Self::Export { ticket, .. }
            | Self::Read { ticket, .. }
            | Self::Import { ticket, .. } => *ticket,
        }
    }

    fn work(&self) -> Work {
        match self {
            Self::Export { target, .. } => Work::Export(target.path.clone()),
            Self::Import { from, .. } => Work::Import(from.origin()),
            Self::Save | Self::Read { .. } => Work::Read,
        }
    }
}

impl App {
    /// 설정 창이 이 프레임에 낸 부탁을 접수한다.
    pub(crate) fn process_settings_share_requests(&mut self, id: WindowId) {
        let requests = self
            .settings_view_mut(id)
            .map(SettingsView::take_share_requests)
            .unwrap_or_default();
        for request in requests {
            self.start_share(id, request);
        }
    }

    fn start_share(&mut self, id: WindowId, request: ShareRequest) {
        // 저장은 스스로 기다린다. 기다리는 동안 창이 닫혀도 편집을 잃지 않는다.
        if self.journal.has_pending_settings() && !matches!(request, ShareRequest::Save) {
            self.state.settings_share.push(ShareJob {
                window: id,
                ticket: request.ticket(),
                work: request.work(),
                pending: Pending::Held(request),
            });
            return;
        }
        match request {
            ShareRequest::Save => self.save_open_settings(id),
            ShareRequest::Export {
                ticket,
                target,
                sections,
            } => self.start_shared_export(id, ticket, target, sections),
            ShareRequest::Read { ticket, from } => {
                self.start_shared_import(id, ticket, from, None);
            }
            ShareRequest::Import {
                ticket,
                from,
                sections,
                preview,
            } => self.start_shared_import(id, ticket, from, Some((sections, preview))),
        }
    }

    fn start_shared_export(
        &mut self,
        window: WindowId,
        ticket: u64,
        target: SaveTarget,
        sections: Vec<SectionKind>,
    ) {
        let work = Work::Export(target.path.clone());
        let options = ExportOptions {
            path: target.path,
            overwrite: target.overwrite,
            sections,
            device_name: None,
        };
        let started = self
            .current_settings()
            .ok_or_else(|| ExportFailure::new(NOT_READY, "settings are not loaded yet"))
            .and_then(|settings| self.start_settings_document_export(settings, options));
        match started {
            Ok(pending) => self.state.settings_share.push(ShareJob {
                window,
                ticket,
                work,
                pending: Pending::Export(pending),
            }),
            Err(error) => {
                self.deliver_share(window, ticket, &work, ShareResult::Exported(Err(error)))
            }
        }
    }

    /// `import`는 가져올 섹션과 화면이 보이고 있는 미리보기다. 없으면 읽기만 한다.
    fn start_shared_import(
        &mut self,
        window: WindowId,
        ticket: u64,
        from: ImportFrom,
        import: Option<(Vec<SectionKind>, Value)>,
    ) {
        let work = match import {
            Some(_) => Work::Import(from.origin()),
            None => Work::Read,
        };
        let Some(settings) = self.current_settings() else {
            let mut error = Failure::before("settings are not loaded yet");
            error.details = serde_json::json!({ "reason": NOT_READY });
            return self.deliver_share(window, ticket, &work, ShareResult::Imported(Err(error)));
        };
        let dry_run = import.is_none();
        let (sections, preview) = match import {
            Some((sections, shown)) => (Some(sections), PreviewUse::Matches(shown)),
            None => (None, PreviewUse::Comparable),
        };
        let options = ImportOptions {
            source: from.into_source(),
            sections,
            dry_run,
            preview,
        };
        let reply = self.start_settings_document_import(&settings, options);
        self.state.settings_share.push(ShareJob {
            window,
            ticket,
            work,
            pending: Pending::Import(reply),
        });
    }

    /// 끝난 부탁의 결과를 화면에 돌려준다. 가져온 설정을 창에 옮긴 뒤에 부른다.
    ///
    /// 종료가 시작된 뒤에는 기다리던 부탁을 시작하지 않는다. 이미 접수한 저장과 파일 작업은 종료가 기다린다.
    pub(crate) fn finish_settings_share(&mut self) {
        self.finish_window_saves();
        self.announce_unfinished_import();
        for job in std::mem::take(&mut self.state.settings_share) {
            if let Some(result) = job.poll() {
                self.deliver_share(job.window, job.ticket, &job.work, result);
                continue;
            }
            match job.pending {
                Pending::Held(request) if self.state.shutdown.is_some() => {
                    let (request, ticket) = (request.name(), request.ticket());
                    tracing::warn!(
                        request,
                        ticket,
                        "the app is closing; this request was not started"
                    );
                }
                Pending::Held(request) => self.start_share(job.window, request),
                _ => self.state.settings_share.push(job),
            }
        }
    }

    fn deliver_share(&mut self, window: WindowId, ticket: u64, work: &Work, result: ShareResult) {
        if let Some(view) = self.settings_view_mut(window) {
            view.accept_share_result(ticket, result);
            return;
        }
        match (work, result) {
            (Work::Export(path), ShareResult::Exported(result)) => {
                self.report_closed_export(path, result);
            }
            (Work::Import(Origin::File(path)), ShareResult::Imported(result)) => {
                self.report_closed_import(path, result);
            }
            (Work::Import(Origin::Slot(origin)), ShareResult::Imported(result)) => {
                self.report_closed_slot_import(origin, result);
            }
            _ => {}
        }
    }

    /// 창이 닫힌 뒤 끝난 내보내기. 메인 창의 토스트로 알리고, 알릴 것이 있으면 다음에 페이지를 열 때 보이게 둔다.
    fn report_closed_export(&mut self, path: &Path, result: Result<Value, ExportFailure>) {
        let end = settings_ui::export_end(path, result);
        let toast = match (settings_ui::export_notice(path, &end), end) {
            (Some(notice), _) => {
                let toast = settings_ui::details(&notice);
                self.state.share_notices.put(ShareDirection::Export, notice);
                toast
            }
            (None, ExportEnd::Written(toast, _)) => toast,
            (None, _) => return,
        };
        self.toast_settings_result(toast.0, toast.1);
    }

    fn report_closed_import(&mut self, path: &Path, result: Result<Value, Failure>) {
        let end = settings_ui::import_end(result);
        let toast = match (settings_ui::import_notice(path, &end), end) {
            (Some(notice), _) => {
                let toast = settings_ui::details(&notice);
                self.state.share_notices.put(ShareDirection::Import, notice);
                toast
            }
            (None, ImportEnd::Imported(toast, _)) => toast,
            (None, _) => return self.report_unsure_import(),
        };
        self.toast_settings_result(toast.0, toast.1);
    }

    fn report_unsure_import(&mut self) {
        self.state.share_notices.unsure(None);
        if let Some(notice) = self.state.share_notices.unfinished() {
            let (message, kind) = settings_ui::details(&notice);
            self.toast_settings_result(message, kind);
        }
    }

    /// 창이 닫힌 뒤 끝난, 저장 칸에서 가져온 결과. 알릴 것은 Tasty Hub 페이지에 남긴다.
    fn report_closed_slot_import(&mut self, origin: &SlotOrigin, result: Result<Value, Failure>) {
        let end = settings_ui::import_end(result);
        match (settings_ui::slot_import_result(&end), end) {
            (Some(kind), _) => {
                self.state.hub_account.import_ended(origin.clone(), kind);
                self.show_hub_account();
            }
            (None, ImportEnd::Imported((message, kind), _)) => {
                self.toast_settings_result(message, kind);
            }
            (None, _) => self.report_unsure_import(),
        }
    }

    /// 중단된 가져오기를 처리한 결과를 받는다. 기동 때의 결과도 이 길로 온다.
    pub(crate) fn settings_import_recovered(&mut self, recovery: Recovery) {
        let notices = &self.state.share_notices;
        match &recovery {
            Recovery::RolledBack(_) => notices.sure(),
            Recovery::Damaged { .. } => {
                notices.damaged();
                self.state.share_unfinished_toast = true;
            }
            Recovery::Failed { error } => {
                let new = notices.unsure(Some(error.clone()));
                // 화면이 부탁한 가져오기가 끝나지 않았으면 그 결과가 같은 것을 알린다.
                let importing = self
                    .state
                    .settings_share
                    .iter()
                    .any(|job| matches!(job.work, Work::Import(_)));
                self.state.share_unfinished_toast |= new && !importing;
            }
        }
        self.settings_import.note_recovery(recovery);
        self.announce_unfinished_import();
    }

    /// 끝나지 않은 가져오기의 새 경고를 한 번 토스트로 알린다. 보일 창이 없으면 메인 창이 열릴 때까지 기다린다.
    fn announce_unfinished_import(&mut self) {
        if !self.state.share_unfinished_toast {
            return;
        }
        let Some(notice) = self.state.share_notices.unfinished() else {
            self.state.share_unfinished_toast = false;
            return;
        };
        let settings = self
            .view
            .active_modal_id()
            .and_then(|id| self.settings_view_mut(id));
        if let Some(view) = settings {
            view.share_unfinished_changed();
        } else if self.boot.is_none() && self.main_windows_iter_mut().next().is_some() {
            let (message, kind) = settings_ui::details(&notice);
            self.toast_settings_result(message, kind);
        } else {
            return;
        }
        self.state.share_unfinished_toast = false;
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests;
