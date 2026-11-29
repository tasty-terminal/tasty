//! 창의 포커스 위치(팝업 노드 하나)와 passive 전이. 포커스 위치는 창마다 하나다(`PopupManager::focus`).

use super::{PopupId, PopupInstanceId, PopupManager, PopupScope, PopupState};
// 덮는 팝업의 덮음 막이 레이어 id 꼬리. host와 plugin 덮개가 같은 값을 쓴다.
pub(crate) use super::draw::COVER_BLOCK;

/// 팝업 노드 하나. 창의 포커스 위치와 창이 입력 시점에 묶은 키 주인이 이 값이다. host 팝업은 인스턴스,
/// plugin 팝업은 plugin 매니저의 instance id 다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupNode {
    Host(PopupInstanceId),
    /// plugin 팝업 instance id.
    Plugin(u64),
}

impl PopupManager {
    /// 이 창의 포커스 위치가 팝업이면 그 노드. 유효한지(열림·보임·경로)는 보지 않는다. 창의 키 경로는 입력마다
    /// 정규화한 값(`MainViewState::normalize_focus`)을 쓴다.
    pub(crate) fn focus(&self) -> Option<PopupNode> {
        self.focus
    }

    /// 포커스 위치를 바꾼다. 포커스 위치를 바꾸는 모든 경로가 이 함수나 아래 함수들을 거친다.
    pub(crate) fn set_focus(&mut self, node: Option<PopupNode>) {
        self.focus = node;
    }

    /// 포커스 위치가 이 노드면 비운다(포커스 위치는 팝업이 아니게 된다).
    pub(crate) fn unfocus_node(&mut self, node: PopupNode) {
        if self.focus == Some(node) {
            self.focus = None;
        }
    }

    /// 이 인스턴스가 창의 포커스 위치인지. 열림·보임은 보지 않는다(포커스 표시용).
    pub(crate) fn is_instance_focused(&self, iid: PopupInstanceId) -> bool {
        self.focus == Some(PopupNode::Host(iid))
    }

    /// 포커스 위치가 열려 있고 범위가 보이는 host 팝업인지.
    pub fn has_focused(&self) -> bool {
        self.focused_host()
            .is_some_and(|p| p.open && p.scope_visible)
    }

    /// 이 선언의 인스턴스가 포커스 위치인지.
    #[cfg(test)]
    pub fn is_focused(&self, id: PopupId) -> bool {
        self.focused_host()
            .is_some_and(|p| p.id == id && p.open && p.scope_visible)
    }

    fn focused_host(&self) -> Option<&PopupState> {
        match self.focus? {
            PopupNode::Host(iid) => self.instance(iid),
            PopupNode::Plugin(_) => None,
        }
    }

    /// Escape 대상인 host 키 주인과 바깥 클릭 시 닫기 여부를 반환한다.
    pub fn focused_dismissal_target(&self) -> Option<(PopupId, PopupInstanceId, bool)> {
        self.host_key_owner()
            .map(|p| (p.id, p.instance, p.close_on_outside_click))
    }

    /// 키를 받을 수 있는 host 인스턴스: 포커스 위치이고 열려 있으며 범위가 보인다. 부모 버튼이 대표하는(그리지
    /// 않는) 자식은 키를 받지 않으므로 빠진다. 창의 키 주인(`MainViewState::popup_key_owner`)의 host 쪽, 다시 접기
    /// 대상, 일반 Esc 대상, 본문에 키를 주는 인스턴스가 모두 이 값이다. 새로 연 팝업은 그리기 전에도 보이는 것으로
    /// 친다.
    pub(crate) fn host_key_owner(&self) -> Option<&super::PopupState> {
        self.focused_host()
            .filter(|p| p.open && p.scope_visible)
            .filter(|p| p.display != super::display::PopupDisplay::Collapsed(None))
    }

    /// 이 선언의 포커스를 바꾼다. 켤 때는 맨 위 인스턴스가 포커스 위치가 되고, 끌 때는 포커스 위치가 이 선언의
    /// 인스턴스면 비운다(검색창↔터미널 포커스 토글용).
    pub fn set_focused(&mut self, id: PopupId, focused: bool) {
        if focused {
            if let Some(iid) = self.topmost_of(id).map(|p| p.instance) {
                self.give_focus(iid);
            }
            return;
        }
        if self.focused_host().is_some_and(|p| p.id == id) {
            self.focus = None;
        }
    }

    /// 인스턴스 하나를 포커스 위치로 하거나, 포커스 위치가 그 인스턴스면 비운다.
    pub fn set_instance_focused(&mut self, iid: PopupInstanceId, focused: bool) {
        if focused {
            self.give_focus(iid);
        } else {
            self.unfocus_node(PopupNode::Host(iid));
        }
    }

