//! "다운로드 후 실행" 팝업. 원격에 열 핸들러가 없는 mirror 파일을 이 컴퓨터로 받아 로컬 핸들러 설정대로 연다.
//! 묻는 대화상자, 1 MiB 를 넘는 파일의 확인, 받는 동안의 진행 팝업이다. 실패는 전송 실패 팝업의
//! 다운로드 변형([`TransferErrorKind::DownloadRun`])이 맡는다. 다운로드 상태는
//! [`crate::remote::file_download::client`] 에 있고, 메인 루프가 그 결과를 이 창의 상태로 옮긴다.
//!
//! 대화상자와 큰 파일 확인은 Esc·바깥 클릭이 Cancel 과 같다. 진행 팝업은 Esc 로 닫히고 바깥 클릭은 포커스만
//! 푼다. 닫아도 다운로드는 계속 받고, 다운로드를 멈추는 것은 Stop download 하나다.

use std::collections::VecDeque;
use std::time::Instant;

use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize};

use super::super::kinds::transfer::{
    TransferError, TransferErrorKind, TransferRow, body_region, footer_buttons, header_band,
    header_content_h, line_h, progress_row, progress_row_h, row_pct,
};
use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::popup::PopupAction;
use crate::file::dispatch::remote::RemoteOpenBlock;
use crate::i18n::t;
use crate::remote::file_download::client::{self as downloads, Failure};
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::theme;
use tasty_ipc::file_download::DownloadRefusal;

pub const DOWNLOAD_RUN_POPUP_ID: &str = "download_run";
pub const DOWNLOAD_RUN_LARGE_POPUP_ID: &str = "download_run_large";
pub const DOWNLOAD_RUN_PROGRESS_POPUP_ID: &str = "download_run_progress";

/// 창 하나의 "다운로드 후 실행" 상태.
#[derive(Debug, Default)]
pub struct DownloadRunState {
    /// 대화상자가 묻고 있는 원격 파일.
    pub ask: Option<DownloadRunAsk>,
    /// 크기 확인을 기다리는 다운로드. 맨 앞 항목을 표시한다.
    pub large: VecDeque<DownloadRunLarge>,
    /// 이 창에서 시작해 아직 끝나지 않은 다운로드.
    pub runs: Vec<DownloadRunEntry>,
    /// 사용자가 진행 팝업을 닫을 때 받던 다운로드. 이 다운로드들만 받는 동안에는 진행 팝업을 다시 열지 않는다.
    /// 그중 끝난 것은 진행을 맞출 때 빠지고, 닫은 뒤 다른 다운로드가 받기 시작하면 다시 연다.
    pub progress_dismissed: Vec<u64>,
}

#[derive(Debug)]
pub struct DownloadRunAsk {
    /// mirror workspace 의 로컬 ID.
    pub workspace: u32,
    /// 원격 파일을 연 surface. 이 다운로드의 팝업 셋(묻기·크기 확인·진행)의 범위다.
    pub surface: u32,
    /// 원격 호스트의 경로.
    pub path: String,
    /// 경로 줄 앞 표지의 호스트 글자(attach 프로필 이름). 비면 `Remote` 낱말을 쓴다.
    pub host: String,
    /// 서버가 파일 다운로드를 알렸는지. 대화상자를 열 때마다 다시 읽는다.
    pub capable: bool,
    /// 원격에 열 수 없는 까닭. 제목과 설명을 고른다.
    pub cause: RemoteOpenBlock,
    pub content_height: Option<LogicalPx>,
}

/// 까닭에 맞는 제목과 설명의 번역 키.
fn cause_keys(cause: RemoteOpenBlock) -> (&'static str, &'static str) {
    match cause {
        RemoteOpenBlock::NoLocalHandler => (
            "download_run.dialog.title",
            "download_run.dialog.description",
        ),
        RemoteOpenBlock::ViewerNotNegotiated => (
            "download_run.dialog.title_viewer",
            "download_run.dialog.description_viewer",
        ),
    }
}

