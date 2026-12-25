//! 사용자가 누르지 않은 키(서브 이벤트의 "키 보내기")를 새로 만들어 이 WebView에 넣는다.
//!
//! 위젯에 바로 넣으므로 X 포커스와 GTK 포커스를 바꾸지 않는다. 시각이 0이고 `send_event`가 켜진 사건이라 누름은
//! `KeyReplay::send`의 표지로, 뗌은 `send_event`로 host 판정을 건너뛴다(`key_press`).

use gtk::gdk;
use gtk::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk::prelude::*;
use tasty_view::key_input::KeyInput;
use winit::keyboard::{Key, ModifiersState};
use winit::platform::scancode::PhysicalKeyExtScancode;

use super::gdk_keyval_to_winit_key;

/// GDK 키 사건에 넣을 값.
#[derive(Debug, PartialEq, Eq)]
struct EventKey {
    keyval: u32,
    keycode: u16,
    state: gdk::ModifierType,
}

/// 이름 있는 키의 keyval. `gdk_keyval_to_winit_key`의 역이며 숫자패드 keyval은 쓰지 않는다.
fn named_keyval(key: &Key) -> Option<u32> {
    std::iter::once(0x20)
        .chain(0xFF08..0xFF80)
        .chain(0xFFBE..=0xFFFF)
        .find(|&v| gdk_keyval_to_winit_key(v.into()).as_ref() == Some(key))
}

fn event_key(key: &KeyInput) -> Option<EventKey> {
    let keycode = u16::try_from(key.physical.to_scancode()?.checked_add(8)?).ok()?;
    let keyval = match &key.logical {
        Key::Character(s) => *gdk::keys::Key::from_unicode(s.chars().next()?),
        named => named_keyval(named)?,
    };
    let mut state = gdk::ModifierType::empty();
    for (held, mask) in [
        (ModifiersState::CONTROL, gdk::ModifierType::CONTROL_MASK),
        (ModifiersState::SHIFT, gdk::ModifierType::SHIFT_MASK),
        (ModifiersState::ALT, gdk::ModifierType::MOD1_MASK),
        (ModifiersState::SUPER, gdk::ModifierType::SUPER_MASK),
    ] {
        if key.modifiers.contains(held) {
            state |= mask;
        }
    }
    Some(EventKey {
        keyval,
        keycode,
        state,
    })
}

fn new_event(window: &gdk::Window, press: bool, key: &EventKey) -> Option<gdk::Event> {
    let mut event = gdk::Event::new(if press {
        gdk::EventType::KeyPress
    } else {
        gdk::EventType::KeyRelease
    });
    // SAFETY: event는 바로 위에서 GDK_KEY_PRESS·GDK_KEY_RELEASE로 만들어 key 필드가 유효하다. 창 참조는 GDK가 사건을
    // 해제할 때 놓는다. 나머지 필드는 0으로 초기화돼 있다.
    unsafe {
        let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
        let fields = &mut (*raw).key;
        fields.window = window.to_glib_full();
        fields.send_event = 1;
        fields.time = 0;
        fields.state = key.state.bits();
        fields.keyval = key.keyval;
        fields.hardware_keycode = key.keycode;
    }
    let keyboard = window.display().default_seat()?.keyboard()?;
    event.set_device(Some(&keyboard));
    Some(event)
}

impl super::PlatformWebView {
    /// 키 하나의 누름과 뗌을 페이지에 넣는다. host 판정을 거치지 않고 포커스를 바꾸지 않는다. 숨은 WebView이거나
    /// 사건으로 만들 수 없는 키면 넣지 않고 false다.
    pub fn send_key(&self, key: &KeyInput) -> bool {
        self.assert_origin_thread();
        if !self.is_visible() {
            return false;
        }
        let (Some(window), Some(key)) = (self.webview.window(), event_key(key)) else {
            return false;
        };
        let (Some(down), Some(up)) = (
            new_event(&window, true, &key),
            new_event(&window, false, &key),
        ) else {
            return false;
        };
        self.key_replay
            .send(&self.webview, (key.keyval, key.keycode), &down, &up);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(token: &str) -> EventKey {
        event_key(&KeyInput::recorded(token, false).expect(token)).expect(token)
    }

    /// 이름 있는 키와 글자를 X11 keycode와 숫자패드가 아닌 keyval로 옮기고 수식키를 싣는다.
    #[test]
    fn recorded_keys_become_gdk_values() {
        let none = gdk::ModifierType::empty();
        for (token, keyval, keycode, state) in [
            ("pagedown", 0xFF56, 117, none),
            ("pageup", 0xFF55, 112, none),
            ("home", 0xFF50, 110, none),
            ("enter", 0xFF0D, 36, none),
            ("delete", 0xFFFF, 119, none),
            ("f5", 0xFFC2, 71, none),
            ("shift+space", 0x20, 65, gdk::ModifierType::SHIFT_MASK),
            ("ctrl+f", 0x66, 41, gdk::ModifierType::CONTROL_MASK),
            ("alt+j", 0x6A, 44, gdk::ModifierType::MOD1_MASK),
        ] {
            let want = EventKey {
                keyval,
                keycode,
                state,
            };
            assert_eq!(made(token), want, "{token}");
        }
    }
}
