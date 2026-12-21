//! KeyRecorder — 키 하나를 녹화하는 슬롯(정본 `vendor/gallery/components/key-recorder.jsx`).
//!
//! 슬롯과 버튼은 본체와 같은 `tasty_ui_widgets::key_recorder` 를 부른다. 지정된 키의 글자는 본체 설정
//! 화면과 같은 `KeybindingSettings::format_display` 로 만든다. 살아 있는 예제는 녹화 중 호스트(`main.rs`)가
//! egui 에 넘기기 전의 winit 창 사건을 [`take_window_event`] 로 받아, 본체 녹화와 같은 함수
//! (`tasty_key_match::record_any_key`)와 그 사건 순간의 수식키로 이 호스트 OS의 값을 적는다. 녹화 중 누름은 egui 에
//! 넘기지 않으므로 Ctrl+C 가 복사로, Tab·Escape 가 포커스 이동으로 바뀌지 않는다. 다만 지난 그리기 뒤에 포인터
//! 누름이 이미 왔으면([`window_pointer_pressed`]) 다음 그리기까지 키를 가로채지 않는다. 그 그리기에서 위젯이 바깥
//! 누름·포커스 상실을 먼저 처리한다(포인터 누름에는 터치 시작도 든다). 키를 값으로 받아 녹화를 끝내면 그
//! 자리에서 [`tasty_ui_widgets::release_recording_lock`] 으로 슬롯의 포커스 잠금을 풀어, 같은 입력 묶음의 Tab 이
//! 평소 탐색에 쓰이게 한다. 값으로 받은 Enter·Space 는 [`tasty_ui_widgets::note_recorded_key`] 로 위젯에 넘겨,
//! 계속 누른 반복이 슬롯을 다시 녹화로 만들지 않게 한다.

use std::cell::RefCell;

use tasty_settings::{GeneralSettings, KeybindingSettings};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    KeyRecorderAction, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, key_recorder,
    note_recorded_key, release_recording_lock,
};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t_lang;

/// 시안 View 넷의 이름과 라벨. 이름은 식별자로만 쓰고 화면에는 라벨을 그린다(시안 `View`).
const VIEWS: [(&str, &str); 4] = [
    (
        "key-recorder-states",
        "Every state · Windows keycaps · Mocha",
    ),
    (
        "key-recorder-states-macos",
        "Every state · macOS keycaps (ctrl+c as Ctrl+C, the alt token as Cmd)",
    ),
    ("key-recorder-states-latte", "Every state · Latte"),
    ("key-recorder-states-ko", "Every state · Korean copy"),
];

/// 상태 표의 한 줄: (캡션, 값, 녹화 중, 해석 못 함, 다른 녹화 대기). 시안 `StateRow` 의 순서 그대로다.
const STATES: [(&str, &str, bool, bool, bool); 9] = [
    ("empty", "", false, false, false),
    ("recording", "f5", true, false, false),
    ("set · Escape", "escape", false, false, false),
    ("set · Enter", "enter", false, false, false),
    ("set · Tab", "tab", false, false, false),
    ("set · q", "q", false, false, false),
    ("set · ctrl+c", "ctrl+c", false, false, false),
    ("invalid · as written", "ctrl+nokey", false, true, false),
    (
        "disabled · another record waits",
        "enter",
        false,
        false,
        true,
    ),
];

/// 살아 있는 예제의 값과 녹화 상태(시안 `LiveRecorder`, 처음 값 escape). 호스트와 이 예제가 주고받는 칸이다.
struct Live {
    value: String,
    recording: bool,
    /// 예제를 마지막으로 그린 egui 패스 번호(`cumulative_pass_nr`). 다른 페이지로 옮겨 예제가 그려지지 않으면
    /// 호스트가 키를 가로채지 않는다.
    drawn_pass: u64,
    /// 예제를 마지막으로 그린 뒤 창이 포인터 누름을 받았다. 다음 그리기까지 키를 가로채지 않는다.
    pointer_pending: bool,
}

