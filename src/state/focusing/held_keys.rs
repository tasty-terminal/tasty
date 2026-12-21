//! 창의 누름 표: egui 키 하나마다 뗌이 오지 않은 누름 하나와 그 누름을 받은 노드(계획 §2.9, D6 (가)).
//!
//! - 반복은 누름 노드로 간다. 누름 노드가 숨었거나 가려졌거나 없어졌으면 반복을 버린다. 포커스만 다른 노드로 옮겼다는
//!   것으로는 버리지 않는다. 누름 노드는 그 누름을 실제로 받은 자리에서 적는다: egui 에 실은 팝업 수신자(창 egui
//!   게이트)와 끝 목적지 surface(터미널·egui-mesh·attach mesh). 단축키·plugin 명령·복사 모드처럼 앞 단계가 가져간
//!   누름은 노드를 적지 않으므로 그 반복은 보통 창 키 규칙(지금 포커스)으로 간다.
//! - egui 가 그리는 다른 수신자(egui surface·주소 띠·안내·튜토리얼·무대)는 egui 의 위젯 포커스가 키를 고르므로 창이
//!   다른 노드로 보낼 수 없다. 그 누름의 반복은 그 사건의 수신자가 같을 때만 보내고, 다르면 버린다(새 포커스에 찍지
//!   않는다). 그 노드에 반복을 보내는 일은 egui 노드 입력을 노드 문맥으로 옮기는 단위(U2b) 몫이다.
//! - 뗌은 짝 누름의 수신자에게 간다: 누름을 egui 에 실었으면 지금 게이트와 관계없이 egui 입력 순서대로 싣는다(egui 의
//!   눌림 기록이 풀린다). 그 누름을 받은 plugin 팝업이 지금 수신자가 아니거나 그려지지 않아도 뗌은 그 팝업에만 간다:
//!   plugin wire 수집이 창의 키 결속으로 보낸다(`plugin_bridge::PluginKeyBindings`). 누름을 창 egui 에 싣지 않았으면
//!   (끝 목적지가 터미널·egui-mesh·attach mesh) 뗌도 창 egui 로 보내지 않는다. 터미널은 누름만 받고, mesh 에는 창이
//!   그 누름을 받은 surface 로 뗌을 따로 보낸다(`MainView::release_mesh_key`). 뗌은 그 키의 기록을 지운다.
//! - OS 포커스 상실과 모달 진입은 뗌 사건을 기다리지 않고 그 자리에서 남은 눌림을 모두 푸는 뗌을 egui 입력 끝에 싣고
//!   표를 비운다.
//! - Escape 는 누름 노드를 적지 않고 게이트 결과도 바꾸지 않는다. egui 로 가지 않은 뗌은 Esc 몫의 기록
//!   (`PopupManager::note_unfed_escape_release`)이 맡는다. 이 표에는 egui 에 실은 누름이 남아 있는지만 두어, 뗌이 오지
//!   않을 때(포커스 상실·모달 진입) 다른 키와 함께 푼다.

use super::super::MainViewState;
use crate::adapters::ui::input::key_nodes::KeyDecision;
use crate::adapters::ui::input::key_route::{KeyReceiver, Routed};
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::key_input::route::path_of_scope;
use crate::core::CoreState;
use tasty_model::NodeKey;

/// 키 사건 하나의 누름 단계.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyPhase {
    Press,
    Repeat,
    Release,
}

impl KeyPhase {
    pub(crate) fn of(pressed: bool, repeat: bool) -> Self {
        match (pressed, repeat) {
            (false, _) => Self::Release,
            (true, false) => Self::Press,
            (true, true) => Self::Repeat,
        }
    }
}

/// 누름을 받은 노드. 팝업과 surface 는 누름 때의 노드 키를 함께 적어, 같은 id 의 다른 노드(닫고 다시 연 팝업, 옮겨
/// 다시 만든 잎)를 같은 노드로 보지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PressNode {
    Popup {
        node: PopupNode,
        key: NodeKey,
    },
    Surface {
        sid: u32,
        key: NodeKey,
    },
    /// 창이 다른 노드로 보낼 수 없는 egui 수신자(모듈 머리 둘째 항목).
    Receiver(KeyReceiver),
}

#[derive(Clone, Copy, Debug)]
struct HeldPress {
    key: egui::Key,
    /// 이 누름을 받은 노드. 앞 단계가 가져간 누름은 없다.
    node: Option<PressNode>,
    /// 누름을 egui 입력에 실었는지. 실었으면 뗌도 egui 에 싣는다.
    egui: bool,
}

/// 창의 누름 표(모듈 머리).
#[derive(Clone, Debug, Default)]
pub(crate) struct HeldPresses {
    keys: Vec<HeldPress>,
    /// egui 에 실은 Escape 누름의 뗌이 아직 오지 않았다.
    escape: bool,
}

