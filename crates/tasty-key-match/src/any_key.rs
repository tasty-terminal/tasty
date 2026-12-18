//! 키 하나를 설정이 보낼 값으로 적는 규칙(KeyRecorder). 앱의 녹화와 갤러리의 녹화가 같은 winit 사건을
//! [`record_any_key`] 에 넘긴다.
//!
//! 값은 눌린 수식키를 ctrl·alt·extra·shift 순서로 적고 키 이름을 붙여 `+` 로 잇는다. alt·extra 은 하단 수식키 열의
//! 위치로 정한다([`token_axes_for`](crate::token_axes_for)). 키 이름은 물리 키로 정해(IME·Option 변환에 영향받지 않는다)
//! 단축키 녹화와 같은 이름을 쓴다. 문장부호는 물리 키 이름(`minus`, `=`, `,`, `'` …)이다. 물리 키 이름이 없으면
//! 논리 이름 키, 그다음 논리 문자 하나를 소문자로 쓴다(정본 `KeyRecorder.jsx` 의 문자 폴백).

use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

/// 단축키 녹화와 키 하나 녹화가 쓰는 물리 키 이름. 이름이 없는 키는 `None` 이다.
pub fn key_code_token(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::KeyA => "a",
        KeyCode::KeyB => "b",
        KeyCode::KeyC => "c",
        KeyCode::KeyD => "d",
        KeyCode::KeyE => "e",
        KeyCode::KeyF => "f",
        KeyCode::KeyG => "g",
        KeyCode::KeyH => "h",
        KeyCode::KeyI => "i",
        KeyCode::KeyJ => "j",
        KeyCode::KeyK => "k",
        KeyCode::KeyL => "l",
        KeyCode::KeyM => "m",
        KeyCode::KeyN => "n",
        KeyCode::KeyO => "o",
        KeyCode::KeyP => "p",
        KeyCode::KeyQ => "q",
        KeyCode::KeyR => "r",
        KeyCode::KeyS => "s",
        KeyCode::KeyT => "t",
        KeyCode::KeyU => "u",
        KeyCode::KeyV => "v",
        KeyCode::KeyW => "w",
        KeyCode::KeyX => "x",
        KeyCode::KeyY => "y",
        KeyCode::KeyZ => "z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Escape => "escape",
        KeyCode::Tab => "tab",
        KeyCode::Space => "space",
        KeyCode::Enter => "enter",
        KeyCode::Backspace => "backspace",
        KeyCode::Delete => "delete",
        KeyCode::Insert => "insert",
        KeyCode::Home => "home",
        KeyCode::End => "end",
        KeyCode::PageUp => "pageup",
        KeyCode::PageDown => "pagedown",
        KeyCode::ArrowUp => "up",
        KeyCode::ArrowDown => "down",
        KeyCode::ArrowLeft => "left",
        KeyCode::ArrowRight => "right",
        KeyCode::F1 => "f1",
        KeyCode::F2 => "f2",
        KeyCode::F3 => "f3",
        KeyCode::F4 => "f4",
        KeyCode::F5 => "f5",
        KeyCode::F6 => "f6",
        KeyCode::F7 => "f7",
        KeyCode::F8 => "f8",
        KeyCode::F9 => "f9",
        KeyCode::F10 => "f10",
        KeyCode::F11 => "f11",
        KeyCode::F12 => "f12",
        KeyCode::F13 => "f13",
        KeyCode::F14 => "f14",
        KeyCode::F15 => "f15",
        KeyCode::F16 => "f16",
        KeyCode::F17 => "f17",
        KeyCode::F18 => "f18",
        KeyCode::F19 => "f19",
        KeyCode::F20 => "f20",
        KeyCode::F21 => "f21",
        KeyCode::F22 => "f22",
        KeyCode::F23 => "f23",
        KeyCode::F24 => "f24",
        KeyCode::Minus => "minus",
        KeyCode::Equal => "=",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backslash => "\\",
        KeyCode::Backquote => "`",
        KeyCode::Slash => "/",
        _ => return None,
    })
}