thread_local! {
    static LIVE: RefCell<Live> = RefCell::new(Live {
        value: "escape".to_string(),
        recording: false,
        drawn_pass: 0,
        pointer_pending: false,
    });
}

/// 호스트(`main.rs`)가 egui 에 넘기기 전에 winit 창 사건 하나를 넘긴다. 참이면 예제가 그 키 누름을 가져갔으니
/// egui 에 넘기지 않는다.
///
/// - 수식키 변화는 `modifiers` 에 적는다. 키 사건마다 그 순간의 winit 수식키로 녹화한다.
/// - 창이 포커스를 잃으면 수식키를 비우고 녹화를 취소한다.
/// - 포인터 누름(마우스 누름, 터치 시작)은 egui 입력 큐에서 다음 그리기를 기다리므로, 그때까지 키를 가로채지
///   않게 표지를 켠다.
/// - 키 사건은 [`take_window_key`] 로 넘긴다.
pub fn take_window_event(
    ctx: &egui::Context,
    modifiers: &mut winit::keyboard::ModifiersState,
    event: &winit::event::WindowEvent,
) -> bool {
    use winit::event::{ElementState, Touch, TouchPhase, WindowEvent};
    match event {
        WindowEvent::ModifiersChanged(mods) => *modifiers = mods.state(),
        WindowEvent::Focused(false) => {
            *modifiers = winit::keyboard::ModifiersState::empty();
            window_focus_lost();
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        }
        | WindowEvent::Touch(Touch {
            phase: TouchPhase::Started,
            ..
        }) => window_pointer_pressed(),
        WindowEvent::KeyboardInput { event: key, .. } => {
            return take_window_key(ctx, key, *modifiers);
        }
        _ => {}
    }
    false
}

/// 호스트가 egui 에 넘기기 전에 winit 키 사건 하나를 넘긴다. 살아 있는 예제가 녹화 중이면 누름을 먹고(참),
/// 값이 나오면 녹화를 끝낸다. 수식키만 누름·반복·이름 없는 키는 값이 되지 않고 녹화가 계속 기다리며, 그 누름도
/// 먹는다. 뗌은 egui 에 넘긴다. `mods` 는 그 사건 순간의 winit 수식키다. `ctx` 의 완료된 패스 수로 예제가 그려지고
/// 있는지 보고, 값으로 받은 Enter·Space 를 위젯에 넘긴다.
fn take_window_key(
    ctx: &egui::Context,
    event: &winit::event::KeyEvent,
    mods: winit::keyboard::ModifiersState,
) -> bool {
    take_key_event(
        ctx,
        &event.physical_key,
        &event.logical_key,
        event.state == winit::event::ElementState::Pressed,
        event.repeat,
        mods,
        cfg!(target_os = "macos"),
    )
}

/// [`take_window_key`] 의 사건 조각 판(winit `KeyEvent` 는 밖에서 만들 수 없어 시험은 이것을 부른다). 키를 값으로
/// 받아 녹화가 끝나면 egui 패스 전에 위젯의 녹화 잠금을 풀고, 그 누름이 슬롯을 누르는 키면 위젯에 넘긴다.
fn take_key_event(
    ctx: &egui::Context,
    physical: &winit::keyboard::PhysicalKey,
    logical: &winit::keyboard::Key,
    pressed: bool,
    repeat: bool,
    mods: winit::keyboard::ModifiersState,
    macos: bool,
) -> bool {
    let was_recording = LIVE.with(|live| live.borrow().recording);
    let taken = take_key_press(
        physical,
        logical,
        pressed,
        repeat,
        mods,
        macos,
        ctx.cumulative_pass_nr(),
    );
    let ended = was_recording && !LIVE.with(|live| live.borrow().recording);
    if taken && ended {
        release_recording_lock(ctx);
        if let Some(key) = slot_press_key(logical) {
            note_recorded_key(ctx, key);
        }
    }
    taken
}

