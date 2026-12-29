use crate::app::command::{DomainIntent, SendPayload};
use crate::runtime::engine::engine_read::EngineRead;
#[cfg(test)]
use crate::selection::SelectionMode;
use crate::selection::{self, SelectionPoint, TextSelection};
use crate::view::ui::View;
use tasty_model::PhysicalRect;

use super::super::MainView;

impl MainView {
    /// Extend the current selection (or create one from last click) to the given position.
    /// Used for Shift+Click range selection.
    pub(in super::super) fn extend_selection(
        &mut self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) {
        if let Some((point, surface_id)) = self.mouse_to_grid(&engine.as_ref(), x, y, terminal_rect)
        {
            self.presentation.selection.extend(surface_id, point);
            self.mark_dirty();
        }
    }

    /// Start a new text selection from the given pixel position.
    pub(in super::super) fn start_selection(
        &mut self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) {
        if let Some((point, surface_id, word_bounds, cols)) =
            self.mouse_selection_context(&engine.as_ref(), x, y, terminal_rect)
        {
            self.presentation.selection.start(
                surface_id,
                point,
                word_bounds,
                cols,
                std::time::Instant::now(),
            );
            self.mark_dirty();
        } else {
            // Clicked outside terminal — clear selection

            self.presentation.selection.mouse = None;
        }
    }

    /// Move the terminal cursor to the clicked position using the click_cursor module.
    pub(in super::super) fn move_cursor_to_click(
        &mut self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) {
        if !engine.settings.general.click_to_move_cursor {
            return;
        }

        // Only move cursor when a shell is in the foreground.
        // Non-shell programs have their own cursor semantics that don't match
        // terminal grid positions, so arrow-key injection would be incorrect.
        let is_shell = self
            .state
            .focused_surface_id(engine)
            .and_then(|sid| engine.foreground_process_name_now(sid))
            .map(|name| crate::click_cursor::is_shell_process(&name))
            .unwrap_or(false);
        if !is_shell {
            return;
        }

        let surface_id = match self.state.focused_surface_id(engine) {
            Some(sid) => sid,
            None => return,
        };

        // Commit any in-progress IME composition before moving cursor.
        // preedit text 도 Intent 큐로 — Intent FIFO 라 arrow 보다 먼저 처리.
        if self.presentation.ime_preedit.is_some() {
            super::super::keys::ime::flush_preedit(self, engine);
        }

        let terminal = match self.state.focused_terminal(&engine.as_ref()) {
            Some(t) => t,
            None => return,
        };

        // Use the actual content rect (after tab bar) instead of the raw pane rect
        let surface_rect = match self.state.focused_surface_rect(
            engine,
            *terminal_rect,
            self.base.gpu.scale_factor(),
        ) {
            Some(r) => r,
            None => return,
        };
        let position =
            terminal.with_view(&self.state.terminal_views.get(engine, surface_id), |view| {
                let region = crate::click_cursor::EditableRegion::from_terminal(&view)?;
                let (cols, rows) = view.dimensions();
                let (click_col, click_row) = crate::click_cursor::pixel_to_grid(
                    x,
                    y,
                    &surface_rect,
                    self.base.gpu.cell_width(),
                    self.base.gpu.cell_height(),
                    cols,
                    rows,
                );
                let (click_row, click_col) = region.clamp(click_row, click_col)?;
                if click_row == region.cursor_row && click_col == region.cursor_col {
                    return None;
                }
                let going_right = (click_row, click_col) > (region.cursor_row, region.cursor_col);
                let count = crate::click_cursor::count_arrows(
                    &view,
                    region.cursor_row,
                    region.cursor_col,
                    click_row,
                    click_col,
                    cols,
                );
                (count != 0).then_some((going_right, count, view.application_cursor_keys()))
            });
        let Some((going_right, arrow_count, app_cursor)) = position else {
            return;
        };
        let arrow: &'static [u8] = if going_right {
            if app_cursor { b"\x1bOC" } else { b"\x1b[C" }
        } else if app_cursor {
            b"\x1bOD"
        } else {
            b"\x1b[D"
        };