/// Translate a recorder token back to the physical key using the recorder's table.
pub fn recorded_physical_key(token: &str) -> PhysicalKey {
    const CODES: &[KeyCode] = &[
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Escape,
        KeyCode::Tab,
        KeyCode::Space,
        KeyCode::Enter,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::ArrowUp,
        KeyCode::ArrowDown,
        KeyCode::ArrowLeft,
        KeyCode::ArrowRight,
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
        KeyCode::F13,
        KeyCode::F14,
        KeyCode::F15,
        KeyCode::F16,
        KeyCode::F17,
        KeyCode::F18,
        KeyCode::F19,
        KeyCode::F20,
        KeyCode::F21,
        KeyCode::F22,
        KeyCode::F23,
        KeyCode::F24,
        KeyCode::Minus,
        KeyCode::Equal,
        KeyCode::Comma,
        KeyCode::Period,
        KeyCode::Semicolon,
        KeyCode::Quote,
        KeyCode::BracketLeft,
        KeyCode::BracketRight,
        KeyCode::Backslash,
        KeyCode::Backquote,
        KeyCode::Slash,
    ];
    CODES
        .iter()
        .find(|&&c| key_code_token(c) == Some(token))
        .copied()
        .map(PhysicalKey::Code)
        .unwrap_or(PhysicalKey::Unidentified(
            winit::keyboard::NativeKeyCode::Unidentified,
        ))
}

/// 물리 키 이름이 없을 때 쓰는 논리 이름 키의 이름.
pub fn named_key_token(key: NamedKey) -> Option<&'static str> {
    Some(match key {
        NamedKey::Escape => "escape",
        NamedKey::Tab => "tab",
        NamedKey::Space => "space",
        NamedKey::Enter => "enter",
        NamedKey::Backspace => "backspace",
        NamedKey::Delete => "delete",
        NamedKey::Insert => "insert",
        NamedKey::Home => "home",
        NamedKey::End => "end",
        NamedKey::PageUp => "pageup",
        NamedKey::PageDown => "pagedown",
        NamedKey::ArrowUp => "up",
        NamedKey::ArrowDown => "down",
        NamedKey::ArrowLeft => "left",
        NamedKey::ArrowRight => "right",
        NamedKey::F1 => "f1",
        NamedKey::F2 => "f2",
        NamedKey::F3 => "f3",
        NamedKey::F4 => "f4",
        NamedKey::F5 => "f5",
        NamedKey::F6 => "f6",
        NamedKey::F7 => "f7",
        NamedKey::F8 => "f8",
        NamedKey::F9 => "f9",
        NamedKey::F10 => "f10",
        NamedKey::F11 => "f11",
        NamedKey::F12 => "f12",
        NamedKey::F13 => "f13",
        NamedKey::F14 => "f14",
        NamedKey::F15 => "f15",
        NamedKey::F16 => "f16",
        NamedKey::F17 => "f17",
        NamedKey::F18 => "f18",
        NamedKey::F19 => "f19",
        NamedKey::F20 => "f20",
        NamedKey::F21 => "f21",
        NamedKey::F22 => "f22",
        NamedKey::F23 => "f23",
        NamedKey::F24 => "f24",
        _ => return None,
    })
}

/// 수식키만 누른 사건인지. 수식키만 누르면 녹화가 계속 기다린다.
fn is_modifier_only(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::Fn
                | NamedKey::FnLock
                | NamedKey::CapsLock
                | NamedKey::NumLock
                | NamedKey::ScrollLock
                | NamedKey::Symbol
                | NamedKey::SymbolLock
        )
    )
}

/// 눌린 수식키와 키 이름으로 키 하나의 값을 만든다. `macos` 는 창의 OS 다(macOS Command 가 alt, Option 이 extra).
fn any_key_value(mods: ModifiersState, macos: bool, key: &str) -> String {
    let (alt, extra) = crate::token_axes_for(mods, macos);
    any_key_value_parts(mods.control_key(), alt, extra, mods.shift_key(), key)
}

fn any_key_value_parts(ctrl: bool, alt: bool, extra: bool, shift: bool, key: &str) -> String {
    let mut parts = Vec::new();
    for (held, name) in [
        (ctrl, "ctrl"),
        (alt, "alt"),
        (extra, "extra"),
        (shift, "shift"),
    ] {
        if held {
            parts.push(name);
        }
    }
    parts.push(key);
    parts.join("+")
}

