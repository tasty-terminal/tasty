//! Main window key encoding and viewport actions for the terminal receiving a native press.
use winit::keyboard::{Key, ModifiersState, NamedKey};

pub enum KeyPayload {
    Bytes(Vec<u8>),
    Text(String),
}

/// `decide_key_to_terminal` 의 입력 — 현재 focused terminal 의 read-only 상태.
/// UI 가 sequence 결정에 필요한 정보만 추출. terminal mut borrow 불필요.
pub struct KeyboardReadState {
    pub shift_enter_newline: bool,
    pub app_cursor: bool,
    pub is_alt_screen: bool,
    pub scroll_offset: usize,
    pub rows: usize,
    /// macOS "Option as Meta" 설정 값. 호출부가 cfg 분기로 채운다(비-macOS=false).
    /// 켜져 있으면 Option(Alt)+문자가 `ESC` + base 문자 Meta 시퀀스로 인코딩된다.
    pub option_as_meta: bool,
    /// 입력을 읽는 PTY가 Windows 콘솔(ConPTY)이다. mirror는 클라이언트가 아니라 서버 OS를 따른다.
    pub win32_console: bool,
}

/// 키 처리 뒤 호출자가 적용할 터미널 스크롤 동작. PTY 전송과 별도로 처리한다.
pub enum KeyboardScrollAction {
    None,
    ScrollUp(usize),
    ScrollDown(usize),
    ScrollToBottom,
}

/// `decide_key_to_terminal` 의 반환. PTY input 은 `payloads` 로 Intent 큐잉,
/// 터미널 자체 mutate 는 `scroll_action` 으로 호출자가 처리.
pub struct KeyboardSendOutcome {
    pub payloads: Vec<KeyPayload>,
    pub scroll_action: KeyboardScrollAction,
    pub dirty: bool,
    pub sent: bool,
}

