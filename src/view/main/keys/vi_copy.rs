//! Connect the terminal copy-mode controller to window focus, scroll position and clipboard.
use crate::runtime::engine::engine_read::EngineRead;
use tasty_selection::SelectionPoint;
pub(crate) use tasty_view::vi_copy::ViCopyMode;
use tasty_view::vi_copy::{SearchDir, ViKeyOutcome, handle_vi_key};
use winit::keyboard::ModifiersState;

/// 복사 모드 진입 요청 하나의 결과. 결과마다 다른 토스트로 알린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViCopyEntry {
    Entered,
    AlreadyActive,
    NoTerminal,
    AlternateScreen,
}

impl ViCopyEntry {
    fn toast_key(self) -> &'static str {
        match self {
            Self::Entered => "toast.vi_copy_entered",
            Self::AlreadyActive => "toast.vi_copy_already_active",
            Self::NoTerminal => "toast.vi_copy_needs_terminal",
            Self::AlternateScreen => "toast.vi_copy_blocked_alt_screen",
        }
    }
}

/// 진입 요청 플래그를 소비하고 결과를 토스트로 알린다. 진입했을 때만 새 mode를 돌려준다.
/// 요청이 접수된 뒤의 결과만 다루며, 모달·팝업이 먼저 가져간 키는 여기까지 오지 않는다.
fn take_vi_copy_entry(
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    active_surface: Option<u32>,
) -> Option<ViCopyMode> {
    if !std::mem::take(&mut state.dialogs.pending_enter_copy_mode) {
        return None;
    }
    let focused = state.focused_surface_id(engine);
    vi_copy_entry(state, engine, active_surface, focused)
}

/// `target` 터미널에서 진입을 시도하고 결과를 토스트로 알린다. 진입했을 때만 새 mode를 돌려준다.
fn vi_copy_entry(
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    active_surface: Option<u32>,
    target: Option<u32>,
) -> Option<ViCopyMode> {
    let terminal = target.and_then(|sid| engine.as_ref().terminals.get(sid));
    let (outcome, scope_surface, mode) = if let Some(sid) = active_surface {
        (ViCopyEntry::AlreadyActive, Some(sid), None)
    } else if let (Some(sid), Some(terminal)) = (target, terminal) {
        let mode = terminal.with_view(&state.terminal_views.get(engine, sid), |view| {
            (!view.is_alternate_screen()).then(|| ViCopyMode::enter(sid, &view))
        });
        match mode {
            Some(mode) => (ViCopyEntry::Entered, Some(sid), Some(mode)),
            None => (ViCopyEntry::AlternateScreen, Some(sid), None),
        }
    } else {
        (ViCopyEntry::NoTerminal, target, None)
    };
    let scope = scope_surface
        .map(crate::adapters::ui::ToastScope::Surface)
        .unwrap_or(crate::adapters::ui::ToastScope::Window);
    state
        .toasts
        .push_info(crate::i18n::t(outcome.toast_key()), scope);
    mode
}

use crate::selection::extract_selected_text;

use super::super::MainView;

impl MainView {
    /// `pending_enter_copy_mode` 플래그를 소비하고 mode 진입을 시도한다.
    pub(crate) fn try_enter_vi_copy_mode(&mut self, engine: &EngineRead<'_>) {
        let active = self
            .presentation
            .selection
            .vi
            .as_ref()
            .map(|vi| vi.surface_id);
        let mode = take_vi_copy_entry(&mut self.state, engine, active);
        self.start_vi_copy(mode);
    }

    /// 입력 시점에 정한 터미널 `sid` 에서 mode 진입을 시도한다.
    pub(crate) fn enter_vi_copy_mode_on(&mut self, engine: &EngineRead<'_>, sid: u32) {
        let active = self
            .presentation
            .selection
            .vi
            .as_ref()
            .map(|vi| vi.surface_id);
        let mode = vi_copy_entry(&mut self.state, engine, active, Some(sid));
        self.start_vi_copy(mode);
    }

    fn start_vi_copy(&mut self, mode: Option<ViCopyMode>) {
        let Some(mode) = mode else {
            return;
        };
        self.presentation.selection.vi = Some(mode);
        self.presentation.selection.mouse = None;
        self.base.state.dirty = true;
    }

