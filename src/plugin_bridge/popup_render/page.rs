//! 계정 창의 페이지: 플러그인 팝업 인스턴스 하나를 창이 준 자리에 그리고 그 자리의 입력을 보낸다. 팝업과 같은 mesh
//! 채널·입력 수집·송신 판정을 쓴다. 팝업 선언의 크기·배치·껍데기·Esc 처리는 쓰지 않는다. 자리와 닫기는 계정 창이 정한다.

use egui::{Context, Rect};
use tasty_plugin_protocol::{
    FocusExitWire, ModifiersWire, PopupSetContextParams, RawInputEventWire, ThemeWire,
};

use super::plugin_keys::{KeyRoutes, PassKeyEvent, pass_keys};
use super::{
    MeshContent, MeshRoutes, PopupMeshPaint, collect_mesh_popup_input, context_to_send,
    is_user_activation, map_modifiers, next_edit_seq, sends_edit,
};
use crate::app::plugins::plugin_display::MeshFrame;
use crate::plugin_bridge::{MeshForwardCommon, PassKey, PluginKeyBindings};

/// 페이지의 포커스 정지점. 창에는 페이지가 하나뿐이라 id 도 하나다.
pub(crate) fn page_stop() -> egui::Id {
    egui::Id::unique("accounts_window.page")
}

/// 플러그인 페이지가 키 포커스를 쥐고 있는지. 편집 키 판정이 이때 복사·잘라내기·붙여넣기를 그대로 페이지에 보낸다.
pub(crate) fn page_has_focus(ctx: &Context) -> bool {
    ctx.memory(|m| m.has_focus(page_stop()))
}

/// 계정 창이 여는 페이지 인스턴스 하나의 표시·입력 기록.
pub(crate) struct MeshPage {
    instance: u64,
    plugin: String,
    forward: MeshForwardCommon,
    keys: PluginKeyBindings,
    frame: Option<(u64, MeshFrame)>,
    repaint: bool,
    had_focus: bool,
    /// 마지막으로 복사·잘라내기를 보낸 순번(`next_edit_seq`).
    edit_sent: Option<u64>,
    /// 사용자의 누름을 보냈고 아직 App 이 기록하지 않았다.
    activated: bool,
    /// 페이지가 알린 Tab. 다음 그리기에서 포커스를 옮긴다.
    exit: Option<FocusExitWire>,
    /// 직전 패스에 페이지 밖에서 누른 Tab 의 수식 키. egui 는 Shift+Tab 의 포커스를 다음 패스에 옮긴다.
    tab_outside: Option<ModifiersWire>,
}

impl MeshPage {
    pub(crate) fn new(instance: u64, plugin: String) -> Self {
        Self {
            instance,
            plugin,
            forward: MeshForwardCommon::default(),
            keys: PluginKeyBindings::default(),
            frame: None,
            repaint: false,
            had_focus: false,
            edit_sent: None,
            activated: false,
            exit: None,
            tab_outside: None,
        }
    }

    pub(crate) fn instance(&self) -> u64 {
        self.instance
    }

    pub(crate) fn plugin(&self) -> &str {
        &self.plugin
    }

    pub(crate) fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// GPU 가 디코드할 프레임.
    pub(crate) fn frames(&self) -> &[(u64, MeshFrame)] {
        self.frame.as_slice()
    }

    /// 가진 프레임의 (순번, 세대). App 이 매니저의 새 프레임과 견준다.
    pub(crate) fn frame_stamp(&self) -> Option<(u64, u64)> {
        self.frame
            .as_ref()
            .map(|(_, f)| (f.frame.frame_seq, f.frame.generation))
    }

    pub(crate) fn set_frame(&mut self, frame: MeshFrame) {
        self.frame = Some((self.instance, frame));
    }

    /// 플러그인이 입력 없이 다시 그리기를 요청했다.
    pub(crate) fn request_repaint(&mut self) {
        self.repaint = true;
    }

    /// 다음 context 에 전체 텍스처를 요청한다.
    pub(crate) fn request_full_textures(&mut self) {
        self.forward.pending_full = true;
    }

    pub(crate) fn edit_sent(&self) -> Option<u64> {
        self.edit_sent
    }

    pub(crate) fn take_activated(&mut self) -> bool {
        std::mem::take(&mut self.activated)
    }

    /// 페이지의 Tab 이 끝을 지났다. 그동안 포커스가 떠났으면 다음 그리기에서 버린다.
    pub(crate) fn leave(&mut self, exit: FocusExitWire) {
        self.exit = Some(exit);
    }

