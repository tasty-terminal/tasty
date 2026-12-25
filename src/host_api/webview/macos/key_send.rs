//! 사용자가 누르지 않은 키(서브 이벤트의 "키 보내기")를 새로 만들어 이 WKWebView에 넣는다.
//!
//! WebKit은 페이지가 처리하지 않은 key-down을 같은 `NSEvent` 객체로 `NSApp sendEvent:`에 다시 보낸다. AppKit은 그
//! 이벤트를 이벤트의 창이 아니라 key window로 보내므로, 그대로 두면 이 창이 비활성일 때 다른 Tasty 창에 글자가
//! 입력되거나 단축키가 실행된다. 그래서 만든 이벤트를 기억했다가 로컬 이벤트 모니터가 그 객체를 버린다.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{Message, msg_send};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSView};
use objc2_foundation::{NSPoint, NSProcessInfo, NSString};
use tasty_view::key_input::KeyInput;
use winit::keyboard::{Key, ModifiersState};
use winit::platform::scancode::PhysicalKeyExtScancode;

use super::KeyWebView;
use super::keyboard::ns_chars_to_winit_key;

/// 기억하는 이벤트 수. 페이지가 멈춰 반송이 늦어도 그동안 보낸 키를 덮을 만큼 둔다. 객체를 쥐고 있는 동안에는
/// 주소가 다시 쓰이지 않으므로 다른 이벤트를 잘못 버리지 않는다.
const SENT_LIMIT: usize = 64;

#[derive(Default)]
struct Sent {
    events: VecDeque<Retained<NSEvent>>,
    /// 처음 보낼 때 달고 프로세스가 끝날 때까지 둔다.
    monitor: Option<Retained<AnyObject>>,
}

thread_local! {
    static SENT: RefCell<Sent> = RefCell::default();
}

fn is_sent(event: &NSEvent) -> bool {
    SENT.with_borrow(|sent| sent.events.iter().any(|e| std::ptr::eq(&**e, event)))
}

/// 이벤트를 넘기기 전에 기억한다. 모니터를 달지 못하면 false다.
fn remember(event: &NSEvent) -> bool {
    SENT.with_borrow_mut(|sent| {
        if sent.monitor.is_none() {
            let handler = RcBlock::new(|ptr: NonNull<NSEvent>| {
                // SAFETY: AppKit이 콜백 동안 유효한 이벤트를 넘긴다. 같은 포인터를 돌려주면 원래대로 처리된다.
                if is_sent(unsafe { ptr.as_ref() }) {
                    std::ptr::null_mut()
                } else {
                    ptr.as_ptr()
                }
            });
            // SAFETY: 블록은 받은 이벤트나 null을 돌려준다. AppKit이 블록을 복사해 쥔다.
            sent.monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                    NSEventMask::KeyDown | NSEventMask::KeyUp,
                    &handler,
                )
            };
        }
        sent.events.push_back(event.retain());
        if sent.events.len() > SENT_LIMIT {
            sent.events.pop_front();
        }
        sent.monitor.is_some()
    })
}

/// `NSEvent`에 넣을 값.
#[derive(Debug, PartialEq, Eq)]
struct EventKey {
    code: u16,
    chars: String,
    plain: String,
    flags: NSEventModifierFlags,
}

/// AppKit이 이름 있는 키에 쓰는 문자. `ns_chars_to_winit_key`의 역이다.
fn named_char(key: &Key) -> Option<char> {
    [0x0D, 0x09, 0x7F, 0x1B, 0x20]
        .into_iter()
        .chain(0xF700..=0xF72D)
        .filter_map(char::from_u32)
        .find(|c| ns_chars_to_winit_key(&c.to_string()).as_ref() == Some(key))
}

