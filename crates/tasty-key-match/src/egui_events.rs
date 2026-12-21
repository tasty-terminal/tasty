//! What egui-winit 0.37 puts in egui's input for a window event, brought back to what 0.31 put there.
//! Popups, shortcuts and egui-mesh plugins judge keys on those events. Everything egui-winit adds
//! goes through [`settle_window_event`], called right after it handled the event. Tasty and the
//! gallery share it.
use egui::{Event, Key, Modifiers};

/// Keys egui did not know in 0.31. A press of one of them made no key event. Modifier keys pressed
/// alone are among them, and they would count as a pressed key in every popup.
#[rustfmt::skip]
pub fn is_unused_key(key: Key) -> bool {
    matches!(
        key,
        Key::BrowserBack | Key::BrowserForward | Key::BrowserRefresh | Key::BrowserSearch
            | Key::BrowserHome | Key::BrowserFavorites | Key::BrowserStop
            | Key::MediaPlayPause | Key::MediaTrackNext | Key::MediaTrackPrevious | Key::MediaStop
            | Key::AudioVolumeMute | Key::AudioVolumeDown | Key::AudioVolumeUp
            | Key::LaunchMail | Key::LaunchApp1 | Key::LaunchApp2
            | Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight
            | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
            | Key::IntlBackslash
            | Key::CapsLock | Key::NumLock | Key::ScrollLock | Key::PrintScreen | Key::Pause | Key::Menu
            | Key::Fn | Key::Eject | Key::Help | Key::Power | Key::Sleep | Key::Clear
    )
}

// The three judgments of egui-winit 0.31.1 by the same names. 0.37 asks for the command key alone,
// so Ctrl+Shift+V would no longer paste.
pub fn is_cut_command(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Cut
        || (modifiers.command && key == Key::X)
        || (cfg!(target_os = "windows") && modifiers.shift && key == Key::Delete)
}

pub fn is_copy_command(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Copy
        || (modifiers.command && key == Key::C)
        || (cfg!(target_os = "windows") && modifiers.ctrl && key == Key::Insert)
}

pub fn is_paste_command(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Paste
        || (modifiers.command && key == Key::V)
        || (cfg!(target_os = "windows") && modifiers.shift && key == Key::Insert)
}

/// egui-winit 0.31 ignored these gestures. The caller does not hand them to egui-winit.
pub fn is_unused_window_event(event: &winit::event::WindowEvent) -> bool {
    use winit::event::WindowEvent;
    matches!(
        event,
        WindowEvent::RotationGesture { .. } | WindowEvent::PanGesture { .. }
    )
}

/// Settles the events from `from` on, which egui-winit added for one window event. `key_has_text`
/// is false for a key event without text: 0.37 makes one up from the key's name.
fn settle(
    events: &mut Vec<Event>,
    from: usize,
    key_has_text: bool,
    mut clipboard: impl FnMut() -> Option<String>,
) {
    let added = events.split_off(from);
    events.extend(added.into_iter().filter_map(|event| match event {
        Event::Key {
            key,
            physical_key,
            pressed,
            repeat,
            modifiers,
        } => {
            // 0.31 fell back to the physical key when it did not know the logical one.
            let physical_key = physical_key.filter(|key| !is_unused_key(*key));
            let key = Some(key)
                .filter(|key| !is_unused_key(*key))
                .or(physical_key)?;
            if pressed && is_cut_command(modifiers, key) {
                return Some(Event::Cut);
            }
            if pressed && is_copy_command(modifiers, key) {
                return Some(Event::Copy);
            }
            if pressed && is_paste_command(modifiers, key) {
                return clipboard()
                    .map(|text| text.replace("\r\n", "\n"))
                    .filter(|text| !text.is_empty())
                    .map(Event::Paste);
            }
            Some(Event::Key {
                key,
                physical_key,
                pressed,
                repeat,
                modifiers,
            })
        }
        Event::Text(_) if !key_has_text => None,
        // An image on the clipboard pastes nothing into a text field.
        Event::PasteImage(_) => None,
        // With a known phase egui stops smoothing large steps and drops what is left at the end.
        Event::MouseWheel {
            unit,
            delta,
            modifiers,
            ..
        } => Some(Event::MouseWheel {
            unit,
            delta,
            modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }),
        event => Some(event),
    }));
}

/// Settles the events from `from` on, which egui-winit added for `event`, the window event it just
/// handled. `clipboard` reads the text a restored paste carries.
pub fn settle_window_event(
    events: &mut Vec<Event>,
    from: usize,
    event: &winit::event::WindowEvent,
    clipboard: impl FnMut() -> Option<String>,
) {
    use winit::event::WindowEvent;
    let key_has_text =
        !matches!(event, WindowEvent::KeyboardInput { event, .. } if event.text.is_none());
    settle(events, from, key_has_text, clipboard);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn settled(events: Vec<Event>, key_has_text: bool) -> Vec<Event> {
        let mut queue = vec![key(Key::ShiftLeft, true, Modifiers::NONE)];
        queue.extend(events);
        settle(&mut queue, 1, key_has_text, || Some("a\r\nb".into()));
        assert_eq!(
            queue.remove(0),
            key(Key::ShiftLeft, true, Modifiers::NONE),
            "events queued before stay"
        );
        queue
    }

    #[test]
    fn a_modifier_key_alone_is_not_a_key_press() {
        for k in [Key::ShiftLeft, Key::AltRight, Key::SuperLeft, Key::CapsLock] {
            let events = vec![
                key(k, true, Modifiers::SHIFT),
                key(k, false, Modifiers::NONE),
            ];
            assert_eq!(settled(events, true), vec![]);
        }
        let plain = key(Key::A, true, Modifiers::NONE);
        assert_eq!(settled(vec![plain.clone()], true), vec![plain]);
    }

    #[test]
    fn clipboard_keys_with_shift_still_edit() {
        let held = Modifiers::COMMAND | Modifiers::SHIFT;
        let got = |k| settled(vec![key(k, true, held)], true);
        assert_eq!(got(Key::X), vec![Event::Cut]);
        assert_eq!(got(Key::C), vec![Event::Copy]);
        assert_eq!(got(Key::V), vec![Event::Paste("a\nb".into())]);
        let released = key(Key::V, false, held);
        assert_eq!(settled(vec![released.clone()], true), vec![released]);
    }

    #[test]
    fn text_made_up_from_the_key_name_is_dropped() {
        let text = Event::Text(" ".into());
        assert_eq!(settled(vec![text.clone()], false), vec![]);
        assert_eq!(settled(vec![text.clone()], true), vec![text]);
    }

    /// The last step of a touchpad scroll carries the end phase, with which egui 0.37 throws the
    /// rest of the scroll away.
    #[test]
    fn the_wheel_phase_does_not_reach_egui() {
        let step = |phase, source| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -30.0),
            modifiers: Modifiers::NONE,
            phase,
            source,
        };
        let got = settled(
            vec![step(
                egui::TouchPhase::End,
                egui::MouseWheelSource::Trackpad,
            )],
            true,
        );
        let want = step(egui::TouchPhase::Move, egui::MouseWheelSource::Unknown);
        assert_eq!(got, vec![want]);
    }
}
