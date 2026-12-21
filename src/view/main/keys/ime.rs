//! OS별 IME 조합 처리. macOS는 조합 종료 때 위치 보정을 초기화한다.
//! Windows·Linux는 빈 Preedit이나 Disabled가 글자마다 올 수 있어 화면만 지우고
//! PTY 에코 위치 보정은 유지한다. 공통 처리는 Commit 문자 폭을 더하고 에코가 따라온 만큼 뺀다.

use crate::runtime::engine::engine_read::EngineRead;
use crate::state::focusing::input_destination::InputDestination;
use tasty_plugin_protocol::ImeWire;
use winit::event::Ime;

use super::super::MainView;
use crate::app::command::{DomainIntent, SendPayload};
use crate::gpu::ImePreeditState;
use crate::view::ui::View as _;

#[derive(Clone)]
pub(crate) struct CompositionTarget {
    selection: std::sync::Weak<()>,
    pending: u64,
    surface: Option<u32>,
    // Keep the prior target for an ensuing Commit; the next nonempty Preedit starts anew.
    preedit_ended: bool,
    flushed: bool,
    #[cfg(target_os = "linux")]
    mirror_preedit: bool,
    leaf: Option<tasty_model::NodeKey>,
}
impl CompositionTarget {
    fn capture(state: &crate::state::MainViewState, engine: &EngineRead<'_>) -> Self {
        let surface = state.focused_surface_id(engine);
        let leaf = surface.and_then(|sid| {
            crate::input::tree::selected_key(
                state,
                engine,
                crate::state::focusing::focus_node::FocusNode::Surface(Some(sid)),
            )
        });
        Self {
            selection: state.navigation.generation(),
            pending: state.attach_pending.selection_serial,
            surface,
            preedit_ended: false,
            flushed: false,
            #[cfg(target_os = "linux")]
            mirror_preedit: false,
            leaf,
        }
    }
    /// 확정 문자열을 `sid` 로 보낼지. 조합을 시작한 leaf 가 그대로여야 하고, 그 surface 를 최소화했으면 조합과 타이핑
    /// 기록을 버린다.
    fn flushes_to(&self, engine: &EngineRead<'_>, sid: u32) -> bool {
        let leaf = engine.node_of_surface(sid).map(|node| node.key());
        self.surface == Some(sid)
            && leaf.is_some()
            && self.leaf == leaf
            && !engine.live.suppresses_body_input(sid)
    }
    /// 조합을 시작한 surface. 시험이 조합 대상을 확인한다.
    #[cfg(test)]
    pub(crate) fn surface(&self) -> Option<u32> {
        self.surface
    }
    #[cfg(target_os = "linux")]
    fn lost_mirror_focus(&self, focus: Option<u32>) -> Option<u32> {
        self.surface
            .filter(|&sid| self.mirror_preedit && !self.preedit_ended && focus != Some(sid))
    }

    fn matches(&self, current: &Self) -> bool {
        self.selection.ptr_eq(&current.selection)
            && self.pending == current.pending
            && self.surface == current.surface
            && self.leaf == current.leaf
    }
}

// XIM keeps a single input context per OS window. A tab switch does not
// generate FocusOut, even when the composing mirror has just disappeared.
#[cfg(target_os = "linux")]
pub(in super::super) fn cancel_hidden_mirror_preedit(w: &mut MainView, focus: Option<u32>) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Some(target) = w.ime_request_target.as_mut() else {
        return;
    };
    let Some(sid) = target.lost_mirror_focus(focus) else {
        return;
    };
    if !matches!(
        w.base.winit.window_handle().map(|h| h.as_raw()),
        Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
    ) {
        return;
    }
    target.preedit_ended = true;
    target.flushed = true;
    w.end_composition_event();
    w.base.winit.set_ime_allowed(false);
    w.base.winit.set_ime_allowed(true);
    if w.attach_mesh_input.contains_key(&sid) {
        w.attach_mesh_push_ime(sid, ImeWire::Disabled);
    }
}

/// IME 사건 하나가 가는 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImeRoute {
    /// 창의 egui 게이트가 egui 로 보냈다.
    Egui,
    /// 조합을 시작한 대상(선택·생성 대기·포커스 surface)이 바뀌어 버리는 확정.
    Dropped,
    /// 창이 고른 갈래(`MainViewState::input_destination`).
    To(InputDestination),
    /// 창이 고른 갈래의 surface 가 로컬 본문 입력을 닫았다(최소화). 조합·확정을 보내지 않는다.
    Closed,
}

