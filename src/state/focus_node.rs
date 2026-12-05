//! 창의 포커스 노드 하나. 키는 이 노드에서 시작해 트리 부모로 올라간다. 팝업이 포커스 위치면 그 노드는 팝업
//! 관리자가 갖고(`PopupManager::focus`), 나머지(엔진 포커스 surface, html 주소 띠, tutorial 말풍선)는 각자의
//! 상태에서 계산한다.
//!
//! `focus_node` 는 무대 → 설정 열기 요청 → 팝업(`PopupManager` 의 포커스 칸) → html 주소 띠 → 튜토리얼 말풍선의 키
//! 포커스 → 엔진 포커스 surface 순서로 고른다. 포커스 위치는 그 값들을 바꾸는 전이(포커스 칸을 바꾸는 `set_focus`·
//! `give_focus`·`unfocus_node`·`focus_on_press` 등, 무대 열기·닫기, 주소 띠의 포커스, 설정 열기 요청, 튜토리얼 키 포커스,
//! 엔진 포커스 surface 선택)로 바뀐다. 그 호출 자리는 팝업 설계 문서(docs/design/systems/popup.md)의 Esc 소유권 절에
//! 있다. 사건 처리 중의 전이는 즉시 적용한다. 사용자 입력이 포커스를 주며 연 팝업 요청(host intent, plugin 팝업
//! 단축키의 열기)도 그 키 사건 처리 안에서 적용한다(`App::apply_user_focus_opens`). 사건 시점의 노드가 지금 입력 몫의 노드와 다르면 그 사건에서 몫을 끊고,
//! 그 사건이 키면 새 노드의 빈 몫을 하나 먼저 둔다(`cut_key_frame`). 정규화(`normalize_focus`)는 창의 입력과 프레임마다 돌며 보이지 않거나 닫힌 팝업, 엔진
//! 포커스가 옮겨 간 뒤 경로에서 빠진 팝업의 포커스를 풀고, 덮인 노드에 있는 포커스를 덮는 노드로 옮긴다. 범위마다
//! 포커스를 기억하지 않는다.
//!
//! 그리기는 끊어 둔 입력 몫 하나를 그리므로 그리는 동안 키를 받을지 정하는 판정은 그 몫의 포커스 노드
//! (`pass_focus_node`·`pass_key_node`)를 읽는다. 무엇을 그릴지(무대와 일반 화면)는 지금 상태로 고르고, 몫 노드가 그
//! 화면에 없으면 그 몫에서 위젯에 입력을 넣는 사건을 빼고 누름을 끝내는 사건은 남긴다(`drop_input_without_its_node`).
//! 남긴 버튼 뗌은 egui 의 눌림 상태만 풀고 클릭·끌기 끝·드롭은 만들지 않는다(`end_press_without_click`).

use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::frame_keys::{Incoming, NodeChange};
use crate::adapters::ui::popup::route::{PressSnapshot, ScopePath, path_of_focus, path_of_scope};
use crate::core::CoreState;

/// surface `sid` 의 본문(탐색기 타입어헤드·찾기·이름·주소 입력칸, html 주소 띠, 버튼)이 지금 그리는 몫의 키를 받는지.
/// 몫의 키 노드(`pass_key_node`)가 그 surface 이거나 그 surface 의 주소 띠이고, 그 몫의 키를 복원 안내 안쪽 포커스가
/// 없을 때 분류했을 때다(`pass_notice_focus`). 값이 없으면 키가 없는 몫이라 받을 키도 없다. egui 포커스 위젯이 어느
/// surface 에 남아 있든 키는 포커스 노드에서 시작하므로, 노드가 아닌 surface 본문은 그 몫의 키를 읽지 않는다. 창의
/// 그리기(`draw_egui_panels` 의 surface 본문 문)와 그리기 전 판정(`MainViewState::focus_body_takes_keys`)이 이 판정
/// 하나를 쓴다.
pub(crate) fn surface_body_takes_keys(
    sid: u32,
    pass_key_node: Option<FocusNode>,
    pass_notice_focus: Option<bool>,
) -> bool {
    matches!(
        pass_key_node,
        Some(FocusNode::Surface(Some(node)) | FocusNode::HtmlAddress(node)) if node == sid
    ) && pass_notice_focus != Some(true)
}

/// 창의 포커스 노드.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusNode {
    /// 전체화면 무대가 창을 덮었다.
    Stage,
    /// 아직 처리하지 않은 설정 창 열기 요청.
    SettingsRequest,
    /// 팝업 노드.
    Popup(PopupNode),
    /// 이 surface 의 html 주소 띠.
    HtmlAddress(u32),
    /// tutorial 말풍선.
    Tutorial,
    /// 엔진 포커스 surface. surface 가 없으면 `None`이다.
    Surface(Option<u32>),
}

/// 창 포커스 칸 하나를 가리키는 핸들. 창 루트(`EngineRegistry`의 창 루트)와 그 창의 `MainViewState`가 같은 칸을
/// 가리킨다. 칸에는 [`MainViewState::focus_target`]이 고른 위치와 현재 인스턴스의 노드 키를 함께 저장한다. 칸을 직접
/// 읽는 곳은 같은 함수에서 `focus_node()`를 부른 직후뿐이라 오래된 값을 보지 않는다.
#[derive(Debug, Clone)]
pub(crate) struct WindowFocus(std::rc::Rc<std::cell::Cell<Option<FocusedNode>>>);

/// A focus location paired with its runtime tree identity. Surface aliases and
/// reopened popups must not inherit input held by the previous incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusedNode {
    pub(crate) node: FocusNode,
    pub(crate) key: tasty_model::NodeKey,
}

/// The OS composition stays active until its last text is delivered or its editor disappears.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Composition {
    pub(crate) focus: FocusedNode,
    pub(crate) editor: Option<crate::adapters::ui::input::key_route::KeyReceiver>,
    pub(crate) ended: bool,
}