/// 키를 PTY 전송 데이터와 스크롤 동작으로 변환한다. 실제 반영은 호출자가 한다.
pub fn decide_key_to_terminal(
    state: KeyboardReadState,
    key: &Key,
    text: &Option<winit::keyboard::SmolStr>,
    modifiers: ModifiersState,
) -> KeyboardSendOutcome {
    let mut payloads: Vec<KeyPayload> = Vec::new();
    let mut scroll_action = KeyboardScrollAction::None;
    let mut dirty = false;
    let mut sent = false;

    let is_scrollback_key = !state.is_alt_screen
        && matches!(
            key.as_ref(),
            Key::Named(NamedKey::PageUp) | Key::Named(NamedKey::PageDown)
        );

    let push_bytes = |payloads: &mut Vec<KeyPayload>, bytes: &[u8]| {
        payloads.push(KeyPayload::Bytes(bytes.to_vec()));
    };

    match key.as_ref() {
        Key::Named(NamedKey::Enter) => {
            if modifiers == ModifiersState::SHIFT && state.shift_enter_newline {
                push_bytes(&mut payloads, b"\n");
            } else if modifiers.shift_key() {
                if state.win32_console {
                    push_bytes(&mut payloads, &win32_key_press(13, 13, modifiers));
                } else {
                    // Unix PTYs pass CSI-u through to the application.
                    // Kitty keyboard protocol: CSI 13 ; 2 u (Shift+Enter)
                    push_bytes(&mut payloads, b"\x1b[13;2u");
                }
            } else {
                push_bytes(&mut payloads, b"\r");
            }
            sent = true;
        }
        Key::Named(NamedKey::Backspace) => {
            push_bytes(&mut payloads, b"\x7f");
            sent = true;
        }
        Key::Named(NamedKey::Tab) => {
            if modifiers.shift_key() {
                push_bytes(&mut payloads, b"\x1b[Z");
            } else {
                push_bytes(&mut payloads, b"\t");
            }
            sent = true;
        }
        Key::Named(NamedKey::Escape) => {
            push_bytes(&mut payloads, b"\x1b");
            sent = true;
        }
        Key::Named(
            arrow @ (NamedKey::ArrowUp
            | NamedKey::ArrowDown
            | NamedKey::ArrowRight
            | NamedKey::ArrowLeft),
        ) => {
            let suffix = match arrow {
                NamedKey::ArrowUp => 'A',
                NamedKey::ArrowDown => 'B',
                NamedKey::ArrowRight => 'C',
                NamedKey::ArrowLeft => 'D',
                _ => unreachable!(),
            };
            // xterm cursor modifiers: 1 + Shift + 2*Alt + 4*Control.
            // Use physical Alt (Option on macOS), not the host binding's
            // `alt` token (Command on macOS). Super keeps its old behavior.
            // Option-as-Meta only affects characters, not cursor keys.
            let parameter = 1
                + u8::from(modifiers.shift_key())
                + 2 * u8::from(modifiers.alt_key())
                + 4 * u8::from(modifiers.control_key());
            let sequence = if parameter == 1 {
                let prefix = if state.app_cursor { 'O' } else { '[' };
                format!("\x1b{prefix}{suffix}")
            } else {
                // Modified arrows use CSI even in application cursor mode.
                format!("\x1b[1;{parameter}{suffix}")
            };
            push_bytes(&mut payloads, sequence.as_bytes());
            sent = true;
        }
        Key::Named(NamedKey::Home) => {
            push_bytes(&mut payloads, b"\x1b[H");
            sent = true;
        }
        Key::Named(NamedKey::End) => {
            push_bytes(&mut payloads, b"\x1b[F");
            sent = true;
        }
        Key::Named(NamedKey::PageUp) => {
            if state.is_alt_screen {
                push_bytes(&mut payloads, b"\x1b[5~");
                sent = true;
            } else {
                scroll_action = KeyboardScrollAction::ScrollUp(state.rows);
                dirty = true;
            }
        }
        Key::Named(NamedKey::PageDown) => {
            if state.is_alt_screen {
                push_bytes(&mut payloads, b"\x1b[6~");
                sent = true;
            } else {
                scroll_action = KeyboardScrollAction::ScrollDown(state.rows);
                dirty = true;
            }
        }
        Key::Named(NamedKey::Insert) => {
            push_bytes(&mut payloads, b"\x1b[2~");
            sent = true;
        }
        Key::Named(NamedKey::Delete) => {
            push_bytes(&mut payloads, b"\x1b[3~");
            sent = true;
        }
        Key::Named(NamedKey::F1) => {
            push_bytes(&mut payloads, b"\x1bOP");
            sent = true;
        }
        Key::Named(NamedKey::F2) => {
            push_bytes(&mut payloads, b"\x1bOQ");
            sent = true;
        }
        Key::Named(NamedKey::F3) => {
            push_bytes(&mut payloads, b"\x1bOR");
            sent = true;
        }
        Key::Named(NamedKey::F4) => {
            push_bytes(&mut payloads, b"\x1bOS");
            sent = true;
        }
        Key::Named(NamedKey::F5) => {
            push_bytes(&mut payloads, b"\x1b[15~");
            sent = true;
        }
        Key::Named(NamedKey::F6) => {
            push_bytes(&mut payloads, b"\x1b[17~");
            sent = true;
        }
        Key::Named(NamedKey::F7) => {
            push_bytes(&mut payloads, b"\x1b[18~");
            sent = true;
        }
        Key::Named(NamedKey::F8) => {
            push_bytes(&mut payloads, b"\x1b[19~");
            sent = true;
        }
        Key::Named(NamedKey::F9) => {
            push_bytes(&mut payloads, b"\x1b[20~");
            sent = true;
        }
        Key::Named(NamedKey::F10) => {
            push_bytes(&mut payloads, b"\x1b[21~");
            sent = true;
        }
        Key::Named(NamedKey::F11) => {
            push_bytes(&mut payloads, b"\x1b[23~");
            sent = true;
        }
        Key::Named(NamedKey::F12) => {
            push_bytes(&mut payloads, b"\x1b[24~");
            sent = true;
        }
        _ => {
            // Ctrl+letter → send control character (0x01-0x1A)
            if modifiers.control_key()
                && !modifiers.alt_key()
                && let Key::Character(c) = key
                && let Some(ch) = c.chars().next()
                && ch.is_ascii_alphabetic()
            {
                let ctrl_char = (ch.to_ascii_lowercase() as u8) - b'a' + 1;
                if state.win32_console && ctrl_char == b'\n' {
                    // ConPTY decodes bare LF as Ctrl+Enter (VK_RETURN), not
                    // Ctrl+J. Native console readers need the original VK_J.
                    push_bytes(&mut payloads, &win32_key_press(b'J', ctrl_char, modifiers));
                } else {
                    push_bytes(&mut payloads, &[ctrl_char]);
                }
                sent = true;
                return KeyboardSendOutcome {
                    payloads,
                    scroll_action,
                    dirty,
                    sent,
                };
            }
            // Option as Meta는 조합된 문자 대신 물리 키의 US 문자를 사용한다.
            if state.option_as_meta
                && modifiers.alt_key()
                && !modifiers.control_key()
                && !modifiers.super_key()
                && let Key::Character(c) = key
                && let Some(ch) = c.chars().next()
            {
                let mut buf = vec![0x1b_u8];
                let mut utf8 = [0u8; 4];
                buf.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
                push_bytes(&mut payloads, &buf);
                sent = true;
                // text 분기로 내려가 특수문자가 중복 전송되지 않도록 early return.
                return KeyboardSendOutcome {
                    payloads,
                    scroll_action,
                    dirty,
                    sent,
                };
            }
            if let Some(text) = text {
                let s = text.as_str();
                if !s.is_empty() {
                    payloads.push(KeyPayload::Text(s.to_string()));
                    sent = true;
                }
            }
        }
    }
    // Scroll to bottom only when actual content was sent to the terminal,
    // not on modifier-only keypresses (Ctrl, Cmd, Shift, Alt).
    // PageUp/PageDown (scrollback) 의 scroll_action 을 덮어쓰지 않도록 None 일 때만.
    if sent
        && !is_scrollback_key
        && state.scroll_offset > 0
        && matches!(scroll_action, KeyboardScrollAction::None)
    {
        scroll_action = KeyboardScrollAction::ScrollToBottom;
        dirty = true;
    }

    KeyboardSendOutcome {
        payloads,
        scroll_action,
        dirty,
        sent,
    }
}