/// 창의 IME 사건 하나의 갈래를 고르고 조합 대상(`target`, 창의 `ime_request_target`)을 갱신한다. 창의 IME 처리
/// (`handle_event`)가 이 판정 하나로 갈래를 고른다. 창 없이 시험이 직접 부른다.
pub(crate) fn route(
    state: &crate::state::MainViewState,
    target: &mut Option<CompositionTarget>,
    engine: &EngineRead<'_>,
    event: &Ime,
    egui_consumed: bool,
) -> ImeRoute {
    if egui_consumed {
        return ImeRoute::Egui;
    }
    let current = CompositionTarget::capture(state, engine);
    match event {
        // Enabled activates an input method; the first nonempty Preedit begins a composition.
        Ime::Preedit(text, _) if text.is_empty() => {
            if let Some(target) = target {
                target.preedit_ended = true;
            }
        }
        Ime::Preedit(_, _) if target.as_ref().is_none_or(|target| target.preedit_ended) => {
            *target = Some(current)
        }
        Ime::Commit(_) => {
            if !target
                .take()
                .is_none_or(|target| !target.flushed && target.matches(&current))
            {
                return ImeRoute::Dropped;
            }
        }
        Ime::Disabled => *target = None,
        _ => {}
    }
    // 팝업·무대가 있으면 조합 문자를 배경 터미널에 보내지 않는다.
    // 고른 갈래의 surface 를 최소화했으면 조합·확정을 보내지 않는다.
    let chosen = state.input_destination(engine, state.window_keys_to_overlay());
    if tasty_view::surface_key::body_surface(chosen, None)
        .is_some_and(|sid| engine.live.suppresses_body_input(sid))
    {
        return ImeRoute::Closed;
    }
    ImeRoute::To(state.input_destination(engine, state.window_keys_to_overlay()))
}

/// 최소화한 surface 가 고른 갈래면 조합·확정을 보내지 않는다. 일반으로 돌리면 같은 갈래로 간다.
#[cfg(test)]
#[test]
fn a_minimized_surface_takes_no_composition() {
    use crate::core::display_mode::SurfaceDisplayMode;
    let (state, mut session) = crate::state::tests::test_state();
    let sid = session
        .read()
        .workspace_at(0)
        .expect("workspace")
        .all_surface_ids()[0];
    let route_now = |session: &crate::runtime::engine::engine_session::EngineSession,
                     event: &Ime| {
        route(&state, &mut None, &session.read(), event, false)
    };
    let preedit = Ime::Preedit("가".into(), Some((3, 3)));
    assert_eq!(
        route_now(&session, &preedit),
        ImeRoute::To(InputDestination::Terminal(sid))
    );
    session
        .borrow_mut()
        .live
        .display_modes
        .set(sid, SurfaceDisplayMode::Minimized);
    assert_eq!(route_now(&session, &preedit), ImeRoute::Closed);
    assert_eq!(
        route_now(&session, &Ime::Commit("가".into())),
        ImeRoute::Closed
    );
    session
        .borrow_mut()
        .live
        .display_modes
        .set(sid, SurfaceDisplayMode::Normal);
    assert_eq!(
        route_now(&session, &preedit),
        ImeRoute::To(InputDestination::Terminal(sid))
    );
}

