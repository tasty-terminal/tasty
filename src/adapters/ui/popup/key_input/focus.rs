//! 창의 포커스 위치(팝업 노드 하나)와 passive 전이. 포커스 위치는 창마다 하나다(`PopupManager::focus`).

use super::super::{PopupId, PopupInstanceId, PopupManager, PopupScope, PopupState};
// 덮는 팝업의 덮음 막이 레이어 id 꼬리. host와 plugin 덮개가 같은 값을 쓴다.
pub(crate) use super::super::draw::COVER_BLOCK;

/// 팝업 노드 하나. 창의 포커스 위치와 창이 입력 시점에 묶은 키 주인이 이 값이다. host 팝업은 인스턴스,
/// plugin 팝업은 plugin 매니저의 instance id 다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupNode {
    Host(PopupInstanceId),
    /// plugin 팝업 instance id.
    Plugin(u64),
}

impl PopupNode {
    pub(crate) fn host(self) -> Option<PopupInstanceId> {
        match self {
            Self::Host(id) => Some(id),
            Self::Plugin(_) => None,
        }
    }

    pub(crate) fn plugin(self) -> Option<u64> {
        match self {
            Self::Plugin(id) => Some(id),
            Self::Host(_) => None,
        }
    }
}

impl super::super::PopupState {
    pub(crate) fn visible_for_input(&self) -> bool {
        self.open
            && self.scope_visible
            && self.display != super::super::display::PopupDisplay::Collapsed(None)
    }

    /// 아래 노드가 쓰지 않은 Esc의 후보인지. 키를 받지 않는다고 선언한 팝업은 아니다.
    pub(crate) fn accepts_attached_input(&self) -> bool {
        self.visible_for_input() && !self.covers() && self.arrange.takes_focus
    }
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
    pub(crate) fn host_key_owner(&self) -> Option<&super::super::PopupState> {
        self.focused_host().filter(|p| p.visible_for_input())
    }