#[derive(Debug)]
pub struct DownloadRunLarge {
    pub id: u64,
    /// 다운로드를 시작한 surface. 확인 팝업의 범위다.
    pub surface: u32,
    pub name: String,
    pub size: u64,
    /// Download and run 으로 답했다. 닫힐 때 취소하지 않는다.
    pub confirmed: bool,
    pub content_height: Option<LogicalPx>,
}

#[derive(Debug)]
pub struct DownloadRunEntry {
    pub id: u64,
    /// 다운로드를 시작한 surface. 크기 확인·진행·실패 팝업의 범위다.
    pub surface: u32,
    pub name: String,
    pub received: u64,
    pub total: u64,
    /// 조각을 받는 중이다. 진행 팝업은 이 다운로드만 보여 준다.
    pub receiving: bool,
    pub started: Option<Instant>,
}

/// 원격에 열 핸들러가 없는 사용자 파일 열기에서 대화상자를 연다.
pub(crate) fn ask(
    state: &mut MainViewState,
    workspace: u32,
    surface: u32,
    path: String,
    host: String,
    cause: RemoteOpenBlock,
    origin: crate::file::dispatch::FileDispatchOrigin,
) {
    let capable = downloads::client().capable(workspace);
    state.dialogs.download_run.ask = Some(DownloadRunAsk {
        workspace,
        surface,
        path,
        host,
        capable,
        cause,
        content_height: None,
    });
    // 새 요청이 내용을 바꾸므로 다른 surface에 열려 있으면 그 surface 범위로 다시 연다.
    let intent = crate::intent::UiIntent::ReopenPopup(
        crate::intent::OpenRequest::new(
            DOWNLOAD_RUN_POPUP_ID,
            tasty_model::popup_kind::PopupScope::Surface(surface),
        )
        .centered()
        .focused(),
    );
    // 핸들러 picker와 같은 출처 규칙이다. 다운로드는 대화상자의 버튼을 누를 때만 시작한다.
    state.dispatch_intent(match origin {
        crate::file::dispatch::FileDispatchOrigin::User => intent.from_user_menu("download_run"),
        crate::file::dispatch::FileDispatchOrigin::Agent => intent.from_agent_ipc(),
    });
}

/// 1 MiB 를 넘는 다운로드의 크기 확인을 큐에 넣는다. 첫 항목이면 그 다운로드를 시작한 surface
/// 범위로 확인을 연다. 다음 항목은 앞 확인이 닫힐 때 그 항목의 surface 로 연다.
pub(crate) fn queue_large_confirm(state: &mut MainViewState, id: u64, name: String, size: u64) {
    let runs = &mut state.dialogs.download_run;
    let Some(run) = runs.runs.iter_mut().find(|r| r.id == id) else {
        return;
    };
    run.name.clone_from(&name);
    let surface = run.surface;
    runs.large.push_back(DownloadRunLarge {
        id,
        surface,
        name,
        size,
        confirmed: false,
        content_height: None,
    });
    if runs.large.len() == 1 {
        state.dispatch_intent(
            crate::intent::UiIntent::OpenPopup(
                crate::intent::OpenRequest::new(
                    DOWNLOAD_RUN_LARGE_POPUP_ID,
                    tasty_model::popup_kind::PopupScope::Surface(surface),
                )
                .centered()
                .focused(),
            )
            .from_user_menu("download_run_large"),
        );
    }
}

