//! 팝업 내용의 Tab 순서 끝을 알아낸다. egui 는 끝에서 처음으로 돌 뿐 그 사실을 밖에 알리지 않는다.
//!
//! 앞으로 나감은 누른 패스에서 포커스를 받은 위젯이 없는 것으로 안다. 뒤로 나감은 Shift+Tab 을 누른 패스의 맨 앞에
//! 보이지 않는 정지점([`start_stop`])을 두고, 첫 위젯에서 물러난 포커스가 거기 오는 것으로 안다. egui 가 그 포커스를 다음
//! 패스에 옮기므로 뒤로 나감은 한 패스 늦게 안다.
//!
//! 알림을 쓰지 않는 호스트에서도 포커스는 전과 같이 내용 안에서 돈다. 호스트가 포커스를 가져가 `focused` 가 거짓이 되면 돌아간
//! 위젯의 포커스를 걷는다.

use egui::{Context, Event, FocusDirection, Id, Key, Rect, Sense};
use tasty_plugin_protocol::FocusExitWire;

fn start_stop() -> Id {
    Id::unique("tasty_plugin_sdk.focus_start")
}

/// 팝업 하나의 Tab 기록.
#[derive(Default)]
pub(super) struct FocusEdge {
    /// 직전 패스에 호스트의 키 포커스가 이 내용에 있었는지.
    focused: bool,
    /// 끝을 지난 뒤 다른 누름이 없었다. 이때 호스트 포커스가 떠나면 내용의 포커스를 걷는다.
    left: bool,
    exit: Option<FocusExitWire>,
}

impl FocusEdge {
    /// 이번 렌더에서 지난 끝. 새 렌더가 시작하면 지운다.
    pub(super) fn exit(&self) -> Option<FocusExitWire> {
        self.exit
    }

    pub(super) fn start_render(&mut self) {
        self.exit = None;
    }

    /// 내용을 그리기 전에 부른다.
    pub(super) fn begin(&mut self, ctx: &Context) {
        let focused = ctx.input(|i| i.focused);
        let tab = tab_press(ctx);
        if ctx.memory(|m| m.focused()) == Some(start_stop()) {
            // 직전 패스의 Shift+Tab 이 첫 위젯을 지났다. 정지점 대신 마지막 위젯으로 돌린다.
            ctx.memory_mut(|m| {
                m.stop_text_input();
                if tab.is_none() {
                    m.move_focus(FocusDirection::Previous);
                }
            });
            if focused {
                self.leave(FocusExitWire::Backward);
            }
        }
        if focused && pressed(ctx) {
            self.left = false;
        }
        if !focused && std::mem::take(&mut self.left) {
            // 정지점이 egui 가 다음 위젯에 주려던 포커스를 받아 없앤다.
            place_start_stop(ctx);
            ctx.memory_mut(|m| {
                m.stop_text_input();
                m.move_focus(FocusDirection::None);
            });
        }
        if let Some(exit) = tab {
            if focused && !self.focused {
                // Tab 으로 들어왔다. 지난번 자리가 아니라 들어온 쪽 끝에서 시작한다.
                ctx.memory_mut(|m| {
                    m.stop_text_input();
                    m.move_focus(match exit {
                        FocusExitWire::Forward => FocusDirection::Next,
                        FocusExitWire::Backward => FocusDirection::Previous,
                    });
                });
            }
            if exit == FocusExitWire::Backward {
                place_start_stop(ctx);
            }
        }
    }

    /// 내용을 그린 뒤에 부른다.
    pub(super) fn end(&mut self, ctx: &Context) {
        self.focused = ctx.input(|i| i.focused);
        let Some(exit) = tab_press(ctx) else {
            return;
        };
        let at = ctx.memory(|m| m.focused());
        if at == Some(start_stop()) {
            ctx.memory_mut(|m| m.stop_text_input());
        }
        // 모달이 떠 있으면 포커스는 모달 안에서 돈다.
        let nowhere = at.is_none_or(|id| id == start_stop());
        if self.focused && nowhere && ctx.memory(|m| m.top_modal_layer()).is_none() {
            self.leave(exit);
        }
    }

    fn leave(&mut self, exit: FocusExitWire) {
        self.exit = Some(exit);
        self.left = true;
    }
}

/// 이 패스에 마지막으로 누른 Tab 의 방향. egui 도 마지막 것만 따른다.
fn tab_press(ctx: &Context) -> Option<FocusExitWire> {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|event| match event {
            Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } => Some(if modifiers.shift {
                FocusExitWire::Backward
            } else {
                FocusExitWire::Forward
            }),
            _ => None,
        })
    })
}

fn pressed(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(
                event,
                Event::Key { pressed: true, .. } | Event::PointerButton { pressed: true, .. }
            )
        })
    })
}

fn place_start_stop(ctx: &Context) {
    ctx.root_ui(|ui| {
        let at = Rect::from_min_size(ui.max_rect().min, egui::Vec2::ZERO);
        ui.interact(at, start_stop(), Sense::FOCUSABLE);
    });
}