impl Composition {
    pub(crate) fn editor_is_live(
        self,
        state: &super::MainViewState,
        core: &CoreState,
        current: FocusedNode,
    ) -> bool {
        use crate::adapters::ui::input::key_route::KeyReceiver;
        if matches!(self.editor, None | Some(KeyReceiver::Drop)) {
            return false;
        }
        current == self.focus
            || match self.focus.node {
                FocusNode::Popup(node) => {
                    state.popup_accepts_held_input(core, node, self.focus.key)
                }
                FocusNode::Surface(Some(id)) | FocusNode::HtmlAddress(id) => {
                    !state.fullscreen_stage_active()
                        && state
                            .displayed_surface_owner(core, self.focus.key, id)
                            .is_some()
                }
                _ => false,
            }
    }
}

impl WindowFocus {
    /// 새 칸. 제품에서는 `MainViewState`를 만들 때 한 번 만든다.
    pub(crate) fn new() -> Self {
        Self(std::rc::Rc::new(std::cell::Cell::new(None)))
    }

    /// 마지막으로 `focus_node()`가 고른 노드.
    pub(crate) fn get(&self) -> Option<FocusedNode> {
        self.0.get()
    }

    /// 두 핸들이 같은 칸을 가리키는지.
    #[cfg(test)]
    pub(crate) fn same_slot(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }

    fn set(&self, node: FocusedNode) {
        self.0.set(Some(node));
    }
}

/// 끊은 자리 뒤 그리기 몫 하나의 누름 스냅샷과 포커스 노드.
#[derive(Debug, Default)]
pub(crate) struct SegmentAfterCut {
    /// 그 몫의 첫 누름 스냅샷.
    press: Option<PressSnapshot>,
    /// 그 몫에 처음 든 키 사건 시점의 포커스 노드. 누름만 든 몫은 끊어 닫을 때의 포커스 노드다.
    focus: Option<FocusNode>,
    surface: Option<tasty_model::NodeKey>,
    ime: Option<(FocusedNode, bool)>,
    /// 그 몫 키들의 사건 시점 복원 안내(`restore_notice::focused_notice`). 키가 없으면 `None` 이다.
    notice: Option<Option<crate::adapters::ui::popup::PopupInstanceId>>,
    /// 그 몫이 열린 화면(무대 ID, 일반 화면이면 `None`).
    screen: Option<crate::fullscreen_stages::StageId>,
    /// 그리기 중 전환 앞 화면에서 열린 몫이다(`seal_after_drawing_transition`).
    before_transition: bool,
}

mod press_forecast;

/// 누름 하나가 정한 대상(`MainViewState::apply_press_target`).
enum PressTarget {
    /// 포인터 대상이거나 누른 surface 경로를 덮는 팝업 노드.
    Popup(PopupNode),
    /// surface 본문·창 크롬. native 누름은 누른 surface 다.
    Body(Option<u32>),
    /// 포인터 대상이 팝업 사각형이지만 지금 노드가 없다(닫힘). 팝업 포커스를 바꾸지 않는다.
    Unresolved,
}

/// 시험이 읽는 몫 하나의 칸(`MainViewState::segment_slots`).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SegmentSlots {
    pub(crate) screen: Option<crate::fullscreen_stages::StageId>,
    pub(crate) marked: bool,
    pub(crate) focus: Option<FocusNode>,
    pub(crate) notice: Option<bool>,
    pub(crate) press: bool,
}

impl FocusNode {
    /// debug 상태 조회(`debug.ui_state`의 `focus_node`)에 싣는 값. `kind`와 대상 id 다.
    #[cfg(debug_assertions)]
    pub(crate) fn describe(self) -> serde_json::Value {
        use serde_json::json;
        match self {
            Self::Stage => json!({"kind": "stage"}),
            Self::SettingsRequest => json!({"kind": "settings_request"}),
            Self::Popup(PopupNode::Host(iid)) => json!({"kind": "host_popup", "instance": iid.0}),
            Self::Popup(PopupNode::Plugin(id)) => json!({"kind": "plugin_popup", "instance": id}),
            Self::HtmlAddress(sid) => json!({"kind": "html_address", "surface": sid}),
            Self::Tutorial => json!({"kind": "tutorial"}),
            Self::Surface(sid) => json!({"kind": "surface", "surface": sid}),
        }
    }
}

impl super::MainViewState {
    /// 지금 몫과 뒤 큐 몫들의 칸(열린 화면·전환 앞 표시·노드·안내 값·누름 스냅샷 유무), 그리는 순서다.
    #[cfg(test)]
    pub(crate) fn segment_slots(&self) -> Vec<SegmentSlots> {
        let current = SegmentSlots {
            screen: self.segment_screen,
            marked: self.segment_before_transition,
            focus: self.segment_focus,
            notice: self.segment_notice.map(|n| n.is_some()),
            press: self.press_snapshot.is_some(),
        };
        std::iter::once(current)
            .chain(self.segments_after_cut.iter().map(|s| SegmentSlots {
                screen: s.screen,
                marked: s.before_transition,
                focus: s.focus,
                notice: s.notice.map(|n| n.is_some()),
                press: s.press.is_some(),
            }))
            .collect()
    }

    /// 지금 포커스 노드. 팝업 노드는 정규화한 값(`normalize_focus`)이다.
    pub(crate) fn focus_node(&self, core: &CoreState) -> FocusNode {
        self.focus_target(core).node
    }

    pub(crate) fn focus_target(&self, core: &CoreState) -> FocusedNode {
        let node = if self.fullscreen_stage_active() {
            FocusNode::Stage
        } else if self.has_settings_open_request() {
            FocusNode::SettingsRequest
        } else if let Some(node) = self.popup_focus() {
            FocusNode::Popup(node)
        } else if let Some(sid) = self.html_address.focused_surface() {
            FocusNode::HtmlAddress(sid)
        } else if self.tutorial.active.is_some() && self.tutorial.keyboard_focus {
            FocusNode::Tutorial
        } else {
            FocusNode::Surface(self.focused_surface_id(core))
        };
        let key = match node {
            FocusNode::Popup(popup) => self.popups.node_key(popup),
            FocusNode::Surface(None) => self
                .attach_pending
                .selected(core, &self.navigation)
                .map(|draft| draft.input_key.get())
                .or_else(|| crate::input::tree::selected_key(self, core, node)),
            FocusNode::Surface(Some(_)) | FocusNode::HtmlAddress(_) => {
                crate::input::tree::selected_key(self, core, node)
            }
            _ => None,
        }
        .unwrap_or_else(|| self.window_key.get());
        let focus = FocusedNode { node, key };
        self.window_focus.set(focus);
        focus
    }

