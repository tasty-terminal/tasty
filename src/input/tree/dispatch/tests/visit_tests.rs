//! 디스패처 처리기 호출 기록 시험(전파 계획 §5.2 E2-1·E2-2·E2-10). 실제 `KeyPath::capture` 로 경로를 잡고 실제
//! `dispatch` 가 만든 `NodeCx` 로 처리기를 부른다. 처리기는 받은 문맥(노드 키·level·포트)을 기록하고 정한 `Flow` 를
//! 돌려준다. 그래서 기록이 곧 처리기 호출 기록이다.
//!
//! 창: pane 10 에 surface 101·102, pane 20 에 surface 201(`state::tests::two_pane_fixture`, 포커스 201). T=201 에서
//! 시작한 경로의 다른 가지는 pane 10 과 그 탭·surface·팝업이다.
//!
//! 앱 입구를 지나는 같은 장면(실제 X11 키)은 `app::key_bubble_tests` 에, 연결이 만든 후속 사건의 정리 순서와
//! 재연결 억제는 이웃 `tests` 에 있다.

use super::*;
use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupId, PopupScope};
use crate::intent::OpenRequest;
use crate::state::focusing::focus_node::FocusNode;
use tasty_core::TreeNodeId;

const S: u32 = 101;
const T: u32 = 201;

/// 처리기 한 번의 기록.
#[derive(Debug, Clone, PartialEq)]
struct Visit {
    key: Option<NodeKey>,
    level: Option<KeyLevel>,
    surface: Option<u32>,
    popup: Option<PopupNode>,
}

fn visit(cx: &NodeCx<'_>) -> Visit {
    Visit {
        key: cx.here(),
        level: cx.level(),
        surface: cx.ports().surface(),
        popup: cx.ports().popup(),
    }
}

fn scene() -> (
    MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
) {
    let (mut state, session) = crate::state::tests::two_pane_fixture();
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state
        .popups
        .refresh_layout(state.window_key.get(), &session.core_state);
    assert_eq!(state.focused_surface_id(&session.read()), Some(T));
    (state, session)
}

/// `scope` 에 host 팝업 `id` 를 포커스 없이 연다(시험 준비). 레이아웃 칸을 새로 읽는다.
fn open(state: &mut MainViewState, core: &CoreState, id: PopupId, scope: PopupScope) -> PopupNode {
    // intent-exempt: 시험 준비가 팝업 칸을 직접 만든다.
    let iid = state
        .popups
        .open_request(&OpenRequest::new(id, scope), false)
        .expect("the popup opens");
    state.popups.refresh_layout(state.window_key.get(), core);
    PopupNode::Host(iid)
}

fn popup_key(state: &MainViewState, node: PopupNode) -> NodeKey {
    state
        .popups
        .input_branch(node)
        .first()
        .expect("a live popup")
        .key()
}

fn surface_key(core: &CoreState, sid: u32) -> NodeKey {
    core.node_of_surface(sid).map(TreeNodeId::key).unwrap()
}

/// `start` 에서 잡은 경로를 처리기 `flow` 로 버블하고 처리기 호출 기록을 돌려준다.
fn bubble(
    state: &mut MainViewState,
    core: &CoreState,
    start: FocusNode,
    mut flow: impl FnMut(&Visit) -> Flow,
) -> (Flow, Vec<Visit>) {
    let path = KeyPath::capture(state, core, start);
    let mut log = Vec::new();
    let outcome = dispatch(
        &path,
        state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| {
            let v = visit(cx);
            let f = flow(&v);
            log.push(v);
            f
        },
    );
    let Outcome::Finished(result) = outcome else {
        panic!("the captured path is live");
    };
    (result, log)
}

/// 시작 노드부터 창·engine 까지 모든 처리기가 넘기면 그 순서대로 한 번씩 불린다.
fn full_path(state: &mut MainViewState, core: &CoreState, start: FocusNode) -> Vec<Visit> {
    let (flow, log) = bubble(state, core, start, |_| Flow::Pass);
    assert_eq!(flow, Flow::Pass);
    log
}

