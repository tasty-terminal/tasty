//! Main terminal presentation and the actions a native window performs after egui has
//! received an event. Events are moved from winit; this boundary has no channel or clock.
use crate::{double_tap::DoubleTapDetector, selection::TerminalSelection};
use std::path::PathBuf;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::ModifiersState;

pub struct ImePreeditState {
    pub text: String,
    pub cursor: Option<(usize, usize)>,
    pub anchor: tasty_selection::SelectionPoint,
    pub surface_id: u32,
}

#[derive(Default)]
pub struct MainView {
    pub selection: TerminalSelection,
    pub double_tap: DoubleTapDetector,
    pub ime_preedit: Option<ImePreeditState>,
    pub ime_active: bool,
    pub ime_cursor_advance: usize,
    pub ime_advance_base: (usize, usize),
}

pub enum MainInput {
    Focus(bool),
    Occluded(bool),
    FollowOverlay,
    Modifiers(ModifiersState),
    Key(KeyEvent),
    Ime(Ime),
    MovePointer(PhysicalPosition<f64>),
    LeavePointer,
    Button(ElementState, MouseButton),
    Wheel(MouseScrollDelta),
    HoverFile(PathBuf),
    CancelHoverFile,
    DropFile(PathBuf),
}

impl MainView {
    pub fn after_egui(&mut self, event: WindowEvent, os_resize_press: bool) -> Option<MainInput> {
        Some(match event {
            WindowEvent::Focused(focused) => {
                self.double_tap.reset();
                MainInput::Focus(focused)
            }
            WindowEvent::Occluded(value) => MainInput::Occluded(value),
            WindowEvent::Moved(_) => MainInput::FollowOverlay,
            WindowEvent::ModifiersChanged(modifiers) => MainInput::Modifiers(modifiers.state()),
            WindowEvent::KeyboardInput { event, .. } => MainInput::Key(event),
            WindowEvent::Ime(ime) => MainInput::Ime(ime),
            WindowEvent::CursorMoved { position, .. } => MainInput::MovePointer(position),
            WindowEvent::CursorLeft { .. } => MainInput::LeavePointer,
            WindowEvent::MouseInput { state, button, .. } if !os_resize_press => {
                MainInput::Button(state, button)
            }
            WindowEvent::MouseWheel { delta, .. } => MainInput::Wheel(delta),
            WindowEvent::HoveredFile(path) => MainInput::HoverFile(path),
            WindowEvent::HoveredFileCancelled => MainInput::CancelHoverFile,
            WindowEvent::DroppedFile(path) => MainInput::DropFile(path),
            _ => return None,
        })
    }
}

impl MainView {
    pub fn update_preedit(
        &mut self,
        anchor: Option<(u32, tasty_selection::SelectionPoint)>,
        text: String,
        cursor: Option<(usize, usize)>,
    ) {
        self.ime_preedit = anchor.map(|(surface_id, anchor)| ImePreeditState {
            surface_id,
            anchor,
            text,
            cursor,
        });
    }
    pub fn commit_text(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        if self.ime_cursor_advance == 0
            && let Some(cursor) = cursor
        {
            self.ime_advance_base = cursor;
        }
        self.ime_cursor_advance += text
            .chars()
            .map(tasty_cell_width::unicode_width)
            .sum::<usize>();
        self.ime_preedit = None;
    }
    pub fn echo_anchor(&mut self, col: usize, row: usize, cols: usize) -> (usize, usize) {
        if self.ime_cursor_advance > 0 {
            let (base_col, base_row) = self.ime_advance_base;
            let echoed = compute_raw_advance(col, row, base_col, base_row, cols);
            self.ime_cursor_advance = self.ime_cursor_advance.saturating_sub(echoed);
            self.ime_advance_base = (col, row);
        }
        advanced_anchor(col, row, cols, self.ime_cursor_advance)
    }
}
fn compute_raw_advance(
    col: usize,
    row: usize,
    base_col: usize,
    base_row: usize,
    cols: usize,
) -> usize {
    if row > base_row {
        (row - base_row) * cols + col.saturating_sub(base_col)
    } else {
        col.saturating_sub(base_col)
    }
}

fn advanced_anchor(col: usize, row: usize, cols: usize, advance: usize) -> (usize, usize) {
    let adjusted_col = col + advance;
    if cols > 0 && adjusted_col >= cols {
        (adjusted_col % cols, row + adjusted_col / cols)
    } else {
        (adjusted_col, row)
    }
}
