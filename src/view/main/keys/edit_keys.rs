//! 메인 창의 편집 키(복사·잘라내기·붙여넣기) 판정 입구. host egui 입력칸이 키보드를 가진 동안
//! 바인딩 판정을 egui-winit과 단축키 디스패치보다 먼저 한 번 한다. 보류한 키의 결과는 창의 GPU 상태가
//! 정하고, 넘길 키는 App이 이 창의 평소 이벤트 경로로 재생한다. 계약: `docs/design/policies/key-mapping.md`.

use winit::event::WindowEvent;

use super::super::MainView;
use crate::adapters::ui::input::edit_key::{EditBindings, EditKey};
use crate::adapters::ui::input::edit_target::edit_port;
use crate::adapters::ui::input::key_nodes::{focused_surface_takes_egui, graph_text_input_active};
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::gfx::gpu::edit_keys::{EditKeyOwner, EguiKey};
use crate::input::tree::{InputPort, NodeEditor, SurfacePort};
use crate::runtime::engine::engine_read::EngineRead;
use crate::view::ui::View;

impl MainView {
    /// 편집 키 판정의 결과를 이벤트 경로에 넘긴다. 판정이 키를 가져갔으면 `None`(다시 그리기만
    /// 요청한다), 아니면 이 키가 넘어가는 편집(한 번 판정 표시)이다.
    pub(in super::super) fn run_node_editor(
        &mut self,
        engine: &EngineRead<'_>,
        event: &WindowEvent,
    ) -> Option<Option<EditKey>> {
        if let Some(edit) = self.edit_replay.take() {
            return Some(Some(edit));
        }
        let port = if matches!(event, WindowEvent::KeyboardInput { .. }) {
            edit_port(self.key_decision).unwrap_or_else(|| self.current_edit_port(engine))
        } else {
            InputPort::None
        };
        let mut editor = WindowEditor {
            view: self,
            engine,
            event,
        };
        match port.edit(&mut editor) {
            EguiKey::Taken => {
                self.mark_dirty();
                None
            }
            EguiKey::Pass(edit) => Some(Some(edit)),
            EguiKey::Free => Some(None),
        }
    }

    /// 보류했던 편집이 거절되면 같은 팝업에서 누른 키의 미실행 후보만 이어 간다.
    pub(in super::super) fn continue_popup_edit(
        &mut self,
        replay: bool,
        taken: bool,
        bindings: &mut crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings,
    ) -> bool {
        let owner = self
            .key_bindings
            .after_popup_edit
            .as_ref()
            .map(|edit| edit.owner);
        let previous = self.held_popup_edit.take();
        if replay && let Some(held) = previous {
            if owner != Some(held.owner) {
                return false;
            }
            self.key_bindings = held.plan;
            *bindings = held.commands;
        } else if taken
            && (self.base.gpu.edit_keys_busy() || self.plugin_edit_ask.is_some())
            && let Some(owner) = owner
        {
            self.held_popup_edit = Some(HeldPopupEdit {
                owner,
                plan: std::mem::take(&mut self.key_bindings),
                commands: std::mem::take(bindings),
            });
        }
        true
    }

    fn current_edit_port(&self, engine: &EngineRead<'_>) -> InputPort {
        if let Some(id) = self.state.plugin_popup_key_target() {
            return InputPort::Popup(PopupNode::Plugin(id));
        }
        if self.state.window_keys_to_overlay() {
            return InputPort::Widget;
        }
        if focused_surface_takes_egui(&self.state, engine)
            && let Some(id) = self.state.focused_surface_id(engine)
        {
            return InputPort::EguiSurface(SurfacePort { id, key: None });
        }
        crate::adapters::ui::input::key_nodes::edit_key_surface(&self.state, engine)
            .map_or(InputPort::None, |id| {
                InputPort::Surface(SurfacePort { id, key: None })
            })
    }

    /// 단계 6·8 의 plugin 팝업 편집 대상(`edit_target::plugin_popup_edit_target`).
    pub(in super::super) fn plugin_popup_edit_target(&self) -> Option<u64> {
        crate::adapters::ui::input::edit_target::plugin_popup_edit_target(self.key_decision, || {
            self.state.plugin_popup_key_target()
        })
    }
}

/// 플러그인 회신이나 egui 패스를 기다리는 동안 원래 팝업 키와 아직 시도하지 않은 단축키를 보관한다.
pub(in super::super) struct HeldPopupEdit {
    owner: tasty_model::NodeKey,
    plan: crate::adapters::ui::input::key_level::BindingPlan,
    commands: crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings,
}

struct WindowEditor<'a, 'engine> {
    view: &'a mut MainView,
    engine: &'a EngineRead<'engine>,
    event: &'a WindowEvent,
}