impl HeldPresses {
    fn at(&self, key: egui::Key) -> Option<usize> {
        self.keys.iter().position(|p| p.key == key)
    }

    fn entry(&mut self, key: egui::Key) -> &mut HeldPress {
        let at = match self.at(key) {
            Some(at) => at,
            None => {
                self.keys.push(HeldPress {
                    key,
                    node: None,
                    egui: false,
                });
                self.keys.len() - 1
            }
        };
        &mut self.keys[at]
    }

    /// 지금 표의 누름 노드(시험).
    #[cfg(test)]
    pub(crate) fn node_of(&self, key: egui::Key) -> Option<PressNode> {
        self.keys.iter().find(|p| p.key == key)?.node
    }
}

pub(crate) use tasty_view::main_input::HeldRoute;

impl MainViewState {
    /// 단계 4 판정(`decision`) 직후 부른다. 반복 누름이고 그 키의 누름 노드가 적혀 있으면 판정을 그 노드로 바꾸거나
    /// 버린다(모듈 머리). 새 누름은 앞 누름의 노드를 지운다(egui 적재 여부는 짝 뗌을 위해 남긴다).
    pub(crate) fn route_held_key(
        &mut self,
        core: &CoreState,
        key: Option<(egui::Key, KeyPhase)>,
        decision: KeyDecision,
    ) -> (KeyDecision, HeldRoute) {
        let Some((key, phase)) = key.filter(|(key, _)| *key != egui::Key::Escape) else {
            return (decision, HeldRoute::Fresh);
        };
        match phase {
            KeyPhase::Release => return (decision, HeldRoute::Fresh),
            KeyPhase::Press => {
                if let Some(at) = self.held_presses.at(key) {
                    self.held_presses.keys[at].node = None;
                }
                return (decision, HeldRoute::Fresh);
            }
            KeyPhase::Repeat => {}
        }
        let Some(node) = self
            .held_presses
            .at(key)
            .and_then(|at| self.held_presses.keys[at].node)
        else {
            return (decision, HeldRoute::Fresh);
        };
        let levels = match decision {
            KeyDecision::Path(routed) => routed.levels,
            KeyDecision::Current => {
                crate::adapters::ui::input::key_level::PathLevels::engine_only()
            }
        };
        let to = |receiver| {
            let surface = match node {
                PressNode::Surface { sid, key } => Some(crate::input::tree::SurfacePort {
                    id: sid,
                    key: Some(key),
                }),
                _ => None,
            };
            KeyDecision::Path(Routed {
                receiver,
                port: crate::input::tree::InputPort::for_receiver(receiver, surface),
                levels,
                escape: false,
            })
        };
        let owned = match node {
            PressNode::Popup { node, key } => self
                .popup_accepts_held_input(core, node, key)
                .then(|| popup_receiver(node)),
            PressNode::Surface { sid, key } => self
                .press_surface_takes_repeat(core, sid, key)
                .then_some(KeyReceiver::Surface(sid)),
            PressNode::Receiver(receiver) => {
                return if matches!(decision, KeyDecision::Path(r) if r.receiver == receiver) {
                    (decision, HeldRoute::Fresh)
                } else {
                    (to(KeyReceiver::Drop), HeldRoute::Dropped)
                };
            }
        };
        match owned {
            Some(receiver) => (to(receiver), HeldRoute::Owned),
            None => (to(KeyReceiver::Drop), HeldRoute::Dropped),
        }
    }

    /// 누름을 실제로 받은 노드를 적는다(모듈 머리). 단계 4 수신자 `receiver` 가 egui 에 실린 누름이면 그 수신자,
    /// 끝 목적지 surface 로 간 누름이면 `KeyReceiver::Surface` 를 준다. 노드 키를 찾지 못하면 적지 않는다.
    pub(crate) fn note_press_node(
        &mut self,
        core: &CoreState,
        key: Option<(egui::Key, KeyPhase)>,
        receiver: KeyReceiver,
    ) {
        let Some((key, KeyPhase::Press)) = key.filter(|(key, _)| *key != egui::Key::Escape) else {
            return;
        };
        let node = match receiver {
            KeyReceiver::Popup(iid) => self.popup_press_node(PopupNode::Host(iid)),
            KeyReceiver::PluginPopup(id) => self.popup_press_node(PopupNode::Plugin(id)),
            KeyReceiver::Surface(sid) => crate::input::tree::selected_key(
                self,
                core,
                super::super::focusing::focus_node::FocusNode::Surface(Some(sid)),
            )
            .filter(|key| {
                core.tree_snapshot()
                    .domain_of(tasty_core::NodeKind::Surface, *key)
                    == Some(sid)
            })
            .map(|key| PressNode::Surface { sid, key }),
            KeyReceiver::Notice(_)
            | KeyReceiver::Tutorial
            | KeyReceiver::HtmlAddress(_)
            | KeyReceiver::EguiSurface(_)
            | KeyReceiver::Stage
            | KeyReceiver::Window => Some(PressNode::Receiver(receiver)),
            KeyReceiver::Shortcut { .. } | KeyReceiver::Drop | KeyReceiver::SettingsRequest => None,
        };
        if node.is_some() {
            self.held_presses.entry(key).node = node;
        }
    }