        // arrow_count 만큼 sequence 를 한 Vec<u8> 에 concat 후 1 Intent 발행
        // (큐 폭증 회피).
        let mut bytes = Vec::with_capacity(arrow.len() * arrow_count);
        for _ in 0..arrow_count {
            bytes.extend_from_slice(arrow);
        }
        self.state.dispatch_intent(
            DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Bytes(bytes),
            }
            .from_user_shortcut("click_cursor"),
        );
    }

    /// Convert mouse physical coordinates to a grid SelectionPoint for the focused terminal.
    pub(in super::super) fn mouse_to_grid(
        &self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) -> Option<(SelectionPoint, u32)> {
        self.mouse_selection_context(engine, x, y, terminal_rect)
            .map(|(point, sid, _, _)| (point, sid))
    }

    fn mouse_selection_context(
        &self,
        engine: &EngineRead<'_>,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) -> Option<(SelectionPoint, u32, (usize, usize), usize)> {
        self.selection_context_for_surface(
            engine,
            self.state.focused_surface_id(engine)?,
            x,
            y,
            terminal_rect,
        )
    }

    pub(in super::super) fn selection_context_for_surface(
        &self,
        engine: &EngineRead<'_>,
        surface_id: u32,
        x: f32,
        y: f32,
        terminal_rect: &PhysicalRect,
    ) -> Option<(SelectionPoint, u32, (usize, usize), usize)> {
        // hard 점유(readonly)면 mirror, 아니면 live — 실제 렌더되는 것과 동일 대상을
        // 참조해야 좌표 변환이 화면과 일치한다(docs/dev-guide/attach-behavior.md).
        let terminal = engine.visible_terminal(surface_id)?;
        // Use the actual content rect (after tab bar) instead of the raw pane rect
        let surface_rect = self.state.surface_rect_by_id(
            engine,
            surface_id,
            *terminal_rect,
            self.base.gpu.scale_factor(),
        )?;
        terminal.with_view(&self.state.terminal_views.get(engine, surface_id), |view| {
            let point = selection::pixel_to_grid(
                x,
                y,
                &surface_rect,
                self.base.gpu.cell_width(),
                self.base.gpu.cell_height(),
                view.viewport(),
            );
            Some((
                point,
                surface_id,
                tasty_view::selection::word_bounds(&view, point),
                view.cols(),
            ))
        })
    }

    /// 현재 선택을 복사하고 선택 범위는 유지한다. 우클릭 복사는 포커스와 무관하다.
    /// Ctrl+C의 포커스 일치 검사는 호출자인 `run_copy_on`에서 한다. 실제로 복사했을 때만 true다.
    pub fn copy_selection_to_clipboard(&mut self, engine: &EngineRead<'_>) -> bool {
        self.copy_selection_with_hint(engine, Vec::new())
    }

    /// [`Self::copy_selection_to_clipboard`]와 같고 토스트에 `hint` 키캡을 붙인다.
    /// 우클릭 메뉴처럼 키보드가 아닌 경로에서 부른다.
    pub fn copy_selection_with_hint(&mut self, engine: &EngineRead<'_>, hint: Vec<String>) -> bool {
        let selection = self.presentation.selection.mouse.clone();
        copy_selection(engine, selection.as_ref(), false, |text, sid| {
            self.copy_text(
                text,
                false,
                crate::clipboard::copy::CopyToast::Copied,
                hint,
                crate::adapters::ui::ToastScope::Surface(sid),
            )
        })
    }

    /// Copy with hard newlines replaced by spaces, retaining the selection.
    pub fn copy_selection_no_newline(&mut self, engine: &EngineRead<'_>) -> bool {
        let selection = self.presentation.selection.mouse.clone();
        copy_selection(engine, selection.as_ref(), true, |text, sid| {
            self.copy_text(
                text,
                false,
                crate::clipboard::copy::CopyToast::Copied,
                Vec::new(),
                crate::adapters::ui::ToastScope::Surface(sid),
            )
        })
    }
}