    /// 포커스 위치인 팝업 노드가 지금 키를 받을 수 있으면 그 노드. host 는 열려 있고 범위가 보이며 부모 버튼이
    /// 대표하지 않는 인스턴스, plugin 은 열려 있고(결속 범위가 있고) 범위가 숨지 않은 인스턴스다.
    pub(crate) fn popup_focus(&self) -> Option<PopupNode> {
        match self.popups.focus()? {
            PopupNode::Host(iid) => self
                .popups
                .host_key_owner()
                .filter(|p| p.instance == iid)
                .map(|_| PopupNode::Host(iid)),
            PopupNode::Plugin(id) => self.plugin_node_alive(id).then_some(PopupNode::Plugin(id)),
        }
    }

    pub(super) fn plugin_node_alive(&self, id: u64) -> bool {
        self.popups.plugin_scope_visible(id)
    }

    /// 포커스 위치를 지금 상태에 맞춘다. 창이 키·IME 를 받을 때, 누름 뒤, 그리고 팝업 층을 그리기 전에 부른다.
    pub(crate) fn normalize_focus(&mut self, core: &CoreState) {
        // 닫히거나 숨은 팝업은 포커스 위치가 아니다.
        if self.popups.focus().is_some() && self.popup_focus().is_none() {
            self.popups.set_focus(None);
        }
        // 엔진 포커스 surface 가 바뀌었으면(포커스 이동 단축키·IPC·workspace 전환) 새 경로 위에 없는 팝업의 포커스를
        // 푼다. Window 범위 팝업은 늘 경로 위다. 바뀌지 않았거나 처음 보는 값이면 다른 범위 팝업을 누른 포커스를
        // 그대로 둔다.
        let engine_surface = self.focused_surface_id(core);
        let seen = self.focus_seen_surface.replace(engine_surface);
        if seen.is_some_and(|seen| seen != engine_surface)
            && let Some(node) = self.popups.focus()
            && let Some(scope) = self.node_logical_scope(node)
            && !path_of_focus(self, core).contains(&scope)
        {
            self.popups.set_focus(None);
        }
        // 덮인 노드는 포커스 노드가 될 수 없다. 포커스 위치를 덮는 노드가 있으면 그 노드가 포커스 위치다
        // (passive 여도 같다).
        let (path, above) = match self.popups.focus() {
            Some(node) => match self.node_placement(node) {
                Some((placement, z)) => (path_of_scope(core, &placement), Some(z)),
                None => (path_of_focus(self, core), None),
            },
            None => (path_of_focus(self, core), None),
        };
        if let Some(cover) = self.top_cover_over(&path, above) {
            self.popups.set_focus(Some(cover));
        }
        // 포커스 노드는 창에 하나다. 팝업이 포커스 노드면 주소 띠와 튜토리얼 말풍선은 키 포커스를 놓는다(둘이
        // 포커스를 얻는 누름은 이미 팝업 칸을 비운다).
        if self.popup_focus().is_some() {
            self.html_address.release_focus();
            self.tutorial.keyboard_focus = false;
        }
    }

    /// 누름 하나의 스냅샷을 남기고 그 누름이 정하는 포커스 위치로 옮긴다. 창의 누름(winit), debug 주입, 그리고
    /// 스냅샷 없이 egui 프레임에 들어온 누름이 모두 이 함수를 부른다. 같은 이벤트 묶음에서 누름 뒤에 오는 키는
    /// 옮긴 포커스 위치를 따른다. 포인터 대상 층(`pointer_layer`)이 팝업 노드면 그 팝업, 아니면(surface·배너·창 크롬)
    /// 포커스 위치는 팝업이 아니게 된다.
    pub(crate) fn take_press_snapshot(
        &mut self,
        core: &CoreState,
        pos: egui::Pos2,
        button: egui::PointerButton,
    ) -> PressSnapshot {
        let snapshot = PressSnapshot::take(self, core, pos, button);
        let target = match self.pointer_layer(Some(pos), false, false) {
            super::popup_pointer::PointerLayer::Popup(target) => {
                match target.live_owner(&self.popups) {
                    Some((node, _)) => PressTarget::Popup(node),
                    None => PressTarget::Unresolved,
                }
            }
            _ => PressTarget::Body(None),
        };
        self.apply_press_target(core, target);
        snapshot
    }

    /// 창 누름 하나의 기록만 찍는다(누름 직전 포커스·버튼·좌표). 포커스는 그 누름의 버블(`input::tree::pointer`)이
    /// 효과로 한 번 옮기고, 버블 뒤 `settle_window_press`가 정리한다. 스냅샷 없이 egui 프레임에 들어온 누름과 주입
    /// 누름은 `take_press_snapshot`을 그대로 쓴다.
    pub(crate) fn record_press_snapshot(
        &self,
        core: &CoreState,
        pos: egui::Pos2,
        button: egui::PointerButton,
    ) -> PressSnapshot {
        PressSnapshot::take(self, core, pos, button)
    }

    /// 창 누름의 버블 뒤 정리. 팝업 포커스·surface 선택은 버블 효과가 이미 옮겼다. hit이 팝업이 아니면 팝업 포커스를
    /// 놓는다(`take_press_snapshot`의 본문 누름과 같다). 어느 쪽이든 말풍선 키보드 포커스를 끄고 정규화한다.
    pub(crate) fn settle_window_press(&mut self, core: &CoreState, popup_hit: bool) -> bool {
        let target = if popup_hit {
            PressTarget::Unresolved
        } else {
            PressTarget::Body(None)
        };
        self.apply_press_target(core, target)
    }

