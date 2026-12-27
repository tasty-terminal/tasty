//! 키 하나를 녹화하는 슬롯(KeyRecorder) — 설정이 보낼 키 하나를 수식키와 함께 또는 없이 받는다.
//!
//! 단축키 녹화 슬롯([`kb_record_slot`])을 그대로 그리고, 그 뒤에 IconButton 하나를 둔다. 키가 있거나
//! 해석하지 못한 값이면 지우기, 녹화 중이면 취소다. 버튼이 없는 상태에도 버튼 자리를 비워 두어 슬롯이
//! 움직이지 않는다. 모든 키가 값이 될 수 있으므로 지우기와 취소는 키가 아니라 버튼이 한다.
//!
//! 이 위젯은 상태를 그리고 사용자 동작(녹화 시작·지우기·취소)만 돌려준다. 녹화 중에는 슬롯이 egui 키 포커스를
//! 잡고 놓지 않아 Tab·화살표가 포커스를 옮기지 않고 Escape 가 포커스를 놓지 않으며, Enter 는 슬롯 누름으로 읽히지
//! 않는다. 녹화가 끝나면 그 잠금을 풀어 슬롯이 일반 키보드 탐색으로 돌아온다. 슬롯이 포커스를 잃거나 슬롯 밖을
//! 누르면 취소다. 다만 버튼을 누르는 동안의 포커스 상실은 취소로 보지 않고, 누른 순간의 버튼 역할을 뗄 때까지
//! 지킨다(누르고 떼는 한 동작이 동작 하나다).
//!
//! 키 사건을 값으로 바꾸는 일(`tasty_key_match::record_any_key`)과, 녹화 중 키를 egui·다른 처리(창 닫기·버튼·
//! 단축키)보다 먼저 먹는 일과, 창이 포커스를 잃을 때의 취소는 호스트가 한다. 눌러 둔 키의 반복은 값이 되지 않는다.
//!
//! 호스트(갤러리 예제, 앱 설정 창)의 의무는 넷이다.
//!
//! - (a) 값으로 받은 누름의 키를 [`note_recorded_key`] 로 넘긴다. 위젯은 그 키 하나를 기억했다가, egui 에 들어온
//!   사건을 순서대로 보며 그 키의 뗌(또는 창 포커스 상실)보다 앞의 누름·반복만 슬롯에 닿기 전에 지우고, 뗌에서
//!   기억을 지운다. 그래서 값으로 받은 Enter·Space 를 계속 눌러도 포커스가 남은 슬롯이 다시 녹화를 시작하지
//!   않고, 뗀 뒤 따로 누른 키는 평소 입력이다. 위젯이 그려지지 않은 패스가 끼면 그 사이의 뗌을 보지 못했을
//!   수 있으므로 기억을 버린다. 슬롯을 누름으로 읽는 키는 Enter·Space 뿐이므로 그 둘만 넘겨도 된다.
//! - (b) 키 뗌은 가로채지 않고 egui 에 넘긴다.
//! - (c) 지난 그리기 뒤에 포인터 누름이 왔으면 다음 그리기까지 키를 가로채지 않는다. 그 그리기에서 위젯이 바깥
//!   누름·포커스 상실을 먼저 처리한다. 포인터 누름에는 터치 시작도 든다.
//! - (d) 키를 값으로 받아 녹화를 끝내면 그 자리에서(egui 패스 전에) [`release_recording_lock`] 을 부른다. egui 는
//!   위젯을 그리기 전에 지난 패스의 포커스 잠금으로 Tab 을 거르므로, 그렇지 않으면 같은 입력 묶음에 함께 온
//!   Tab 이 탐색에서 빠진다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::controls::control::ControlSize;
use crate::controls::icon_button::IconButton;
use crate::controls::kb_record::{KbRecordSlot, kb_record_slot_drawn, kb_record_slot_width};

