//! Commands carry a weak reference to the invoking view. Never use the focused window.
use super::{App, CaptureDestination, Selection, ToastKind};
use crate::app::screenshot::ScreenshotCommand;
use crate::app::screenshot::screenshot_queue::run::StartPaste;
use std::sync::Weak;

impl App {
    pub(crate) fn handle_screenshot_command(
        &mut self,
        origin: Weak<()>,
        command: ScreenshotCommand,
    ) {
        let Some(window) = self.view.views.iter().find_map(|(&window, view)| {
            view.main_in(crate::view::main::role::RoleScope::Workspace)
                .filter(|main| main.base.state.matches_identity(&origin))
                .map(|_| window)
        }) else {
            return;
        };
        let Some(engine) = self.engines.of_window(window) else {
            return;
        };
        let (mode, target) = match command {
            ScreenshotCommand::Copy => {
                self.start_screenshot_capture(engine, origin, CaptureDestination::Clipboard);
                return;
            }
            ScreenshotCommand::StartQueue | ScreenshotCommand::StartFrozenQueue => {
                if let Ok(session) = self.screenshot_queue.begin_capture_session(window) {
                    let selection = if matches!(command, ScreenshotCommand::StartFrozenQueue) {
                        Selection::Frozen
                    } else {
                        Selection::Direct
                    };
                    self.start_screenshot_capture(
                        engine,
                        origin,
                        CaptureDestination::Queue { session, selection },
                    );
                }
                return;
            }
            ScreenshotCommand::Paste(mode, target) => (mode, target),
        };
        if self.engines.read(engine).is_none_or(|read| {
            !target.current_in(&read)
                || (target.mirror_workspace().is_none()
                    && !read.terminals.contains(target.surface_id()))
        }) {
            return;
        }
        let remote = target
            .mirror_workspace()
            .and_then(|ws| self.queue_destination(ws, target.surface_id()));
        let (key, kind) =
            match self
                .screenshot_queue
                .begin_paste(mode, engine, target, origin.clone(), remote)
            {
                StartPaste::Started(issue) => {
                    tracing::debug!(item=?issue.item,"starting queued screenshot paste");
                    self.issue_queue_paste(issue);
                    return;
                }
                StartPaste::Empty => ("toast.screenshot_queue_empty", ToastKind::Info),
                StartPaste::Busy => ("toast.screenshot_queue_busy", ToastKind::Info),
                StartPaste::Unsupported => {
                    ("toast.screenshot_queue_unsupported", ToastKind::Warning)
                }
                StartPaste::Stopped(item) => {
                    tracing::debug!(?item, "an earlier screenshot paste is unconfirmed");
                    ("toast.screenshot_queue_stopped_unknown", ToastKind::Warning)
                }
            };
        self.toast_screenshot_origin(&origin, crate::i18n::t(key).to_string(), kind);
    }
}