/// 조합 중인 leaf 를 최소화하면 단축키 앞의 확정(`flush_preedit`)이 그 surface 로 보내지 않는다.
#[cfg(test)]
#[test]
fn a_minimized_leaf_takes_no_flushed_composition() {
    use crate::core::display_mode::SurfaceDisplayMode;
    let (state, mut session) = crate::state::tests::test_state();
    let sid = session
        .read()
        .workspace_at(0)
        .expect("workspace")
        .all_surface_ids()[0];
    let target = CompositionTarget::capture(&state, &session.read());
    assert!(target.flushes_to(&session.read(), sid), "일반이면 보낸다");
    session
        .borrow_mut()
        .live
        .display_modes
        .set(sid, SurfaceDisplayMode::Minimized);
    assert!(!target.flushes_to(&session.read(), sid));
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn only_a_live_mirror_composition_losing_focus_resets_xim() {
    let (state, session) = crate::state::tests::test_state();
    let mut target = CompositionTarget::capture(&state, &session.read());
    target.surface = Some(7);
    assert_eq!(target.lost_mirror_focus(None), None);
    target.mirror_preedit = true;
    assert_eq!(target.lost_mirror_focus(Some(7)), None);
    assert_eq!(target.lost_mirror_focus(Some(8)), Some(7));
    assert_eq!(target.lost_mirror_focus(None), Some(7));
    target.preedit_ended = true;
    assert_eq!(target.lost_mirror_focus(None), None);
}

#[cfg(test)]
#[test]
fn composition_cannot_cross_pending_selection_even_back_to_the_same_surface() {
    let selection = std::sync::Arc::new(());
    let old = CompositionTarget {
        selection: std::sync::Arc::downgrade(&selection),
        pending: 0,
        surface: Some(7),
        flushed: false,
        #[cfg(target_os = "linux")]
        mirror_preedit: false,
        leaf: None,
        preedit_ended: false,
    };
    let pending = CompositionTarget {
        pending: 1,
        surface: None,
        ..old.clone()
    };
    let returned = CompositionTarget {
        pending: 2,
        ..old.clone()
    };
    assert!(!old.matches(&pending));
    assert!(!old.matches(&returned));
    assert!(!pending.matches(&returned));
    assert!(returned.matches(&returned.clone()));
}

/// IME 입력의 preedit/commit text 를 Intent 큐로 보낸다. surface_id 가
/// None 이거나 text 가 비어있으면 no-op.
fn dispatch_send_text(
    w: &mut MainView,
    engine: &EngineRead<'_>,
    surface_id: Option<u32>,
    text: &str,
) {
    let Some(sid) = surface_id else { return };
    if text.is_empty() {
        return;
    }
    w.state
        .terminal_views
        .update(engine, sid, |viewport, _| viewport.scroll_to_bottom());
    w.state.dispatch_intent(
        DomainIntent::SendToSurface {
            surface_id: sid,
            payload: SendPayload::Text(text.to_string()),
        }
        .from_user_shortcut("ime_commit"),
    );
}

fn on_wayland(w: &MainView) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    matches!(
        w.base.winit.window_handle().map(|handle| handle.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

pub(crate) fn handle_event(
    w: &mut MainView,
    engine: &EngineRead<'_>,
    event: Ime,
    egui_consumed: bool,
) {
    let route = route(
        &w.state,
        &mut w.ime_request_target,
        engine,
        &event,
        egui_consumed,
    );
    let wayland = on_wayland(w);
    w.state.ime_composition.observe(
        engine,
        route,
        &event,
        wayland,
        &mut w.state.pending_host_events,
    );
    let destination = match route {
        ImeRoute::Egui => {
            if matches!(event, Ime::Commit(_) | Ime::Disabled) {
                w.ime_request_target = None;
            }
            if matches!(event, Ime::Disabled) {
                w.presentation.ime_active = false;
            }
            w.mark_dirty();
            return;
        }
        ImeRoute::Dropped => {
            w.presentation.ime_preedit = None;
            w.mark_dirty();
            return;
        }
        ImeRoute::To(destination) => destination,
        // 최소화한 surface 는 오버레이처럼 켜짐·꺼짐만 기록한다.
        ImeRoute::Closed => InputDestination::Overlay,
    };

    // Enabled/Disabled는 상태 추적에 사용한다. plugin 팝업 입력은 egui 수집기가 이미 전달하므로 여기서 반복하지 않는다.
    // mesh surface는 터미널 오버레이 대신 플러그인에 조합·확정을 전달한다.
    match destination {
        InputDestination::Overlay => {
            match event {
                Ime::Enabled => {
                    w.presentation.ime_active = true;
                }
                Ime::Disabled => {
                    w.presentation.ime_active = false;
                }
                Ime::Preedit(..) | Ime::Commit(..) => {}
            }
            w.mark_dirty();
            return;
        }
        InputDestination::EguiMesh(sid) => {
            forward_ime_to_egui_mesh(w, sid, event);
            w.mark_dirty();
            return;
        }
        InputDestination::AttachMesh(sid) => {
            forward_ime_to_attach_mesh(w, sid, event);
            w.mark_dirty();
            return;
        }
        InputDestination::Terminal(_) | InputDestination::Other(_) => {}
    }

    match event {
        Ime::Enabled => w.presentation.ime_active = true,
        Ime::Disabled => on_disabled(w, engine),
        Ime::Preedit(text, cursor) => on_preedit(w, engine, text, cursor),
        Ime::Commit(text) => on_commit(w, engine, text),
    }
}

/// mesh로 전달할 때 터미널 조합 상태는 바꾸지 않고 키보드 중복 입력을 막는 ime_active만 갱신한다.
fn forward_ime_to_egui_mesh(w: &mut MainView, surface_id: u32, event: Ime) {
    let wire = match event {
        Ime::Enabled => {
            w.presentation.ime_active = true;
            ImeWire::Enabled
        }
        Ime::Disabled => {
            w.presentation.ime_active = false;
            ImeWire::Disabled
        }
        Ime::Preedit(text, _cursor) => ImeWire::Preedit { text },
        Ime::Commit(text) => ImeWire::Commit { text },
    };
    w.egui_mesh_push_ime(surface_id, wire);
}

/// [`forward_ime_to_egui_mesh`]의 attach mesh mirror 대응 — 목적지가 원격
/// plugin 이라는 점만 다르다.
fn forward_ime_to_attach_mesh(w: &mut MainView, surface_id: u32, event: Ime) {
    #[cfg(target_os = "linux")]
    if matches!(&event, Ime::Preedit(text, _) if !text.is_empty())
        && let Some(target) = &mut w.ime_request_target
    {
        target.mirror_preedit = true;
    }
    let wire = match event {
        Ime::Enabled => {
            w.presentation.ime_active = true;
            ImeWire::Enabled
        }
        Ime::Disabled => {
            w.presentation.ime_active = false;
            ImeWire::Disabled
        }
        Ime::Preedit(text, _cursor) => ImeWire::Preedit { text },
        Ime::Commit(text) => ImeWire::Commit { text },
    };
    w.attach_mesh_push_ime(surface_id, wire);
}

/// PTY 출력이 도착해 terminal cursor(또는 TUI의 fake cursor)가 움직였을 수 있을
/// 때 호출. advance가 차감되어 0이 되거나, fake cursor가 최신 위치로 갱신된 순간을
/// 포착해 preedit anchor를 재계산한다.
pub(in super::super) fn recalc_anchor(w: &mut MainView, engine: &EngineRead<'_>) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    let Some(preedit) = &w.presentation.ime_preedit else {
        return;
    };
    let surface_id = preedit.surface_id;
    // 클릭으로 터미널을 바꾸면 AppKit의 marked text를 다음 터미널로 넘기지 않는다.
    #[cfg(target_os = "macos")]
    if w.state.focused_surface_id(engine) != Some(surface_id) {
        clear_preedit(w, engine);
        return;
    }
    let Some(terminal) = engine.find_terminal_by_id(surface_id) else {
        return;
    };

    let (col, row, cut) = terminal.with_content(|view| {
        let (col, row) = reference_cursor(&view);
        (col, row, view.cut())
    });
    if invalidate_stale_composition(
        &mut w.presentation.ime_preedit,
        &mut w.presentation.ime_cursor_advance,
        &mut w.presentation.ime_advance_base,
        cut.epoch,
    ) {
        discard_native_preedit(w);
        w.end_composition_event();
        w.mark_dirty();
        return;
    }
    if w.presentation.ime_cursor_advance == 0 {
        return;
    }
    let (anchor_col, anchor_row) = w.presentation.echo_anchor(col, row, cut.cols);
    if let Some(p) = &mut w.presentation.ime_preedit {
        p.anchor = tasty_selection::SelectionPoint {
            epoch: cut.epoch,
            col: anchor_col,
            absolute_row: cut.screen_start + anchor_row,
        };
    }
}

/// Tasty가 직접 처리한 조합만 OS 입력기에서도 끝낸다. 입력기가 확정하는 중간의 빈 Preedit에는 호출하지 않는다.
pub(crate) fn discard_native_preedit(_view: &MainView) {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowExtMacOS;
        _view.base.winit.discard_ime_preedit();
    }
}

/// 현재 preedit이 있으면 확정해서 PTY로 보낸다 (단축키 소비 전 호출).
pub(in super::super) fn flush_preedit(w: &mut MainView, engine: &EngineRead<'_>) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    let preedit = match w.presentation.ime_preedit.take() {
        Some(p) if !p.text.is_empty() => p,
        _ => {
            w.presentation.ime_cursor_advance = 0;
            w.presentation.ime_advance_base = (0, 0);
            return;
        }
    };
    discard_native_preedit(w);
    if let Some(target) = &mut w.ime_request_target {
        target.preedit_ended = true;
        target.flushed = true;
        if target.flushes_to(engine, preedit.surface_id) {
            dispatch_send_text(w, &engine.as_ref(), Some(preedit.surface_id), &preedit.text);
            w.record_typing_intent(engine, preedit.surface_id);
        }
    }
    w.end_composition_event();
    w.presentation.ime_cursor_advance = 0;
    w.presentation.ime_advance_base = (0, 0);
    w.mark_dirty();
}