/// 받는 중인 다운로드의 진행(`progress`)을 이 창의 다운로드 행에 옮기고 진행 팝업을 열지 정한다. 메인 루프가
/// 끝난 다운로드 사건을 적용한 뒤 창마다 한 번 부른다. 바뀐 것이 있으면 참이다.
pub(crate) fn sync_progress(state: &mut MainViewState, progress: &[downloads::Progress]) -> bool {
    let mut changed = false;
    for run in &mut state.dialogs.download_run.runs {
        let Some(p) = progress.iter().find(|p| p.id == run.id) else {
            continue;
        };
        if !run.receiving || run.received != p.received || run.total != p.total {
            changed = true;
        }
        run.receiving = true;
        run.received = p.received;
        run.total = p.total;
        if !p.name.is_empty() {
            run.name.clone_from(&p.name);
        }
        run.started.get_or_insert_with(Instant::now);
    }
    if open_progress_for_receiving(state) {
        changed = true;
    }
    changed
}

/// 받는 중인 다운로드가 있고 진행 팝업이 닫혀 있으면 처음 받는 다운로드의 surface 범위로
/// 포커스 없이 연다. 여러 다운로드가 한 팝업을 공유하며, 열린 뒤에는 범위를 바꾸지 않는다.
/// 사용자가 닫을 때 받던 다운로드만 받는 동안에는 다시 열지 않는다. 닫은 뒤 다른 다운로드가 받기 시작하면 그
/// 다운로드의 surface 범위로 다시 연다. 펌프 한 번에 앞 다운로드가 끝나고 새 다운로드가 시작해도 같다.
pub(crate) fn open_progress_for_receiving(state: &mut MainViewState) -> bool {
    let runs = &mut state.dialogs.download_run;
    let live: Vec<u64> = runs
        .runs
        .iter()
        .filter(|r| r.receiving)
        .map(|r| r.id)
        .collect();
    runs.progress_dismissed.retain(|id| live.contains(id));
    let receiving = runs
        .runs
        .iter()
        .find(|r| r.receiving && !runs.progress_dismissed.contains(&r.id))
        .map(|r| r.surface);
    let Some(surface) = receiving else {
        return false;
    };
    if state.popups.is_open(DOWNLOAD_RUN_PROGRESS_POPUP_ID) {
        return false;
    }
    state.dialogs.download_run.progress_dismissed.clear();
    // intent-exempt: 받기 시작이라는 시스템 사건이 연다. 사용자 출처 Intent가 없고 passive로 열면 WebView 가림 규칙이 달라져 포커스 없는 일반 팝업으로 직접 연다.
    state.popups.open_request(
        &crate::intent::OpenRequest::new(
            DOWNLOAD_RUN_PROGRESS_POPUP_ID,
            tasty_model::popup_kind::PopupScope::Surface(surface),
        )
        .centered(),
        true,
    );
    true
}

/// 실패 이유의 문장 키. 사용자가 멈춘 다운로드는 알리지 않는다.
pub(crate) fn failure_key(failure: &Failure) -> Option<&'static str> {
    Some(match failure {
        Failure::Cancelled => return None,
        Failure::Unsupported => "download_run.dialog.unsupported_server",
        Failure::Disconnected => "download_run.reason.disconnected",
        Failure::TimedOut => "download_run.reason.timeout",
        Failure::Protocol => "download_run.reason.bad_response",
        Failure::LocalWrite => "download_run.reason.local_write",
        Failure::Refused(reason) => match reason {
            DownloadRefusal::Directory => "download_run.reason.directory",
            DownloadRefusal::NotRegular => "download_run.reason.not_regular",
            DownloadRefusal::NotFound => "download_run.reason.not_found",
            DownloadRefusal::PermissionDenied => "download_run.reason.permission_denied",
            DownloadRefusal::Changed => "download_run.reason.changed",
            DownloadRefusal::NotAttached => "download_run.reason.not_attached",
            DownloadRefusal::Io => "download_run.reason.io",
        },
    })
}

/// 실패 팝업을 연다. 사용자가 멈춘 다운로드면 아무것도 하지 않는다.
pub(crate) fn report_failure(
    state: &mut MainViewState,
    surface: u32,
    name: String,
    failure: &Failure,
) {
    let Some(key) = failure_key(failure) else {
        return;
    };
    crate::adapters::ui::popup::kinds::transfer::push_error(
        state,
        TransferError {
            scope: tasty_model::popup_kind::PopupScope::Surface(surface),
            name,
            reason: t(key).to_string(),
            retry: None,
            kind: TransferErrorKind::DownloadRun {
                content_height: None,
            },
        },
    );
}