/// 포커스가 있는 슬롯을 누름으로 읽는 키(Enter·Space)의 egui 이름. egui-winit 처럼 논리 키로 정한다.
fn slot_press_key(logical: &winit::keyboard::Key) -> Option<egui::Key> {
    use winit::keyboard::{Key, NamedKey};
    match logical {
        Key::Named(NamedKey::Enter) => Some(egui::Key::Enter),
        Key::Named(NamedKey::Space) => Some(egui::Key::Space),
        _ => None,
    }
}

/// 창이 포인터 누름(마우스 누름, 터치 시작)을 받았다. 예제를 다시 그릴 때까지 키를 가로채지 않는다.
fn window_pointer_pressed() {
    LIVE.with(|live| live.borrow_mut().pointer_pending = true);
}

/// [`take_window_key`] 의 사건 조각 판. `macos` 는 창의 OS 다.
fn take_key_press(
    physical: &winit::keyboard::PhysicalKey,
    logical: &winit::keyboard::Key,
    pressed: bool,
    repeat: bool,
    mods: winit::keyboard::ModifiersState,
    macos: bool,
    pass_nr: u64,
) -> bool {
    LIVE.with(|live| {
        let mut live = live.borrow_mut();
        if !live.recording {
            return false;
        }
        // 직전 패스에 예제가 그려지지 않았으면(다른 페이지) 녹화를 끝내고 이전 값을 둔다.
        if live.drawn_pass + 1 < pass_nr {
            live.recording = false;
            return false;
        }
        // 그리기 전에 온 포인터 누름이 먼저다. 위젯이 그 누름을 처리할 때까지 키는 egui 로 간다.
        if !pressed || live.pointer_pending {
            return false;
        }
        if let Some(value) =
            tasty_key_match::record_any_key(physical, logical, pressed, repeat, mods, macos)
        {
            live.value = value;
            live.recording = false;
        }
        true
    })
}

/// 창이 포커스를 잃었다. 녹화 중이면 끝내고 이전 값을 둔다(창 밖에서 뗀 수식키는 사건이 오지 않는다).
fn window_focus_lost() {
    LIVE.with(|live| live.borrow_mut().recording = false);
}

fn labels(lang: &str) -> KeyRecorderLabels<'static> {
    KeyRecorderLabels {
        empty: t_lang(lang, "settings.keybindings.hint_none"),
        recording: t_lang(lang, "settings.keybindings.hint_press_any_key"),
        clear: t_lang(lang, "settings.keybindings.key_recorder_clear"),
        cancel: t_lang(lang, "settings.keybindings.key_recorder_cancel"),
        tooltip: t_lang(lang, "settings.keybindings.key_recorder_tooltip"),
    }
}

/// 창의 OS 키캡 표기. macOS 는 alt 토큰을 Cmd 로 적는다.
fn keycap(value: &str, macos: bool) -> String {
    let mut general = GeneralSettings::default();
    if macos {
        general.alt_display_style = "cmd".to_string();
    }
    KeybindingSettings::format_display(value, &general)
}

/// 캡션 글자(시안 `cap`: caption 크기, text-muted).
fn caption(ui: &mut egui::Ui, th: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(th.font_size_caption.value())
            .color(th.text_muted().to_egui()),
    );
}

/// 시안 `StateRow`: 설정 패널 바탕(bg-panel, 여백 space-md) 위에 캡션과 녹화기 두 열.
fn state_rows(ui: &mut egui::Ui, th: &Theme, id: &str, macos: bool, lang: &str) {
    let labels = labels(lang);
    egui::Frame::new()
        .fill(th.bg_panel().to_egui())
        .corner_radius(th.corner_radius.value())
        .inner_margin(egui::Margin::same(th.spacing_md.value() as i8))
        .show(ui, |ui| {
            egui::Grid::new(("key_recorder_states", id))
                .num_columns(2)
                .spacing(egui::vec2(th.spacing_lg.value(), th.spacing_sm.value()))
                .show(ui, |ui| {
                    for (cap, value, recording, invalid, disabled) in STATES {
                        let shown = keycap(value, macos);
                        let state = if disabled {
                            KeyRecorderState::Disabled(value)
                        } else if recording {
                            KeyRecorderState::Recording
                        } else if invalid && !value.is_empty() {
                            KeyRecorderState::Invalid(value)
                        } else if value.is_empty() {
                            KeyRecorderState::Empty
                        } else {
                            KeyRecorderState::Set(&shown)
                        };
                        caption(ui, th, cap);
                        ui.push_id(cap, |ui| {
                            // 상태 표는 고정된 그림이라 사용자 동작을 받지 않는다(interactive 거짓, 늘 None).
                            let _ = key_recorder(
                                ui,
                                th,
                                &KeyRecorderView {
                                    state,
                                    height: None,
                                    labels,
                                    interactive: false,
                                },
                            );
                        });
                        ui.end_row();
                    }
                });
        });
}