/// 슬롯의 상태. 글자는 호스트가 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRecorderState<'a> {
    /// 키가 없다. 슬롯은 [`KeyRecorderLabels::empty`] 를 쓰고 버튼이 없다.
    Empty,
    /// 다음 키를 기다린다. 슬롯은 [`KeyRecorderLabels::recording`] 을 쓰고 버튼은 취소다.
    Recording,
    /// 지정된 키. 창의 OS 키캡 표기로 바꾼 글자를 넘긴다. 버튼은 지우기다.
    Set(&'a str),
    /// 저장된 값을 해석하지 못했다. 적힌 그대로의 글자를 넘긴다. 버튼은 지우기다. 그 아래 안내 줄은 호스트가 그린다.
    Invalid(&'a str),
    /// 다른 녹화가 기다린다. 저장된 값을 적힌 그대로 넘긴다. 버튼이 없고 클릭을 받지 않는다.
    Disabled(&'a str),
}

/// 호스트 언어의 문구.
#[derive(Debug, Clone, Copy)]
pub struct KeyRecorderLabels<'a> {
    /// 빈 슬롯의 낱말(`settings.keybindings.hint_none`).
    pub empty: &'a str,
    /// 녹화 중 안내(`settings.keybindings.hint_press_any_key`).
    pub recording: &'a str,
    /// 키가 있거나 해석하지 못한 값일 때 버튼 이름(`settings.keybindings.key_recorder_clear`).
    pub clear: &'a str,
    /// 녹화 중 버튼 이름(`settings.keybindings.key_recorder_cancel`).
    pub cancel: &'a str,
    /// 녹화 중이 아닐 때 슬롯의 툴팁(`settings.keybindings.key_recorder_tooltip`).
    pub tooltip: &'a str,
}

/// 그릴 값 한 벌.
#[derive(Debug, Clone, Copy)]
pub struct KeyRecorderView<'a> {
    pub state: KeyRecorderState<'a>,
    /// 슬롯 높이. `None` 이면 `kb-record-height`, 28 줄에 놓는 호스트는 `kb-plugin-record-height` 를 넘긴다.
    pub height: Option<LogicalPx>,
    pub labels: KeyRecorderLabels<'a>,
    /// 사용자 동작을 받는지. 거짓이면 같은 모양만 그리고 포커스를 요청하지 않으며 클릭·호버를 받지 않는다
    /// (갤러리의 고정 상태 표). 모양은 [`state`](Self::state) 만으로 정한다.
    pub interactive: bool,
}

/// 사용자가 한 동작. 호스트가 녹화 상태와 값을 바꾼다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRecorderAction {
    /// 녹화하지 않는 슬롯을 눌렀다(포커스가 있을 때 Enter·Space 포함).
    StartRecording,
    /// 지우기 버튼을 눌렀다. 키가 없는 값이 된다.
    Clear,
    /// 녹화 중에 취소 버튼을 눌렀거나, 슬롯 밖을 눌렀거나, 슬롯이 키 포커스를 잃었다. 이전 값을 유지한다.
    Cancel,
}

/// 버튼이 무엇을 하는지. 상태에서 정해지고, 누르는 동안은 누른 순간의 역할을 지킨다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonRole {
    Clear,
    Cancel,
}

fn button_role(state: KeyRecorderState<'_>) -> Option<ButtonRole> {
    match state {
        KeyRecorderState::Recording => Some(ButtonRole::Cancel),
        KeyRecorderState::Set(_) | KeyRecorderState::Invalid(_) => Some(ButtonRole::Clear),
        KeyRecorderState::Empty | KeyRecorderState::Disabled(_) => None,
    }
}

/// 녹화 중 포커스 잠금을 건 슬롯의 id 가 남는 자리(창마다 하나).
fn locked_slot_id() -> egui::Id {
    egui::Id::unique("tasty_ui_widgets::key_recorder::locked_slot")
}