/// 확인 문장의 크기. 0.1 단위로 올림해 1 MiB 를 넘는 파일이 1.0 MiB 로 보이지 않게 한다. 올림한 값이
/// 1024 MiB 이상이면 GiB 로 다시 올림한다.
pub(crate) fn format_size_up(bytes: u64) -> String {
    let tenths = |unit: u128| (u128::from(bytes) * 10).div_ceil(unit);
    let mib = tenths(1 << 20);
    if mib < 10240 {
        return format!("{}.{} MiB", mib / 10, mib % 10);
    }
    let gib = tenths(1 << 30);
    format!("{}.{} GiB", gib / 10, gib % 10)
}

fn measured(h: Option<LogicalPx>, th: &theme::Theme) -> egui::Vec2 {
    // 첫 프레임은 재기 전이라 대략의 높이를 쓰고, 그린 뒤 잰 높이로 맞춘다.
    let h = h.unwrap_or(LogicalPx(th.transfer_popup_width().value() / 2.0));
    egui::vec2(th.transfer_popup_width().value(), h.value())
}

/// PopupDef.decl.size — 등록 시점의 placeholder. sizer 가 매 프레임 다시 계산한다.
pub fn download_run_default_size() -> egui::Vec2 {
    let th = theme::theme();
    measured(None, &th)
}

pub fn download_run_sizer(
    state: &MainViewState,
    _e: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let th = theme::theme();
    let h = state
        .dialogs
        .download_run
        .ask
        .as_ref()
        .and_then(|a| a.content_height);
    measured(h, &th)
}

pub fn download_run_large_sizer(
    state: &MainViewState,
    _e: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let th = theme::theme();
    let h = state
        .dialogs
        .download_run
        .large
        .front()
        .and_then(|l| l.content_height);
    measured(h, &th)
}

/// 진행 팝업 높이 = header + 받는 다운로드 행 + footer.
pub fn download_run_progress_sizer(
    state: &MainViewState,
    _e: &EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let n = state
        .dialogs
        .download_run
        .runs
        .iter()
        .filter(|r| r.receiving)
        .count()
        .max(1);
    let th = theme::theme();
    let header_h = th.transfer_header_pad_y().scaled(2.0) + header_content_h(&th);
    let footer_h = th.transfer_footer_pad_y().scaled(2.0) + LogicalPx(ControlSize::Sm.height(&th));
    let body_h = th.transfer_pad_x().scaled(2.0)
        + progress_row_h(&th).scaled(n as f32)
        + th.transfer_body_gap().scaled(n.saturating_sub(1) as f32);
    egui::vec2(
        th.transfer_popup_width().value(),
        (header_h + body_h + footer_h).value(),
    )
}

/// 닫으면 묻던 파일을 버린다(Cancel·Esc·바깥 클릭).
pub fn on_close_download_run(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _e: &EngineRead<'_>,
    _closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    state.dialogs.download_run.ask = None;
}

/// 사용자가 진행 팝업을 닫으면 그때 받던 다운로드를 적어 둔다. 그 다운로드들만 받는 동안에는 다시 열지 않는다.
/// 다운로드는 멈추지 않는다(멈춤은 Stop download). 받는 다운로드가 없어 본문이 스스로 닫은 경우는 적지 않는다.
pub fn on_close_download_run_progress(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _e: &EngineRead<'_>,
    closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    use crate::adapters::ui::popup::PopupCloseReason as R;
    if matches!(closed.reason, R::Escape | R::CloseButton | R::OutsideClick) {
        let runs = &mut state.dialogs.download_run;
        runs.progress_dismissed = runs
            .runs
            .iter()
            .filter(|r| r.receiving)
            .map(|r| r.id)
            .collect();
    }
}