    /// native 페이지 본문 누름 하나의 포커스 전이. 창 누름(`take_press_snapshot`)과 같은 전이(`apply_press_target`)를
    /// 쓴다. 그 surface 경로를 덮는 덮개가 있으면 창 누름이 덮개를 누른 것과 같다(포커스를 받는 덮개면 포커스 위치가
    /// 되고 passive 가 풀린다. 밑 선택은 그대로다). 없으면 그 surface 본문 누름이다(native 페이지 누름은 egui 가 보지
    /// 않아 주소 띠 입력칸이 스스로 놓지 않으므로 전이가 놓는다). 포커스 위치나 선택이 바뀌었으면 참이다.
    pub(crate) fn press_surface_body(&mut self, core: &CoreState, surface_id: u32) -> bool {
        let path = path_of_scope(core, &PopupScope::Surface(surface_id));
        let target = match self.top_cover_over(&path, None) {
            Some(cover) => PressTarget::Popup(cover),
            None => PressTarget::Body(Some(surface_id)),
        };
        self.apply_press_target(core, target)
    }

    /// 그 surface 경로를 덮개가 덮는지(`top_cover_over`). 덮인 surface 의 포커스 획득 알림은 아무 효과도 없다
    /// (`webview_keys::apply_native_press`).
    #[cfg(any(windows, target_os = "macos", test))]
    pub(crate) fn surface_covered(&self, core: &CoreState, surface_id: u32) -> bool {
        let path = path_of_scope(core, &PopupScope::Surface(surface_id));
        self.top_cover_over(&path, None).is_some()
    }

    pub(crate) fn layout_node_covered(
        &self,
        core: &CoreState,
        node: tasty_core::TreeNodeId,
    ) -> bool {
        let path = crate::adapters::ui::popup::route::tree_path(Some(node), core);
        self.top_cover_over(&path, None).is_some()
    }

    /// 누름 대상 하나의 포커스 전이. 창 누름(`take_press_snapshot`)과 native 본문 누름(`press_surface_body`)이 함께
    /// 쓴다. 팝업(상자 또는 덮개)이면 그 팝업이 포커스 위치가 되고 passive 가 풀린다(`PopupManager::focus_on_press`).
    /// 본문이면 팝업 포커스를 놓고, native 누름처럼 surface 가 정해졌으면 주소 띠 키 포커스를 놓은 뒤 선택을 그
    /// surface 로 옮긴다(창 누름은 egui 위젯이 주소 띠와 선택을 맡는다). 어느 쪽이든 말풍선 키보드 포커스를 끄고(말풍선을
    /// 누른 누름이면 그 패스의 그리기가 다시 켠다) 정규화한다. 그린 것이 바뀌었으면(선택, 팝업 포커스 위치·passive,
    /// 주소 띠 키 포커스, 말풍선 키보드 포커스, 정규화가 놓은 팝업 포커스) 참이다.
    fn apply_press_target(&mut self, core: &CoreState, target: PressTarget) -> bool {
        let mut changed = false;
        match target {
            PressTarget::Popup(node) => {
                changed = crate::input::tree::dispatch::press_popup(self, node)
            }
            PressTarget::Body(surface) => {
                changed = self.popups.focus_on_press(None);
                if let Some(sid) = surface {
                    changed |= self.html_address.has_keyboard_focus();
                    self.html_address.release_focus();
                    changed |= self.focus_surface_by_id(core, sid);
                }
            }
            PressTarget::Unresolved => {}
        }
        changed |= self.tutorial.keyboard_focus;
        self.tutorial.keyboard_focus = false;
        let focus = self.popups.focus();
        self.normalize_focus(core);
        changed || self.popups.focus() != focus
    }

    /// 창이 받은 누름의 스냅샷을 그 누름을 처리할 그리기 몫에 남긴다. 한 몫에는 첫 누름만 남긴다. 입력을 끊었으면
    /// (`cut_key_frame`) 마지막으로 끊은 뒤 몫의 것이다.
    pub(crate) fn keep_press_snapshot(&mut self, snapshot: PressSnapshot) {
        match self.segments_after_cut.back_mut() {
            Some(slot) => {
                slot.press.get_or_insert(snapshot);
            }
            None => {
                self.press_snapshot.get_or_insert(snapshot);
            }
        }
    }

    /// 누름·키(`incoming`)가 egui 입력 큐 `events` 끝에 들어오기 전에 부른다. 그 사건 시점의 포커스 노드가 지금 몫의
    /// 노드와 다르거나, 같은 노드라도 그 사건이 몫을 나눠야 하면(`PopupManager::cut_key_frame` 의 누름·누름 뒤 키 조건)
    /// 그 자리에서 끊어 그 사건부터를 뒤 그리기 몫으로 둔다. 몫의 노드는 그 몫에 처음 든 키 사건 시점의 포커스
    /// 노드다. 키 없이 누름만 든 몫은 끊는 시점(누름이 옮긴 뒤)의 포커스 노드로 닫는다. 사건 처리 중에 포커스 노드를
    /// 바꾸는 전이(누름, 무대 열기·닫기, 주소 띠 해제 등)는 즉시 적용되고, 다음 사건이 그 차이로 끊는다. 그 몫을
    /// 그리는 동안 포커스 노드를 읽는 판정은 그 몫의 노드를 읽는다(`pass_focus_node`). 노드 차이로 끊은 자리에 키가
    /// 오면 같은 자리에서 한 번 더 끊어 새 노드의 빈 몫을 둔다(`PopupManager::cut_key_frame`). 끊은 수를 돌려준다.
    /// 호출자는 egui 입력도 그 자리에서 그 수만큼 끊는다.
    pub(crate) fn cut_key_frame(
        &mut self,
        core: &CoreState,
        events: &[egui::Event],
        incoming: Incoming,
    ) -> usize {
        let focus = self.focus_node(core);
        self.cut_key_frame_at(core, events, incoming, focus)
    }

