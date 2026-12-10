use super::KeyCapture;

pub fn capture_winit_key_combo(
    event: &winit::event::KeyEvent,
    modifiers: winit::keyboard::ModifiersState,
) -> KeyCapture {
    use winit::event::ElementState;
    use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

    if event.state != ElementState::Pressed {
        return KeyCapture::None;
    }

    // Escape → clear
    if event.logical_key == Key::Named(NamedKey::Escape) {
        return KeyCapture::Clear;
    }

    // modifier-only 키는 무시
    if let Key::Named(n) = &event.logical_key
        && matches!(
            n,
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
    {
        return KeyCapture::None;
    }

    // 물리 키에서 키 이름 결정 (IME/Option 변환에 영향받지 않도록)
    let key_name =
        physical_key_to_name(&event.physical_key).or_else(|| named_key_to_name(&event.logical_key));
    let Some(key_name) = key_name else {
        return KeyCapture::None;
    };

    // modifier 없는 타이핑 키는 단축키로 등록 불가
    let is_typing_key = matches!(
        event.physical_key,
        PhysicalKey::Code(
            KeyCode::KeyA
                | KeyCode::KeyB
                | KeyCode::KeyC
                | KeyCode::KeyD
                | KeyCode::KeyE
                | KeyCode::KeyF
                | KeyCode::KeyG
                | KeyCode::KeyH
                | KeyCode::KeyI
                | KeyCode::KeyJ
                | KeyCode::KeyK
                | KeyCode::KeyL
                | KeyCode::KeyM
                | KeyCode::KeyN
                | KeyCode::KeyO
                | KeyCode::KeyP
                | KeyCode::KeyQ
                | KeyCode::KeyR
                | KeyCode::KeyS
                | KeyCode::KeyT
                | KeyCode::KeyU
                | KeyCode::KeyV
                | KeyCode::KeyW
                | KeyCode::KeyX
                | KeyCode::KeyY
                | KeyCode::KeyZ
                | KeyCode::Digit0
                | KeyCode::Digit1
                | KeyCode::Digit2
                | KeyCode::Digit3
                | KeyCode::Digit4
                | KeyCode::Digit5
                | KeyCode::Digit6
                | KeyCode::Digit7
                | KeyCode::Digit8
                | KeyCode::Digit9
                | KeyCode::Space
                | KeyCode::Minus
                | KeyCode::Equal
        )
    );
    combo_decision(modifiers, key_name, is_typing_key)
}

/// 눌린 수식키와 키 이름으로 녹화 결과를 정한다. alt·option 은 키 위치로 정한다
/// (macOS Command·Option, 다른 OS Alt·Win/Super).
fn combo_decision(
    modifiers: winit::keyboard::ModifiersState,
    key_name: &str,
    is_typing_key: bool,
) -> KeyCapture {
    let mut parts = Vec::new();
    if modifiers.control_key() {
        parts.push("ctrl");
    }
    let (alt, option) = tasty_key_match::token_axes(modifiers);
    if alt {
        parts.push("alt");
    }
    if option {
        parts.push("option");
    }
    if modifiers.shift_key() {
        parts.push("shift");
    }
    if is_typing_key && parts.is_empty() {
        return KeyCapture::None;
    }

    parts.push(key_name);
    KeyCapture::Combo(parts.join("+"))
}

/// 수식키 없이 단일 키를 녹화한다. Escape는 비우기이며 release와 수식키는 무시한다.
/// 눌린 수식키는 버리고 문자만 저장하는 대신 입력 전체를 거절한다.
pub fn capture_bare_key(
    event: &winit::event::KeyEvent,
    modifiers: winit::keyboard::ModifiersState,
) -> KeyCapture {
    use winit::event::ElementState;
    use winit::keyboard::{Key, NamedKey};

    if event.state != ElementState::Pressed {
        return KeyCapture::None;
    }

    let is_escape = event.logical_key == Key::Named(NamedKey::Escape);
    let is_modifier_only = matches!(
        &event.logical_key,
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
    );
    let key_name =
        physical_key_to_name(&event.physical_key).or_else(|| named_key_to_name(&event.logical_key));

    bare_key_decision(is_escape, is_modifier_only, modifiers, key_name)
}

/// KeyEvent에서 추출한 값으로 단일 키 녹화 결과를 결정한다.
fn bare_key_decision(
    is_escape: bool,
    is_modifier_only: bool,
    modifiers: winit::keyboard::ModifiersState,
    key_name: Option<&'static str>,
) -> KeyCapture {
    if is_escape {
        return KeyCapture::Clear;
    }
    if is_modifier_only {
        return KeyCapture::None;
    }
    // modifier 가 하나라도 눌려 있으면 무효 — 순수 키 입력만 유효.
    if modifiers.control_key()
        || modifiers.alt_key()
        || modifiers.shift_key()
        || modifiers.super_key()
    {
        return KeyCapture::None;
    }
    match key_name {
        Some(name) => KeyCapture::Combo(name.to_string()),
        None => KeyCapture::None,
    }
}

/// 키 하나를 설정이 보낼 값으로 녹화한다(KeyRecorder). 단축키 녹화와 달리 수식키 없는 키, Escape·Tab·Enter 도
/// 키로 받는다. 값은 수식키를 ctrl·alt·option·shift 순서로 적고 키를 붙인다. alt·option 은 `macos` 로 고른
/// 창의 OS 위치로 정한다(macOS Command 가 alt, Option 이 option). 키 이름과 값 규칙은 갤러리의 녹화와 함께
/// `tasty_key_match::record_any_key`(값 표 시험 `capture_any_key_token_table`)에 있다.
/// 뗌·눌러 둔 키의 반복·수식키만 누름·이름 없는 키는 `None` 이고 녹화는 계속 기다린다.
#[expect(
    dead_code,
    reason = "the Sub events subtab records the key it sends with this capture and is not wired yet"
)]
pub fn capture_any_key(
    event: &winit::event::KeyEvent,
    modifiers: winit::keyboard::ModifiersState,
    macos: bool,
) -> Option<String> {
    tasty_key_match::record_any_key(
        &event.physical_key,
        &event.logical_key,
        event.state == winit::event::ElementState::Pressed,
        event.repeat,
        modifiers,
        macos,
    )
}