/// 키 사건 하나의 키 이름. 물리 키 이름([`key_code_token`]), 논리 이름 키([`named_key_token`]), 논리 문자 하나의
/// 소문자 순서로 찾는다. 문자는 출력되는 글자 하나이고 바인딩 파서가 그 글자를 키 하나로 다시 읽을 때만 쓴다.
/// 이름이 없으면 `None` 이다(녹화는 계속 기다린다).
fn any_key_name(physical: &PhysicalKey, logical: &Key) -> Option<String> {
    if let PhysicalKey::Code(code) = physical
        && let Some(name) = key_code_token(*code)
    {
        return Some(name.to_string());
    }
    match logical {
        Key::Named(named) => named_key_token(*named).map(str::to_string),
        Key::Character(text) => character_token(text),
        _ => None,
    }
}

/// 논리 문자 하나의 키 이름. 제어 문자·공백·여러 글자와, 소문자로 바꾼 글자를 파서가 키 하나로 읽지 못하면 `None` 이다.
fn character_token(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() || ch.is_control() || ch.is_whitespace() {
        return None;
    }
    let lower = ch.to_lowercase().collect::<String>();
    let reads_back = crate::parse_binding(&lower).is_some_and(|p| p.key == lower);
    (reads_back && crate::binding_key_recognized(&lower)).then_some(lower)
}