/// Copies the selection. True only when its text was non-empty and the write succeeded: a Copy
/// that copied nothing lets its key pass on (a failed write still shows its failure toast).
fn copy_selection(
    engine: &EngineRead<'_>,
    selection: Option<&TextSelection>,
    no_newline: bool,
    write: impl FnOnce(&str, u32) -> bool,
) -> bool {
    let Some(sel) = selection.filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(terminal) = engine.visible_terminal(sel.surface_id) else {
        return false;
    };
    let text = selection::extract_selected_text(terminal, sel);
    if text.is_empty() {
        return false;
    }
    let text = if no_newline {
        text.replace('\n', " ")
    } else {
        text
    };
    write(
        crate::terminal_link::selected_address(&text),
        sel.surface_id,
    )
}

/// 선택한 surface와 포커스가 같은지 확인한다. Ctrl+C에만 적용하며 우클릭 복사는 제외한다.
pub(crate) fn selection_matches_focus(selection_surface_id: u32, focused: Option<u32>) -> bool {
    focused == Some(selection_surface_id)
}

/// 선택이 있고 포커스된 surface에 속하는지 확인한다.
pub(crate) fn should_copy_via_focused_selection(
    selection_surface_id: Option<u32>,
    focused: Option<u32>,
) -> bool {
    selection_surface_id
        .map(|sid| selection_matches_focus(sid, focused))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{selection_matches_focus, should_copy_via_focused_selection};

    /// Given a terminal selection whose clipboard write fails, When Copy runs, Then the failure
    /// toast shows, the selection stays, and the copy reports that nothing was copied so the key
    /// passes on.
    #[test]
    fn clipboard_failure_passes_copy_and_keeps_selection() {
        use super::*;
        let (mut state, mut session) = crate::state::tests::test_state();
        let sid = session.read().workspace_at(0).unwrap().all_surface_ids()[0];
        session
            .borrow_mut()
            .find_terminal_by_id_mut(sid)
            .unwrap()
            .feed_bytes(b"fixture");
        let engine = session.read();
        let epoch = engine
            .visible_terminal(sid)
            .unwrap()
            .with_content(|v| v.cut().epoch);
        let selection = TextSelection {
            surface_id: sid,
            anchor: SelectionPoint {
                epoch,
                col: 0,
                absolute_row: 0,
            },
            cursor: SelectionPoint {
                epoch,
                col: 6,
                absolute_row: 0,
            },
            mode: SelectionMode::Normal,
            dragging: false,
        };
        let mut clipboard = crate::clipboard::terminal::TerminalClipboard::unavailable(
            crate::clipboard::error::ClipboardError::BackendUnavailable("fixture".into()),
        );
        let mut writes = 0;
        assert!(!copy_selection(
            &engine,
            Some(&selection),
            false,
            |text, target| {
                writes += 1;
                assert_eq!(target, sid);
                assert_eq!(text, "fixture");
                crate::clipboard::copy::copy_text(
                    &mut clipboard,
                    &mut state.toasts,
                    text,
                    false,
                    crate::clipboard::copy::CopyToast::Copied,
                    Vec::new(),
                    crate::adapters::ui::ToastScope::Surface(sid),
                )
            }
        ));
        assert_eq!(writes, 1);
        assert_eq!(selection.cursor.col, 6);
        assert_eq!(
            state.toasts.messages(),
            vec![crate::i18n::t("toast.clipboard_unavailable")]
        );
        assert!(!copy_selection(&engine, None, false, |_, _| panic!(
            "no selection"
        )));
    }

    /// Given a selection whose text is empty (its content cut is gone), When Copy runs, Then
    /// nothing is written and the copy reports that nothing was copied.
    #[test]
    fn an_empty_selection_text_passes_copy_without_writing() {
        use super::*;
        let (_state, mut session) = crate::state::tests::test_state();
        let sid = session.read().workspace_at(0).unwrap().all_surface_ids()[0];
        let stale = session
            .read()
            .visible_terminal(sid)
            .unwrap()
            .with_content(|v| v.cut().epoch);
        // Entering the alternate screen retires the epoch the selection was made in.
        session
            .borrow_mut()
            .find_terminal_by_id_mut(sid)
            .unwrap()
            .feed_bytes(b"fixture\x1b[?1049h");
        let engine = session.read();
        let point = |col| SelectionPoint {
            epoch: stale,
            col,
            absolute_row: 0,
        };
        let selection = TextSelection {
            surface_id: sid,
            anchor: point(0),
            cursor: point(6),
            mode: SelectionMode::Normal,
            dragging: false,
        };
        assert!(!copy_selection(&engine, Some(&selection), false, |_, _| {
            panic!("an empty selection text is not written")
        }));
    }

    /// Given a selection with text and a working clipboard, When Copy runs, Then it reports the
    /// copy.
    #[test]
    fn a_written_selection_reports_the_copy() {
        use super::*;
        let (_state, mut session) = crate::state::tests::test_state();
        let sid = session.read().workspace_at(0).unwrap().all_surface_ids()[0];
        session
            .borrow_mut()
            .find_terminal_by_id_mut(sid)
            .unwrap()
            .feed_bytes(b"fixture");
        let engine = session.read();
        let epoch = engine
            .visible_terminal(sid)
            .unwrap()
            .with_content(|v| v.cut().epoch);
        let point = |col| SelectionPoint {
            epoch,
            col,
            absolute_row: 0,
        };
        let selection = TextSelection {
            surface_id: sid,
            anchor: point(0),
            cursor: point(6),
            mode: SelectionMode::Normal,
            dragging: false,
        };
        assert!(copy_selection(
            &engine,
            Some(&selection),
            false,
            |text, _| { text == "fixture" }
        ));
    }

    #[test]
    fn copying_a_parenthesized_link_keeps_the_url_parentheses() {
        use super::*;
        let (_state, mut session) = crate::state::tests::test_state();
        let sid = session.read().workspace_at(0).unwrap().all_surface_ids()[0];
        session
            .borrow_mut()
            .find_terminal_by_id_mut(sid)
            .unwrap()
            .feed_bytes(b"(https://x/a(b))");
        let engine = session.read();
        let epoch = engine
            .visible_terminal(sid)
            .unwrap()
            .with_content(|v| v.cut().epoch);
        let point = |col| SelectionPoint {
            epoch,
            col,
            absolute_row: 0,
        };
        let selection = TextSelection {
            surface_id: sid,
            anchor: point(0),
            cursor: point(15),
            mode: SelectionMode::Normal,
            dragging: false,
        };
        assert!(copy_selection(
            &engine,
            Some(&selection),
            false,
            |text, _| { text == "https://x/a(b)" }
        ));
    }

    #[test]
    fn matches_when_focused_surface_owns_the_selection() {
        assert!(selection_matches_focus(5, Some(5)));
    }

    #[test]
    fn does_not_match_after_focus_moves_to_another_surface() {
        // 터미널 A(5)에서 드래그 선택 후 Explorer B(2)로 포커스 이동 — A 의 선택은 여전히
        // `text_selection` 에 남아있지만 더 이상 포커스와 일치하지 않는다.
        assert!(!selection_matches_focus(5, Some(2)));
    }

    #[test]
    fn does_not_match_when_nothing_is_focused() {
        assert!(!selection_matches_focus(5, None));
    }

    #[test]
    fn copy_shortcut_uses_selection_when_focus_matches() {
        assert!(should_copy_via_focused_selection(Some(5), Some(5)));
    }

    #[test]
    fn copy_shortcut_skips_stale_selection_after_focus_moves() {
        // 다른 surface에 포커스가 있으면 그 surface의 복사 처리를 사용한다.
        assert!(!should_copy_via_focused_selection(Some(5), Some(2)));
    }

    #[test]
    fn copy_shortcut_skips_when_no_selection_exists() {
        // 선택이 없으면 false다.
        assert!(!should_copy_via_focused_selection(None, Some(2)));
    }
}