/// 답하지 않고 닫으면 그 다운로드를 취소한다. 남은 확인이 있으면 이어서 연다.
pub fn on_close_download_run_large(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _e: &EngineRead<'_>,
    _closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    let Some(front) = state.dialogs.download_run.large.pop_front() else {
        return;
    };
    if !front.confirmed {
        downloads::client().cancel(front.id);
    }
    if let Some(next) = state.dialogs.download_run.large.front() {
        // intent-exempt: popup 자기-close cleanup — on_close 훅에서 큐의 다음 항목을 잇는다
        state.popups.open_request(
            &crate::intent::OpenRequest::new(
                DOWNLOAD_RUN_LARGE_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Surface(next.surface),
            )
            .centered()
            .focused(),
            true,
        );
    }
}

/// 묻는 대화상자. 제목·원격 경로 → 설명·한 파일 안내(·옛 서버 이유) → Cancel / Download and run.
pub(in super::super) fn draw_download_run(
    ui: &mut egui::Ui,
    pending: &mut Option<DownloadRunAsk>,
) -> super::super::PopupChoice<DownloadRunAsk> {
    let th = theme::theme();
    let Some(ask) = pending.as_mut() else {
        return super::super::PopupChoice::Close;
    };
    let path = &ask.path;
    let host = &ask.host;
    let capable = ask.capable;
    let (title_key, description_key) = cause_keys(ask.cause);
    let mut cancel = false;
    let mut run = false;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let drawn = ui.vertical(|ui| {
        ui.set_width(th.transfer_popup_width().value());
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let head = egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(
                th.transfer_pad_x().value() as i8,
                th.transfer_header_pad_y().value() as i8,
            ))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
                wrapped(
                    ui,
                    &th,
                    egui::RichText::new(t(title_key))
                        .size(th.font_size_max.value())
                        .strong()
                        .color(th.text_primary()),
                    th.font_size_max,
                );
                let empty_label = t("attach.mirror_pill_label");
                remote_path_line(
                    ui,
                    &th,
                    &tasty_ui_widgets::RemoteMark {
                        host,
                        empty_label,
                        reconnecting: None,
                    },
                    path,
                );
            });
        let rect = head.response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom(),
            egui::Stroke::new(
                th.border_width.value(),
                th.separator.to_egui_premultiplied(),
            ),
        );
        body_region(ui, &th, |ui| {
            ui.spacing_mut().item_spacing.y = th.transfer_body_gap().value();
            wrapped(
                ui,
                &th,
                egui::RichText::new(t(description_key))
                    .size(th.font_size_body.value())
                    .color(th.text_secondary()),
                th.font_size_body,
            );
            wrapped(
                ui,
                &th,
                egui::RichText::new(t("download_run.dialog.single_file"))
                    .size(th.font_size_caption.value())
                    .color(th.text_muted()),
                th.font_size_caption,
            );
            if !capable {
                old_server_well(ui, &th);
            }
        });
        footer_buttons(ui, &th, |ui| {
            run = Button::new(t("download_run.dialog.run"))
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .enabled(capable)
                .leading_icon(&|ui, rect, c| {
                    icons::DOWNLOAD.image(rect.width(), c).paint_at(ui, rect);
                })
                .show(ui, &th)
                .clicked();
            cancel = Button::new(t("download_run.dialog.cancel"))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .show(ui, &th)
                .clicked();
        });
    });
    ask.content_height = Some(LogicalPx(drawn.response.rect.height()));
    if cancel {
        return super::super::PopupChoice::Close;
    }
    if run && let Some(confirmed) = pending.take() {
        return super::super::PopupChoice::Submit(confirmed);
    }
    super::super::PopupChoice::Stay
}