/// 호스트가 키를 값으로 받아 녹화를 끝낸 순간(egui 패스 전)에 부른다. 녹화 중 슬롯에 건 포커스 잠금을 바로 풀어,
/// 같은 입력 묶음에 함께 온 Tab·화살표·Escape 가 다음 패스에서 평소 포커스 탐색에 쓰이게 한다. 잠근 슬롯이 없으면
/// 아무것도 하지 않는다.
pub fn release_recording_lock(ctx: &egui::Context) {
    let Some(slot) = ctx.data(|d| d.get_temp::<egui::Id>(locked_slot_id())) else {
        return;
    };
    ctx.data_mut(|d| d.remove::<egui::Id>(locked_slot_id()));
    ctx.memory_mut(|m| m.set_focus_lock_filter(slot, egui::EventFilter::default()));
}

/// 값으로 받은 키가 뗄 때까지 남는 자리(창마다 하나).
fn held_key_id() -> egui::Id {
    egui::Id::unique("tasty_ui_widgets::key_recorder::held_key")
}

/// 기억한 키와, 그 기억을 이어 볼 수 있는 가장 이른 다음 패스 번호(`cumulative_pass_nr`).
#[derive(Debug, Clone, Copy)]
struct HeldKey {
    key: egui::Key,
    next_pass: u64,
}

/// 호스트가 녹화로 값을 받은 누름의 키를 넘긴다(패스 사이). 그 키를 뗄 때까지 그 키의 누름·반복은 슬롯을 다시
/// 작동시키지 않는다.
pub fn note_recorded_key(ctx: &egui::Context, key: egui::Key) {
    let held = HeldKey {
        key,
        next_pass: ctx.cumulative_pass_nr(),
    };
    ctx.data_mut(|d| d.insert_temp(held_key_id(), held));
}

/// 이번 패스 입력을 순서대로 보며, 기억한 키의 뗌이나 창 포커스 상실보다 앞에 온 그 키의 누름·반복만 지운다.
/// 뗌을 만나면 기억을 지우고, 그 뒤의 누름은 남긴다. 기억한 뒤 이 함수가 불리지 않은 패스가 끼었으면(위젯을
/// 그리지 않은 동안 뗌이 지나갔을 수 있다) 아무것도 지우지 않고 기억을 버린다.
fn drop_held_key_presses(ui: &mut egui::Ui) {
    let Some(held) = ui.data(|d| d.get_temp::<HeldKey>(held_key_id())) else {
        return;
    };
    let pass = ui.ctx().cumulative_pass_nr();
    // 같은 패스에 녹화기가 여럿이면 앞의 것이 next_pass 를 pass + 1 로 옮겨 둔다.
    if held.next_pass < pass {
        ui.data_mut(|d| d.remove::<HeldKey>(held_key_id()));
        return;
    }
    let mut holding = true;
    ui.input_mut(|i| {
        i.events.retain(|e| {
            if !holding {
                return true;
            }
            match e {
                egui::Event::Key { key, pressed, .. } if *key == held.key => {
                    if *pressed {
                        return false;
                    }
                    holding = false;
                }
                egui::Event::WindowFocused(false) => holding = false,
                _ => {}
            }
            true
        });
    });
    if holding {
        let next = HeldKey {
            next_pass: pass + 1,
            ..held
        };
        ui.data_mut(|d| d.insert_temp(held_key_id(), next));
    } else {
        ui.data_mut(|d| d.remove::<HeldKey>(held_key_id()));
    }
}

