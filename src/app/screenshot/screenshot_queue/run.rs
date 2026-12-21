//! 대기열 붙여넣기 실행기. 한 장(`One`)은 대기열 첫 항목 하나를, 전체(`All`)는 앞 항목이 받아진
//! 순간의 대기열 첫 항목을 차례로 보낸다. 항목 하나는 번호표 하나로 보내고, 번호표는 정확히 한 번
//! 받아짐·거절·결과 불명 중 하나로 끝난다. 끝나야 다음 실행을 받는다.
//!
//! 대상과 engine은 시작 때 한 번 정하고, 항목마다 그 대상이 그대로인지 다시 확인한다. bracketed
//! paste 모드는 터미널 상태라 도중에 바뀔 수 있으므로 실제 입력 직전에 읽는다(`image_jobs::paste`).

use std::path::PathBuf;

use super::{ItemId, Place, QueueEvent, ScreenshotQueue};
use crate::app::App;
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_session::EngineId;
use crate::runtime::surfaces::surface_binding::SurfaceBinding;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Ticket(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasteMode {
    One,
    All,
}

/// 붙여넣기를 거절한 자리. 항목은 대기열 제자리에 남고 다시 실행하면 다시 보낸다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasteRejection {
    /// 원 터미널이 닫혔거나 같은 번호의 새 터미널로 바뀌었다.
    TargetRetired,
    /// 다른 client가 그 터미널을 점유하고 있다.
    HardOccupied,
    /// 이미지 worker가 저장 요청을 받지 않았다.
    SaveRejected,
    /// 보낼 사본을 저장하지 못했다.
    SaveFailed,
    /// 터미널 입력 경로가 쓰기를 받지 않았다.
    InputClosed,
    /// 진행 중에 engine이나 창이 끝났다.
    Shutdown,
    /// 이 대상에는 대기열 붙여넣기를 보낼 수 없다.
    Unsupported,
}

/// 번호표가 끝난 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TicketOutcome {
    Accepted,
    Rejected(PasteRejection),
    /// 보낸 뒤 받았는지 모르게 끝났다(mirror 회신 전 단절).
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TicketEnd {
    pub(crate) ticket: Ticket,
    pub(crate) outcome: TicketOutcome,
}

/// 진행 중인 실행. 대상과 engine은 시작 때 고정한다.
pub(crate) struct PasteRun {
    remote: Option<super::remote::Destination>,
    ticket: Ticket,
    item: ItemId,
    mode: PasteMode,
    engine: EngineId,
    target: SurfaceBinding,
    origin_view: std::sync::Weak<()>,
}

/// 지금 보낼 항목 하나.
#[derive(Clone, Debug)]
pub(crate) struct Issue {
    pub(crate) ticket: Ticket,
    pub(crate) item: ItemId,
    pub(crate) engine: EngineId,
    pub(crate) target: SurfaceBinding,
    pub(crate) origin_view: std::sync::Weak<()>,
    /// 보낼 원본. 보내는 쪽은 사본을 만들어 보내므로 원본은 저장소가 계속 소유한다.
    pub(crate) source: PathBuf,
}

/// 실행 시작 결과.
#[derive(Debug)]
pub(crate) enum StartPaste {
    Started(Issue),
    /// 대기열이 비었다. 아무것도 보내지 않았다.
    Empty,
    /// 다른 실행이 진행 중이다(연타 포함). 아무것도 보내지 않았다.
    Busy,
    /// 수락 회신을 받을 수 없는 mirror 대상이다.
    Unsupported,
    /// 전체 붙여넣기의 첫 항목이 결과 불명이라 보내지 않았다.
    Stopped(ItemId),
}

/// 원본 파일과 함께 engine에 넘기는 대기열 번호표. 일반 붙여넣기에는 없다.
#[derive(Clone, Debug)]
pub(crate) struct QueueTicket {
    pub(crate) ticket: Ticket,
    pub(crate) source: PathBuf,
}