    /// 이 인스턴스가 지금 키를 받을 수 있게 그려지는지(열림, 범위 보임, 부모 버튼이 대표하지 않음). 포커스 위치와
    /// 관계없다. 창의 누름 표가 반복을 누름 노드로 보낼지 정할 때 읽는다(`state::held_keys`).
    pub(crate) fn instance_takes_keys(&self, iid: PopupInstanceId) -> bool {
        self.instance(iid)
            .is_some_and(super::super::PopupState::visible_for_input)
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

    /// Apply the host popup's own Escape declaration before its body draws this press.
    pub(crate) fn receive_host_escape(&mut self, iid: PopupInstanceId) {
        if self
            .instance_mut(iid)
            .is_some_and(|popup| popup.receive_escape())
        {
            self.unfocus_node(PopupNode::Host(iid));
        }
    }

    /// 열린 인스턴스 하나를 포커스 위치로 한다(열기·펼침·passive 승격). 포커스 위치는 창에 하나라 다른 팝업은
    /// 저절로 포커스를 잃는다. 포커스를 받지 않는 인스턴스면 포커스 위치를 바꾸지 않는다. 포커스 위치나 passive 가
    /// 바뀌었으면 참이다(그 팝업을 다시 그려야 한다).
    pub(in super::super) fn give_focus(&mut self, iid: PopupInstanceId) -> bool {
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

    /// 그 노드를 누르면 포커스 위치가 그 노드로 바뀌는지(`focus_on_press`). 포커스를 받지 않는 팝업(host·plugin)과
    /// 닫힌 host 인스턴스는 바꾸지 않는다.
    pub(crate) fn press_takes_focus(&self, node: PopupNode) -> bool {
        match node {
            PopupNode::Host(iid) => self
                .popups
                .iter()
                .any(|p| p.open && p.instance == iid && p.arrange.takes_focus),
            PopupNode::Plugin(id) => self.plugin_takes_focus(id),
        }
    }

    /// 누름이 정한 포커스 위치. `target`은 누른 좌표의 포인터 대상인 팝업 노드(상자 또는 덮는 범위)이고, 팝업이
    /// 아니면 `None`이다. 팝업이면 그 팝업이 포커스 위치가 되고, 아니면 포커스 위치는 팝업이 아니게 된다(누른
    /// surface·창 크롬). 포커스를 받지 않는 팝업(`keyboard = None`)을 누르면 바꾸지 않는다. 포커스 위치나
    /// passive 가 바뀌었으면 참이다.
    pub(crate) fn focus_on_press(&mut self, target: Option<PopupNode>) -> bool {
        match target {
            Some(PopupNode::Host(iid)) => self.give_focus(iid),
            Some(node @ PopupNode::Plugin(id)) => {
                self.plugin_takes_focus(id) && self.focus.replace(node) != Some(node)
            }
            None => self.focus.take().is_some(),
        }
    }

    /// 닫힌 인스턴스가 포커스 위치였으면 열린 부모(host 부모, 아니면 plugin 부모)로, 부모가 없거나
    /// plugin 부모가 포커스를 받지 않으면 비운다.
    pub(in super::super) fn focus_after_close(
        &mut self,
        closed: PopupInstanceId,
        parent: Option<PopupNode>,
    ) {
        if self.focus != Some(PopupNode::Host(closed)) {
            return;
        }
        self.focus = parent.filter(|node| match node {
            PopupNode::Host(id) => self.instance(*id).is_some(),
            PopupNode::Plugin(id) => self.plugin_takes_focus(*id),
        });
    }

    /// 호스트가 확인한 사용자 입력으로 passive popup을 포커스 위치로 하고 맨 앞으로 올린다. 열린 passive popup이
    /// 보일 때만 바뀐다.
    pub fn focus_passive(&mut self, id: PopupId) -> bool {
        self.focus_passive_where(|p| p.id == id)
    }

    /// `scope` 에 열린 `id` 의 passive 인스턴스를 포커스 위치로 한다. 다른 범위의 같은 팝업은 건드리지 않는다.
    pub fn focus_passive_in(&mut self, id: PopupId, scope: &PopupScope) -> bool {
        self.focus_passive_where(|p| p.id == id && *p.scope() == *scope)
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

    /// 범위를 덮는 보이는 host 인스턴스와 그 배치 범위·순번. 포커스를 받지 않는 인스턴스는 포커스 노드가 될 수
    /// 없으므로 빠진다. 부모 버튼이 대표하는(그리지 않는) 자식도 빠진다. 그 자식이 덮는 노드로 남으면 포커스를
    /// 보기 버튼으로 넘긴 뒤 정규화가 포커스를 숨은 자식에게 되돌려 키를 받는 팝업이 없어진다.
    pub(crate) fn covering_nodes(
        &self,
    ) -> impl Iterator<Item = (PopupInstanceId, PopupScope, u64)> + '_ {
        self.popups
            .iter()
            .filter(|p| p.visible_for_input() && p.covers() && p.arrange.takes_focus)
            .map(|p| (p.instance, p.placement_scope(), p.z_seq))
    }

    /// A partial cover is a keyboard boundary only while it owns the keys.
    pub(crate) fn host_tab_block(
        &self,
        id: PopupInstanceId,
        layout: Option<&crate::adapters::ui::LayoutContext>,
    ) -> Option<egui::LayerId> {
        let popup = self.host_key_owner()?;
        (popup.instance == id
            && popup.covers()
            && popup.arrange.takes_focus
            && !popup.collapsed()
            // A refold sets Fits until the next draw decides whether only the
            // compact button fits. Do not trap the first Tab on that stale shell.
            && !self.covers.drawn.contains(&super::super::draw::area_id_of(popup.id, id))
            && popup.placement_scope() != PopupScope::Window
            && layout.is_none_or(|layout| Self::is_scope_visible(popup.scope(), Some(layout))))
        .then(|| cover_block_layer(popup.id, id))
    }

    /// 창 전체를 덮는 host 덮개(창 하한 후보). 열려 있고, 덮고, 포커스를 받고, 부모 버튼이 대표하지 않고, 배치 범위가
    /// 창이고, 논리 범위가 보이는 인스턴스다. 보임은 `visible`(이번 패스 레이아웃)로 판정하고, 없으면 지난 그리기의
    /// 판정(`scope_visible`)을 쓴다. 패스 끝에는 그 패스 그리기가 갱신한 판정이 남아 있다.
    pub(crate) fn host_window_covers<'a>(
        &'a self,
        visible: Option<&'a crate::adapters::ui::LayoutContext>,
    ) -> impl Iterator<Item = WindowCover> + 'a {
        self.popups
            .iter()
            .filter(|p| p.open && p.covers() && p.arrange.takes_focus)
            .filter(|p| p.display != super::super::display::PopupDisplay::Collapsed(None))
            .filter(|p| matches!(p.placement_scope(), PopupScope::Window))
            .filter(move |p| match visible {
                Some(layout) => Self::is_scope_visible(p.scope(), Some(layout)),
                None => p.scope_visible,
            })
            .map(|p| WindowCover {
                block: cover_block_layer(p.id, p.instance),
                body: egui::LayerId::new(
                    egui::Order::Foreground,
                    super::super::draw::area_id_of(p.id, p.instance),
                ),
                owner: Some(p.instance),
                z: p.z_seq,
            })
    }