/// E2-1(디스패처): 처리기가 넘기면 부모 처리기가 받고, 처리하면 그 위 처리기는 불리지 않는다. 두 갈래를 노드 종류마다
/// (surface, 탭·pane 같은 layout 조상, 창) 본다.
#[test]
fn a_passed_key_reaches_the_parent_and_a_handled_key_stops_there() {
    let (mut state, session) = scene();
    let core = &session.core_state;
    let all = full_path(&mut state, core, FocusNode::Surface(Some(T)));
    assert_eq!(all.first().unwrap().key, Some(surface_key(core, T)));
    assert_eq!(all.first().unwrap().surface, Some(T));
    assert_eq!(all.last().unwrap().level, Some(KeyLevel::Engine));
    let levels: Vec<_> = all.iter().filter_map(|v| v.level).collect();
    for want in [
        KeyLevel::Surface,
        KeyLevel::Tab,
        KeyLevel::Pane,
        KeyLevel::Workspace,
        KeyLevel::Window,
        KeyLevel::Engine,
    ] {
        assert!(levels.contains(&want), "{want:?} in {levels:?}");
    }
    for (at, stop) in all.iter().enumerate() {
        let (flow, log) = bubble(&mut state, core, FocusNode::Surface(Some(T)), |v| {
            if v == stop { Flow::Handled } else { Flow::Pass }
        });
        assert_eq!(flow, Flow::Handled);
        assert_eq!(log, all[..=at], "stopping at {stop:?}");
    }
}

/// E2-2(디스패처): T 에서 시작한 사건의 처리기 호출 기록에 다른 가지(pane 10, 그 탭·surface S, S 에 붙은 팝업)가 0번
/// 나온다. 창·공통 조상 처리기의 포트도 S 를 열지 않는다. 대조: 같은 팝업에서 시작하면 그 팝업과 S 가 기록에 나온다.
#[test]
fn a_key_from_t_never_visits_the_branch_of_s_or_its_popup() {
    let (mut state, session) = scene();
    let core = &session.core_state;
    let on_s = open(
        &mut state,
        core,
        SEARCH_BAR_POPUP_ID,
        PopupScope::Surface(S),
    );
    let other = [
        popup_key(&state, on_s),
        surface_key(core, S),
        core.node_of_tab(S).map(TreeNodeId::key).unwrap(),
        core.node_of_pane(10).map(TreeNodeId::key).unwrap(),
    ];
    let log = full_path(&mut state, core, FocusNode::Surface(Some(T)));
    assert!(!log.is_empty());
    for v in &log {
        assert!(v.key.is_none_or(|k| !other.contains(&k)), "{v:?}");
        assert_ne!(v.surface, Some(S), "{v:?}");
        assert_ne!(v.popup, Some(on_s), "{v:?}");
    }

    let from_popup = full_path(&mut state, core, FocusNode::Popup(on_s));
    assert_eq!(from_popup[0].popup, Some(on_s));
    assert!(from_popup.iter().any(|v| v.surface == Some(S)));
    assert!(from_popup.iter().all(|v| v.surface != Some(T)));
}

/// E2-10(디스패처): 처리기가 버블 중 자기 팝업을 열고 그 팝업에 포커스 효과를 적어도, 같은 사건의 남은 처리기는 사건
/// 시작 때 잡은 경로 그대로 한 번씩만 불리고 새 팝업의 처리기는 불리지 않는다. 포커스는 버블이 끝난 뒤 적용된다.
/// 새 팝업은 열린 즉시 팝업 목록에 있어(증분 갱신) 다음 사건의 경로가 그 팝업에서 시작한다. 경로를 잡은 뒤 사건이 끝날
/// 때까지 레이아웃 색인은 다시 만들어지지 않는다(같은 색인 객체).
#[test]
fn a_popup_opened_during_the_bubble_is_not_reentered_and_takes_focus_after_it() {
    let (mut state, session) = scene();
    let core = &session.core_state;
    let all = full_path(&mut state, core, FocusNode::Surface(Some(T)));
    let index = core.tree_snapshot();
    let path = KeyPath::capture(&state, core, FocusNode::Surface(Some(T)));
    let mut opened = None;
    let mut log = Vec::new();
    let mut focus_during = Vec::new();
    let flow = dispatch(
        &path,
        &mut state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| {
            log.push(visit(cx));
            if cx.ports().surface() == Some(T) {
                let request = OpenRequest::new(SEARCH_BAR_POPUP_ID, PopupScope::Surface(T));
                let node = cx.open_own(&request, false).expect("own popup");
                let reach = cx.reach_own_popup(node).expect("reach own popup");
                cx.focus(reach);
                opened = Some(node);
            } else if let Some(node) = opened {
                // 조상은 새 팝업을 자기 것으로 닿지 못한다.
                focus_during.push(cx.reach_own_popup(node).is_none());
            }
            Flow::Pass
        },
    );
    assert_eq!(flow, Outcome::Finished(Flow::Pass));
    let node = opened.unwrap();
    assert_eq!(log, all, "the same captured path, once each");
    assert!(log.iter().all(|v| v.popup != Some(node)));
    assert!(focus_during.iter().all(|none| *none));
    assert!(std::sync::Arc::ptr_eq(&index, &core.tree_snapshot()));
    assert_eq!(state.popups.focus(), Some(node));

    let next = full_path(&mut state, core, FocusNode::Popup(node));
    assert_eq!(next[0].popup, Some(node));
    assert_eq!(next[1..], all[..]);
}