/// 시안 `LiveRecorder`: 녹화기와 그 아래 저장 값 캡션.
fn live(ui: &mut egui::Ui, th: &Theme) {
    LIVE.with(|live| {
        let mut live = live.borrow_mut();
        live.drawn_pass = ui.ctx().cumulative_pass_nr();
        live.pointer_pending = false;
        let shown = keycap(&live.value, cfg!(target_os = "macos"));
        let state = if live.recording {
            KeyRecorderState::Recording
        } else if live.value.is_empty() {
            KeyRecorderState::Empty
        } else {
            KeyRecorderState::Set(&shown)
        };
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
            let action = key_recorder(
                ui,
                th,
                &KeyRecorderView {
                    state,
                    height: None,
                    labels: labels(crate::i18n::current_language()),
                    interactive: true,
                },
            );
            match action {
                Some(KeyRecorderAction::StartRecording) => live.recording = true,
                Some(KeyRecorderAction::Cancel) => live.recording = false,
                Some(KeyRecorderAction::Clear) => live.value.clear(),
                None => {}
            }
            let kept = if live.value.is_empty() {
                "\"\"".to_string()
            } else {
                live.value.clone()
            };
            caption(ui, th, &format!("value as kept: {kept}"));
        });
    });
}

/// 시안 `View`(wide)와 `.fixed-view`: 본문 컬럼 전체 폭을 차지하는 figure. 위에 캡션(mono caption, text-secondary,
/// 아래 space-xs)을, 그 아래 틀(bg-panel, border-default 테두리, radius, 여백 space-md)을 두고, 틀 안이 넘치면
/// 가로로 스크롤한다. 캡션과 틀은 페이지 테마로 그린다(Latte view 도 틀 안의 내용만 Latte 다).
fn view(ui: &mut egui::Ui, th: &Theme, name: &str, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.push_id(name, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
            ui.label(
                egui::RichText::new(label)
                    .monospace()
                    .size(th.font_size_caption.value())
                    .color(th.text_secondary().to_egui()),
            );
            let pad = th.spacing_md.value();
            let border = th.border_width.value();
            let inner = (spec::body_column_width(ui) - pad * 2.0 - border * 2.0).max(0.0);
            egui::Frame::new()
                .fill(th.bg_panel().to_egui())
                .stroke(egui::Stroke::new(border, th.border_default().to_egui()))
                .corner_radius(th.corner_radius.value())
                .inner_margin(egui::Margin::same(pad as i8))
                .show(ui, |ui| {
                    ui.set_width(inner);
                    egui::ScrollArea::horizontal()
                        .id_salt(("key_recorder_view", name))
                        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                        .show(ui, add);
                });
        });
    });
}

