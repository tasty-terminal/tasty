//! Drives every window's native Wayland text clipboard (`GpuState::poll_text_selection`). Pastes
//! read from another app arrive between frames, so the window that asked is redrawn to take them.

use super::super::App;

impl App {
    pub(crate) fn poll_text_selections(&mut self) {
        for w in self.view.views.values_mut() {
            let base = w.base_mut();
            if base.gpu.poll_text_selection() {
                base.winit.request_redraw();
            }
        }
        if let Some(setup) = &mut self.setup_window
            && let Some(gpu) = &mut setup.gpu
            && gpu.poll_text_selection()
        {
            setup.window.request_redraw();
        }
        // 마법사·셸 설정·부팅 오류 창은 views 밖에 있다.
        for (gpu, window) in [
            (&mut self.shell_setup_gpu, &self.shell_setup_window),
            (&mut self.boot_error_gpu, &self.boot_error_window),
        ] {
            if let (Some(gpu), Some(window)) = (gpu.as_mut(), window.as_ref())
                && gpu.poll_text_selection()
            {
                window.request_redraw();
            }
        }
    }

    /// Starts the clipboard and toasts of a setup wizard, shell setup or boot error screen being entered. The
    /// toast lifetime is `toast_ms`, or the default when no settings are known.
    pub(crate) fn reset_boot_screen_feedback(&mut self, toast_ms: Option<u64>) {
        self.boot_screen_clipboard = None;
        self.boot_screen_toasts = crate::adapters::ui::ToastManager::new();
        self.boot_screen_toasts.set_lifetime_ms_or_default(toast_ms);
    }

    /// Writes what the setup wizard, shell setup or boot error screen copied through the copy door and shows the
    /// result in that screen, which is redrawn to show it. The clipboard is made on the first copy
    /// and dropped when a screen is entered (`reset_boot_screen_feedback`), so it always belongs to
    /// the window shown now.
    pub(crate) fn copy_boot_screen_text(
        clipboard: &mut Option<crate::clipboard::terminal::TerminalClipboard>,
        toasts: &mut crate::adapters::ui::ToastManager,
        display_owner: &Option<winit::event_loop::OwnedDisplayHandle>,
        gpu: &mut crate::gpu::GpuState,
        window: &winit::window::Window,
    ) {
        if !gpu.has_egui_copy() {
            return;
        }
        let clipboard = clipboard.get_or_insert_with(|| {
            crate::clipboard::terminal::TerminalClipboard::new(window, display_owner.clone())
        });
        if crate::clipboard::copy::copy_egui_text(gpu, clipboard, toasts) {
            window.request_redraw();
        }
    }

    /// Answers OSC 52 reads whose clipboard text arrived, in the engine that holds the terminal.
    /// A terminal that is gone gets nothing.
    pub(crate) fn poll_clipboard_reads(&mut self) {
        if self.services.pending_clipboard_reads.is_empty() {
            return;
        }
        for (sid, generation, result) in self.services.take_finished_clipboard_reads() {
            let mut result = Some(result);
            let scan = crate::app::window_access::engines_mut!(self);
            for (_, _, mut engine) in scan.window_entries() {
                if engine.find_terminal_by_id(sid).is_some()
                    && let Some(result) = result.take()
                {
                    crate::app::services::AppServices::reply_clipboard_query(
                        &mut engine,
                        sid,
                        generation,
                        result,
                        true,
                    );
                }
            }
            for (_, _, mut engine) in
                crate::app::window_access::engines_mut!(self).parked_sessions_with_ids()
            {
                if engine.find_terminal_by_id(sid).is_some()
                    && let Some(result) = result.take()
                {
                    crate::app::services::AppServices::reply_clipboard_query(
                        &mut engine,
                        sid,
                        generation,
                        result,
                        true,
                    );
                }
            }
        }
    }

    /// A paste is being read or copied text is being sent, so the poll timer must keep running.
    pub(crate) fn text_selection_busy(&self) -> bool {
        !self.services.pending_clipboard_reads.is_empty()
            || self
                .view
                .views
                .values()
                .any(|w| w.base().gpu.text_selection_busy())
            || [&self.shell_setup_gpu, &self.boot_error_gpu]
                .into_iter()
                .flatten()
                .chain(self.setup_window.iter().flat_map(|setup| &setup.gpu))
                .any(|gpu| gpu.text_selection_busy())
    }
}