    pub(crate) fn cut_key_frame_at(
        &mut self,
        core: &CoreState,
        events: &[egui::Event],
        incoming: Incoming,
        focus: FocusNode,
    ) -> usize {
        let notice = crate::adapters::ui::restore_notice::focused_notice(&self.popups);
        let mut cuts = 0;
        loop {
            let node = *self.open_segment_focus();
            let popup = match node.unwrap_or(focus) {
                FocusNode::Popup(node) => Some(node),
                _ => None,
            };
            // 몫의 노드는 포커스 노드와 그 키 시점의 안내 인스턴스다. 안내 값은 키가 든 몫에만 있다.
            let assigned = *self.open_surface_port();
            let different_surface = assigned.is_some_and(|key| {
                Some(key) != crate::input::tree::selected_key(self, core, focus)
            });
            let changed = if different_surface || node.is_some_and(|node| node != focus) {
                NodeChange::Focus
            } else if incoming.is_key() && self.open_segment_notice().is_some_and(|n| n != notice) {
                NodeChange::Notice
            } else {
                NodeChange::Same
            };
            if !self.popups.cut_key_frame(events, incoming, popup, changed) {
                break;
            }
            self.open_segment_focus().get_or_insert(focus);
            self.segments_after_cut.push_back(SegmentAfterCut {
                screen: self.fullscreen_stage_id(),
                ..SegmentAfterCut::default()
            });
            cuts += 1;
        }
        if incoming.is_key() {
            self.open_segment_focus().get_or_insert(focus);
            self.open_segment_notice().get_or_insert(notice);
        }
        cuts
    }

    /// 지금 사건을 받는 몫의 사건 시점 안내 칸.
    fn open_segment_notice(
        &mut self,
    ) -> &mut Option<Option<crate::adapters::ui::popup::PopupInstanceId>> {
        match self.segments_after_cut.back_mut() {
            Some(slot) => &mut slot.notice,
            None => &mut self.segment_notice,
        }
    }

    pub(crate) fn bind_ime_field(&mut self, focus: FocusedNode, focus_moved: bool) {
        match self.segments_after_cut.back_mut() {
            Some(slot) => slot.ime = Some((focus, focus_moved)),
            None => self.segment_ime = Some((focus, focus_moved)),
        }
    }

    pub(super) fn open_surface_port(&mut self) -> &mut Option<tasty_model::NodeKey> {
        match self.segments_after_cut.back_mut() {
            Some(slot) => &mut slot.surface,
            None => &mut self.segment_surface,
        }
    }

    /// 지금 사건을 받는 몫(마지막으로 끊은 뒤 몫, 없으면 이번 그리기 몫)의 포커스 노드 칸.
    fn open_segment_focus(&mut self) -> &mut Option<FocusNode> {
        match self.segments_after_cut.back_mut() {
            Some(slot) => &mut slot.focus,
            None => &mut self.segment_focus,
        }
    }

    /// 지금 그리는 몫의 포커스 노드. 그 몫에 키 사건이 들었으면 첫 키 사건 시점의 값, 누름만 든 몫을 끊어 닫았으면
    /// 그때의 값, 아니면 지금 포커스 노드다. 그리기 중 포커스
    /// 노드를 읽는 판정(튜토리얼 말풍선 등)은 이 값을 읽는다.
    pub(crate) fn pass_focus_node(&self, core: &CoreState) -> FocusNode {
        self.segment_focus.unwrap_or_else(|| self.focus_node(core))
    }

    /// 지금 패스를 전체화면 무대로 그리는지. 지금 무대 상태다(무엇을 그릴지는 지금 상태로 고른다). 창의 패스 경로
    /// (`GpuState::render`)가 이 값으로 무대와 일반 화면을 고른다. 그리기 전에 종료 키가 무대를 닫았으면 무대 노드의
    /// 몫도 일반 화면으로 그린다(빈 무대 프레임을 제출하지 않는다). 그 몫의 입력은 `drop_input_without_its_node` 가 뺀다.
    pub(crate) fn pass_draws_stage(&self) -> bool {
        self.fullscreen_stage_active()
    }

    /// 이번 패스 입력 `events` 에서, 그 몫의 포커스 노드가 지금 그리는 화면에 없으면 위젯에 입력을 넣는 사건
    /// (`delivers_input`: 키 누름·글자·IME·붙여넣기·복사·잘라내기·포인터 이동·버튼 누름·휠·터치 시작·이동·확대)을
    /// 뺀다. 누름을 끝내는 사건(버튼 뗌·포인터 사라짐·터치 끝·취소·키 뗌)은 남겨, 다른 화면에서 시작한 egui 의 눌림
    /// 상태가 풀리게 한다. 남긴 버튼 뗌은 클릭·드래그 끝·드롭을 만들지 않게 넘긴다(`end_press_without_click`).
    /// 포인터 이동을 빼는 것은 그 화면에서 눌린 채인 버튼의 끌기가 되지 않게 하기 위해서다. 창은 무대와 일반 화면을
    /// 지금 무대 상태로 고른다(`GpuState::render`). 그리기 전에 종료 키가 무대를 닫았으면 무대 노드의 몫(무대 안
    /// 글자·누름·종료 키)은 일반 화면으로 그리지만 그 입력은 일반 화면의 어느 노드 것도 아니다. 그리기 전에 무대가
    /// 열렸으면 무대 밖 노드의 몫도 같다. 패스 입력을 꺼내는 곳(`GpuState::run_main_pass`)이 그 패스를 돌리기 직전에
    /// 부른다.
    ///
    /// 그리기 중 전환 앞 화면에서 열린 몫(`seal_after_drawing_transition` 의 표시)은 노드와 관계없이 그 화면이 아닌 화면을
    /// 그릴 때 같이 뺀다. 같은 화면을 다시 그리면 그 화면의 정상 입력이다. 빼든 전달하든 몫 폐기가 뺀 누름의 짝 뗌은
    /// 버린다(`drop_stray_releases`). 입력을 뺐으면 참이다(그 몫에 든 보류 편집은 대상이 사라진 것으로 끝난다,
    /// `EditKeyState::input_dropped`).
    pub(crate) fn drop_input_without_its_node(
        &mut self,
        ctx: &egui::Context,
        events: &mut Vec<egui::Event>,
    ) -> bool {
        let off_screen =
            self.segment_before_transition && self.segment_screen != self.fullscreen_stage_id();
        let off_node = self
            .segment_focus
            .is_some_and(|node| (node == FocusNode::Stage) != self.pass_draws_stage());
        let dropping = off_screen || off_node;
        self.drop_stray_releases(ctx, events, dropping);
        if dropping {
            events.retain(|e| !delivers_input(e));
            end_press_without_click(ctx, events);
        }
        dropping
    }