/// IME 억제). 억제 조건: 빈 문자열 / 제어·사설영역 문자(Delete 의 `\u{f728}` 등) /
/// command modifier 동반(Ctrl+key 는 문자 삽입 아님) / IME 조합 중 non-ASCII(조합 결과는
/// IME `Commit` 으로 도착하므로 중복 방지 — ASCII 숫자·기호는 조합을 안 거쳐 통과).
pub fn should_forward_text(text: &str, is_cmd: bool, ime_active: bool) -> bool {
    if text.is_empty() || is_cmd {
        return false;
    }
    // IME 조합 중 non-ASCII 는 Commit 으로 도착하므로 여기선 억제.
    if ime_active && !text.is_ascii() {
        return false;
    }
    text.chars().all(is_printable_char)
}

/// egui-winit `is_printable_char` 미러 — ASCII 제어문자와 유니코드 사설 사용 영역
/// (일부 플랫폼이 Delete/기능키를 이 영역 문자로 보냄)을 비인쇄로 걸러낸다.
fn is_printable_char(chr: char) -> bool {
    let is_in_private_use_area = ('\u{e000}'..='\u{f8ff}').contains(&chr)
        || ('\u{f0000}'..='\u{ffffd}').contains(&chr)
        || ('\u{100000}'..='\u{10fffd}').contains(&chr);
    !is_in_private_use_area && !chr.is_ascii_control()
}