pub(in super::super) fn start_confirmed(state: &mut MainViewState, ask: DownloadRunAsk) {
    let name = downloads::safe_file_name(&ask.path);
    match downloads::client().start(ask.workspace, ask.path) {
        Ok(id) => state.dialogs.download_run.runs.push(DownloadRunEntry {
            id,
            surface: ask.surface,
            name,
            received: 0,
            total: 0,
            receiving: false,
            started: None,
        }),
        Err(failure) => report_failure(state, ask.surface, name, &failure),
    }
}

/// 1 MiB 를 넘는 파일의 확인. attention 글리프·제목 → 파일 이름·크기 문장 → Cancel / Download and run.
pub fn draw_download_run_large(ui: &mut egui::Ui, downloads: &mut DownloadRunState) -> PopupAction {
    let th = theme::theme();
    let Some(front) = downloads.large.front() else {
        return PopupAction::Close;
    };
    let name = front.name.clone();
    let surface = front.surface;
    let size = format_size_up(front.size);
    let mut cancel = false;
    let mut run = false;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let drawn = ui.vertical(|ui| {
        ui.set_width(th.transfer_popup_width().value());
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        header_band(
            ui,
            &th,
            icons::ALERT_TRIANGLE,
            th.accent_attention_raised().into(),
            t("download_run.large.title"),
            None,
        );
        body_region(ui, &th, |ui| {
            ui.spacing_mut().item_spacing.y = th.transfer_body_gap().value();
            let row = TransferRow {
                id: 0,
                surface_id: surface,
                name: name.clone(),
                sent: 0,
                total: 0,
                rate: String::new(),
            };
            super::super::kinds::transfer::file_name_line(ui, &th, &row);
            wrapped(
                ui,
                &th,
                egui::RichText::new(t("download_run.large.body").replace("{}", &size))
                    .size(th.font_size_body.value())
                    .color(th.text_secondary()),
                th.font_size_body,
            );
        });
        footer_buttons(ui, &th, |ui| {
            run = Button::new(t("download_run.dialog.run"))
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .leading_icon(&|ui, rect, c| {
                    icons::DOWNLOAD.image(rect.width(), c).paint_at(ui, rect);
                })
                .show(ui, &th)
                .clicked();
            cancel = Button::new(t("download_run.dialog.cancel"))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .show(ui, &th)
                .clicked();
        });
    });
    if let Some(front) = downloads.large.front_mut() {
        front.content_height = Some(LogicalPx(drawn.response.rect.height()));
        if run {
            front.confirmed = true;
            downloads::client().confirm(front.id);
        }
    }
    if run || cancel {
        return PopupAction::Close;
    }
    PopupAction::None
}

/// 받는 동안의 진행. 업로드 진행 팝업과 같은 형상에 다운로드 제목과 Stop download 를 둔다.
/// 받는 다운로드가 없으면 닫는다.
pub fn draw_download_run_progress(
    ui: &mut egui::Ui,
    downloads: &mut DownloadRunState,
) -> PopupAction {
    let th = theme::theme();
    let rows: Vec<TransferRow> = downloads
        .runs
        .iter()
        .filter(|r| r.receiving)
        .map(|r| TransferRow {
            id: r.id,
            surface_id: r.surface,
            name: r.name.clone(),
            sent: r.received,
            total: r.total,
            rate: r.started.map_or_else(String::new, |at| {
                crate::app::attach::image_upload::format_rate(r.received, at.elapsed())
            }),
        })
        .collect();
    if rows.is_empty() {
        return PopupAction::Close;
    }
    let head_pct = rows.first().map(row_pct).unwrap_or(0);
    let mut stop = false;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    ui.vertical(|ui| {
        ui.set_width(th.transfer_popup_width().value());
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        header_band(
            ui,
            &th,
            icons::DOWNLOAD,
            th.text_muted().into(),
            t("transfer.progress.title_download_run"),
            Some(&format!("{head_pct}%")),
        );
        body_region(ui, &th, |ui| {
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    ui.add_space(th.transfer_body_gap().value());
                }
                progress_row(ui, &th, row);
            }
        });
        stop = footer_buttons(ui, &th, |ui| {
            Button::new(t("transfer.progress.stop"))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .show(ui, &th)
                .clicked()
        });
    });
    if stop {
        let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();
        let mut client = downloads::client();
        for id in &ids {
            client.cancel(*id);
        }
        drop(client);
        downloads.runs.retain(|r| !ids.contains(&r.id));
        return PopupAction::Close;
    }
    PopupAction::None
}