impl NodeEditor for WindowEditor<'_, '_> {
    fn popup(&mut self, id: u64) -> Option<EguiKey> {
        self.view
            .judge_plugin_popup_edit_key(self.engine, self.event, id)
    }
    fn surface(&mut self, port: SurfacePort) -> Option<EguiKey> {
        self.view
            .judge_plugin_surface_edit_key(self.engine, self.event, port)
    }
    fn egui_surface(&mut self, port: SurfacePort) -> EguiKey {
        let (typing, inactive) = surface_edit_target(&self.view.state, self.engine, port);
        self.host(typing, inactive)
    }
    fn host(&mut self, target: bool, input_surface: bool) -> EguiKey {
        let entry = edit_key_entry(
            target,
            input_surface,
            self.view.base.gpu.egui_input_pending(),
            self.view.base.gpu.edit_keys_busy(),
        );
        let bindings = || {
            Some(EditBindings::from_settings(
                &self.engine.settings.keybindings,
            ))
        };
        let window = &self.view.base.winit;
        let gpu = &mut self.view.base.gpu;
        match entry {
            EditKeyEntry::Free => EguiKey::Free,
            EditKeyEntry::Judge => {
                gpu.set_edit_bindings(if target { bindings() } else { None });
                gpu.judge_egui_key(window, self.event, EditKeyOwner::Window)
            }
            EditKeyEntry::Unsettled => {
                gpu.set_edit_bindings(bindings());
                gpu.judge_unsettled_egui_key(window, self.event)
            }
        }
    }
}

/// 키 경로가 방문한 잎에서 입력칸 포커스와 클릭 뒤 재판정 대상을 가른다.
fn surface_edit_target(
    state: &crate::state::MainViewState,
    engine: &EngineRead<'_>,
    port: SurfacePort,
) -> (bool, bool) {
    let surface = match port.key {
        Some(key) => engine.read_surface_key(key),
        None => engine.find_surface_by_id(port.id),
    };
    let active = surface.and_then(|surface| {
        if let Some(panel) = surface.explorer() {
            Some(
                state
                    .explorer_views
                    .get(panel.id)
                    .is_some_and(|view| view.text_input_active()),
            )
        } else {
            graph_text_input_active(state, surface)
        }
    });
    (active == Some(true), active == Some(false))
}

/// 편집 키 판정 입구가 키 하나를 보내는 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum EditKeyEntry {
    /// 판정하지 않는다. 기존 경로(탐색기 파일 액션 등)가 받는다.
    Free,
    /// 공통 판정. 대상이 아니면 바인딩 없이 판정해 보류 중인 키 뒤에 줄만 세운다.
    Judge,
    /// 입력칸 포커스가 아직 정해지지 않았다. 직전 렌더의 포커스 값은 그 뒤 egui 입력(입력칸 클릭 등)이
    /// 바꿀 수 있으므로, 그 입력이 처리된 뒤 이 키를 새로 판정하게 GPU 판정에 맡긴다.
    Unsettled,
}

/// `target`: 키를 host egui 입력칸이 받는다(직전 렌더 기준). `input_surface`: 탐색기나 그래프에
/// 포커스가 있고 입력칸은 비활성이다. `pending`: egui가 아직 처리하지 않은 입력이 있다. `busy`: 보류한 키가 있다.
pub(in super::super) fn edit_key_entry(
    target: bool,
    input_surface: bool,
    pending: bool,
    busy: bool,
) -> EditKeyEntry {
    if target {
        EditKeyEntry::Judge
    } else if input_surface && pending {
        EditKeyEntry::Unsettled
    } else if busy {
        EditKeyEntry::Judge
    } else {
        EditKeyEntry::Free
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_edit_keys_wait_for_clicks_and_judge_focused_fields() {
        use crate::adapters::ui::input::key_nodes::graph_input_tests::graph_scene;

        for child in [false, true] {
            for focused in [false, true] {
                let (state, session, sid) = graph_scene(child, focused);
                let port = SurfacePort { id: sid, key: None };
                let (typing, inactive) = surface_edit_target(&state, &session.read(), port);
                let entry = |pending| edit_key_entry(typing, inactive, pending, false);
                if focused {
                    assert_eq!(entry(false), EditKeyEntry::Judge);
                    assert_eq!(entry(true), EditKeyEntry::Judge);
                } else {
                    assert_eq!(entry(false), EditKeyEntry::Free);
                    assert_eq!(entry(true), EditKeyEntry::Unsettled);
                }
            }
        }
    }

    /// 탐색기 목록에 포커스가 있던 직후 미처리 입력(입력칸 클릭)이 있으면 GPU 판정에 가고, 없으면 기존
    /// 경로로 간다. 입력칸이 포커스를 가졌으면 늘 공통 판정이다.
    #[test]
    fn an_explorer_key_after_unprocessed_input_reaches_the_judgment() {
        assert_eq!(
            edit_key_entry(false, true, true, false),
            EditKeyEntry::Unsettled
        );
        assert_eq!(
            edit_key_entry(false, true, false, false),
            EditKeyEntry::Free
        );
        assert_eq!(
            edit_key_entry(true, false, false, false),
            EditKeyEntry::Judge
        );
        assert_eq!(
            edit_key_entry(false, false, true, false),
            EditKeyEntry::Free
        );
        assert_eq!(
            edit_key_entry(false, false, false, true),
            EditKeyEntry::Judge
        );
    }
}