/// 현재 preedit을 PTY로 보내지 않고 버린다.
/// 팝업/오버레이가 열릴 때 조합 중 문자가 터미널로 전달되지 않도록 사용.
pub(in super::super) fn clear_preedit(
    w: &mut MainView,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    if w.presentation.ime_preedit.is_some() {
        discard_native_preedit(w);
    }
    w.end_composition_event();
    w.presentation.ime_preedit = None;
    if let Some(target) = &mut w.ime_request_target {
        target.preedit_ended = true;
    }
    w.presentation.ime_cursor_advance = 0;
    w.presentation.ime_advance_base = (0, 0);
    w.mark_dirty();
}

/// 완전 리셋 — composition 세션 종료(`Disabled`/`Preedit("")`)에서 advance까지 0으로 미는 경로.
/// macOS만 호출한다 (Windows/Linux는 매 글자마다 빈 시그널이 들어와 advance를 보존해야 함).
#[cfg(target_os = "macos")]
fn clear_all(w: &mut MainView, engine: &crate::runtime::engine::engine_read::EngineRead<'_>) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    w.presentation.ime_preedit = None;
    w.presentation.ime_cursor_advance = 0;
    w.presentation.ime_advance_base = (0, 0);
}

// 강제 조합 상태 설정은 debug 전용이며 전체 세션 모델로 처리한다.