    /// 열린 인스턴스 하나를 포커스 위치로 한다(열기·펼침·passive 승격). 포커스 위치는 창에 하나라 다른 팝업은
    /// 저절로 포커스를 잃는다. 포커스를 받지 않는 인스턴스면 포커스 위치를 바꾸지 않는다. 포커스 위치나 passive 가
    /// 바뀌었으면 참이다(그 팝업을 다시 그려야 한다).
    pub(super) fn give_focus(&mut self, iid: PopupInstanceId) -> bool {
        let Some(p) = self
            .popups
            .iter_mut()
            .find(|p| p.open && p.instance == iid)
            .filter(|p| p.arrange.takes_focus)
        else {
            return false;
        };
        let promoted = std::mem::replace(&mut p.passive, false);
        let node = Some(PopupNode::Host(iid));
        let moved = std::mem::replace(&mut self.focus, node) != node;
        promoted || moved
    }

    /// 그 노드를 누르면 포커스 위치가 그 노드로 바뀌는지(`focus_on_press`). 포커스를 받지 않는 host 팝업과 닫힌
    /// 인스턴스는 바꾸지 않는다.
    pub(crate) fn press_takes_focus(&self, node: PopupNode) -> bool {
        match node {
            PopupNode::Host(iid) => self
                .popups
                .iter()
                .any(|p| p.open && p.instance == iid && p.arrange.takes_focus),
            PopupNode::Plugin(_) => true,
        }
    }

    /// 누름이 정한 포커스 위치. `target`은 누른 좌표의 포인터 대상인 팝업 노드(상자 또는 덮는 범위)이고, 팝업이
    /// 아니면 `None`이다. 팝업이면 그 팝업이 포커스 위치가 되고, 아니면 포커스 위치는 팝업이 아니게 된다(누른
    /// surface·창 크롬). 포커스를 받지 않는 host 팝업(`keyboard = None`)을 누르면 바꾸지 않는다. 포커스 위치나
    /// passive 가 바뀌었으면 참이다.
    pub(crate) fn focus_on_press(&mut self, target: Option<PopupNode>) -> bool {
        match target {
            Some(PopupNode::Host(iid)) => self.give_focus(iid),
            Some(node @ PopupNode::Plugin(_)) => self.focus.replace(node) != Some(node),
            None => self.focus.take().is_some(),
        }
    }

    /// 닫힌 인스턴스가 포커스 위치였으면 열린 부모(host 부모, 아니면 plugin 부모)로, 부모가 없으면 비운다.
    pub(super) fn focus_after_close(
        &mut self,
        closed: PopupInstanceId,
        (parent, plugin_parent): (Option<PopupInstanceId>, Option<u64>),
    ) {
        if self.focus != Some(PopupNode::Host(closed)) {
            return;
        }
        self.focus = match parent.filter(|p| self.instance(*p).is_some_and(|p| p.open)) {
            Some(parent) => Some(PopupNode::Host(parent)),
            None => plugin_parent.map(PopupNode::Plugin),
        };
    }

    /// 호스트가 확인한 사용자 입력으로 passive popup을 포커스 위치로 하고 맨 앞으로 올린다. 열린 passive popup이
    /// 보일 때만 바뀐다.
    pub fn focus_passive(&mut self, id: PopupId) -> bool {
        self.focus_passive_where(|p| p.id == id)
    }

    /// `scope` 에 열린 `id` 의 passive 인스턴스를 포커스 위치로 한다. 다른 범위의 같은 팝업은 건드리지 않는다.
    pub fn focus_passive_in(&mut self, id: PopupId, scope: &PopupScope) -> bool {
        self.focus_passive_where(|p| p.id == id && p.scope == *scope)
    }

    fn focus_passive_where(&mut self, target: impl Fn(&PopupState) -> bool) -> bool {
        let Some(iid) = self
            .popups
            .iter()
            .rev()
            .find(|p| target(p) && p.open && p.scope_visible && p.passive)
            .map(|p| p.instance)
        else {
            return false;
        };
        self.give_focus(iid);
        self.bring_to_front(iid);
        true
    }

    /// 이 순번의 열린 host 인스턴스.
    pub(crate) fn open_with_z(&self, z: u64) -> Option<PopupInstanceId> {
        self.popups
            .iter()
            .find(|p| p.open && p.z_seq == z)
            .map(|p| p.instance)
    }

