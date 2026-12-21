//! Per-window display positions and owned terminal frames shown at each position.
use crate::runtime::engine::engine_read::EngineRead;
use std::collections::HashMap;
use tasty_terminal::{ContentCut, TerminalViewport};

use crate::core::CoreState;

#[derive(Default)]
struct SurfaceViewports {
    local: TerminalViewport,
    readonly: TerminalViewport,
}

#[derive(Default)]
pub(crate) struct TerminalViewports {
    positions: HashMap<u32, SurfaceViewports>,
    frames: std::cell::RefCell<HashMap<u32, std::sync::Arc<tasty_cell_renderer::TerminalFrame>>>,
}

pub(crate) use tasty_view::terminal_pass::{TerminalDisplay, TerminalPaintRegion};

impl TerminalViewports {
    pub(crate) fn display(
        &self,
        engine: &EngineRead<'_>,
        surface_id: u32,
    ) -> Option<TerminalDisplay> {
        let terminal = engine.visible_terminal(surface_id)?;
        let frames = self.frames.borrow();
        let display = TerminalDisplay::capture_after(
            terminal,
            self.get(engine, surface_id),
            engine.live.occupancy.is_hard_occupied(surface_id),
            frames.get(&surface_id),
        );
        Some(display)
    }

    pub(crate) fn paint_region(
        &self,
        engine: &EngineRead<'_>,
        id: u32,
        rect: crate::model::PhysicalRect,
        key_focus: Option<u32>,
    ) -> Option<TerminalPaintRegion> {
        let terminal = engine.visible_terminal(id)?;
        let focus = super::focusing::surface_focus::TerminalFocusPaint::of(
            super::focusing::surface_focus::bed_focused(key_focus, id, &engine.live.occupancy),
            || terminal.should_suppress_cursor_during_output(),
        );
        let display = self.display(engine, id)?;
        self.frames.borrow_mut().insert(id, display.frame.clone());
        Some(TerminalPaintRegion {
            id,
            rect,
            display,
            focus,
        })
    }

    pub(crate) fn retain_drawn_frames(&self, regions: &[TerminalPaintRegion]) {
        self.frames
            .borrow_mut()
            .retain(|sid, _| regions.iter().any(|region| region.id == *sid));
    }

    pub fn get(&self, engine: &EngineRead<'_>, surface_id: u32) -> TerminalViewport {
        self.positions
            .get(&surface_id)
            .map_or(TerminalViewport::LIVE, |entry| {
                if engine.live.occupancy.is_hard_occupied(surface_id) {
                    entry.readonly
                } else {
                    entry.local
                }
            })
    }
    pub fn update(
        &mut self,
        engine: &EngineRead<'_>,
        surface_id: u32,
        apply: impl FnOnce(&mut TerminalViewport, ContentCut),
    ) {
        let Some(terminal) = engine.visible_terminal(surface_id) else {
            return;
        };
        let entry = self.positions.entry(surface_id).or_default();
        let viewport = if engine.live.occupancy.is_hard_occupied(surface_id) {
            &mut entry.readonly
        } else {
            &mut entry.local
        };
        let current = *viewport;
        terminal.with_view(&current, |view| apply(viewport, view.cut()));
    }
    pub fn remove(&mut self, surface_id: u32) {
        self.positions.remove(&surface_id);
        self.frames.get_mut().remove(&surface_id);
    }
    pub fn retain(&mut self, engine: &CoreState) {
        self.positions.retain(|id, _| engine.has_surface(*id));
        self.frames
            .get_mut()
            .retain(|id, _| engine.has_surface(*id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_windows_keep_anchors_and_retire_surface_entries() {
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let sid = state.focused_surface_id(&engine).unwrap();
        let mut terminal = tasty_terminal::Terminal::new_detached(20, 3);
        terminal.feed_bytes(b"zero\r\none\r\ntwo\r\nthree\r\nfour");
        engine.runtime.terminals.insert(sid, terminal, None);
        let second_window = TerminalViewports::default();
        state
            .terminal_views
            .update(&engine.read(), sid, |viewport, cut| {
                viewport.scroll_up(cut, 1)
            });
        engine
            .find_terminal_by_id_mut(sid)
            .unwrap()
            .feed_bytes(b"\r\nfive");
        let cut = engine.find_terminal_by_id(sid).unwrap().content_cut();
        assert_eq!(
            state
                .terminal_views
                .get(&engine.read(), sid)
                .resolve(cut)
                .top_row,
            1
        );
        assert_eq!(
            second_window
                .get(&engine.read(), sid)
                .resolve(cut)
                .scroll_offset(),
            0
        );
        state
            .terminal_views
            .positions
            .insert(u32::MAX, SurfaceViewports::default());
        state.reconcile_presentation(&engine);
        assert!(!state.terminal_views.positions.contains_key(&u32::MAX));
        state.release_surface_views(sid);
        assert!(state.terminal_views.positions.is_empty());
    }
}