/// 녹화 중 받은 winit 키 사건 하나의 값. 뗌, 눌러 둔 키의 반복, 수식키만 누름, 이름 없는 키는 `None` 이고 녹화는 계속
/// 기다린다. `mods` 는 그 사건 순간의 수식키 상태, `macos` 는 창의 OS 다(macOS Command 가 alt, Option 이 extra).
/// 앱의 설정 화면과 갤러리 예제가 같은 사건을 이 함수에 넘긴다.
pub fn record_any_key(
    physical: &PhysicalKey,
    logical: &Key,
    pressed: bool,
    repeat: bool,
    mods: ModifiersState,
    macos: bool,
) -> Option<String> {
    if !pressed || repeat || is_modifier_only(logical) {
        return None;
    }
    let name = any_key_name(physical, logical)?;
    Some(any_key_value(mods, macos, &name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 키 하나 녹화의 값 표. 수식키 순서, macOS 의 Command(alt)·Option(extra), 다른 OS 의 Alt·Win/Super,
    /// 물리 키 이름으로 적는 문장부호(Quote 포함), 수식키 없는 키와 Escape·Tab·Enter, 물리 키 이름이 없는 키의 논리
    /// 문자 폴백(Num Lock 이 켜진 키패드 1). 각 행은 실제 사건처럼 물리·논리 키를 함께 [`record_any_key`] 에 넘긴다.
    /// 값은 바인딩 파서로 다시 읽어 같은 수식키 축과 같은 키가 되는지 확인한다(M6b 의 왕복 시험을 대신하지 않는다).
    #[test]
    fn capture_any_key_token_table() {
        let none = ModifiersState::empty();
        let all = ModifiersState::CONTROL
            .union(ModifiersState::ALT)
            .union(ModifiersState::SUPER)
            .union(ModifiersState::SHIFT);
        let ch = |c: &str| Key::Character(c.into());
        let named = Key::Named;
        let rows: [(ModifiersState, bool, KeyCode, Key, &str, &str); 27] = [
            (none, false, KeyCode::KeyQ, ch("q"), "q", "q"),
            (
                none,
                false,
                KeyCode::Escape,
                named(NamedKey::Escape),
                "escape",
                "escape",
            ),
            (
                none,
                false,
                KeyCode::Tab,
                named(NamedKey::Tab),
                "tab",
                "tab",
            ),
            (
                none,
                false,
                KeyCode::Enter,
                named(NamedKey::Enter),
                "enter",
                "enter",
            ),
            (none, false, KeyCode::F5, named(NamedKey::F5), "f5", "f5"),
            // Ctrl+C 의 논리 키는 플랫폼에 따라 제어 문자다. 물리 키로 c 가 된다.
            (
                ModifiersState::CONTROL,
                false,
                KeyCode::KeyC,
                ch("\u{3}"),
                "ctrl+c",
                "c",
            ),
            (
                ModifiersState::ALT,
                false,
                KeyCode::KeyC,
                ch("c"),
                "alt+c",
                "c",
            ),
            (
                ModifiersState::SUPER,
                false,
                KeyCode::KeyK,
                ch("k"),
                "extra+k",
                "k",
            ),
            // macOS Cmd+C 는 alt+c 다.
            (
                ModifiersState::SUPER,
                true,
                KeyCode::KeyC,
                ch("c"),
                "alt+c",
                "c",
            ),
            (
                ModifiersState::ALT,
                true,
                KeyCode::Slash,
                ch("÷"),
                "extra+/",
                "/",
            ),
            (
                ModifiersState::SHIFT,
                false,
                KeyCode::Equal,
                ch("+"),
                "shift+=",
                "=",
            ),
            (
                all,
                false,
                KeyCode::KeyK,
                ch("k"),
                "ctrl+alt+extra+shift+k",
                "k",
            ),
            (
                all,
                true,
                KeyCode::Escape,
                named(NamedKey::Escape),
                "ctrl+alt+extra+shift+escape",
                "escape",
            ),
            (none, false, KeyCode::Minus, ch("-"), "minus", "minus"),
            (none, false, KeyCode::Equal, ch("="), "=", "="),
            (none, false, KeyCode::Comma, ch(","), ",", ","),
            (none, false, KeyCode::Period, ch("."), ".", "."),
            (none, false, KeyCode::Semicolon, ch(";"), ";", ";"),
            (none, false, KeyCode::Quote, ch("'"), "'", "'"),
            (
                ModifiersState::SHIFT,
                false,
                KeyCode::Quote,
                ch("\""),
                "shift+'",
                "'",
            ),
            (none, false, KeyCode::BracketLeft, ch("["), "[", "["),
            (none, false, KeyCode::BracketRight, ch("]"), "]", "]"),
            (none, false, KeyCode::Backslash, ch("\\"), "\\", "\\"),
            (none, false, KeyCode::Backquote, ch("`"), "`", "`"),
            (none, false, KeyCode::Slash, ch("/"), "/", "/"),
            (
                none,
                false,
                KeyCode::Space,
                named(NamedKey::Space),
                "space",
                "space",
            ),
            // 물리 표에 없는 키패드 1(Num Lock 켜짐)은 논리 문자 1 이다.
            (none, false, KeyCode::Numpad1, ch("1"), "1", "1"),
        ];
        for (mods, macos, code, logical, want, key) in rows {
            let got = record_any_key(&PhysicalKey::Code(code), &logical, true, false, mods, macos);
            assert_eq!(
                got.as_deref(),
                Some(want),
                "{mods:?} macos={macos} {code:?}"
            );
            assert!(crate::binding_key_recognized(want), "{want}");
            let parsed = crate::parse_binding(want).unwrap();
            let (alt, extra) = crate::token_axes_for(mods, macos);
            assert_eq!(
                (
                    parsed.ctrl,
                    parsed.alt,
                    parsed.extra,
                    parsed.shift,
                    parsed.key
                ),
                (mods.control_key(), alt, extra, mods.shift_key(), key),
                "{want}"
            );
        }

        // 기다리는 사건: 뗌, 반복, 수식키만, 이름 없는 키, 파서가 키 하나로 읽지 못하는 글자.
        let q = PhysicalKey::Code(KeyCode::KeyQ);
        assert_eq!(
            record_any_key(&q, &ch("q"), false, false, none, false),
            None
        );
        assert_eq!(record_any_key(&q, &ch("q"), true, true, none, false), None);
        let shift = PhysicalKey::Code(KeyCode::ShiftLeft);
        assert_eq!(
            record_any_key(
                &shift,
                &named(NamedKey::Shift),
                true,
                false,
                ModifiersState::SHIFT,
                false
            ),
            None
        );
        let unknown = PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified);
        assert_eq!(
            record_any_key(
                &unknown,
                &named(NamedKey::AudioVolumeUp),
                true,
                false,
                none,
                false
            ),
            None
        );
        // İ 의 소문자는 두 글자(i + 결합 점)라 파서가 키 하나로 읽지 못한다.
        assert_eq!(
            record_any_key(&unknown, &ch("İ"), true, false, none, false),
            None
        );
        assert_eq!(
            record_any_key(&unknown, &ch("ab"), true, false, none, false),
            None
        );
        // 물리 키가 없는 글자 하나는 소문자로 적는다.
        assert_eq!(
            record_any_key(&unknown, &ch("É"), true, false, none, false).as_deref(),
            Some("é")
        );
        assert_eq!(named_key_token(NamedKey::Escape), Some("escape"));
        assert!(is_modifier_only(&Key::Named(NamedKey::Super)));
        assert!(!is_modifier_only(&Key::Named(NamedKey::Escape)));
    }
}