    /// 탐색기 Find 입력칸이 받을 정착한 붙여넣기를 이번 패스에 넣을 수 있는지(`HeldPastes::receive_find`): 이번 패스가
    /// 일반 화면을 그리고, 창 키 문이 열렸고, egui 포커스 위젯이 든 surface 본문이 그 몫의 키를 받는다
    /// (`focus_body_takes_keys`). 무대 패스는 Find 를 그리지 않고, 팝업이 키를 묶은 패스와 다른 surface 가 노드인 몫은
    /// 본문 키 문이 붙여넣기를 가린다(`with_body_keys`).
    pub(crate) fn find_paste_open(&self, ctx: &egui::Context) -> bool {
        !self.pass_draws_stage() && self.surfaces_take_keys() && self.focus_body_takes_keys(ctx)
    }

    /// 그리기 전 자리에서 본 이번 몫의 키 노드. 그리기의 `pass_key_node` 와 같은 우선순위(몫의 노드, 없으면 포커스
    /// 노드)와 거름(창 키 문, 무대 노드)이다. 그리기 전에는 엔진이 없어 포커스 노드는 프레임 첫머리에 적은 값
    /// (`refresh_frame_key_focus`)을 읽는다.
    pub(super) fn pre_draw_key_node(&self) -> Option<FocusNode> {
        self.surfaces_take_keys()
            .then(|| self.segment_focus.or(self.frame_focus_node()))
            .flatten()
            .filter(|node| *node != FocusNode::Stage)
    }