    /// 범위를 덮는 보이는 host 인스턴스와 그 배치 범위·순번. 포커스를 받지 않는 인스턴스는 포커스 노드가 될 수
    /// 없으므로 빠진다. 부모 버튼이 대표하는(그리지 않는) 자식도 빠진다. 그 자식이 덮는 노드로 남으면 포커스를
    /// 보기 버튼으로 넘긴 뒤 정규화가 포커스를 숨은 자식에게 되돌려 키를 받는 팝업이 없어진다.
    pub(crate) fn covering_nodes(
        &self,
    ) -> impl Iterator<Item = (PopupInstanceId, PopupScope, u64)> + '_ {
        self.popups
            .iter()
            .filter(|p| p.open && p.scope_visible && p.covers() && p.arrange.takes_focus)
            .filter(|p| p.display != super::display::PopupDisplay::Collapsed(None))
            .map(|p| (p.instance, p.placement_scope(), p.z_seq))
    }

    /// 창 전체를 덮는 host 덮개 가운데 맨 위(z 최대)의 덮음 막이 레이어. 창의 egui 하한이다: 그 아래 레이어의 위젯은
    /// 포커스를 얻지 못하고 그릴 때 포커스를 놓는다. 포커스 노드를 출발로 찾지 않는다(정규화로 덮개가 포커스가 되면
    /// 그 위를 찾아 덮개가 빠진다). 막이 위의 팝업 Area와 등록 자식은 하한 위다.
    pub(crate) fn window_cover_floor(&self) -> Option<egui::LayerId> {
        self.window_cover_layers()
            .max_by_key(|(_, z)| *z)
            .map(|(layer, _)| layer)
    }

    /// 창 전체를 덮는 host 덮개마다 그 덮음 막이 레이어와 순번.
    fn window_cover_layers(&self) -> impl Iterator<Item = (egui::LayerId, u64)> + '_ {
        self.covering_nodes()
            .filter(|(_, scope, _)| matches!(scope, PopupScope::Window))
            .filter_map(|(iid, _, z)| {
                self.instance(iid)
                    .map(|p| (cover_block_layer(p.id, p.instance), z))
            })
    }

    /// egui 패스마다 위젯을 그리기 전(`run_input_pass`가 패스 콜백 첫머리에서) 부른다. 닫힘 기록(그리기 밖의 명령·
    /// `close_orphans` 닫기)의 레이어에 egui 포커스가 있으면 놓는다. egui 는 패스 시작에서 Tab 방향을 정하고, 포커스
    /// 위젯이 그 패스에 그려지지 않으면 Tab 이 어느 위젯에도 가지 않는다. 그래서 닫힌 레이어의 포커스를 위젯 탐색 전에
    /// 놓아, 닫은 뒤 첫 Tab 이 포커스 없음에서 출발하게 한다. 역방향 탐색이 예약해 이 패스 시작에 옮겨진 포커스도 같다.
    /// egui 의 창 하한은 지난 패스 끝에 등록한 값이다. 그 하한이 이번 패스 전에 닫힌 덮개의 막이 레이어면, 위젯 탐색
    /// 전에 지난 패스의 층 순서에서 닫힌 하한 아래에 있고 지난 패스에 그려진 살아 있는 Window 덮개 가운데 맨 위로
    /// 내린다(`egui::Memory::sync_top_modal_layer`, 포크 패치). 그런 덮개가 없고 새로 연 덮개만 있으면 그대로 두고,
    /// 덮개가 없으면 하한을 비운다. 그래서 닫은 뒤 첫 Tab 이
    /// 닫힌 덮개 아래 창 위젯으로 가고, 닫기와 함께 연 새 덮개가 남은 덮개를 하한에서 빼지 않는다. 올리는 쪽(새로 연
    /// 덮개)은 지난 패스 순서표에 없어 바꾸지 않는다. 기록은 지우지 않는다(패스 끝이 지운다).
    pub(crate) fn release_closed_focus(&self, ctx: &egui::Context) {
        if let Some(focused) = self.closed_layer_focus(ctx, &self.closed_this_pass) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        let Some(floor) = ctx.memory(|m| m.top_modal_layer()) else {
            return;
        };
        let floor_closed =
            (self.closed_this_pass.iter()).any(|(id, iid, _)| floor == cover_block_layer(id, *iid));
        if !floor_closed {
            return;
        }
        // 지난 패스의 층 순서(`Memory::layer_ids`, 뒤 → 앞)에서 닫힌 하한 아래에 있고, 아직 열렸고, 지난 패스에 그려진
        // Window 덮개 가운데 맨 위로 내린다. 새로 연 덮개는 지난 패스 순서에 없어 후보가 아니다. 그런 덮개가 없는데
        // 열린 덮개가 있으면 닫힌 하한을 둔다(패스 끝이 새 덮개를 하한으로 등록한다). 덮개가 없으면 하한을 비운다.
        let live: Vec<egui::LayerId> = self.window_cover_layers().map(|(layer, _)| layer).collect();
        let below = ctx.memory(|m| {
            let order: Vec<egui::LayerId> = m.layer_ids().collect();
            // 지난 패스에 그려지지 않은 하한은 순서에 없다. 포크는 순서에 없는 레이어를 순서 있는 레이어보다 낮게
            // 비교하므로 그 하한 아래에 놓일 덮개는 없다.
            let top = order.iter().position(|l| *l == floor)?;
            (order[..top].iter().rev())
                .find(|l| live.contains(l) && m.areas().visible_last_frame(l))
                .copied()
        });
        match below {
            Some(layer) => ctx.memory_mut(|m| m.sync_top_modal_layer(Some(layer))),
            None if live.is_empty() => ctx.memory_mut(|m| m.sync_top_modal_layer(None)),
            None => {}
        }
    }

    /// 창마다 패스 끝 한 곳(그 패스의 닫기를 모두 적용한 뒤, `end_pass` 전)에서 부른다. 닫힘 기록의 레이어에 egui
    /// 포커스가 있으면 놓고(그리기 중 닫힘), 기록을 비운다. 창 하한(`window_cover_floor`)이 있으면 egui에 등록한다.
    /// egui는 등록한 다음 패스부터 하한을 적용하고, 등록이 없는 패스 뒤에는 하한을 비운다(패스 사이에 닫힌 덮개의 하한은
    /// 다음 패스 첫머리 `release_closed_focus`가 내린다).
    pub(crate) fn finish_pass_focus(&mut self, ctx: &egui::Context) {
        let closed = std::mem::take(&mut self.closed_this_pass);
        if let Some(focused) = self.closed_layer_focus(ctx, &closed) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        if let Some(floor) = self.window_cover_floor() {
            ctx.memory_mut(|m| m.set_modal_layer(floor));
        }
    }

    /// egui 포커스 위젯이 `closed` 기록의 레이어(Area와 닫힌 순간의 등록 자식)에 있으면 그 id. 포커스 위젯의 레이어는
    /// 위젯 기록에서 읽는다. `Context::read_response`는 그 패스에 다른 곳을 누른 포커스 위젯의 포커스를 놓으므로 쓰지
    /// 않는다.
    fn closed_layer_focus(
        &self,
        ctx: &egui::Context,
        closed: &[(PopupId, PopupInstanceId, Vec<egui::Id>)],
    ) -> Option<egui::Id> {
        let focused = ctx.memory(|m| m.focused())?;
        let layer = ctx.viewport(|v| {
            v.this_pass
                .widgets
                .get(focused)
                .or_else(|| v.prev_pass.widgets.get(focused))
                .map(|w| w.layer_id.id)
        })?;
        closed
            .iter()
            .any(|(id, iid, children)| {
                super::draw::area_id_of(id, *iid) == layer || children.contains(&layer)
            })
            .then_some(focused)
    }

    /// 범위를 덮지 않는 보이는 host 인스턴스와 그 배치 범위·순번·Esc 선언. 범위 노드에 붙는 팝업의 원천이다
    /// (`key_nodes::window_key_path`). 부모 버튼이 대표하는(그리지 않는) 자식은 빠진다.
    pub(crate) fn attached_nodes(
        &self,
    ) -> impl Iterator<Item = (PopupInstanceId, PopupScope, u64, super::PopupEscape)> + '_ {
        self.popups
            .iter()
            .filter(|p| p.open && p.scope_visible && !p.covers())
            .filter(|p| p.display != super::display::PopupDisplay::Collapsed(None))
            .map(|p| (p.instance, p.placement_scope(), p.z_seq, p.escape_decl()))
    }

    /// 이 인스턴스가 지금 화면에 보이는 passive popup인지.
    pub fn instance_is_visible_passive(&self, iid: PopupInstanceId) -> bool {
        self.instance(iid)
            .is_some_and(|p| p.scope_visible && p.passive)
    }

    /// 지금 화면에 보이는 passive popup인지. 범위 밖에 숨은 popup은 올릴 수 없다.
    #[cfg(test)]
    pub fn is_visible_passive(&self, id: PopupId) -> bool {
        self.popups
            .iter()
            .any(|p| p.id == id && p.open && p.scope_visible && p.passive)
    }
}

/// 덮개 인스턴스의 덮음 막이 레이어(그 덮개가 세우는 창 하한).
fn cover_block_layer(id: PopupId, instance: PopupInstanceId) -> egui::LayerId {
    let block = super::draw::area_id_of(id, instance).with(super::draw::COVER_BLOCK);
    egui::LayerId::new(egui::Order::Foreground, block)
}