#[cfg(debug_assertions)]
pub(crate) fn ipc_set_preedit(
    w: &mut MainView,
    engine: &EngineRead<'_>,
    text: String,
    cursor: Option<(usize, usize)>,
) -> Option<(usize, usize, u32)> {
    // This debug entry remains terminal-only, including a selected pending terminal area.
    if w.state.focused_surface_id(engine).is_some() && w.state.focused_terminal(engine).is_none() {
        return None;
    }
    handle_event(w, engine, Ime::Preedit(text, cursor), false);
    let preedit = w.presentation.ime_preedit.as_ref()?;
    let terminal = engine.find_terminal_by_id(preedit.surface_id)?;
    Some((
        preedit.anchor.col,
        preedit
            .anchor
            .absolute_row
            .saturating_sub(terminal.content_cut().screen_start),
        preedit.surface_id,
    ))
}

#[cfg(debug_assertions)]
pub(crate) fn ipc_commit(w: &mut MainView, engine: &EngineRead<'_>, text: &str) {
    if w.state.focused_surface_id(engine).is_some() && w.state.focused_terminal(engine).is_none() {
        return;
    }
    handle_event(w, engine, Ime::Commit(text.to_owned()), false);
}

/// 종료 시 macOS는 위치 보정도 초기화하고 Windows·Linux는 다음 글자의 에코 보정을 위해 유지한다.
fn on_composition_end(
    w: &mut MainView,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    #[cfg(windows)]
    {
        w.presentation.ime_preedit = None;
    }
    #[cfg(target_os = "linux")]
    {
        w.presentation.ime_preedit = None;
    }
    #[cfg(target_os = "macos")]
    {
        clear_all(w, engine);
    }
}

fn on_disabled(w: &mut MainView, engine: &crate::runtime::engine::engine_read::EngineRead<'_>) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    w.presentation.ime_active = false;
    on_composition_end(w, engine);
}