/// 물리 키 이름(IME/Option 변환에 영향받지 않는다). 표는 키 하나 녹화와 함께 `tasty_key_match` 에 있다.
fn physical_key_to_name(physical: &winit::keyboard::PhysicalKey) -> Option<&'static str> {
    match physical {
        winit::keyboard::PhysicalKey::Code(code) => tasty_key_match::key_code_token(*code),
        _ => None,
    }
}

/// 물리 키 이름이 없을 때 쓰는 논리 이름 키의 이름.
fn named_key_to_name(key: &winit::keyboard::Key) -> Option<&'static str> {
    match key {
        winit::keyboard::Key::Named(named) => tasty_key_match::named_key_token(*named),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KeyCapture, bare_key_decision, combo_decision, named_key_to_name, physical_key_to_name,
    };
    use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

    /// 녹화가 F1~F24 전부를 물리 키·논리 키 두 경로 모두 `f<n>` 으로 저장하고, 그 이름을 매칭 규칙이 받는다.
    /// macOS 의 F21~F24 는 논리 키가 이름 키로 오지 않아 물리 표에만 의존하므로 표의 줄마다 확인한다.
    #[test]
    fn function_keys_up_to_f24_record_as_recognized_names() {
        let keys = [
            (KeyCode::F1, NamedKey::F1),
            (KeyCode::F2, NamedKey::F2),
            (KeyCode::F3, NamedKey::F3),
            (KeyCode::F4, NamedKey::F4),
            (KeyCode::F5, NamedKey::F5),
            (KeyCode::F6, NamedKey::F6),
            (KeyCode::F7, NamedKey::F7),
            (KeyCode::F8, NamedKey::F8),
            (KeyCode::F9, NamedKey::F9),
            (KeyCode::F10, NamedKey::F10),
            (KeyCode::F11, NamedKey::F11),
            (KeyCode::F12, NamedKey::F12),
            (KeyCode::F13, NamedKey::F13),
            (KeyCode::F14, NamedKey::F14),
            (KeyCode::F15, NamedKey::F15),
            (KeyCode::F16, NamedKey::F16),
            (KeyCode::F17, NamedKey::F17),
            (KeyCode::F18, NamedKey::F18),
            (KeyCode::F19, NamedKey::F19),
            (KeyCode::F20, NamedKey::F20),
            (KeyCode::F21, NamedKey::F21),
            (KeyCode::F22, NamedKey::F22),
            (KeyCode::F23, NamedKey::F23),
            (KeyCode::F24, NamedKey::F24),
        ];
        for (n, (code, named)) in (1..).zip(keys) {
            let expected = format!("f{n}");
            let physical = physical_key_to_name(&PhysicalKey::Code(code));
            let logical = named_key_to_name(&Key::Named(named));
            assert_eq!(physical, Some(expected.as_str()), "{code:?}");
            assert_eq!(logical, Some(expected.as_str()), "{named:?}");
            assert!(
                tasty_key_match::binding_key_recognized(&expected),
                "{expected}"
            );
        }
        assert_eq!(physical_key_to_name(&PhysicalKey::Code(KeyCode::F25)), None);
        assert_eq!(named_key_to_name(&Key::Named(NamedKey::F25)), None);
    }

    /// 비-macOS 에서 Win·Super+K 는 `option+k` 로 녹화되고, 녹화한 문자열이 같은 입력에 맞는다.
    /// macOS 는 Option 이 `option`, Command 가 `alt` 그대로다.
    #[test]
    fn the_option_position_key_records_as_option() {
        let (option_key, alt_key) = if cfg!(target_os = "macos") {
            (ModifiersState::ALT, ModifiersState::SUPER)
        } else {
            (ModifiersState::SUPER, ModifiersState::ALT)
        };
        let recorded = combo_decision(option_key, "k", true);
        assert_eq!(recorded, KeyCapture::Combo("option+k".into()));
        assert_eq!(
            combo_decision(alt_key, "k", true),
            KeyCapture::Combo("alt+k".into())
        );
        assert_eq!(
            combo_decision(option_key | ModifiersState::CONTROL, "k", true),
            KeyCapture::Combo("ctrl+option+k".into())
        );
        let KeyCapture::Combo(binding) = recorded else {
            unreachable!()
        };
        assert!(tasty_key_match::matches_binding(
            &binding,
            &Key::Character("k".into()),
            option_key
        ));
        assert_eq!(
            combo_decision(ModifiersState::empty(), "k", true),
            KeyCapture::None
        );
    }

    #[test]
    fn capture_bare_key_rejects_when_modifier_held() {
        // ctrl 이 눌린 상태에서 'q' 키 입력은 무효(대기 유지) — 순수 키만 유효.
        let result = bare_key_decision(false, false, ModifiersState::CONTROL, Some("q"));
        assert_eq!(result, KeyCapture::None);

        // alt / shift / super 도 동일하게 거부.
        assert_eq!(
            bare_key_decision(false, false, ModifiersState::ALT, Some("q")),
            KeyCapture::None
        );
        assert_eq!(
            bare_key_decision(false, false, ModifiersState::SHIFT, Some("q")),
            KeyCapture::None
        );
        assert_eq!(
            bare_key_decision(false, false, ModifiersState::SUPER, Some("q")),
            KeyCapture::None
        );
    }

    #[test]
    fn capture_bare_key_accepts_plain_key() {
        // modifier 없이 'q' 입력 → raw 키 이름만(콤보 접두사 없음).
        let result = bare_key_decision(false, false, ModifiersState::empty(), Some("q"));
        assert_eq!(result, KeyCapture::Combo("q".to_string()));
    }

    #[test]
    fn capture_bare_key_escape_clears() {
        assert_eq!(
            bare_key_decision(true, false, ModifiersState::empty(), None),
            KeyCapture::Clear
        );
    }

    #[test]
    fn capture_bare_key_modifier_only_waits() {
        // modifier-only 키(Ctrl 단독) 는 무효 — 대기 유지.
        assert_eq!(
            bare_key_decision(false, true, ModifiersState::CONTROL, None),
            KeyCapture::None
        );
    }
}