    /// 덮개가 빠질 때 egui 포커스를 놓을 레이어: 본체(`body`)와, host 덮개면 그 인스턴스의 등록 자식 레이어
    /// (지난 그리기가 적은 `child_layers`). 닫힘 기록이 담는 레이어와 같은 묶음이다.
    fn cover_layers<'a>(
        &'a self,
        covers: &'a [WindowCover],
    ) -> impl Iterator<Item = egui::Id> + 'a {
        covers.iter().flat_map(|c| {
            let children = c.owner.and_then(|iid| self.child_layers.get(&iid));
            std::iter::once(c.body.id).chain(children.into_iter().flatten().copied())
        })
    }

    /// 창 하한 = host 패스 끝 후보 가운데 맨 위의 덮음 막이(별도 창과 plugin 없는 장면의 시험용).
    #[cfg(test)]
    pub(crate) fn window_cover_floor(&self) -> Option<egui::LayerId> {
        top_cover(self.host_window_covers(None)).map(|c| c.block)
    }

    /// egui 패스마다 위젯을 그리기 전(`run_input_pass`가 패스 콜백 첫머리에서) 부른다. `covers`는 이번 패스 창 덮개
    /// 후보 전체다(무대면 비어 있다). egui 는 패스 시작에서 Tab 방향을 정하고, 포커스 위젯이 그 패스에 그려지지 않으면
    /// Tab 이 어느 위젯에도 가지 않는다. 그래서 위젯 탐색 전에 두 가지를 한다.
    /// - 닫힘 기록(그리기 밖의 명령·`close_orphans` 닫기)의 레이어와, 지난 패스에 창 덮개였는데 이번 후보가 아닌
    ///   덮개(닫힘·접힘·범위 숨김·무대)의 레이어(본체와 등록 자식)에 egui 포커스가 있으면 놓는다. 둘 다 같은 해제
    ///   함수(`release_layer_focus`)다.
    /// - 후보마다 덮개 자신의 레이어를 그 막이 바로 위로 옮기고(`place_above_block`), 이 패스의 창 하한을 이번 후보
    ///   가운데 맨 위(z 최대) 덮개의 덮음 막이로 둔다(`egui::Memory::sync_top_modal_layer`, 포크 패치). 후보가 없으면
    ///   비운다. egui 가 읽는 하한은 지난 패스 끝 등록값이라, 패스 사이에 덮개가 빠지거나 새로 열린 몫도 이번 후보로
    ///   정한다. 아직 그리지 않은 막이는 지난 층 순서에 없어 같은 층(Foreground)의 순서 있는 레이어보다 낮게
    ///   비교되므로, 그 첫 패스에는 순서 있는 Foreground 레이어가 막히지 않는다.
    ///
    /// 기록은 지우지 않는다(패스 끝이 지운다).
    pub(crate) fn release_closed_focus(&mut self, ctx: &egui::Context, covers: Vec<WindowCover>) {
        release_layer_focus(ctx, |layer| closed_owns(&self.closed_this_pass, layer));
        let live: Vec<egui::Id> = self.cover_layers(&covers).collect();
        release_layer_focus(ctx, |layer| {
            self.covers.drawn.contains(&layer) && !live.contains(&layer)
        });
        place_above_block(ctx, &covers, &self.child_layers);
        let floor = top_cover(covers.iter().copied()).map(|c| c.block);
        ctx.memory_mut(|m| m.sync_top_modal_layer(floor));
        self.covers.pass_start = covers;
    }

    /// 창마다 패스 끝 한 곳(그 패스의 닫기를 모두 적용한 뒤, `end_pass` 전)에서 부른다. 메인 창은 plugin 그리기 뒤다.
    /// 닫힘 기록의 레이어에 egui 포커스가 있으면 놓고(그리기 중 닫힘), 기록을 비운다. 창 하한(host 패스 끝 후보와 이번
    /// 패스에 그린 plugin 창 덮개 `plugin` 가운데 맨 위의 덮음 막이)이 있으면 egui에 등록한다. egui는 등록한 다음
    /// 패스부터 하한을 적용하고, 등록이 없는 패스 뒤에는 하한을 비운다. 이 패스에 막이가 본체 위로 올라갔어도 다음
    /// 패스 시작이 본체를 막이 위로 다시 옮긴 뒤 그 패스 후보로 하한을 다시 정한다. 이 패스 시작·끝 후보의 레이어를 다음 패스
    /// 시작이 포커스를 놓을 기록으로 남긴다.
    pub(crate) fn finish_pass_focus(&mut self, ctx: &egui::Context, plugin: &[WindowCover]) {
        let closed = std::mem::take(&mut self.closed_this_pass);
        release_layer_focus(ctx, |layer| closed_owns(&closed, layer));
        let end: Vec<WindowCover> = self
            .host_window_covers(None)
            .chain(plugin.iter().copied())
            .collect();
        let start = std::mem::take(&mut self.covers.pass_start);
        let drawn: Vec<WindowCover> = start.into_iter().chain(end.iter().copied()).collect();
        self.covers.drawn = self.cover_layers(&drawn).collect();
        if let Some(floor) = top_cover(end.iter().copied()).map(|c| c.block) {
            ctx.memory_mut(|m| m.set_modal_layer(floor));
        }
    }

    /// 범위를 덮지 않는 보이는 host 인스턴스와 그 배치 범위·순번·Esc 선언. 범위 노드에 붙는 팝업의 원천이다
    /// (`key_nodes::window_key_path`). 부모 버튼이 대표하는(그리지 않는) 자식은 빠진다.
    pub(crate) fn attached_nodes(
        &self,
    ) -> impl Iterator<Item = (PopupInstanceId, PopupScope, u64, super::super::PopupEscape)> + '_
    {
        self.popups
            .iter()
            .filter(|p| p.accepts_attached_input())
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

/// 창 전체를 덮는 덮개 하나(host 또는 plugin). 창 하한 후보다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowCover {
    /// 그 덮개의 덮음 막이 레이어. 맨 위 덮개의 하한은 이 막이다.
    pub(crate) block: egui::LayerId,
    /// 덮개의 본체 레이어(host 팝업 Area, plugin 셸). 덮개가 빠질 때 이 레이어의 egui 포커스를 놓고, 하한은 이
    /// 레이어를 막지 않는다.
    pub(crate) body: egui::LayerId,
    /// host 덮개의 인스턴스. 빠질 때 그 등록 자식 레이어도 놓는다. plugin 덮개는 없다.
    pub(crate) owner: Option<PopupInstanceId>,
    pub(crate) z: u64,
}