    /// egui 포커스 위젯이 든 surface 본문이 이번 몫의 키를 받는지(`surface_body_takes_keys`). 그 위젯의 레이어가 직전
    /// 일반 패스가 그린 surface 본문 영역(`surface_body_areas`)이 아니면(팝업, 포커스 없음) 참이다. 그리기 전에 붙여넣기
    /// 수령과 편집 대상을 정하는 자리가 읽는다. 그리기의 본문 문과 같은 판정이라, 문이 가릴 위젯에는 그리기 전에도
    /// 아무것도 넣지 않는다.
    pub(crate) fn focus_body_takes_keys(&self, ctx: &egui::Context) -> bool {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return true;
        };
        // 레이어만 읽는다(`text_focus::release_non_owner_text_focus` 와 같은 읽기).
        let Some(layer) = ctx.viewport(|v| {
            v.this_pass
                .widgets
                .get(focused)
                .or_else(|| v.prev_pass.widgets.get(focused))
                .map(|w| w.layer_id)
        }) else {
            return true;
        };
        let Some(&(_, port)) = self
            .surface_body_areas
            .iter()
            .find(|(area, _)| *area == layer.id)
        else {
            return true;
        };
        self.segment_accepts_surface(port)
            && surface_body_takes_keys(port.id, self.pre_draw_key_node(), self.pass_notice_focus())
    }

    /// 몫 폐기가 뺀 누름의 짝 뗌을 뺀다. 사건을 순서대로 보며 버튼의 눌림을 따라간다(시작은 egui 의
    /// `pointer.button_down`, 그 뒤 이 패스에 전달하는 누름·뗌). 뗌은 먼저 눌림을 본다. 눌려 있으면(다른 입력원의 누름,
    /// 이 패스 앞쪽에서 전달한 누름) 남긴다. 눌려 있지 않고 그 버튼의 뺀 누름이 남았으면 그 뗌을 빼고 수를 내린다.
    /// `dropping` 이면 이 몫의 누름은 빠지므로 수를 올리고, 아니면 그 버튼의 누름을 전달하므로 수를 0 으로 되돌린다.
    fn drop_stray_releases(
        &mut self,
        ctx: &egui::Context,
        events: &mut Vec<egui::Event>,
        dropping: bool,
    ) {
        let mut down = [false; egui::NUM_POINTER_BUTTONS];
        ctx.input(|i| {
            for (n, d) in down.iter_mut().enumerate() {
                *d = POINTER_BUTTONS
                    .get(n)
                    .is_some_and(|b| i.pointer.button_down(*b));
            }
        });
        let dropped = &mut self.dropped_presses;
        events.retain(|e| {
            let egui::Event::PointerButton {
                button, pressed, ..
            } = e
            else {
                return true;
            };
            let n = *button as usize;
            if *pressed {
                if dropping {
                    dropped[n] = dropped[n].saturating_add(1);
                } else {
                    down[n] = true;
                    dropped[n] = 0;
                }
                true
            } else if down[n] {
                down[n] = false;
                true
            } else if dropped[n] > 0 {
                dropped[n] -= 1;
                false
            } else {
                true
            }
        });
    }

    /// 그리기 중 전환을 처리한다. `run_main_pass` 가 몫을 닫은 뒤(`close_input_pass`) 부른다. `drawn` 은 이번 패스가 그린
    /// 화면(패스를 돌리기 전에 읽은 `fullscreen_stage_id`)이다. 지금 화면이 그와 다르면 그 패스 안에서 전환이 일어났다.
    /// 남은 몫(닫기로 승계된 지금 몫과 뒤 큐) 가운데 열린 화면이 `drawn` 인 몫에만 전환 앞 표시를 적는다. 그 뒤 열린 몫
    /// (뒤 큐의 꼬리, 없으면 지금 몫)이 표시된 몫이면 남은 원시 큐 끝(`raw_left`)에서 한 번 닫는다(봉인). 전환 뒤
    /// 다음 묶음의 입력은 지금 화면에서 연 새 몫에 든다. 열린 몫에 사건도 노드·결속·넘길 Esc·누름 스냅샷도 없으면
    /// 봉인하지 않고 그 몫의 표시를 지워 지금 화면의 몫으로 바꾼다.
    ///
    /// 봉인은 끊는 조건(`cut_key_frame` 의 루프)을 거치지 않는다. 세 저장 위치(GPU `cuts`, 팝업 관리자의 뒤 몫, 뒤 큐
    /// `segments_after_cut`)에 한 칸씩 넣고, 닫는 몫의 노드·결속·넘길 Esc·누름 스냅샷·안내 값은 그대로 둔다. 새 몫은
    /// 기본값(결속 없음, 안내 값 없음)이고 열린 화면이 지금 화면이며 표시가 없다.
    pub(crate) fn seal_after_drawing_transition(
        &mut self,
        drawn: Option<crate::fullscreen_stages::StageId>,
        cuts: &mut crate::adapters::ui::popup::frame_keys::InputCuts,
        raw_left: usize,
    ) {
        let now = self.fullscreen_stage_id();
        if now == drawn {
            return;
        }
        if self.segment_screen == drawn {
            self.segment_before_transition = true;
        }
        for segment in &mut self.segments_after_cut {
            if segment.screen == drawn {
                segment.before_transition = true;
            }
        }
        let (marked, no_meta) = match self.segments_after_cut.back() {
            Some(open) => (
                open.before_transition,
                open.focus.is_none() && open.press.is_none(),
            ),
            None => (
                self.segment_before_transition,
                self.segment_focus.is_none() && self.press_snapshot.is_none(),
            ),
        };
        if !marked {
            return;
        }
        if no_meta && self.popups.open_segment_is_bare(raw_left) {
            match self.segments_after_cut.back_mut() {
                Some(open) => {
                    open.before_transition = false;
                    open.screen = now;
                }
                None => {
                    self.segment_before_transition = false;
                    self.segment_screen = now;
                }
            }
            return;
        }
        self.popups.seal_open_segment(raw_left);
        cuts.cut_at(raw_left);
        self.segments_after_cut.push_back(SegmentAfterCut {
            screen: now,
            ..SegmentAfterCut::default()
        });
    }

    /// 지금 그리는 몫의 키를 받는 포커스 노드. 그 몫의 키가 팝업에 묶이지 않았을 때 그 몫의 포커스 노드다. 그리기 중
    /// surface 본문(탐색기 타입어헤드)과 html 주소 입력칸이 그 몫의 키를 받을지는 지금 포커스(`focused_surface_id`·
    /// `window_keys_to_overlay`·주소 띠의 소유권)가 아니라 이 값이 자기 노드(`Surface`·`HtmlAddress`)인지로 정한다.
    /// 뒤 몫의 사건이 옮긴 포커스로 앞 몫의 키를 판정하지 않기 위해서다. 무대 노드의 몫은 surface·주소 띠가 받지 않는다
    /// (`None`).
    pub(crate) fn pass_key_node(&self, core: &CoreState) -> Option<FocusNode> {
        self.surfaces_take_keys()
            .then(|| self.pass_focus_node(core))
            .filter(|node| *node != FocusNode::Stage)
    }

    /// 지금 그리는 몫 키들의 사건 시점 복원 안내 안쪽 포커스. 그 몫에 키가 없으면 `None` 이다. 안내 안쪽 컨트롤이
    /// 포커스를 가진 동안 분류한 키는 창이 egui 로 보내지만 surface 본문의 키가 아니다. 그 값은 그리기 때 다시 읽지
    /// 않는다(앞 몫의 바깥 누름이 안내 포커스를 풀 수 있다).
    pub(crate) fn pass_notice_focus(&self) -> Option<bool> {
        self.segment_notice.map(|n| n.is_some())
    }

    /// 지금 그리는 몫 키들의 사건 시점 안내 인스턴스(그 키의 출발점 `KeyNode::Notice`). 그리기는 그 인스턴스만 그 키를
    /// 받는다(`PopupManager::set_pass_notice`, `restore_notice::draw_notice_popup`).
    pub(crate) fn pass_notice(&self) -> Option<crate::adapters::ui::popup::PopupInstanceId> {
        self.segment_notice.flatten()
    }

    /// egui 패스 하나(입력 몫 하나)를 닫는다. 그 몫의 결속·넘길 Esc(`PopupManager::close_key_pass`)와 누름 스냅샷·
    /// 포커스 노드를 함께 꺼내, 다음 몫의 것(끊어 넘긴 몫의 것, 없으면 비움)을 다음 패스에 남긴다. 창의 egui 패스는
    /// 모두 이 함수로 닫는다(`GpuState::run_main_pass`). 그 몫에 egui 로 보내지 않은 Esc 뗌이 왔으면 패스를 마친
    /// `ctx` 의 Escape 눌림을 푼다(`PopupManager::note_unfed_escape_release`). 닫는 몫의 노드는
    /// `closed_segment_focus` 에 남긴다. 팝업 층 그리기가 이미 적었으면 그 값을 둔다.
    pub(crate) fn close_input_pass(&mut self, ctx: &egui::Context) {
        if self.closed_segment_focus.is_none() {
            self.closed_segment_focus = self.segment_focus;
        }
        if self.popups.close_key_pass() {
            crate::adapters::ui::popup::body_keys::release_escape(ctx);
        }
        let next = self
            .segments_after_cut
            .pop_front()
            .unwrap_or_else(|| SegmentAfterCut {
                screen: self.fullscreen_stage_id(),
                ..SegmentAfterCut::default()
            });
        self.press_snapshot = next.press;
        self.segment_focus = next.focus;
        self.segment_surface = next.surface;
        self.segment_ime = next.ime;
        self.segment_notice = next.notice;
        self.segment_screen = next.screen;
        self.segment_before_transition = next.before_transition;
    }

    /// 이 창이 소유하는 팝업 노드의 논리 범위.
    fn node_logical_scope(&self, node: PopupNode) -> Option<PopupScope> {
        match node {
            PopupNode::Host(iid) => self.popups.instance(iid).map(|p| p.scope().clone()),
            PopupNode::Plugin(id) => self.popups.plugin_scope(id).cloned(),
        }
    }

    /// 팝업 노드의 배치 범위와 순번. 펼친 팝업은 창에 선다.
    pub(super) fn node_placement(&self, node: PopupNode) -> Option<(PopupScope, u64)> {
        match node {
            PopupNode::Host(iid) => self
                .popups
                .instance(iid)
                .map(|p| (p.placement_scope(), p.z_seq)),
            PopupNode::Plugin(id) => {
                if !self.plugin_popup_key_candidates.contains(&id) {
                    return None;
                }
                let (logical, z) = self.popups.plugin_scope_and_rank(id)?;
                let placement = if self.popups.plugin_is_expanded(id) {
                    PopupScope::Window
                } else {
                    logical.clone()
                };
                Some((placement, z))
            }
        }
    }

    /// Only a cover painted by the current instance can block its scope's key path.
    pub(crate) fn plugin_has_painted_cover(&self, id: u64) -> bool {
        let node = PopupNode::Plugin(id);
        self.plugin_popup_covers.iter().any(|cover| {
            cover
                .live_owner(&self.popups)
                .is_some_and(|(owner, _)| owner == node)
        })
    }

    /// `path` 위의 범위를 덮는 보이는 팝업 중 순번이 가장 큰 것. `above` 를 주면 그보다 순번이 큰 것만 본다.
    pub(super) fn top_cover_over(&self, path: &ScopePath, above: Option<u64>) -> Option<PopupNode> {
        let host = self.popups.covering_nodes().filter_map(|(iid, scope, z)| {
            path.contains(&scope).then_some((PopupNode::Host(iid), z))
        });
        let plugin = self
            .plugin_popup_key_candidates
            .iter()
            .copied()
            .filter(|id| self.plugin_has_painted_cover(*id))
            .filter_map(|id| {
                let (scope, z) = self.node_placement(PopupNode::Plugin(id))?;
                path.contains(&scope).then_some((PopupNode::Plugin(id), z))
            });
        host.chain(plugin)
            .filter(|(_, z)| above.is_none_or(|a| *z > a))
            .max_by_key(|(_, z)| *z)
            .map(|(node, _)| node)
    }

    /// 범위를 덮지 않는 보이는 팝업(host·plugin)과 그 배치 범위·순번·Esc 선언. 범위 노드에 붙는 팝업의 원천이다
    /// (`key_nodes::window_key_path`). host 는 `PopupManager::attached_nodes` 이고, plugin 은 살아 있는 키 후보 가운데
    /// 지난 프레임 덮는 사각형(`plugin_popup_covers`)이 없는 인스턴스다. 펼친 plugin 팝업은 창에 서므로 덮는다.
    pub(crate) fn attached_popup_nodes(
        &self,
        owner: tasty_model::NodeKey,
        scope: &PopupScope,
    ) -> impl Iterator<Item = (PopupNode, u64, crate::adapters::ui::popup::PopupEscape)> + '_ {
        use crate::adapters::ui::popup::PopupEscape;
        self.popups
            .input_layout_children(owner, scope)
            .filter_map(|node| match node {
                PopupNode::Host(id) => {
                    let p = self.popups.instance(id)?;
                    p.accepts_attached_input()
                        .then(|| (node, p.z_seq, p.escape_decl()))
                }
                PopupNode::Plugin(id) => {
                    let (_, z) = self.node_placement(node)?;
                    if !self.plugin_node_alive(id)
                        || self.popups.plugin_is_expanded(id)
                        || self.plugin_has_painted_cover(id)
                    {
                        return None;
                    }
                    let escape = self
                        .plugin_popup_key_decls
                        .get(&id)
                        .map_or(PopupEscape::Close, |(_, e)| *e);
                    Some((node, z, escape))
                }
            })
    }
}

