//! Terminal cells for one viewport. Owning only the visible rows lets the GPU use or
//! retain a frame after the terminal has resumed ingesting PTY output.
use tasty_terminal::{CursorShape, ScrollbackLine, TerminalReadView, ViewportInfo};
use termwiz::surface::line::Line;

pub struct TerminalFrame {
    pub(crate) viewport: ViewportInfo,
    pub(crate) screen: Vec<Line>,
    pub(crate) history: Vec<Option<ScrollbackLine>>,
    pub(crate) cursor: Option<(usize, usize, CursorShape)>,
    pub(crate) reversed: bool,
    complete: bool,
}

impl TerminalFrame {
    pub fn capture(view: &TerminalReadView<'_>) -> Self {
        let viewport = view.viewport();
        let history_end = viewport
            .top_row
            .saturating_add(view.rows())
            .min(view.screen_start());
        let history: Vec<_> = view
            .scrollback_lines(viewport.top_row..history_end)
            .into_iter()
            .map(|row| row.map(|line| line.into_owned()))
            .collect();
        let complete = history.iter().all(Option::is_some);
        let visible_live_rows = view.rows() - history.len();
        let screen = view
            .surface()
            .screen_lines()
            .into_iter()
            .take(visible_live_rows)
            .map(|row| row.into_owned())
            .collect();
        let cursor = view.cursor_visible().then(|| {
            let (col, row) = view.cursor_position();
            (col, row, view.cursor_shape())
        });
        Self {
            viewport,
            screen,
            history,
            cursor,
            reversed: view.screen_reverse(),
            complete,
        }
    }

    pub fn matches(&self, viewport: ViewportInfo) -> bool {
        self.complete
            && self.viewport.cut == viewport.cut
            && self.viewport.top_row == viewport.top_row
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.viewport.cut.cols, self.viewport.cut.rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_terminal::{Terminal, TerminalViewport};

    #[cfg(unix)]
    #[test]
    fn pty_child_replies_while_another_thread_holds_its_frame() {
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};

        let (wake, output) = mpsc::channel();
        let (mut terminal, _pty) = tasty_terminal::spawn_terminal(
            tasty_terminal::TerminalConfig {
                cols: 60,
                rows: 4,
                shell: Some("/bin/sh"),
                args: &["-c", "read value && printf 'child=%s\\n' \"$value\""],
                surface_id: 1,
                working_dir: None,
                initial_input: None,
                extra_env: &[],
            },
            Arc::new(move || {
                let _delivered = wake.send(());
            }),
        )
        .unwrap();
        let before = terminal.with_content(|v| TerminalFrame::capture(&v));
        let deadline = Instant::now() + Duration::from_secs(5);
        std::thread::scope(|scope| {
            let (release, hold) = mpsc::channel::<()>();
            let (ready, acquired) = mpsc::sync_channel(0);
            let consumer = scope.spawn(move || {
                ready.send(()).unwrap();
                let _released = hold.recv_timeout(Duration::from_secs(8));
                before.viewport.cut
            });
            acquired.recv_timeout(Duration::from_secs(5)).unwrap();
            terminal.send_bytes(b"probe-27\r");
            while !terminal.with_content(|v| v.screen_text(true).contains("child=probe-27")) {
                output
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("PTY child did not reply while a frame was retained");
            }
            release.send(()).unwrap();
            let cut = consumer.join().unwrap();
            assert!(terminal.content_cut().revision > cut.revision);
        });
    }

    #[test]
    fn a_retained_frame_spans_history_and_screen_while_the_terminal_keeps_writing() {
        let mut terminal = Terminal::new_detached(12, 2);
        terminal.feed_bytes(b"zero\r\none\r\ntwo");
        let mut anchor = TerminalViewport::LIVE;
        anchor.scroll_up(terminal.content_cut(), 1);
        let frame = terminal.with_view(&anchor, |v| TerminalFrame::capture(&v));

        terminal.feed_bytes(b"\r\nthree");
        let live = terminal.with_content(|v| TerminalFrame::capture(&v));
        assert!(live.viewport.top_row > frame.viewport.top_row);
        assert_eq!(frame.viewport.cut.epoch, live.viewport.cut.epoch);
        assert!(live.viewport.cut.revision > frame.viewport.cut.revision);
        assert_eq!(frame.history.len(), 1);
        let history: String = frame.history[0]
            .as_ref()
            .unwrap()
            .cells()
            .map(|(s, _)| s)
            .collect();
        assert_eq!(history.trim_end(), "zero");
        assert_eq!(frame.screen.len(), 1);
        assert_eq!(frame.screen[0].as_str().trim_end(), "one");
        assert!(live.history.is_empty());
        assert_eq!(live.screen[1].as_str().trim_end(), "three");
    }
}