    pub(crate) fn popup_release_owner(
        &self,
        core: &CoreState,
        key: egui::Key,
    ) -> Option<PopupNode> {
        let held = self.held_presses.keys.get(self.held_presses.at(key)?)?;
        let PressNode::Popup { node, key } = held.node? else {
            return None;
        };
        (held.egui && self.popup_accepts_held_input(core, node, key)).then_some(node)
    }

    fn popup_press_node(&self, node: PopupNode) -> Option<PressNode> {
        self.popups
            .node_key(node)
            .map(|key| PressNode::Popup { node, key })
    }

    /// 팝업 누름 노드가 반복을 받는지: 같은 노드가 열려 있고 보이며 덮이지 않았다.
    pub(crate) fn popup_accepts_held_input(
        &self,
        core: &CoreState,
        node: PopupNode,
        key: NodeKey,
    ) -> bool {
        if self.popups.node_key(node) != Some(key) || self.fullscreen_stage_active() {
            return false;
        }
        let shown = match node {
            PopupNode::Host(iid) => self.popups.instance_takes_keys(iid),
            PopupNode::Plugin(id) => self.plugin_node_alive(id),
        };
        shown
            && self.node_placement(node).is_some_and(|(placement, z)| {
                self.top_cover_over(&path_of_scope(core, &placement), Some(z))
                    .is_none()
            })
    }

    /// surface 누름 노드가 반복을 받는지: 같은 잎이 남아 있고 창이 그 surface 를 그리며 덮이지 않았다.
    fn press_surface_takes_repeat(&self, core: &CoreState, sid: u32, key: NodeKey) -> bool {
        !self.fullscreen_stage_active() && self.displayed_surface_owner(core, key, sid).is_some()
    }

    /// 키 사건 하나의 egui 게이트 결과(`window_feeds_key`)를 짝 누름 기준으로 고친다. `key` 는 그 사건의 egui 키와
    /// 누름 여부이고(egui 키가 없거나 Escape 면 게이트 결과 그대로다). 반환은 `window_feeds_key` 와 같은 꼴이다.
    pub(crate) fn pair_key_release(
        &mut self,
        key: Option<(egui::Key, bool)>,
        fed: Option<bool>,
    ) -> Option<bool> {
        let Some((key, pressed)) = key else {
            return fed;
        };
        if key == egui::Key::Escape {
            self.held_presses.escape = pressed && (fed.is_some() || self.held_presses.escape);
            return fed;
        }
        if pressed {
            if fed.is_some() {
                self.held_presses.entry(key).egui = true;
            }
            return fed;
        }
        let at = self.held_presses.at(key)?;
        let held = self.held_presses.keys.swap_remove(at);
        held.egui.then(|| fed.unwrap_or(false))
    }

    /// OS 포커스가 바뀐 창의 남은 눌림. 포커스를 잃으면 egui 에 실은 눌림을 모두 푸는 뗌이다(창의 egui 입력에
    /// 넣는다). X11·Windows 가 포커스를 잃을 때 합성한 짝뗌은 App 이 거르므로 기다리지 않는다.
    pub(crate) fn release_on_window_focus(&mut self, focused: bool) -> Vec<egui::Event> {
        if focused {
            return Vec::new();
        }
        self.take_held_key_releases()
    }

    /// 모달이 열릴 때 창의 남은 눌림을 푸는 뗌. 모달이 열린 동안 오는 뗌은 단계 0·1 에서 막힌다.
    pub(crate) fn release_on_modal_entry(&mut self) -> Vec<egui::Event> {
        self.take_held_key_releases()
    }

    fn take_held_key_releases(&mut self) -> Vec<egui::Event> {
        let held = std::mem::take(&mut self.held_presses);
        held.keys
            .into_iter()
            .filter(|held| held.egui)
            .map(|held| held.key)
            .chain(held.escape.then_some(egui::Key::Escape))
            .map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect()
    }
}

fn popup_receiver(node: PopupNode) -> KeyReceiver {
    match node {
        PopupNode::Host(iid) => KeyReceiver::Popup(iid),
        PopupNode::Plugin(id) => KeyReceiver::PluginPopup(id),
    }
}