/// 슬롯과 버튼을 가로로 그리고 이번 프레임의 사용자 동작을 돌려준다.
/// 슬롯은 `kb-record-width` 이상이고 글자가 길면 넓어진다. 버튼은 `space-xs` 뒤의 IconButton sm 이다.
/// 줄을 바꾸는 부모에서 남은 폭이 모자라면 슬롯과 버튼이 한 덩어리로 다음 줄에 간다.
pub fn key_recorder(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &KeyRecorderView<'_>,
) -> Option<KeyRecorderAction> {
    let height = view.height.unwrap_or_else(|| theme.kb_record_height());
    let labels = &view.labels;
    let (slot, enabled) = match view.state {
        KeyRecorderState::Empty => (KbRecordSlot::AnyKeyEmpty(labels.empty), true),
        KeyRecorderState::Recording => (KbRecordSlot::AnyKeyRecording(labels.recording), true),
        KeyRecorderState::Set(text) => (KbRecordSlot::Binding(text), true),
        KeyRecorderState::Invalid(text) => (KbRecordSlot::Invalid(text), true),
        KeyRecorderState::Disabled(text) => (KbRecordSlot::Binding(text), false),
    };
    let recording = view.state == KeyRecorderState::Recording;
    let role = button_role(view.state);
    let interactive = view.interactive;

    if interactive && enabled {
        drop_held_key_presses(ui);
    }

    // 버튼 자리는 버튼이 없는 상태에도 든다.
    let width = kb_record_slot_width(ui, theme, slot, theme.kb_record_width())
        + theme.spacing_xs
        + LogicalPx(ControlSize::Sm.height(theme));
    crate::controls::inline_row::inline_row(ui, Some(width), height, |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let mut slot_resp = kb_record_slot_drawn(
            ui,
            theme,
            slot,
            theme.kb_record_width(),
            height,
            enabled,
            interactive,
        );
        if interactive && enabled && !recording && !labels.tooltip.is_empty() {
            slot_resp = slot_resp.on_hover_text(labels.tooltip);
        }

        // 버튼이 없는 상태에도 자리는 차지한다(보이지 않게 그린다).
        let builder = if role.is_some() {
            egui::UiBuilder::new()
        } else {
            egui::UiBuilder::new().invisible()
        };
        let button = ui.scope_builder(builder, |ui| {
            IconButton::new()
                .size(ControlSize::Sm)
                .enabled(role.is_some())
                .interactive(interactive)
                .show(ui, theme, &|ui, rect, color| {
                    tasty_icons::CLOSE
                        .image(rect.width(), color)
                        .paint_at(ui, rect);
                })
        });
        let mut button_resp = button.inner;
        if interactive && let Some(role) = role {
            let name = match role {
                ButtonRole::Clear => labels.clear,
                ButtonRole::Cancel => labels.cancel,
            };
            if !name.is_empty() {
                button_resp = button_resp.on_hover_text(name);
            }
        }

        // 누른 순간의 역할을 뗄 때까지 지킨다. 누르는 동안 녹화가 끝나 역할이 바뀌어도 뗄 때는 누른 역할이다.
        let pressed_role_id = button_resp.id.with("pressed_role");
        let pressed_role = ui.data(|d| d.get_temp::<ButtonRole>(pressed_role_id));
        let pressing = button_resp.is_pointer_button_down_on();
        if pressing {
            if pressed_role.is_none()
                && let Some(role) = role
            {
                ui.data_mut(|d| d.insert_temp(pressed_role_id, role));
            }
        } else if pressed_role.is_some() {
            ui.data_mut(|d| d.remove::<ButtonRole>(pressed_role_id));
        }
        if let Some(role) = pressed_role.or(role)
            && button_resp.clicked()
        {
            return Some(match role {
                ButtonRole::Clear => KeyRecorderAction::Clear,
                ButtonRole::Cancel => KeyRecorderAction::Cancel,
            });
        }
        if !enabled || !interactive {
            return None;
        }
        let id = slot_resp.id;
        if recording {
            // 슬롯을 떠나면 녹화를 끝내고 이전 값을 둔다. 버튼 클릭은 위에서 이미 처리했다. 버튼을 누르는 동안
            // egui 가 슬롯의 포커스를 거두지만 이는 떠남이 아니다(정본의 onMouseDown 포커스 이동 막기).
            let on_button = button_resp.hovered() || pressing;
            if (slot_resp.lost_focus() && !on_button)
                || (slot_resp.clicked_elsewhere() && !button_resp.hovered())
            {
                return Some(KeyRecorderAction::Cancel);
            }
            // 녹화 중 모든 키는 녹화의 것이다. 슬롯이 포커스를 잡고 Tab·화살표·Escape 로 놓지 않는다.
            // 호스트가 녹화를 끝낼 때 바로 풀 수 있게 잠근 슬롯을 적어 둔다.
            ui.data_mut(|d| d.insert_temp(locked_slot_id(), id));
            ui.memory_mut(|m| {
                m.request_focus(id);
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
            None
        } else {
            // 녹화가 끝난 슬롯은 일반 키보드 탐색으로 돌아온다.
            if ui.memory(|m| m.has_focus(id)) {
                ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter::default()));
            }
            if ui.data(|d| d.get_temp::<egui::Id>(locked_slot_id())) == Some(id) {
                ui.data_mut(|d| d.remove::<egui::Id>(locked_slot_id()));
            }
            slot_resp
                .clicked()
                .then_some(KeyRecorderAction::StartRecording)
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_role_follows_the_state() {
        assert_eq!(button_role(KeyRecorderState::Empty), None);
        assert_eq!(
            button_role(KeyRecorderState::Recording),
            Some(ButtonRole::Cancel)
        );
        assert_eq!(
            button_role(KeyRecorderState::Set("Ctrl+C")),
            Some(ButtonRole::Clear)
        );
        assert_eq!(
            button_role(KeyRecorderState::Invalid("ctrl+nokey")),
            Some(ButtonRole::Clear)
        );
        assert_eq!(button_role(KeyRecorderState::Disabled("enter")), None);
    }

    /// 버튼 자리는 모든 상태에서 같은 폭을 차지해 슬롯이 움직이지 않는다.
    #[test]
    fn every_state_takes_the_same_width() {
        let theme = tasty_themes::mocha_fallback();
        let labels = KeyRecorderLabels {
            empty: "None",
            recording: "Press a key...",
            clear: "Clear",
            cancel: "Cancel",
            tooltip: "Click, then press a key",
        };
        let states = [
            KeyRecorderState::Empty,
            KeyRecorderState::Recording,
            KeyRecorderState::Set("Esc"),
            KeyRecorderState::Invalid("q"),
            KeyRecorderState::Disabled("enter"),
        ];
        let ctx = tasty_egui_theme::new_context();
        let mut widths = Vec::new();
        for state in states {
            // 그리기 결과(FullOutput)는 이 시험이 재는 폭과 상관없어 버린다.
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let start = ui.cursor().min.x;
                        let resp = ui.horizontal(|ui| {
                            key_recorder(
                                ui,
                                &theme,
                                &KeyRecorderView {
                                    state,
                                    height: None,
                                    labels,
                                    interactive: true,
                                },
                            )
                        });
                        widths.push(resp.response.rect.right() - start);
                    })
                });
            })
            .textures_delta
            .clear();
        }
        assert!(
            widths.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01),
            "{widths:?}"
        );
    }

    const LABELS: KeyRecorderLabels<'static> = KeyRecorderLabels {
        empty: "None",
        recording: "Press a key...",
        clear: "Clear",
        cancel: "Cancel",
        tooltip: "Click, then press a key",
    };

    /// 한 프레임: 포커스를 받을 수 있는 버튼 하나와 녹화기 둘(살아 있는 것, 고정 표의 녹화 중 행)을 그린다.
    /// 버튼 id 와 살아 있는 녹화기의 동작을 돌려준다.
    fn frame(
        ctx: &egui::Context,
        theme: &tasty_type_appearance::theme::Theme,
        live: KeyRecorderState<'_>,
        focus_button: bool,
    ) -> (egui::Id, Option<KeyRecorderAction>) {
        let mut out = (egui::Id::NULL, None);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let other = ui.button("other");
                    if focus_button {
                        other.request_focus();
                    }
                    out.0 = other.id;
                    out.1 = ui
                        .push_id("live", |ui| {
                            key_recorder(
                                ui,
                                theme,
                                &KeyRecorderView {
                                    state: live,
                                    height: None,
                                    labels: LABELS,
                                    interactive: true,
                                },
                            )
                        })
                        .inner;
                    for (i, state) in [KeyRecorderState::Recording, KeyRecorderState::Set("Esc")]
                        .into_iter()
                        .enumerate()
                    {
                        ui.push_id(("fixed", i), |ui| {
                            let action = key_recorder(
                                ui,
                                theme,
                                &KeyRecorderView {
                                    state,
                                    height: None,
                                    labels: LABELS,
                                    interactive: false,
                                },
                            );
                            assert_eq!(action, None, "a fixed view answers nothing");
                        });
                    }
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    /// 고정 표의 녹화 중 행은 포커스를 요청하지 않는다. 뒤에 그려도 다른 컨트롤의 포커스가 그대로다.
    #[test]
    fn a_fixed_view_leaves_the_focus_where_it_is() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let (button, _) = frame(&ctx, &theme, KeyRecorderState::Set("Esc"), true);
        for _ in 0..3 {
            frame(&ctx, &theme, KeyRecorderState::Set("Esc"), false);
        }
        assert_eq!(ctx.memory(|m| m.focused()), Some(button));
    }

    /// 살아 있는 녹화기가 녹화 중 포커스를 잡고, 그 포커스를 다른 컨트롤이 가져가면 취소를 돌려준다.
    /// 고정 표의 녹화 중 행은 살아 있는 녹화기의 포커스를 가져가지 않는다.
    #[test]
    fn recording_ends_when_the_slot_loses_focus() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let mut button = egui::Id::NULL;
        for _ in 0..3 {
            let (b, action) = frame(&ctx, &theme, KeyRecorderState::Recording, false);
            assert_eq!(action, None);
            button = b;
        }
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_some() && focused != Some(button), "{focused:?}");
        // 앞에 그린 컨트롤이 포커스를 가져간다. 같은 프레임에 녹화기가 취소를 돌려주고 포커스를 되찾지 않는다.
        let (button, action) = frame(&ctx, &theme, KeyRecorderState::Recording, true);
        assert_eq!(action, Some(KeyRecorderAction::Cancel));
        assert_eq!(ctx.memory(|m| m.focused()), Some(button));
    }

    /// 살아 있는 녹화기 하나와 그 뒤의 버튼 하나를 그리는 패스 하나. 녹화기의 동작, 녹화기 줄의 사각형, 뒤 버튼의 id 를
    /// 돌려준다.
    fn pass(
        ctx: &egui::Context,
        theme: &tasty_type_appearance::theme::Theme,
        state: KeyRecorderState<'_>,
        events: Vec<egui::Event>,
    ) -> (Option<KeyRecorderAction>, egui::Rect, egui::Id) {
        let mut out = (None, egui::Rect::NOTHING, egui::Id::NULL);
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let row = ui.horizontal(|ui| {
                        key_recorder(
                            ui,
                            theme,
                            &KeyRecorderView {
                                state,
                                height: None,
                                labels: LABELS,
                                interactive: true,
                            },
                        )
                    });
                    out.0 = row.inner;
                    out.1 = row.response.rect;
                    out.2 = ui.button("next").id;
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// 호스트 하나: 값과 녹화 상태를 들고, 받은 동작을 그대로 적용한다(갤러리 예제와 같다).
    struct Host {
        value: &'static str,
        recording: bool,
        actions: Vec<KeyRecorderAction>,
    }

    impl Host {
        fn state(&self) -> KeyRecorderState<'static> {
            if self.recording {
                KeyRecorderState::Recording
            } else if self.value.is_empty() {
                KeyRecorderState::Empty
            } else {
                KeyRecorderState::Set(self.value)
            }
        }

        fn pass(
            &mut self,
            ctx: &egui::Context,
            theme: &tasty_type_appearance::theme::Theme,
            events: Vec<egui::Event>,
        ) -> (egui::Rect, egui::Id) {
            let (action, rect, next) = pass(ctx, theme, self.state(), events);
            if let Some(action) = action {
                self.actions.push(action);
                match action {
                    KeyRecorderAction::StartRecording => self.recording = true,
                    KeyRecorderAction::Cancel => self.recording = false,
                    KeyRecorderAction::Clear => self.value = "",
                }
            }
            (rect, next)
        }
    }

    /// 녹화 중 Cancel 을 누르는 패스와 떼는 패스를 나눠도 동작은 Cancel 하나이고 이전 값이 남는다.
    /// 누르는 패스에 egui 가 슬롯 포커스를 거두지만 취소로 보지 않고, 뗄 때까지 버튼 역할이 Cancel 이다.
    #[test]
    fn pressing_and_releasing_cancel_is_one_cancel() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let mut host = Host {
            value: "Esc",
            recording: true,
            actions: Vec::new(),
        };
        let mut rect = egui::Rect::NOTHING;
        for _ in 0..3 {
            rect = host.pass(&ctx, &theme, Vec::new()).0;
        }
        // 버튼은 줄의 오른쪽 끝에 있다.
        let at = egui::pos2(rect.right() - 4.0, rect.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        host.pass(&ctx, &theme, vec![egui::Event::PointerMoved(at)]);
        host.pass(&ctx, &theme, vec![button(true)]);
        assert_eq!(host.actions, Vec::new(), "pressing is not leaving");
        host.pass(&ctx, &theme, vec![button(false)]);
        host.pass(&ctx, &theme, Vec::new());
        assert_eq!(host.actions, vec![KeyRecorderAction::Cancel]);
        assert_eq!((host.value, host.recording), ("Esc", false));
    }

    /// 녹화가 키를 받아 끝난 뒤에는 Tab 이 포커스를 슬롯 다음 컨트롤(지우기 버튼)로 옮긴다.
    #[test]
    fn tab_leaves_the_slot_after_a_key_is_set() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let mut host = Host {
            value: "Esc",
            recording: true,
            actions: Vec::new(),
        };
        for _ in 0..3 {
            host.pass(&ctx, &theme, Vec::new());
        }
        let slot = ctx.memory(|m| m.focused());
        assert!(slot.is_some());
        // 호스트가 q 를 값으로 받고 녹화를 끝냈다.
        host.value = "Q";
        host.recording = false;
        host.pass(&ctx, &theme, Vec::new());
        let (_, next) = host.pass(&ctx, &theme, vec![key(egui::Key::Tab, true)]);
        host.pass(&ctx, &theme, vec![key(egui::Key::Tab, false)]);
        let focused = ctx.memory(|m| m.focused());
        assert!(
            focused.is_some() && focused != slot && focused != Some(next),
            "{focused:?}"
        );
        // 한 번 더 Tab 이면 녹화기 뒤의 컨트롤이다.
        host.pass(&ctx, &theme, vec![key(egui::Key::Tab, true)]);
        host.pass(&ctx, &theme, vec![key(egui::Key::Tab, false)]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(next));
        assert_eq!(host.actions, Vec::new());
    }

    /// 값으로 받은 Enter 를 계속 눌러 생긴 반복은 포커스가 남은 슬롯을 다시 녹화로 만들지 않는다.
    /// 그 키를 뗀 뒤 따로 누른 Enter 는 평소대로 녹화를 시작한다.
    #[test]
    fn the_held_recorded_key_does_not_start_again() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let mut host = Host {
            value: "Esc",
            recording: true,
            actions: Vec::new(),
        };
        for _ in 0..3 {
            host.pass(&ctx, &theme, Vec::new());
        }
        // 호스트가 Enter 누름을 값으로 받고 녹화를 끝냈다. 그 누름은 egui 에 가지 않았다.
        host.value = "Enter";
        host.recording = false;
        note_recorded_key(&ctx, egui::Key::Enter);
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, true)]);
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, true)]);
        assert_eq!(host.actions, Vec::new(), "the repeat starts nothing");
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, false)]);
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, true)]);
        assert_eq!(host.actions, vec![KeyRecorderAction::StartRecording]);
    }

    /// 녹화 중인 호스트 하나를 만들고 슬롯이 포커스를 잡을 때까지 그린다. 슬롯 id 를 돌려준다.
    fn recording_host(
        ctx: &egui::Context,
        theme: &tasty_type_appearance::theme::Theme,
    ) -> (Host, egui::Id) {
        let mut host = Host {
            value: "Esc",
            recording: true,
            actions: Vec::new(),
        };
        for _ in 0..3 {
            host.pass(ctx, theme, Vec::new());
        }
        let slot = ctx
            .memory(|m| m.focused())
            .expect("the recording slot holds the focus");
        (host, slot)
    }

    /// 호스트가 키를 값으로 받아 녹화를 끝내며 잠금을 풀면, 빈 Set 패스 없이 첫 Set 패스에 함께 온 Tab 도
    /// 포커스를 슬롯 다음 컨트롤(지우기 버튼)로 옮긴다.
    #[test]
    fn a_tab_in_the_first_pass_after_the_host_ends_recording_moves_on() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let (mut host, slot) = recording_host(&ctx, &theme);
        // 호스트가 q 를 값으로 받고 녹화를 끝냈다. 같은 입력 묶음에 Tab 이 함께 왔다.
        host.value = "Q";
        host.recording = false;
        release_recording_lock(&ctx);
        let (_, next) = host.pass(
            &ctx,
            &theme,
            vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)],
        );
        let focused = ctx.memory(|m| m.focused());
        assert!(
            focused.is_some() && focused != Some(slot) && focused != Some(next),
            "{focused:?}"
        );
        host.pass(
            &ctx,
            &theme,
            vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)],
        );
        assert_eq!(ctx.memory(|m| m.focused()), Some(next));
        assert_eq!(host.actions, Vec::new());
    }

    /// 한 패스에 값으로 받은 Enter 의 뗌과 새 Enter 누름이 함께 오면, 뗌 뒤의 누름은 평소대로 녹화를 시작한다.
    #[test]
    fn a_new_press_after_the_release_in_one_pass_starts_recording() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let (mut host, _) = recording_host(&ctx, &theme);
        host.value = "Enter";
        host.recording = false;
        release_recording_lock(&ctx);
        note_recorded_key(&ctx, egui::Key::Enter);
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, true)]);
        assert_eq!(host.actions, Vec::new(), "the repeat starts nothing");
        host.pass(
            &ctx,
            &theme,
            vec![key(egui::Key::Enter, false), key(egui::Key::Enter, true)],
        );
        assert_eq!(host.actions, vec![KeyRecorderAction::StartRecording]);
    }

    /// 기억한 키가 남은 채 녹화기를 그리지 않는 패스가 지나면(그 사이 뗌을 못 봤을 수 있다) 기억을 버린다.
    /// 다시 그린 슬롯에 누른 Enter 는 녹화를 시작한다.
    #[test]
    fn a_pass_without_the_recorder_forgets_the_held_key() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let (mut host, slot) = recording_host(&ctx, &theme);
        host.value = "Enter";
        host.recording = false;
        release_recording_lock(&ctx);
        note_recorded_key(&ctx, egui::Key::Enter);
        // 다른 페이지: 녹화기를 그리지 않는다. 뗌은 이 패스에 지나갔다.
        ctx.run_pass(
            egui::RawInput {
                events: vec![key(egui::Key::Enter, false)],
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |_| {}));
            },
        )
        .textures_delta
        .clear();
        // 돌아와 슬롯에 포커스를 두고 Enter 를 누른다.
        ctx.memory_mut(|m| m.request_focus(slot));
        host.pass(&ctx, &theme, vec![key(egui::Key::Enter, true)]);
        assert_eq!(host.actions, vec![KeyRecorderAction::StartRecording]);
    }
}