impl ScreenshotQueue {
    /// 실행을 시작하고 첫 항목을 고른다. 한 장 키로 결과 불명 항목을 고르면 그것이 다시 보내기다.
    /// 시작했으면 호출자가 `App::issue_queue_paste`로 보낸다.
    pub(crate) fn begin_paste(
        &mut self,
        mode: PasteMode,
        engine: EngineId,
        target: SurfaceBinding,
        origin_view: std::sync::Weak<()>,
        remote: Option<super::remote::Destination>,
    ) -> StartPaste {
        if self.run.is_some() {
            return StartPaste::Busy;
        }
        if target.mirror_workspace().is_some() != remote.is_some() {
            return StartPaste::Unsupported;
        }
        let Some(&first) = self.queue.first() else {
            return StartPaste::Empty;
        };
        if mode == PasteMode::All && self.items.get(&first).is_some_and(|i| i.result_unknown) {
            return StartPaste::Stopped(first);
        }
        let ticket = self.claim(first);
        self.run = Some(PasteRun {
            remote,
            ticket,
            item: first,
            mode,
            engine,
            target,
            origin_view,
        });
        match self.issue() {
            Some(issue) => StartPaste::Started(issue),
            None => StartPaste::Empty,
        }
    }

    pub(super) fn remote_issue(
        &self,
        ticket: Ticket,
    ) -> Option<(Issue, super::remote::Destination)> {
        let run = self.run.as_ref().filter(|r| r.ticket == ticket)?;
        Some((self.issue()?, run.remote.clone()?))
    }

    fn claim(&mut self, id: ItemId) -> Ticket {
        self.next_ticket += 1;
        let ticket = Ticket(self.next_ticket);
        if let Some(item) = self.items.get_mut(&id) {
            item.place = Place::InFlight(ticket);
        }
        ticket
    }

    fn issue(&self) -> Option<Issue> {
        let run = self.run.as_ref()?;
        Some(Issue {
            ticket: run.ticket,
            item: run.item,
            engine: run.engine,
            target: run.target.clone(),
            origin_view: run.origin_view.clone(),
            source: self.items.get(&run.item)?.original.clone(),
        })
    }

    /// 진행 중인 실행의 번호표와 engine, 실행을 시작한 창이 아직 열려 있는가.
    pub(crate) fn running(&self) -> Option<(Ticket, EngineId, bool)> {
        self.run
            .as_ref()
            .map(|run| (run.ticket, run.engine, !origin_closed(&run.origin_view)))
    }

    /// 진행 중인 실행을 시작한 창이나 그 engine이 끝났으면 그 번호표.
    pub(crate) fn ended_run(&self, engine_alive: impl FnOnce(EngineId) -> bool) -> Option<Ticket> {
        let run = self.run.as_ref()?;
        (origin_closed(&run.origin_view) || !engine_alive(run.engine)).then_some(run.ticket)
    }

    /// 번호표를 끝낼 거절 사유. 실행을 시작한 창이나 engine이 끝났으면 결과 종류와 관계없이
    /// Shutdown이다. 결과를 적용하기 전에 본다.
    pub(crate) fn rejection_for(
        &self,
        ticket: Ticket,
        reason: PasteRejection,
        engine_alive: impl FnOnce(EngineId) -> bool,
    ) -> PasteRejection {
        if self.ended_run(engine_alive) == Some(ticket) {
            PasteRejection::Shutdown
        } else {
            reason
        }
    }

    /// 번호표를 끝낸다. 지금 번호표가 아니면(이미 끝남) 무시한다. 전체 붙여넣기가 이어지면 다음
    /// 항목을 돌려준다.
    pub(crate) fn finish(&mut self, end: TicketEnd) -> Option<Issue> {
        let run = self.run.take_if(|run| run.ticket == end.ticket)?;
        let id = run.item;
        match end.outcome {
            TicketOutcome::Accepted => {
                if let Some(item) = self.items.get_mut(&id) {
                    item.result_unknown = false;
                }
                self.queue.retain(|queued| *queued != id);
                self.push_history(id);
            }
            TicketOutcome::Rejected(reason) => {
                self.set_queued(id);
                self.emit(QueueEvent::PasteFailed { id, reason });
                return None;
            }
            TicketOutcome::Unknown => {
                self.set_queued(id);
                if let Some(item) = self.items.get_mut(&id) {
                    item.result_unknown = true;
                }
                self.emit(QueueEvent::PasteUnknown(id));
                return None;
            }
        }
        if run.mode == PasteMode::One {
            return None;
        }
        let &next = self.queue.first()?;
        if self
            .items
            .get(&next)
            .is_some_and(|item| item.result_unknown)
        {
            self.emit(QueueEvent::PasteStopped(next));
            return None;
        }
        let ticket = self.claim(next);
        self.run = Some(PasteRun {
            ticket,
            item: next,
            ..run
        });
        self.issue()
    }

