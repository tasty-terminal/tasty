//! 사용자가 누르지 않은 키(서브 이벤트의 "키 보내기")를 새로 만들어 이 WebView2에 넣는다.
//!
//! 창 메시지는 포커스 창으로만 가므로 DevTools `Input.dispatchKeyEvent`로 합성한다. 반송 표지는 다시 넘긴 키와 같다
//! (`key_replay`).

use tasty_view::key_input::KeyInput;
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
use winit::keyboard::{Key, NamedKey};
use winit::platform::scancode::PhysicalKeyExtScancode;

use super::key_replay::CdpKey;
use super::keyboard::vk_to_winit_key;

/// 이름 있는 키는 변환표의 역, 글자 키는 지금 배열에서 그 물리 키가 내는 VK다.
fn virtual_key(key: &KeyInput) -> Option<u32> {
    if let Key::Named(_) = key.logical {
        return (0x08..=0x87).find(|&vk| vk_to_winit_key(vk).as_ref() == Some(&key.logical));
    }
    let scan = key.physical.to_scancode()?;
    // SAFETY: 배열 표를 읽기만 하는 조회다.
    let vk = unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) };
    (vk != 0).then_some(vk)
}

/// 누름이 넣을 글자. Ctrl·Alt·Win 조합과 Tab은 글자를 만들지 않는다.
fn typed_text(key: &KeyInput) -> Option<String> {
    let mods = key.modifiers;
    if mods.control_key() || mods.alt_key() || mods.super_key() {
        return None;
    }
    (key.logical != Key::Named(NamedKey::Tab))
        .then(|| key.text.as_ref().map(ToString::to_string))
        .flatten()
}

fn cdp_key(key: &KeyInput, vk: u32, up: bool) -> CdpKey {
    // 녹화한 글자는 이미 Shift를 적용한 값이라 배열 문자로 그대로 넘긴다.
    let made = CdpKey::new(
        up,
        vk,
        &key.logical,
        Some(&key.logical),
        &key.physical,
        key.modifiers,
        false,
    );
    if up {
        made
    } else {
        made.with_text(typed_text(key))
    }
}

impl super::PlatformWebView {
    /// 키 하나의 누름과 뗌을 페이지에 넣는다. host 판정을 거치지 않고 포커스를 바꾸지 않는다. 숨은 WebView이거나 VK를
    /// 정할 수 없는 키면 넣지 않고 false다.
    pub fn send_key(&self, key: &KeyInput) -> bool {
        // SAFETY: self.hwnd는 self 수명 동안 유효하다.
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return false;
        }
        let Some(vk) = virtual_key(key) else {
            return false;
        };
        self.key_replay.send(cdp_key(key, vk, false));
        self.key_replay.send(cdp_key(key, vk, true));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(token: &str, up: bool) -> serde_json::Value {
        let key = KeyInput::recorded(token, false).expect(token);
        let vk = virtual_key(&key).expect(token);
        serde_json::from_str(&cdp_key(&key, vk, up).params()).expect("json")
    }

    /// 글자가 없는 키는 `rawKeyDown`, 글자 키는 글자를 실은 `keyDown`이다. 뗌과 Ctrl 조합에는 글자가 없다.
    #[test]
    fn recorded_keys_become_devtools_keys() {
        let page = params("pagedown", false);
        assert_eq!(page["type"], "rawKeyDown");
        assert_eq!(page["windowsVirtualKeyCode"], 0x22);
        assert_eq!(page["key"], "PageDown");
        let space = params("shift+space", false);
        assert_eq!(space["type"], "keyDown");
        assert_eq!(space["text"], " ");
        assert_eq!(space["modifiers"], 8);
        assert!(params("space", true).get("text").is_none());
        let find = params("ctrl+f", false);
        assert_eq!(find["type"], "rawKeyDown");
        assert_eq!(find["code"], "KeyF");
        assert!(find.get("text").is_none());
    }
}
