//! 제거가 끝나기를 기다리는 Save를 거두는 입력. 기다리는 동안 사용자가 이 창에 입력하면 창은 열린 채 남고, 저장하려면
//! Save를 다시 누른다. 포인터 이동·스크롤·뗌과 창 포커스 변화, 수식키만 누르는 것, 누르고 있는 키의 자동 반복은
//! 세지 않는다.
//!
//! 두 곳에서 본다. 창 사건은 도착할 때 본다. egui에 가지 않는 사건(창 가장자리 누름, 녹화 중인 키)과 다음 패스로 미룬
//! 사건도 여기서 센다. 패스의 입력은 그리기 전에 본다. Save를 그리기 전에 도착해 다음 패스로 넘어간 입력이 여기서 걸린다.
//!
//! OS가 제목 줄을 맡는 창(Windows, macOS)에서는 제목 줄의 누름이 앱에 오지 않아 기다림을 거두지 않는다.

use winit::event::{ElementState, Ime, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey, NativeKey};

use super::SettingsUiState;

impl SettingsUiState {
    /// 창에 도착한 사건이 입력이면 기다리는 Save를 거둔다.
    pub(in crate::view::settings) fn note_window_event(&mut self, event: &WindowEvent) {
        if is_input(event) {
            self.save_waits = false;
        }
    }

    /// 이 패스에 입력이 있으면 기다리는 Save를 거둔다. egui가 다시 돌리는 패스에는 입력이 없다.
    pub(super) fn note_pass_input(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| !i.raw.dropped_files.is_empty() || has_input(&i.raw.events, 0)) {
            self.save_waits = false;
        }
    }

    /// 이 패스에 누른 Save가 제거를 기다리게 한다. 같은 패스에서 Save를 누른 입력 뒤에 온 입력은 기다림을 거둔다.
    pub(super) fn wait_to_save(&mut self, ctx: &egui::Context) {
        self.save_waits = !ctx.input(|i| {
            let events = &i.raw.events;
            let pressed_save = events.iter().rposition(clicks_a_button);
            pressed_save.is_some_and(|at| has_input(events, at + 1))
        });
    }
}

/// 포커스나 포인터가 있는 버튼을 누르게 하는 사건: 주 버튼의 뗌과 Space·Enter 누름.
fn clicks_a_button(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::PointerButton {
            button: egui::PointerButton::Primary,
            pressed: false,
            ..
        } | egui::Event::Key {
            key: egui::Key::Space | egui::Key::Enter,
            pressed: true,
            ..
        }
    )
}

fn is_input(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::Touch(touch) => touch.phase == TouchPhase::Started,
        // 창 포커스가 바뀔 때 winit이 만든 누름은 사용자가 누른 것이 아니다.
        WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } => {
            event.state == ElementState::Pressed
                && !event.repeat
                && !is_synthetic
                && key_is_input(&event.logical_key)
        }
        // 빈 조합은 입력기를 켜고 끌 때도 온다.
        WindowEvent::Ime(Ime::Preedit(text, _) | Ime::Commit(text)) => !text.is_empty(),
        WindowEvent::DroppedFile(_) => true,
        _ => false,
    }
}

/// XKB의 Meta_L과 Meta_R. winit은 Linux에서 이 둘을 이름 있는 키로 바꾸지 않고 keysym 그대로 준다.
const XKB_META: [u32; 2] = [0xffe7, 0xffe8];

/// 누른 키가 입력인지. 단축키 판정처럼 논리 키로 본다. 수식키만 누르는 것은 값을 바꾸지 않고, 다른 창으로 옮겨 가는
/// 조합(Alt+Tab)에서는 포커스가 떠나기 전에 이 창에 온다. 조합의 나머지 키는 센다. Linux의 기본
/// 자판은 Shift를 누른 채 누른 Alt를 Meta로 낸다.
fn key_is_input(logical: &Key) -> bool {
    !matches!(
        logical,
        Key::Named(
            NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
        )
    ) && !matches!(logical, Key::Unidentified(NativeKey::Xkb(keysym)) if XKB_META.contains(keysym))
}