    fn set_queued(&mut self, id: ItemId) {
        if let Some(item) = self.items.get_mut(&id) {
            item.place = Place::Queued;
        }
    }
}

/// 붙여넣기를 시작한 창이 닫혔는가. 대기열 붙여넣기의 결과는 모두 이 판정으로 원 창을 본다.
pub(crate) fn origin_closed(origin_view: &std::sync::Weak<()>) -> bool {
    origin_view.strong_count() == 0
}

/// 항목 하나를 고정한 대상에 보낸다. 대상이 그대로면 저장 요청을 engine에 남기고 `None`이다.
/// 그 자리에서 끝난 번호표는 결과를 돌려준다.
pub(crate) fn issue_into(engine: &mut EngineMut<'_>, issue: &Issue) -> Option<TicketEnd> {
    let file_name = issue
        .source
        .file_name()
        .map_or_else(|| "capture.png".to_string(), |n| n.to_string_lossy().into());
    crate::app::engine_action::EngineAction::PasteImage {
        target: issue.target.clone(),
        view: issue.origin_view.clone(),
        bracketed: false,
        file_name,
        png_bytes: Vec::new(),
        queue_ticket: Some(QueueTicket {
            ticket: issue.ticket,
            source: issue.source.clone(),
        }),
    }
    .apply_paste_image(engine)
}

impl App {
    /// Only surface the rejection of a still-current ticket to the window that started it.
    fn settle_queue_ticket(&mut self, end: TicketEnd) -> Option<Issue> {
        if end.outcome == TicketOutcome::Unknown
            && let Some(run) = self
                .screenshot_queue
                .run
                .as_ref()
                .filter(|run| run.ticket == end.ticket)
        {
            let view = run.origin_view.clone();
            self.toast_screenshot_origin(
                &view,
                crate::i18n::t("toast.screenshot_queue_stopped_unknown").to_string(),
                crate::adapters::ui::ToastKind::Warning,
            );
        }
        if let TicketOutcome::Rejected(reason) = end.outcome
            && let Some(run) = self
                .screenshot_queue
                .run
                .as_ref()
                .filter(|run| run.ticket == end.ticket)
        {
            let view = run.origin_view.clone();
            let detail = match reason {
                PasteRejection::TargetRetired => "terminal closed or replaced",
                PasteRejection::HardOccupied => "terminal controlled remotely",
                PasteRejection::SaveRejected => "image worker unavailable",
                PasteRejection::SaveFailed => "image copy failed",
                PasteRejection::InputClosed => "terminal input closed",
                PasteRejection::Unsupported => "target unavailable",
                PasteRejection::Shutdown => return self.screenshot_queue.finish(end),
            };
            self.toast_screenshot_origin(
                &view,
                crate::i18n::t_fmt_fit("toast.screenshot_queue_paste_failed", detail),
                crate::adapters::ui::ToastKind::Error,
            );
        }
        self.screenshot_queue.finish(end)
    }

    /// 번호표를 끝내고 전체 붙여넣기면 다음 항목을 보낸다.
    pub(crate) fn finish_queue_ticket(&mut self, end: TicketEnd) {
        if let Some(next) = self.settle_queue_ticket(end) {
            self.issue_queue_paste(next);
        }
    }