/// 옛 서버 이유. info 글리프와 문장을 surface-raised 칸에 항상 보이게 둔다.
fn old_server_well(ui: &mut egui::Ui, th: &theme::Theme) {
    egui::Frame::new()
        .fill(th.surface_raised().into())
        .corner_radius(th.corner_radius.value())
        .inner_margin(egui::Margin::symmetric(
            th.transfer_well_pad_x().value() as i8,
            th.transfer_well_pad_y().value() as i8,
        ))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = th.spacing_sm.value();
                let gsz = th.icon_glyph_size_sm.value();
                let (grect, _) = ui.allocate_exact_size(egui::vec2(gsz, gsz), egui::Sense::hover());
                icons::INFO
                    .image(gsz, th.accent_info_raised().into())
                    .paint_at(ui, grect);
                wrapped(
                    ui,
                    th,
                    egui::RichText::new(t("download_run.dialog.unsupported_server"))
                        .size(th.font_size_caption.value())
                        .color(th.text_secondary()),
                    th.font_size_caption,
                );
            });
        });
}

/// 폭에 맞춰 감는 문장. 줄 높이는 글자 크기 × line-height-ui 다.
fn wrapped(ui: &mut egui::Ui, th: &theme::Theme, text: egui::RichText, font: LogicalPx) {
    ui.add(egui::Label::new(text.line_height(Some(line_h(th, font).value()))).wrap());
}

/// 원격 경로 줄. 맨 앞에 호스트 표지(핸들러 picker 와 같은 공용 위젯)를 두고, 경로는 표지와 그 뒤
/// space-sm 을 뺀 상자에서 앞을 줄인다.
fn remote_path_line(
    ui: &mut egui::Ui,
    th: &theme::Theme,
    mark: &tasty_ui_widgets::RemoteMark<'_>,
    path: &str,
) {
    let font = egui::FontId::monospace(th.font_size_caption.value());
    let line_h = ui.fonts_mut(|f| f.row_height(&font));
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), line_h),
        egui::Sense::hover(),
    );
    let mark_w = tasty_ui_widgets::paint_fh_remote_mark(
        ui,
        th,
        egui::pos2(rect.left(), rect.center().y),
        mark,
    );
    let left = rect.left() + (mark_w + th.spacing_sm).value();
    let shown = elide_front_mono(ui, th, path, rect.right() - left);
    ui.painter().text(
        egui::pos2(left, rect.top()),
        egui::Align2::LEFT_TOP,
        shown,
        font,
        th.text_muted().into(),
    );
}

/// 경로는 끝(파일 이름)이 보이도록 앞을 `…` 로 줄인다.
fn elide_front_mono(ui: &egui::Ui, th: &theme::Theme, s: &str, max_w: f32) -> String {
    let font = egui::FontId::monospace(th.font_size_caption.value());
    let w = |t: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(t.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                .rect
                .width()
        })
    };
    if w(s) <= max_w {
        return s.to_owned();
    }
    let mut cut: VecDeque<char> = s.chars().collect();
    while !cut.is_empty() {
        cut.pop_front();
        let candidate: String = std::iter::once('…').chain(cut.iter().copied()).collect();
        if w(&candidate) <= max_w {
            return candidate;
        }
    }
    "…".to_owned()
}

#[cfg(test)]
#[path = "tests/download_run_tests.rs"]
mod tests;