/// E2-10 효과 순서: 닫기가 명시 포커스보다 먼저라 닫힌 팝업에는 포커스가 가지 않는다. 명시 포커스는 기본 포커스보다
/// 이기고, 막음 표지는 기본 포커스만 막는다.
#[test]
fn effects_run_close_then_explicit_focus_then_the_allowed_default_focus() {
    let (mut state, session) = scene();
    let core = &session.core_state;
    let search = open(
        &mut state,
        core,
        SEARCH_BAR_POPUP_ID,
        PopupScope::Surface(T),
    );
    let palette = open(
        &mut state,
        core,
        COMMAND_PALETTE_POPUP_ID,
        PopupScope::Window,
    );
    let start = FocusNode::Surface(Some(T));

    // 막음 표지는 기본 포커스를 막는다.
    let path = KeyPath::capture(&state, core, start);
    let flow = dispatch(
        &path,
        &mut state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| {
            if let Some(r) = cx.reach_own_popup(search) {
                cx.default_focus(r);
                cx.prevent_default();
            }
            Flow::Pass
        },
    );
    assert_eq!(flow, Outcome::Finished(Flow::Pass));
    assert_eq!(state.popups.focus(), None);

    // 기본 포커스(surface 에서)와 명시 포커스(창에서)가 함께 적히면 명시 포커스가 이긴다.
    let path = KeyPath::capture(&state, core, start);
    let flow = dispatch(
        &path,
        &mut state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| {
            if let Some(r) = cx.reach_own_popup(search) {
                cx.default_focus(r);
            }
            if let Some(r) = cx.reach_own_popup(palette) {
                cx.focus(r);
                return Flow::Handled;
            }
            Flow::Pass
        },
    );
    assert_eq!(flow, Outcome::Finished(Flow::Handled));
    assert_eq!(state.popups.focus(), Some(palette));

    // 기본 포커스만 적히면 그 팝업으로 간다.
    let path = KeyPath::capture(&state, core, start);
    let flow = dispatch(
        &path,
        &mut state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| match cx.reach_own_popup(search) {
            Some(r) => {
                cx.default_focus(r);
                Flow::Handled
            }
            None => Flow::Pass,
        },
    );
    assert_eq!(flow, Outcome::Finished(Flow::Handled));
    assert_eq!(state.popups.focus(), Some(search));

    // 같은 사건에서 닫고 포커스를 주면 닫기가 먼저라 포커스는 닫힌 팝업에 가지 않는다.
    let path = KeyPath::capture(&state, core, FocusNode::Popup(palette));
    let flow = dispatch(
        &path,
        &mut state,
        LayoutAccess::Read(core),
        super::tests::escape(),
        |cx| {
            let r = cx.reach_self().unwrap();
            cx.close(r, PopupCloseReason::Escape);
            cx.focus(r);
            Flow::Handled
        },
    );
    assert_eq!(flow, Outcome::Finished(Flow::Handled));
    assert!(!state.popups.is_open(COMMAND_PALETTE_POPUP_ID));
    assert_ne!(state.popups.focus(), Some(palette));
}