    /// `ScreenshotQueue::begin_paste`가 고른 항목을 보낸다. 그 자리에서 끝난 번호표는 바로 끝내고
    /// 전체 붙여넣기면 다음 항목으로 넘어간다.
    pub(crate) fn issue_queue_paste(&mut self, mut issue: Issue) {
        loop {
            if let Some((_, dest)) = self.screenshot_queue.remote_issue(issue.ticket) {
                if let Err(reason) = self.upload_queue_item(dest, &issue) {
                    self.finish_queue_ticket(TicketEnd {
                        ticket: issue.ticket,
                        outcome: TicketOutcome::Rejected(reason),
                    });
                }
                return;
            }
            let end = match self.engines.get_mut(issue.engine) {
                Some(mut engine) => match issue_into(&mut engine, &issue) {
                    Some(end) => end,
                    None => return,
                },
                None => TicketEnd {
                    ticket: issue.ticket,
                    outcome: TicketOutcome::Rejected(PasteRejection::Shutdown),
                },
            };
            match self.settle_queue_ticket(end) {
                Some(next) => issue = next,
                None => return,
            }
        }
    }

    /// 앱 종료가 시작되면 진행 중인 번호표를 끝낸다. 종료 중 버리는 저장 결과는 터미널에 쓰지 않는다.
    pub(crate) fn end_queue_paste_at_shutdown(&mut self) {
        if let Some((ticket, _, _)) = self.screenshot_queue.running() {
            self.finish_queue_ticket(TicketEnd {
                ticket,
                outcome: TicketOutcome::Rejected(PasteRejection::Shutdown),
            });
        }
    }

    /// 실행의 engine이 끝났거나 실행을 시작한 창이 닫혔으면 번호표를 끝낸다. 저장 요청이 engine과
    /// 함께 사라졌어도 실행이 남지 않는다. 그 뒤 도착하는 저장 결과는 이미 끝난 번호표라 무시된다.
    /// 저장소가 바뀌었으면 저장소를 보는 창을 다시 그린다.
    pub(crate) fn settle_screenshot_queue(&mut self) {
        self.poll_remote_paste();
        if let Some(limit) = self
            .engines()
            .primary()
            .map(|e| e.runtime.settings.general.screenshot_history)
        {
            self.screenshot_queue.set_history_limit(limit);
        }
        let engines = &self.engines;
        if let Some(ticket) = self
            .screenshot_queue
            .ended_run(|engine| engines.get(engine).is_some())
        {
            self.finish_queue_ticket(TicketEnd {
                ticket,
                outcome: TicketOutcome::Rejected(PasteRejection::Shutdown),
            });
        }
        use crate::adapters::ui::overlays::capture_queue::{Action, ID};
        for main in self.view.views.values_mut().filter_map(|v| v.as_main_mut()) {
            match main.state.dialogs.capture_queue.action.take() {
                Some(Action::Remove(id)) => {
                    if let Err(error) = self.screenshot_queue.remove(id) {
                        tracing::debug!(?error, "capture no longer removable");
                    }
                }
                Some(Action::Insert(id, index)) => {
                    match self.screenshot_queue.item(id).map(|i| i.place) {
                        Some(Place::Queued) => {
                            self.screenshot_queue.move_in_queue(id, index);
                        }
                        Some(Place::History) => {
                            self.screenshot_queue.restore_from_history(id, index);
                        }
                        _ => {}
                    }
                }
                None => {}
            }
        }
        for main in self.view.views.values_mut().filter_map(|v| v.as_main_mut()) {
            if (main.state.popups.is_open(ID)
                || main.state.dialogs.capture_queue.selector.is_some())
                && main
                    .state
                    .dialogs
                    .capture_queue
                    .sync(&self.screenshot_queue, self.screenshot_queue.history_limit)
            {
                crate::view::ui::View::mark_dirty(main);
            }
        }
        if self.screenshot_queue.take_wake() {
            // 저장소는 앱 전체에 하나이므로 어느 창의 대기열·캡처 화면이든 같은 내용을 그린다.
            for main in self
                .view
                .views
                .values_mut()
                .filter_map(|view| view.as_main_mut())
            {
                crate::view::ui::View::mark_dirty(main);
            }
        }
    }
}
