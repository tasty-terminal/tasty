//! Hands window events to egui-winit the way Tasty does: the events it adds are brought back to
//! egui-winit 0.31's with [`tasty_key_match::egui_events`], so the clipboard combos with Shift
//! still cut, copy and paste.
use tasty_key_match::egui_events::{is_unused_window_event, settle_window_event};
use winit::event::WindowEvent;
use winit::window::Window;

/// Hands `event` to egui-winit and settles the events it adds.
pub fn feed(
    state: &mut egui_winit::State,
    window: &Window,
    event: &WindowEvent,
) -> egui_winit::EventResponse {
    if is_unused_window_event(event) {
        return egui_winit::EventResponse {
            consumed: false,
            repaint: false,
        };
    }
    let from = state.egui_input().events.len();
    let response = state.on_window_event(window, event);
    settle_added(state, from, event);
    response
}

/// Settles the events from `from` on, which egui-winit added for `event`.
fn settle_added(state: &mut egui_winit::State, from: usize, event: &WindowEvent) {
    let mut events = std::mem::take(&mut state.egui_input_mut().events);
    settle_window_event(&mut events, from, event, || state.clipboard_text());
    state.egui_input_mut().events = events;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use winit::raw_window_handle::DisplayHandle;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// egui-winit 0.37 makes no clipboard command for Cmd/Ctrl+Shift+X/C/V. They reach egui as
    /// keys unless the gallery settles them as Tasty does.
    #[test]
    fn the_clipboard_combos_with_shift_still_cut_copy_and_paste() {
        let ctx = tasty_egui_theme::new_context();
        // A display handle that needs no window or event loop.
        let display = DisplayHandle::web();
        let mut state =
            egui_winit::State::new(ctx, egui::ViewportId::ROOT, &display, None, None, None);
        let shift_command = Modifiers::COMMAND | Modifiers::SHIFT;
        let before = key(Key::A, Modifiers::NONE);
        state.egui_input_mut().events = vec![
            before.clone(),
            key(Key::X, shift_command),
            key(Key::C, shift_command),
            key(Key::V, shift_command),
            key(Key::A, shift_command),
        ];
        settle_added(&mut state, 1, &WindowEvent::Focused(true));
        let events = &state.egui_input().events;
        assert_eq!(events[..3], [before, Event::Cut, Event::Copy]);
        // A paste carries the clipboard text, or nothing when the clipboard holds no text.
        let rest = &events[3..];
        assert_eq!(rest.last(), Some(&key(Key::A, shift_command)));
        assert!(
            rest.len() == 1 || matches!(rest[0], Event::Paste(_)),
            "{rest:?}"
        );
    }
}