/// 창 하한 경계의 기록.
#[derive(Debug, Default)]
pub(crate) struct CoverRecord {
    /// 이번 패스 시작의 후보. 패스 끝이 꺼낸다.
    pass_start: Vec<WindowCover>,
    /// 지난 패스 시작·끝 후보의 놓을 레이어(본체와 등록 자식). 그 패스에 접혀 끝 후보에서 빠진 덮개도 시작 후보로
    /// 남는다.
    drawn: Vec<egui::Id>,
}

/// 후보 가운데 맨 위(z 최대) 덮개.
fn top_cover(covers: impl Iterator<Item = WindowCover>) -> Option<WindowCover> {
    covers.max_by_key(|c| c.z)
}

/// 덮개마다 본체를 그 막이 바로 위로 옮기고, 그다음 host 덮개의 등록 자식 레이어(`children`)를 지금 층 순서대로
/// 하나씩 바로 앞에 옮긴 레이어 바로 위로 옮긴다(`egui::Areas::place_above`, 포크 패치). egui 는 직전 패스에 보이지
/// 않던 Area 와 눌린 Area 를 그 패스 끝에 맨 위로 올리고 함께 올린 레이어끼리는 기존 순서를 지킨다. 그래서 막이를
/// 처음 그린 패스와 egui 가 막이만 올린 패스(막이만 다시 보이거나 막이만 눌림) 끝에는 막이가 본체 위에 서고, 펼친
/// 패스에 처음 그린 창 레이어가 본체와 막이 사이에 낄 수 있다. 덮개 레이어를 함께 올린 누름 패스는 본체가 막이 위에
/// 남는다. 위젯을 그리기 전에 옮기면 그 패스의 입력 판정에서 덮개 자신은 막이 위, 본체와 막이 사이에 끼었던 창
/// 레이어는 막이 아래다. 막이 위에 선 다른 레이어(덮개가 열린 동안 처음 뜬 창 Area)는 내리지 않는다. 막이가 아직
/// 층 순서에 없는 패스(처음 그리기)는 옮기지 않는다. 순서에 없는 자식은 건너뛴다.
fn place_above_block(
    ctx: &egui::Context,
    covers: &[WindowCover],
    children: &std::collections::HashMap<PopupInstanceId, Vec<egui::Id>>,
) {
    ctx.memory_mut(|m| {
        for cover in covers {
            let at =
                |m: &egui::Memory, layer: egui::LayerId| m.layer_ids().position(|l| l == layer);
            if at(m, cover.block).is_none() {
                continue;
            }
            let mut kids: Vec<(usize, egui::LayerId)> = cover
                .owner
                .and_then(|iid| children.get(&iid))
                .into_iter()
                .flatten()
                .map(|id| egui::LayerId::new(egui::Order::Foreground, *id))
                .filter_map(|layer| at(m, layer).map(|p| (p, layer)))
                .collect();
            kids.sort_by_key(|(p, _)| *p);
            let mut below = cover.block;
            for layer in std::iter::once(cover.body).chain(kids.into_iter().map(|(_, l)| l)) {
                m.areas_mut().place_above(layer, below);
                below = layer;
            }
        }
    });
}