/// `events`의 `from`번째부터 입력이 있는지.
fn has_input(events: &[egui::Event], from: usize) -> bool {
    events
        .iter()
        .enumerate()
        .skip(from)
        .any(|(at, event)| match event {
            egui::Event::PointerButton { pressed, .. } => *pressed,
            egui::Event::Key {
                pressed, repeat, ..
            } => *pressed && !repeat,
            egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
            // 키 누름 바로 뒤의 글자는 그 키가 낸 것이다. 그 키를 세지 않았으면 글자도 세지 않는다.
            egui::Event::Text(_) => {
                !(at > 0 && matches!(events[at - 1], egui::Event::Key { pressed: true, .. }))
            }
            egui::Event::Ime(
                egui::ImeEvent::Preedit { text, .. } | egui::ImeEvent::Commit(text),
            ) => !text.is_empty(),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{DeviceId, MouseButton, MouseScrollDelta, Touch};

    /// 창 사건 가운데 누름·조합·파일 놓기만 입력이다. 키 사건은 winit 밖에서 만들 수 없어 키 값의 판정만 아래에서 본다.
    #[test]
    fn presses_composition_and_drops_are_input() {
        let device_id = DeviceId::dummy();
        let mouse = |state| WindowEvent::MouseInput {
            device_id,
            state,
            button: MouseButton::Right,
        };
        let touch = |phase| {
            WindowEvent::Touch(Touch {
                device_id,
                phase,
                location: (1.0, 1.0).into(),
                force: None,
                id: 1,
            })
        };
        for event in [
            mouse(ElementState::Pressed),
            touch(TouchPhase::Started),
            WindowEvent::Ime(Ime::Preedit("ㅎ".into(), Some((0, 3)))),
            WindowEvent::Ime(Ime::Commit("한".into())),
            WindowEvent::DroppedFile("a.txt".into()),
        ] {
            assert!(is_input(&event), "{event:?}");
        }
        for event in [
            mouse(ElementState::Released),
            touch(TouchPhase::Moved),
            touch(TouchPhase::Ended),
            WindowEvent::CursorMoved {
                device_id,
                position: (1.0, 1.0).into(),
            },
            WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                phase: TouchPhase::Moved,
            },
            WindowEvent::Focused(false),
            WindowEvent::Focused(true),
            WindowEvent::Ime(Ime::Enabled),
            WindowEvent::Ime(Ime::Preedit(String::new(), None)),
            WindowEvent::HoveredFile("a.txt".into()),
            WindowEvent::RedrawRequested,
        ] {
            assert!(!is_input(&event), "{event:?}");
        }
    }

    /// 다른 창으로 옮겨 가는 조합의 수식키는 입력이 아니고, 조합의 나머지 키는 입력이다.
    #[test]
    fn a_modifier_alone_is_not_input() {
        let xkb = |keysym| Key::Unidentified(NativeKey::Xkb(keysym));
        let counted = |keys: Vec<Key>| keys.into_iter().filter(key_is_input).collect::<Vec<_>>();
        let modifiers = vec![
            Key::Named(NamedKey::Alt),
            Key::Named(NamedKey::AltGraph),
            Key::Named(NamedKey::Control),
            Key::Named(NamedKey::Shift),
            Key::Named(NamedKey::Super),
            Key::Named(NamedKey::Meta),
            Key::Named(NamedKey::Hyper),
            xkb(0xffe7),
            xkb(0xffe8),
        ];
        assert_eq!(counted(modifiers), Vec::<Key>::new());
        let others = vec![
            Key::Character("v".into()),
            Key::Named(NamedKey::Tab),
            Key::Named(NamedKey::Enter),
            Key::Named(NamedKey::Escape),
            Key::Named(NamedKey::F4),
            // Meta의 바로 앞뒤 keysym과, 값이 같은 다른 OS의 키.
            xkb(0xffe6),
            xkb(0xffe9),
            Key::Unidentified(NativeKey::Windows(0xffe7)),
            Key::Unidentified(NativeKey::Unidentified),
        ];
        assert_eq!(counted(others.clone()), others);
    }

    /// 자동 반복과 그 글자는 입력이 아니고, 첫 누름과 따로 온 글자는 입력이다.
    #[test]
    fn a_repeated_key_and_its_text_are_not_input() {
        let space = |repeat| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        };
        let text = || egui::Event::Text(" ".into());
        assert!(has_input(&[space(false), text()], 0));
        assert!(!has_input(&[space(true), text()], 0));
        assert!(!has_input(&[space(false), text()], 1));
        assert!(has_input(&[space(true), text(), text()], 0));
        assert!(has_input(&[text()], 0));
    }
}