fn on_preedit(
    w: &mut MainView,
    engine: &EngineRead<'_>,
    text: String,
    cursor: Option<(usize, usize)>,
) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    if text.is_empty() {
        on_composition_end(w, engine);
        w.mark_dirty();
        return;
    }

    let surface_id = w.state.focused_surface_id(engine);
    let anchor = reconcile_and_compute_anchor(w, engine);

    w.presentation
        .update_preedit(surface_id.zip(anchor), text, cursor);
    w.update_ime_cursor_area(&engine.as_ref());
    w.mark_dirty();
}

fn on_commit(w: &mut MainView, engine: &EngineRead<'_>, text: String) {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    let cursor = if w.presentation.ime_cursor_advance == 0 {
        w.state
            .focused_terminal(&engine.as_ref())
            .map(|t| t.with_content(|view| reference_cursor(&view)))
    } else {
        None
    };
    w.presentation.commit_text(&text, cursor);

    let sid = w.state.focused_surface_id(engine);
    dispatch_send_text(w, &engine.as_ref(), sid, &text);
    if let Some(sid) = sid {
        w.record_typing_intent(engine, sid);
    }
    w.mark_dirty();
}

fn reconcile_and_compute_anchor(
    w: &mut MainView,
    engine: &EngineRead<'_>,
) -> Option<tasty_selection::SelectionPoint> {
    let _ = engine; // engine alias: 일부 분기/cfg 에서 미사용 — reborrow 로 unused 경고 억제(값 drop, Result 아님).
    let terminal = w.state.focused_terminal(&engine.as_ref())?;
    let (ref_col, ref_row, cut) = terminal.with_content(|view| {
        let (col, row) = reference_cursor(&view);
        (col, row, view.cut())
    });
    let (col, row) = w.presentation.echo_anchor(ref_col, ref_row, cut.cols);
    Some(tasty_selection::SelectionPoint {
        epoch: cut.epoch,
        col,
        absolute_row: cut.screen_start + row,
    })
}

fn invalidate_stale_composition(
    preedit: &mut Option<ImePreeditState>,
    advance: &mut usize,
    base: &mut (usize, usize),
    epoch: tasty_terminal::ContentEpoch,
) -> bool {
    if preedit.as_ref().is_some_and(|p| p.anchor.epoch != epoch) {
        *preedit = None;
        *advance = 0;
        *base = (0, 0);
        true
    } else {
        false
    }
}

/// Preedit/commit 모두가 사용하는 "입력 위치" 좌표.
/// Ink 기반 TUI가 `\e[?25l`로 real cursor를 숨기고 `\e[7m`으로 그린 fake cursor가
/// 있으면 그걸 우선 사용. 없으면 real cursor.
fn reference_cursor(terminal: &tasty_terminal::TerminalReadView<'_>) -> (usize, usize) {
    if !terminal.cursor_visible()
        && let Some(fake) = terminal.find_fake_cursor_cell()
    {
        return fake;
    }
    terminal.cursor_position()
}

#[cfg(test)]
mod viewport_tests {
    use super::*;
    #[test]
    fn stale_preedit_is_cleared_instead_of_rebound_by_echo_reconciliation() {
        let mut terminal = tasty_terminal::Terminal::new_detached(20, 3);
        let mut preedit = Some(ImePreeditState {
            text: "ime".into(),
            cursor: None,
            anchor: tasty_selection::SelectionPoint {
                epoch: terminal.content_cut().epoch,
                col: 1,
                absolute_row: 0,
            },
            surface_id: 1,
        });
        let mut advance = 2;
        let mut base = (1, 0);
        terminal.feed_bytes(b"one\r\ntwo\r\nthree\r\nfour");
        assert!(!invalidate_stale_composition(
            &mut preedit,
            &mut advance,
            &mut base,
            terminal.content_cut().epoch
        ));
        terminal.feed_bytes(b"\x1b[3JNEW");
        assert!(invalidate_stale_composition(
            &mut preedit,
            &mut advance,
            &mut base,
            terminal.content_cut().epoch
        ));
        assert!(preedit.is_none());
        assert_eq!(advance, 0);
        assert_eq!(base, (0, 0));
    }
}