/// 그려진 화면에 노드가 없는 몫에 남은 버튼 뗌을, egui 의 눌림 상태만 풀고 클릭·드래그 끝·드롭은 만들지 않게
/// 고친다. 그 몫을 그리는 패스 바로 전에 부른다.
/// - egui 가 그 버튼을 눌린 상태로 갖고 있지 않으면 그 뗌은 뺀다. egui 는 누른 시점이 없는 뗌도 클릭으로 세고
///   전역 클릭 시각을 갱신한다.
/// - 남긴 첫 뗌 앞에 누른 자리에서 클릭 거리(`max_click_dist`)를 넘는 포인터 이동을 하나 넣는다. egui 는 그만큼
///   움직인 누름의 뗌을 클릭으로 세지 않으므로 전역 클릭 시각(다음 클릭의 더블클릭 판정)이 바뀌지 않는다.
/// - 직전 패스의 끌기를 멈춰(`Context::stop_dragging`) 이번 패스가 그 위젯의 `drag_stopped` 를 내지 않게 하고,
///   끌어 놓기 payload 를 지워(`DragAndDrop::clear_payload`) 이번 화면이 뗌을 드롭으로 받지 않게 한다.
fn end_press_without_click(ctx: &egui::Context, events: &mut Vec<egui::Event>) {
    events.retain(|e| match e {
        egui::Event::PointerButton {
            button,
            pressed: false,
            ..
        } => ctx.input(|i| i.pointer.button_down(*button)),
        _ => true,
    });
    let Some(first) = events
        .iter()
        .position(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. }))
    else {
        return;
    };
    ctx.stop_dragging();
    egui::DragAndDrop::clear_payload(ctx);
    if let Some(origin) = ctx.input(|i| i.pointer.press_origin()) {
        let away = ctx.options(|o| o.input_options.max_click_dist) + 1.0;
        events.insert(
            first,
            egui::Event::PointerMoved(origin + egui::vec2(away, 0.0)),
        );
    }
}

/// `egui::PointerButton` 을 그 순서(`as usize`)대로 늘어놓은 것.
const POINTER_BUTTONS: [egui::PointerButton; egui::NUM_POINTER_BUTTONS] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

/// 위젯에 입력을 넣는 사건인지. 누름을 끝내는 사건(버튼 뗌·포인터 사라짐·터치 끝·취소·키 뗌)과 입력이 아닌 사건은
/// 아니다(`MainViewState::drop_input_without_its_node`).
fn delivers_input(event: &egui::Event) -> bool {
    match event {
        egui::Event::Key { pressed, .. } | egui::Event::PointerButton { pressed, .. } => *pressed,
        egui::Event::Touch { phase, .. } => {
            !matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel)
        }
        egui::Event::Text(_)
        | egui::Event::Ime(_)
        | egui::Event::Paste(_)
        | egui::Event::Copy
        | egui::Event::Cut
        | egui::Event::PointerMoved(_)
        | egui::Event::MouseMoved(_)
        | egui::Event::MouseWheel { .. }
        | egui::Event::Zoom(_) => true,
        _ => false,
    }
}