/// egui 포커스 위젯이 `owns`가 참인 레이어에 있으면 그 포커스를 놓는다. 닫힘 기록과 후보에서 빠진 덮개가 함께 쓰는
/// 해제 함수다.
fn release_layer_focus(ctx: &egui::Context, owns: impl Fn(egui::Id) -> bool) {
    if let Some((focused, layer)) = focused_layer(ctx)
        && owns(layer)
    {
        ctx.memory_mut(|m| m.surrender_focus(focused));
    }
}

/// `layer`가 `closed` 기록의 레이어(Area와 닫힌 순간의 등록 자식)인지.
fn closed_owns(closed: &[(PopupId, PopupInstanceId, Vec<egui::Id>)], layer: egui::Id) -> bool {
    closed.iter().any(|(id, iid, children)| {
        super::super::draw::area_id_of(id, *iid) == layer || children.contains(&layer)
    })
}

/// egui 포커스 위젯과 그 레이어 id. 레이어는 위젯 기록에서 읽는다. `Context::read_response`는 그 패스에 다른 곳을
/// 누른 포커스 위젯의 포커스를 놓으므로 쓰지 않는다.
fn focused_layer(ctx: &egui::Context) -> Option<(egui::Id, egui::Id)> {
    let focused = ctx.memory(|m| m.focused())?;
    let layer = ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get(focused)
            .or_else(|| v.prev_pass.widgets.get(focused))
            .map(|w| w.layer_id.id)
    })?;
    Some((focused, layer))
}

/// 덮개 인스턴스의 덮음 막이 레이어(그 덮개가 세우는 창 하한).
fn cover_block_layer(id: PopupId, instance: PopupInstanceId) -> egui::LayerId {
    let block = super::super::draw::area_id_of(id, instance).with(super::super::draw::COVER_BLOCK);
    egui::LayerId::new(egui::Order::Foreground, block)
}