fn event_key(key: &KeyInput) -> Option<EventKey> {
    let code = u16::try_from(key.physical.to_scancode()?).ok()?;
    let mut flags = NSEventModifierFlags::empty();
    for (held, flag) in [
        (ModifiersState::CONTROL, NSEventModifierFlags::Control),
        (ModifiersState::SHIFT, NSEventModifierFlags::Shift),
        (ModifiersState::ALT, NSEventModifierFlags::Option),
        (ModifiersState::SUPER, NSEventModifierFlags::Command),
    ] {
        if key.modifiers.contains(held) {
            flags |= flag;
        }
    }
    let plain = match &key.logical {
        Key::Character(s) => s.to_string(),
        named => {
            let c = named_char(named)?;
            if ('\u{F700}'..='\u{F72D}').contains(&c) {
                flags |= NSEventModifierFlags::Function;
            }
            if ('\u{F700}'..='\u{F703}').contains(&c) {
                flags |= NSEventModifierFlags::NumericPad;
            }
            c.to_string()
        }
    };
    let chars = match plain.chars().next() {
        Some(c) if key.modifiers.control_key() && c.is_ascii_alphabetic() => {
            char::from(c.to_ascii_lowercase() as u8 & 0x1f).to_string()
        }
        _ => plain.clone(),
    };
    Some(EventKey {
        code,
        chars,
        plain,
        flags,
    })
}

impl KeyWebView {
    fn new_key_event(&self, kind: NSEventType, key: &EventKey) -> Option<Retained<NSEvent>> {
        let window = self.window()?;
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::new(0.0, 0.0),
            key.flags,
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            &NSString::from_str(&key.chars),
            &NSString::from_str(&key.plain),
            false,
            key.code,
        )
    }
}

impl super::PlatformWebView {
    /// 키 하나의 누름과 뗌을 페이지에 넣는다. host 판정과 창·first responder는 거치거나 바꾸지 않는다. 숨은 뷰이거나
    /// 이벤트로 만들 수 없는 키면 넣지 않고 false다.
    pub fn send_key(&self, key: &KeyInput) -> bool {
        let view: &NSView = &self.webview;
        if view.isHiddenOrHasHiddenAncestor() {
            return false;
        }
        let Some(key) = event_key(key) else {
            return false;
        };
        let (Some(down), Some(up)) = (
            self.webview.new_key_event(NSEventType::KeyDown, &key),
            self.webview.new_key_event(NSEventType::KeyUp, &key),
        ) else {
            return false;
        };
        // 반송을 막지 못하면 다른 창에 입력될 수 있어 보내지 않는다.
        if !remember(&down) || !remember(&up) {
            tracing::warn!("webview: no event monitor; the key was not sent to the page");
            return false;
        }
        self.webview.send_key_pair(&down, &up);
        true
    }
}

impl KeyWebView {
    fn send_key_pair(&self, down: &NSEvent, up: &NSEvent) {
        // SAFETY: main thread AppKit. 이 뷰의 super 구현에 넘겨 host 판정을 건너뛴다.
        let (): () = unsafe { msg_send![super(self), keyDown: down] };
        // SAFETY: 위와 같다.
        let (): () = unsafe { msg_send![super(self), keyUp: up] };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(token: &str) -> EventKey {
        event_key(&KeyInput::recorded(token, true).expect(token)).expect(token)
    }

    /// 이름 있는 키는 AppKit 문자와 keyCode로, 수식키는 플래그로 옮긴다. Ctrl+글자는 제어 문자를 함께 싣는다.
    #[test]
    fn recorded_keys_become_appkit_values() {
        let page = made("pagedown");
        assert_eq!((page.code, page.chars.as_str()), (121, "\u{F72D}"));
        assert_eq!(page.flags, NSEventModifierFlags::Function);
        let down = made("down");
        assert_eq!(down.code, 125);
        assert!(down.flags.contains(NSEventModifierFlags::NumericPad));
        let find = made("ctrl+f");
        assert_eq!((find.chars.as_str(), find.plain.as_str()), ("\u{6}", "f"));
        assert_eq!(find.flags, NSEventModifierFlags::Control);
        let space = made("shift+space");
        assert_eq!((space.code, space.chars.as_str()), (49, " "));
        assert_eq!(space.flags, NSEventModifierFlags::Shift);
    }
}