/// KeyRecorder — one key, any key.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        spec::cluster(
            ui,
            theme,
            "click the slot, then press any key (Escape, Enter, Tab included)",
            |ui| live(ui, theme),
        );
    });
    let latte = crate::host_shell::latte_theme();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_md.value();
        for (name, label) in VIEWS {
            let (th, macos, lang) = match name {
                "key-recorder-states-macos" => (theme, true, "en"),
                "key-recorder-states-latte" => (&latte, false, "en"),
                "key-recorder-states-ko" => (theme, false, "ko"),
                _ => (theme, false, "en"),
            };
            view(ui, theme, name, label, |ui| {
                state_rows(ui, th, name, macos, lang)
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "slot",
                "the record slot: min kb-record-width 140 × kb-record-height 24 (a host line of 28 passes its height, as Plugins does) · 1px kb-record-border, kb-record-border-hover on hover · surface-raised fill · radius 4 · pad 0 space-sm · grows with its text",
            ),
            (
                "set",
                "mono caption, text-primary · the window's keycap form (Windows and Linux Ctrl+C, macOS by its keycap rule) · the value keeps the key as written",
            ),
            (
                "empty",
                "settings.keybindings.hint_none (None) in kb-record-empty-fg, UI face · no button",
            ),
            (
                "recording",
                "settings.keybindings.hint_press_any_key in text-muted-raised, UI face · border-focus edge · the button is Cancel",
            ),
            (
                "invalid",
                "a saved value that does not parse, as written · kb-plugin-error-fg edge · the button is Clear · the host draws settings.keybindings.plugins.unrecognized_key under the row",
            ),
            (
                "disabled",
                "another record waits: state-disabled fill, edge and ink · no button · no click",
            ),
            (
                "button",
                "IconButton sm 24, close glyph, after space-xs · Clear (key_recorder_clear) when set or invalid, Cancel (key_recorder_cancel) while recording · its room is kept in every state, so the slot never moves",
            ),
            (
                "keys",
                "while recording every key is the record's: Escape, Tab and Enter do not close the window, move focus or press a button · held-key repeats are ignored · modifier alone keeps waiting · value = modifiers in the order ctrl, alt, extra, shift, then the key, joined by +",
            ),
            (
                "ends",
                "a key (new value) · Cancel or leaving the slot (old value kept) · Clear sets no key",
            ),
            (
                "tooltip",
                "settings.keybindings.key_recorder_tooltip on the slot, not while recording",
            ),
        ],
        &[
            TokenChip::without_color("kb-record-width", "140"),
            TokenChip::without_color("kb-record-height", "24"),
            TokenChip::new(
                "kb-record-border",
                "rest edge",
                theme.kb_record_border().to_egui(),
            ),
            TokenChip::new(
                "kb-record-border-hover",
                "hover edge",
                theme.kb_record_border_hover().to_egui(),
            ),
            TokenChip::new(
                "kb-record-empty-fg",
                "None",
                theme.kb_record_empty_fg().to_egui(),
            ),
            TokenChip::new(
                "border-focus",
                "recording edge",
                theme.border_focus().to_egui(),
            ),
            TokenChip::new(
                "text-muted-raised",
                "prompt",
                theme.text_muted_raised().to_egui(),
            ),
            TokenChip::new(
                "kb-plugin-error-fg",
                "invalid edge",
                theme.kb_plugin_error_fg().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "Why a new component, not a new slot kind. The shortcut slots read Escape as clear and refuse a bare letter, because a bare letter would type into every terminal as a shortcut. A key that is sent is different: q or Escape is exactly what a user wants to send. The look stays the record slot's, so a key reads the same in both places; only what it takes and how it ends differ.",
    );
    spec::dont(
        ui,
        theme,
        "Don't give clear or cancel a key here (Escape, Backspace, Delete): each is a key a user may want to send.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

    /// 살아 있는 예제를 패스 `pass` 에 그린 것처럼 녹화 중으로 둔다.
    fn start_recording(pass: u64) {
        LIVE.with(|live| {
            let mut live = live.borrow_mut();
            live.value = "escape".to_string();
            live.recording = true;
            live.drawn_pass = pass;
            live.pointer_pending = false;
        });
    }

    fn live_state() -> (String, bool) {
        LIVE.with(|live| {
            let live = live.borrow();
            (live.value.clone(), live.recording)
        })
    }

    fn press(code: KeyCode, logical: Key, mods: ModifiersState, macos: bool) -> bool {
        take_key_press(
            &PhysicalKey::Code(code),
            &logical,
            true,
            false,
            mods,
            macos,
            8,
        )
    }

    /// egui-winit 이 복사로 바꾸는 Ctrl+C(macOS Cmd+C)를 그 전에 가로채 값으로 적는다. 수식키는 사건 순간의 winit 상태다.
    #[test]
    fn the_host_takes_ctrl_c_before_egui() {
        start_recording(7);
        assert!(press(
            KeyCode::KeyC,
            Key::Character("\u{3}".into()),
            ModifiersState::CONTROL,
            false
        ));
        assert_eq!(live_state(), ("ctrl+c".to_string(), false));

        start_recording(7);
        assert!(press(
            KeyCode::KeyC,
            Key::Character("c".into()),
            ModifiersState::SUPER,
            true
        ));
        assert_eq!(live_state(), ("alt+c".to_string(), false));

        // 비-macOS 의 Win·Super 는 extra 이다(그 순간의 상태로 적는다).
        start_recording(7);
        assert!(press(
            KeyCode::KeyQ,
            Key::Character("q".into()),
            ModifiersState::SUPER,
            false
        ));
        assert_eq!(live_state(), ("extra+q".to_string(), false));
    }

    /// 녹화 중 수식키만 누름·반복은 값이 되지 않고 먹히며 녹화가 계속된다. 뗌은 egui 로 간다.
    /// 녹화 중이 아니거나 예제가 직전 패스에 그려지지 않았으면 가로채지 않는다.
    #[test]
    fn the_host_waits_and_lets_other_keys_through() {
        start_recording(7);
        assert!(press(
            KeyCode::ShiftLeft,
            Key::Named(NamedKey::Shift),
            ModifiersState::SHIFT,
            false
        ));
        let tab = PhysicalKey::Code(KeyCode::Tab);
        let tab_key = Key::Named(NamedKey::Tab);
        let none = ModifiersState::empty();
        assert!(take_key_press(&tab, &tab_key, true, true, none, false, 8));
        assert!(!take_key_press(
            &tab, &tab_key, false, false, none, false, 8
        ));
        assert_eq!(live_state(), ("escape".to_string(), true));
        assert!(take_key_press(&tab, &tab_key, true, false, none, false, 8));
        assert_eq!(live_state(), ("tab".to_string(), false));
        assert!(!take_key_press(&tab, &tab_key, true, false, none, false, 8));

        // 다른 페이지로 옮겨 예제가 그려지지 않았다.
        start_recording(5);
        assert!(!take_key_press(&tab, &tab_key, true, false, none, false, 8));
        assert_eq!(live_state(), ("escape".to_string(), false));
    }

    /// 그리기 전에 포인터 누름이 먼저 왔으면, 녹화 중이어도 다음 그리기까지 키를 가로채지 않고 값도 바꾸지 않는다.
    /// 그 그리기에서 위젯이 바깥 누름을 처리한다.
    #[test]
    fn a_pointer_press_before_the_draw_goes_first() {
        start_recording(7);
        window_pointer_pressed();
        assert!(!press(
            KeyCode::KeyQ,
            Key::Character("q".into()),
            ModifiersState::empty(),
            false
        ));
        assert_eq!(live_state(), ("escape".to_string(), true));
        // 예제를 다시 그려 표지를 지운 뒤(누름이 바깥이 아니어서 녹화가 남았다)에는 다시 가로챈다.
        LIVE.with(|live| live.borrow_mut().pointer_pending = false);
        assert!(press(
            KeyCode::KeyQ,
            Key::Character("q".into()),
            ModifiersState::empty(),
            false
        ));
        assert_eq!(live_state(), ("q".to_string(), false));
    }

    /// 포커스가 있는 슬롯을 누름으로 읽는 키만 위젯에 넘긴다.
    #[test]
    fn only_the_keys_that_press_the_slot_are_held() {
        assert_eq!(
            slot_press_key(&Key::Named(NamedKey::Enter)),
            Some(egui::Key::Enter)
        );
        assert_eq!(
            slot_press_key(&Key::Named(NamedKey::Space)),
            Some(egui::Key::Space)
        );
        assert_eq!(slot_press_key(&Key::Named(NamedKey::Tab)), None);
        assert_eq!(slot_press_key(&Key::Character("q".into())), None);
    }

    /// 창이 포커스를 잃으면 녹화를 끝내고 이전 값을 둔다.
    #[test]
    fn losing_the_window_focus_cancels() {
        start_recording(7);
        window_focus_lost();
        assert_eq!(live_state(), ("escape".to_string(), false));
        assert!(!press(
            KeyCode::KeyQ,
            Key::Character("q".into()),
            ModifiersState::empty(),
            false
        ));
    }

    /// 살아 있는 예제와 그 뒤의 버튼 하나를 그리는 egui 패스 하나. 뒤 버튼의 id 를 돌려준다.
    fn draw_live(ctx: &egui::Context, theme: &Theme, events: Vec<egui::Event>) -> egui::Id {
        let mut next = egui::Id::NULL;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    live(ui, theme);
                    next = ui.button("next").id;
                })
            });
        })
        .textures_delta
        .clear();
        next
    }

    /// 녹화 중인 예제를 슬롯이 포커스를 잡을 때까지 그린다. 슬롯 id 를 돌려준다.
    fn recording_live(ctx: &egui::Context, theme: &Theme) -> egui::Id {
        start_recording(ctx.cumulative_pass_nr());
        for _ in 0..3 {
            draw_live(ctx, theme, Vec::new());
        }
        ctx.memory(|m| m.focused())
            .expect("the recording slot holds the focus")
    }

    fn key_event(ctx: &egui::Context, code: KeyCode, logical: Key) -> bool {
        take_key_event(
            ctx,
            &PhysicalKey::Code(code),
            &logical,
            true,
            false,
            ModifiersState::empty(),
            false,
        )
    }

    /// 호스트가 q 를 값으로 받아 녹화를 끝내면 그 자리에서 잠금을 푼다. 다음 패스에 함께 온 Tab 이 포커스를
    /// 슬롯 밖으로 옮긴다.
    #[test]
    fn a_tab_right_after_the_recorded_key_moves_on() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let slot = recording_live(&ctx, &theme);
        assert!(key_event(&ctx, KeyCode::KeyQ, Key::Character("q".into())));
        assert_eq!(live_state(), ("q".to_string(), false));
        let tab = |pressed| egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        draw_live(&ctx, &theme, vec![tab(true), tab(false)]);
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_some() && focused != Some(slot), "{focused:?}");
    }

    /// 호스트 입구에서 슬롯 밖 터치 시작 → 키 누름 → 그리기 순서면, 키는 가로채지 않고 그리기에서 위젯이 바깥
    /// 누름으로 녹화를 끝낸다. 이전 값이 남는다.
    #[test]
    fn a_touch_outside_before_the_draw_keeps_the_value() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        recording_live(&ctx, &theme);
        let at = winit::dpi::PhysicalPosition::new(900.0, 700.0);
        let touch = |phase| {
            winit::event::WindowEvent::Touch(winit::event::Touch {
                device_id: winit::event::DeviceId::dummy(),
                phase,
                location: at,
                force: None,
                id: 0,
            })
        };
        let mut mods = ModifiersState::empty();
        assert!(!take_window_event(
            &ctx,
            &mut mods,
            &touch(winit::event::TouchPhase::Started)
        ));
        assert!(!key_event(&ctx, KeyCode::KeyQ, Key::Character("q".into())));
        assert_eq!(live_state(), ("escape".to_string(), true));
        // egui-winit 이 터치를 포인터 이동·누름으로, 넘긴 q 를 키 사건으로 큐에 넣은 다음 그리기.
        let pos = egui::pos2(900.0, 700.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let q = egui::Event::Key {
            key: egui::Key::Q,
            physical_key: Some(egui::Key::Q),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        draw_live(
            &ctx,
            &theme,
            vec![egui::Event::PointerMoved(pos), button(true), q],
        );
        assert!(!take_window_event(
            &ctx,
            &mut mods,
            &touch(winit::event::TouchPhase::Ended)
        ));
        draw_live(&ctx, &theme, vec![button(false)]);
        draw_live(&ctx, &theme, Vec::new());
        assert_eq!(live_state(), ("escape".to_string(), false));
    }
}