    /// vi mode 가 활성일 때 키 이벤트를 가로채고 처리한다. true 면 키가 소비됨.
    pub(crate) fn try_handle_vi_key(
        &mut self,
        engine: &EngineRead<'_>,
        key: &winit::keyboard::Key,
        modifiers: ModifiersState,
    ) -> bool {
        if self.presentation.selection.vi.is_none() {
            return false;
        }

        let sid = self
            .presentation
            .selection
            .vi
            .as_ref()
            .expect("vi mode exists")
            .surface_id;
        let Some(terminal) = engine.as_ref().visible_terminal(sid) else {
            self.presentation.selection.vi = None;
            return true;
        };
        let viewport = self.state.terminal_views.get(engine, sid);
        let outcome = terminal.with_view(&viewport, |view| {
            let vi = self
                .presentation
                .selection
                .vi
                .as_mut()
                .expect("vi mode exists");
            handle_vi_key(vi, &view, key, modifiers)
        });

        match outcome {
            ViKeyOutcome::NotHandled => return false,
            ViKeyOutcome::Consumed => {}
            ViKeyOutcome::Moved => {
                self.vi_copy_viewport_align(&engine.as_ref());
            }
            ViKeyOutcome::Yank => {
                self.vi_copy_yank(engine);
            }
            ViKeyOutcome::Exit => {
                self.presentation.selection.vi = None;
            }
            ViKeyOutcome::SearchCommit {
                query,
                direction: _,
            } => {
                let surface_id = self
                    .presentation
                    .selection
                    .vi
                    .as_ref()
                    .map(|v| v.surface_id)
                    .unwrap_or(0);
                self.state.search.query = query;
                self.state.search.surface_id = surface_id;
                if let Some(terminal) = engine.find_terminal_by_id(surface_id) {
                    self.state.search.execute(terminal);
                }
                Self::vi_copy_jump_to_current_match(self, engine);
            }
            ViKeyOutcome::SearchNext => {
                self.vi_copy_search_navigate(engine, true);
            }
            ViKeyOutcome::SearchPrev => {
                self.vi_copy_search_navigate(engine, false);
            }
            ViKeyOutcome::InvalidRegister => {
                let sid = self
                    .presentation
                    .selection
                    .vi
                    .as_ref()
                    .map(|v| v.surface_id)
                    .unwrap_or(0);
                self.state.toasts.push_info(
                    crate::i18n::t("toast.vi_copy_invalid_register"),
                    crate::adapters::ui::ToastScope::Surface(sid),
                );
            }
            ViKeyOutcome::MacroRecordToggle => {
                let (sid, recording) = self
                    .presentation
                    .selection
                    .vi
                    .as_ref()
                    .map(|v| (v.surface_id, v.recording.is_some()))
                    .unwrap_or((0, false));
                let key = if recording {
                    "toast.vi_copy_macro_recording_started"
                } else {
                    "toast.vi_copy_macro_recording_stopped"
                };
                self.state.toasts.push_info(
                    crate::i18n::t(key),
                    crate::adapters::ui::ToastScope::Surface(sid),
                );
            }
            ViKeyOutcome::MacroReplayFailed => {
                let sid = self
                    .presentation
                    .selection
                    .vi
                    .as_ref()
                    .map(|v| v.surface_id)
                    .unwrap_or(0);
                self.state.toasts.push_info(
                    crate::i18n::t("toast.vi_copy_macro_replay_failed"),
                    crate::adapters::ui::ToastScope::Surface(sid),
                );
            }
        }
        self.base.state.dirty = true;
        true
    }

    /// cursor 가 viewport 밖이면 scroll 하여 정렬.
    fn vi_copy_viewport_align(&mut self, engine: &EngineRead<'_>) {
        let Some(vi) = self.presentation.selection.vi.as_ref() else {
            return;
        };
        let cursor = vi.cursor;
        self.state
            .terminal_views
            .update(engine, vi.surface_id, |viewport, cut| {
                if cursor.epoch != cut.epoch {
                    return;
                }
                let top = viewport.resolve(cut).top_row;
                let bottom = top + cut.rows.saturating_sub(1);
                if cursor.absolute_row < top {
                    viewport.scroll_up(cut, top - cursor.absolute_row);
                } else if cursor.absolute_row > bottom {
                    viewport.scroll_down(cut, cursor.absolute_row - bottom);
                }
            });
    }

    /// 현재 vi selection 을 클립보드에 복사하고 mode 종료.
    fn vi_copy_yank(&mut self, engine: &EngineRead<'_>) {
        let Some(vi) = self.presentation.selection.vi.as_ref() else {
            return;
        };
        if !vi.has_visual() {
            // visual 없으면 yank 무의미 — mode 종료만.
            self.presentation.selection.vi = None;
            return;
        }
        let sel = vi.live_selection();
        let sid = sel.surface_id;
        let register = vi.active_register;
        let text = match engine.find_terminal_by_id(sid) {
            Some(t) => extract_selected_text(t, &sel),
            None => String::new(),
        };
        if text.is_empty() {
            self.presentation.selection.vi = None;
            return;
        }
        if !self.copy_text(
            &text,
            register == Some('*'),
            crate::clipboard::copy::CopyToast::Copied,
            Vec::new(),
            crate::adapters::ui::ToastScope::Surface(sid),
        ) {
            return;
        }
        self.presentation.selection.vi = None;
    }

    fn vi_copy_search_navigate(&mut self, engine: &EngineRead<'_>, forward: bool) {
        if self.state.search.matches.is_empty() {
            return;
        }
        let Some(vi) = self.presentation.selection.vi.as_ref() else {
            return;
        };
        let dir_forward = match vi.search.as_ref().map(|s| s.direction) {
            Some(SearchDir::Backward) => !forward,
            _ => forward,
        };
        if dir_forward {
            self.state.search.next_match();
        } else {
            self.state.search.prev_match();
        }
        Self::vi_copy_jump_to_current_match(self, engine);
    }