    /// 페이지 본문을 그릴 자리와 포커스 정지점을 만든다. 본문을 누르면 포커스를 받는다. Tab·화살표는 페이지 안에서
    /// 쓰므로 host 포커스를 옮기지 않고, 페이지가 끝을 지났다고 알리면([`Self::leave`]) 그때 옮긴다. 첫 프레임이 있을
    /// 때만 부른다.
    pub(crate) fn paint(&mut self, ui: &mut egui::Ui, area: Rect) {
        if let Some(exit) = self.exit.take()
            && page_has_focus(ui.ctx())
        {
            // 정지점을 만들기 전에 정해야 이번 패스에 옮긴다. 뒤로 옮기기와 끝에서 도는 것은 다음 패스에 끝난다.
            ui.memory_mut(|m| {
                m.move_focus(match exit {
                    FocusExitWire::Forward => egui::FocusDirection::Next,
                    FocusExitWire::Backward => egui::FocusDirection::Previous,
                });
            });
            ui.ctx().request_repaint();
        }
        let stop = ui.interact(area, page_stop(), egui::Sense::click());
        let pressed = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| area.contains(p))
        });
        if pressed && stop.contains_pointer() {
            stop.request_focus();
        }
        if ui.memory(|m| m.has_focus(stop.id)) {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    stop.id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
        }
        ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
            rect: area,
            callback: std::sync::Arc::new(PopupMeshPaint {
                instance: self.instance,
                region: crate::plugin_bridge::mesh_region_of(area, ui.ctx().pixels_per_point()),
            }),
        }));
    }

    /// 이 패스에 페이지로 보낼 context. 크기·테마·포커스·입력이 그대로면 `None` 이다. 첫 프레임을 기다리는 동안에도
    /// 불러야 플러그인이 첫 프레임을 그린다. 그동안의 입력은 보이지 않는 본문에 가므로 보내지 않는다.
    pub(crate) fn context(
        &mut self,
        ctx: &Context,
        layer: egui::LayerId,
        area: Rect,
    ) -> Option<PopupSetContextParams> {
        let shown = self.has_frame();
        let focused = shown && page_has_focus(ctx);
        let keys = pass_keys(ctx);
        let mut routes = self.keys.route(
            keys.iter().map(|k| PassKey {
                key: k.key,
                pressed: k.pressed,
            }),
            focused.then_some(self.instance),
        );
        // 누르고 있는 키의 반복은 처음 받은 페이지로 가지만, 페이지를 나간 뒤의 Tab 은 창의 포커스만 옮긴다.
        let tab_press = |k: &PassKeyEvent| k.pressed && k.key == egui::Key::Tab;
        if !focused {
            for (_, to) in keys.iter().zip(&mut routes).filter(|(k, _)| tab_press(k)) {
                *to = None;
            }
        }
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        // 토스트처럼 위에 그린 레이어가 덮은 자리의 포인터는 페이지 몫이 아니다.
        let covered = !shown
            || pointer.is_some_and(|p| ctx.layer_id_at(p).is_some_and(|above| above != layer));
        let mut raw_input = collect_mesh_popup_input(
            ctx,
            area,
            pointer,
            &|_| covered,
            focused,
            MeshRoutes {
                pointer: &mut self.forward.pointer,
                keys: KeyRoutes {
                    routes: &routes,
                    instance: self.instance,
                },
            },
            &[],
        );
        // 이번 패스의 Tab 으로 들어왔으면 그 Tab 이 위에서 이미 페이지로 갔다. 한 패스 늦게 들어왔으면 여기서 보낸다.
        // 페이지는 이 Tab 으로 들어온 쪽 끝의 정지점을 고른다.
        let entered = self
            .tab_outside
            .take()
            .filter(|_| focused && !self.had_focus);
        if !focused {
            self.tab_outside = keys
                .iter()
                .rev()
                .find(|k| tab_press(k))
                .map(|k| map_modifiers(&k.modifiers));
        }
        if let Some(modifiers) = entered
            && !keys.iter().any(tab_press)
        {
            raw_input
                .events
                .extend([true, false].map(|pressed| RawInputEventWire::Key {
                    key: egui::Key::Tab.name().to_string(),
                    pressed,
                    repeat: false,
                    modifiers,
                }));
        }
        if sends_edit(&raw_input) {
            self.edit_sent = Some(next_edit_seq());
        }
        self.activated |= is_user_activation(&raw_input);
        let repaint = std::mem::take(&mut self.repaint) | (self.had_focus != focused);
        self.had_focus = focused;
        let theme = {
            let th = crate::theme::theme();
            ThemeWire {
                colors: th.to_colors(),
                is_light: th.is_light,
                ui_zoom: th.ui_zoom,
            }
        };
        let ppp = ctx.pixels_per_point().max(f32::EPSILON);
        context_to_send(
            &mut self.forward,
            &MeshContent {
                instance_id: self.instance,
                plugin_id: &self.plugin,
                region: crate::plugin_bridge::mesh_region_of(area, ppp),
                ppp,
                theme: &theme,
                has_frame: shown,
            },
            raw_input,
            repaint,
        )
    }

    /// 포커스를 쥔 페이지의 조합 자리. egui 가 창의 IME 를 켜고 후보 창을 여기에 둔다.
    pub(crate) fn ime_output(&self, ctx: &Context, area: Rect) -> Option<egui::output::IMEOutput> {
        if !page_has_focus(ctx) {
            return None;
        }
        let (_, frame) = self.frame.as_ref()?;
        let caret = &frame.frame.ime_cursor.as_ref()?.cursor_rect;
        let rect = Rect::from_min_size(
            area.min + egui::vec2(caret.x, caret.y),
            egui::vec2(caret.width, caret.height),
        );
        Some(egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect,
            cursor_rect: rect,
            should_interrupt_composition: false,
        })
    }
}