/// ConPTY's win32-input sequence: VK;scan;Unicode;down;control-state;repeat.
/// CSI-u is swallowed by ConPTY, whereas this encoding preserves modified
/// Enter and Ctrl+J for native ReadConsoleInput consumers. Emit a balanced pair
/// because the terminal forwarding path only receives pressed winit events.
/// The target PTY decides this, not the build OS: a mirror forwards to its server.
fn win32_key_press(virtual_key: u8, character: u8, modifiers: ModifiersState) -> Vec<u8> {
    // Win32 KEY_EVENT_RECORD flags: LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED,
    // SHIFT_PRESSED. Winit's aggregate modifiers do not retain left/right.
    let control_state = (u8::from(modifiers.alt_key()) * 2)
        | (u8::from(modifiers.control_key()) * 8)
        | (u8::from(modifiers.shift_key()) * 16);
    format!(
        "\x1b[{virtual_key};0;{character};1;{control_state};1_\x1b[{virtual_key};0;{character};0;{control_state};1_"
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read_state(option_as_meta: bool) -> KeyboardReadState {
        KeyboardReadState {
            shift_enter_newline: false,
            app_cursor: false,
            is_alt_screen: false,
            scroll_offset: 0,
            rows: 24,
            option_as_meta,
            win32_console: false,
        }
    }

    /// payload 들을 평탄화해 바이트 열로 모은다(Bytes/Text 모두 UTF-8 바이트로).
    fn collect_bytes(payloads: &[KeyPayload]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in payloads {
            match p {
                KeyPayload::Bytes(b) => out.extend_from_slice(b),
                KeyPayload::Text(s) => out.extend_from_slice(s.as_bytes()),
            }
        }
        out
    }

    #[test]
    fn newline_rule_only_changes_unmodified_shift_enter() {
        for (key, modifiers, expected) in [
            (Key::Named(NamedKey::Enter), ModifiersState::SHIFT, b'\n'),
            (Key::Named(NamedKey::Enter), ModifiersState::empty(), b'\r'),
            (Key::Character("c".into()), ModifiersState::CONTROL, 3),
        ] {
            let mut state = read_state(false);
            state.shift_enter_newline = true;
            let out = decide_key_to_terminal(state, &key, &None, modifiers);
            assert_eq!(collect_bytes(&out.payloads), [expected]);
        }
        let mut state = read_state(false);
        state.shift_enter_newline = true;
        let modifiers = ModifiersState::SHIFT | ModifiersState::CONTROL;
        let out = decide_key_to_terminal(state, &Key::Named(NamedKey::Enter), &None, modifiers);
        assert_ne!(collect_bytes(&out.payloads), b"\n");
    }

    #[test]
    fn newline_keys_preserve_enter_and_other_control_characters() {
        let cases = [
            (Key::Named(NamedKey::Enter), ModifiersState::empty(), b'\r'),
            (Key::Character("m".into()), ModifiersState::CONTROL, b'\r'),
            (Key::Character("i".into()), ModifiersState::CONTROL, b'\t'),
            (Key::Character("c".into()), ModifiersState::CONTROL, 3),
        ];
        for (key, modifiers, expected) in cases {
            let out = decide_key_to_terminal(read_state(false), &key, &None, modifiers);
            assert_eq!(collect_bytes(&out.payloads), [expected]);
            assert!(out.sent);
        }
    }

    #[test]
    fn newline_keys_follow_the_target_console_encoding() {
        // The target PTY decides, not the build OS: a Windows client attached to a
        // Linux server must send VT bytes, and the reverse must send win32-input.
        let cases = [
            (Key::Named(NamedKey::Enter), ModifiersState::SHIFT),
            (Key::Character("j".into()), ModifiersState::CONTROL),
        ];
        let win32: [&[u8]; 2] = [
            b"\x1b[13;0;13;1;16;1_\x1b[13;0;13;0;16;1_",
            b"\x1b[74;0;10;1;8;1_\x1b[74;0;10;0;8;1_",
        ];
        let vt: [&[u8]; 2] = [b"\x1b[13;2u", b"\n"];
        for (win32_console, expected) in [(true, win32), (false, vt)] {
            for ((key, modifiers), expected) in cases.clone().into_iter().zip(expected) {
                let mut state = read_state(false);
                state.scroll_offset = 12;
                state.win32_console = win32_console;
                let out = decide_key_to_terminal(state, &key, &Some("ignored".into()), modifiers);
                assert_eq!(
                    collect_bytes(&out.payloads),
                    expected,
                    "win32={win32_console}"
                );
                assert_eq!(out.payloads.len(), 1);
                assert!(out.sent);
            }
        }
    }

    #[test]
    fn newline_rule_wins_over_the_console_encoding() {
        let mut state = read_state(false);
        state.win32_console = true;
        state.shift_enter_newline = true;
        let out = decide_key_to_terminal(
            state,
            &Key::Named(NamedKey::Enter),
            &None,
            ModifiersState::SHIFT,
        );
        assert_eq!(collect_bytes(&out.payloads), b"\n");
    }

    // Independent xterm PC-style cursor-key table: modifier parameter 2..8.
    // https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-PC-Style-Function-Keys
    #[test]
    fn arrow_modifiers_follow_xterm_in_both_cursor_modes() {
        let cases = [
            (ModifiersState::SHIFT, "2"),
            (ModifiersState::ALT, "3"),
            (ModifiersState::SHIFT | ModifiersState::ALT, "4"),
            (ModifiersState::CONTROL, "5"),
            (ModifiersState::SHIFT | ModifiersState::CONTROL, "6"),
            (ModifiersState::ALT | ModifiersState::CONTROL, "7"),
            (
                ModifiersState::SHIFT | ModifiersState::ALT | ModifiersState::CONTROL,
                "8",
            ),
        ];
        for (key, suffix) in [
            (NamedKey::ArrowUp, "A"),
            (NamedKey::ArrowDown, "B"),
            (NamedKey::ArrowRight, "C"),
            (NamedKey::ArrowLeft, "D"),
        ] {
            for app_cursor in [false, true] {
                for option_as_meta in [false, true] {
                    for is_alt_screen in [false, true] {
                        for (mods, parameter) in cases {
                            let mut state = read_state(option_as_meta);
                            state.app_cursor = app_cursor;
                            state.is_alt_screen = is_alt_screen;
                            let out = decide_key_to_terminal(state, &Key::Named(key), &None, mods);
                            assert_eq!(
                                collect_bytes(&out.payloads),
                                format!("\x1b[1;{parameter}{suffix}").as_bytes()
                            );
                            assert_eq!(out.payloads.len(), 1);
                            assert!(out.sent);
                            assert!(!out.dirty);
                            assert!(matches!(out.scroll_action, KeyboardScrollAction::None));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn arrows_without_terminal_modifiers_preserve_decckm() {
        for (key, normal, application) in [
            (NamedKey::ArrowUp, b"\x1b[A", b"\x1bOA"),
            (NamedKey::ArrowDown, b"\x1b[B", b"\x1bOB"),
            (NamedKey::ArrowRight, b"\x1b[C", b"\x1bOC"),
            (NamedKey::ArrowLeft, b"\x1b[D", b"\x1bOD"),
        ] {
            for app_cursor in [false, true] {
                for option_as_meta in [false, true] {
                    // Super (macOS Command) is not physical Option/Alt. Preserve its
                    // previous terminal behavior when no host shortcut consumes it.
                    for mods in [ModifiersState::empty(), ModifiersState::SUPER] {
                        let mut state = read_state(option_as_meta);
                        state.app_cursor = app_cursor;
                        let out = decide_key_to_terminal(state, &Key::Named(key), &None, mods);
                        assert_eq!(
                            collect_bytes(&out.payloads),
                            if app_cursor { application } else { normal }
                        );
                        assert!(out.sent);
                    }
                }
            }
        }
    }

    #[test]
    fn modified_arrow_sends_once_and_returns_scrollback_to_bottom() {
        let mut state = read_state(false);
        state.scroll_offset = 12;
        let out = decide_key_to_terminal(
            state,
            &Key::Named(NamedKey::ArrowUp),
            &Some("ignored".into()),
            ModifiersState::ALT,
        );
        assert_eq!(collect_bytes(&out.payloads), b"\x1b[1;3A");
        assert_eq!(out.payloads.len(), 1);
        assert!(out.sent && out.dirty);
        assert!(matches!(
            out.scroll_action,
            KeyboardScrollAction::ScrollToBottom
        ));
    }

    // option_as_meta = true, Option(Alt)+'a' → ESC + base 'a' (합성문자 'å' 아님).
    #[test]
    fn option_as_meta_prefixes_esc() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = Some("å".into());
        let out = decide_key_to_terminal(read_state(true), &key, &text, ModifiersState::ALT);
        assert_eq!(collect_bytes(&out.payloads), vec![0x1b, b'a']);
        assert!(out.sent);
    }

    // option_as_meta = false 이면 기존 동작(합성문자 'å' text 전송) 유지.
    #[test]
    fn option_as_meta_off_keeps_compose() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = Some("å".into());
        let out = decide_key_to_terminal(read_state(false), &key, &text, ModifiersState::ALT);
        assert_eq!(collect_bytes(&out.payloads), "å".as_bytes());
        assert!(out.sent);
    }

    // option_as_meta = true 라도 Ctrl 이 함께 눌리면 Meta 분기로 빠지지 않는다
    // (Ctrl+letter control char 우선).
    #[test]
    fn option_as_meta_with_ctrl_is_control_char() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = None;
        let out = decide_key_to_terminal(
            read_state(true),
            &key,
            &text,
            ModifiersState::ALT | ModifiersState::CONTROL,
        );
        // Ctrl 분기는 alt 가 눌리면 배제(`control_key() && !alt_key()`)되고, Meta
        // 분기는 control 이 눌리면 배제(`!control_key()`)되므로 둘 다 안 타고,
        // text 가 None 이라 아무것도 전송되지 않는다.
        assert!(out.payloads.is_empty());
        assert!(!out.sent);
    }

    // egui-mesh Text forward 게이트 — 일반 문자는 통과.
    #[test]
    fn forward_text_passes_plain_char() {
        assert!(should_forward_text("a", false, false));
        assert!(should_forward_text("가", false, false));
    }

    // command modifier(Ctrl/Cmd) 동반 문자는 억제(단축키·제어 삽입 방지).
    #[test]
    fn forward_text_suppresses_command_modifier() {
        assert!(!should_forward_text("a", true, false));
    }

    // 제어문자·사설영역 문자(예: macOS Delete `\u{f728}`)는 억제.
    #[test]
    fn forward_text_suppresses_control_and_private_use() {
        assert!(!should_forward_text("\u{7f}", false, false)); // DEL
        assert!(!should_forward_text("\u{f728}", false, false)); // macOS delete glyph
        assert!(!should_forward_text("", false, false)); // 빈 문자열
    }

    // IME 조합 중: non-ASCII 는 억제(조합 결과는 Commit 으로 도착), ASCII 는 통과.
    #[test]
    fn forward_text_ime_suppresses_non_ascii_only() {
        assert!(!should_forward_text("한", false, true));
        assert!(should_forward_text("1", false, true));
        assert!(should_forward_text(",", false, true));
        // IME 비활성이면 non-ASCII 도 통과(합성 문자 직접 입력).
        assert!(should_forward_text("한", false, false));
    }
}