    fn vi_copy_jump_to_current_match(view: &mut Self, engine: &EngineRead<'_>) {
        let m = match view
            .state
            .search
            .matches
            .get(view.state.search.current_index)
        {
            Some(m) => m.clone(),
            None => return,
        };
        if let Some(vi) = view.presentation.selection.vi.as_mut() {
            vi.cursor = SelectionPoint {
                epoch: view.state.search.epoch,
                col: m.col_start,
                absolute_row: m.row,
            };
        }
        view.vi_copy_viewport_align(&engine.as_ref());
    }

    /// `live_selection` 우선 — vi mode 의 1-cell cursor 또는 visual selection 을
    /// mouse text_selection 보다 우선 반환. None 이면 기존 text_selection 그대로.
    pub(crate) fn active_text_selection(&self) -> Option<crate::selection::TextSelection> {
        self.presentation.selection.active()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 워크스페이스 하나에 `kind` surface 하나를 둔 상태. terminal이면 격자를 붙인다.
    fn entry_fixture(
        kind: &str,
    ) -> (
        crate::state::MainViewState,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "workspace".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::TabCreated {
                id: 10,
                pane: 1,
                index: 0,
                name: kind.into(),
                surface: SurfaceSpec {
                    id: 10,
                    kind: kind.into(),
                    data: None,
                },
            },
        ];
        let (state, mut engine) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        if kind == "terminal" {
            let mut terminal = tasty_terminal::Terminal::new_detached(20, 4);
            terminal.feed_bytes(b"ABCDE\r\n");
            engine.runtime.terminals.insert(10, terminal, None);
        }
        (state, engine)
    }

    fn entry_toasts(state: &crate::state::MainViewState) -> Vec<String> {
        state
            .toasts
            .messages()
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn entering_in_a_shell_announces_the_mode_and_puts_the_cursor_on_the_first_cell() {
        let (mut state, mut owner) = entry_fixture("terminal");
        let engine = owner.borrow_mut();
        state.dialogs.pending_enter_copy_mode = true;
        let mode = take_vi_copy_entry(&mut state, &engine.read(), None).expect("진입해야 한다");
        assert_eq!((mode.surface_id, mode.cursor.col), (10, 0));
        assert!(!mode.has_visual());
        assert!(
            !state.dialogs.pending_enter_copy_mode,
            "요청을 소비해야 한다"
        );
        assert_eq!(
            entry_toasts(&state),
            [crate::i18n::t("toast.vi_copy_entered")]
        );
    }

    #[test]
    fn no_request_means_no_entry_and_no_toast() {
        let (mut state, mut owner) = entry_fixture("terminal");
        let engine = owner.borrow_mut();
        assert!(take_vi_copy_entry(&mut state, &engine.read(), None).is_none());
        assert!(entry_toasts(&state).is_empty());
    }

    #[test]
    fn a_repeated_request_while_active_says_so_instead_of_reentering() {
        let (mut state, mut owner) = entry_fixture("terminal");
        let engine = owner.borrow_mut();
        state.dialogs.pending_enter_copy_mode = true;
        assert!(take_vi_copy_entry(&mut state, &engine.read(), Some(10)).is_none());
        assert_eq!(
            entry_toasts(&state),
            [crate::i18n::t("toast.vi_copy_already_active")]
        );
    }

    #[test]
    fn a_request_on_a_surface_without_a_terminal_explains_why() {
        let (mut state, mut owner) = entry_fixture("markdown");
        let engine = owner.borrow_mut();
        state.dialogs.pending_enter_copy_mode = true;
        assert!(take_vi_copy_entry(&mut state, &engine.read(), None).is_none());
        assert_eq!(
            entry_toasts(&state),
            [crate::i18n::t("toast.vi_copy_needs_terminal")]
        );
    }

    #[test]
    fn the_alternate_screen_blocks_entry_with_one_toast() {
        let (mut state, mut owner) = entry_fixture("terminal");
        let engine = owner.borrow_mut();
        engine
            .runtime
            .terminals
            .get_mut(10)
            .expect("terminal")
            .feed_bytes(b"\x1b[?1049h\x1b[2J\x1b[HALTERNATE\r\n");
        state.dialogs.pending_enter_copy_mode = true;
        assert!(take_vi_copy_entry(&mut state, &engine.read(), None).is_none());
        assert_eq!(
            entry_toasts(&state),
            [crate::i18n::t("toast.vi_copy_blocked_alt_screen")]
        );
    }

    #[test]
    fn every_entry_outcome_has_its_own_message() {
        let keys: std::collections::BTreeSet<_> = [
            ViCopyEntry::Entered,
            ViCopyEntry::AlreadyActive,
            ViCopyEntry::NoTerminal,
            ViCopyEntry::AlternateScreen,
        ]
        .map(ViCopyEntry::toast_key)
        .into();
        assert_eq!(keys.len(), 4);
    }
}
