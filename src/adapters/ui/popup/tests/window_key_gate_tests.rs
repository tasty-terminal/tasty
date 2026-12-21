//! 창의 키 처리(egui 전달 게이트 `window_feeds_key`, Esc 처리 `apply_escape_decision`, 터미널 게이트
//! `window_key_holds_terminal`)를 거친 키를 실은 프레임은 창이 정한 키 주인 하나만 그 키를 소비한다. 본문, 접힌
//! 보기 버튼의 Enter·Space, 접기 버튼이 모두 그 값을 쓴다.
//!
//! 이 시험들은 창(winit·GPU)을 띄우지 않고 창과 같은 판정 함수로 키를 보낸다. 판정 함수 안의 변이는 이 장면 시험이
//! 잡는다. 창 호출부(`view::main::feed_egui_keyboard`, `keyboard::handle_keyboard_input`)가 그 함수를 거치지 않고
//! 키를 보내는 우회는 이 시험이 잡지 못한다.

use super::key_input::window_input_test_support::surface_marks;
use super::*;
use crate::adapters::ui::LayoutContext;
use crate::intent::OpenRequest;
use crate::state::RequestContext;

const ID: PopupId = "window_key_gate_test";

fn rect(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

/// surface 1 은 넓고, surface 2 는 팝업이 접히는 좁은 범위, surface 3 은 넓다.
fn layout() -> LayoutContext {
    LayoutContext {
        active_workspace: 0,
        active_workspace_id: 0,
        pane_rects: vec![],
        surface_rects: vec![
            (1, rect(0.0, 0.0, 600.0, 700.0)),
            (2, rect(600.0, 0.0, 120.0, 80.0)),
            (3, rect(600.0, 100.0, 600.0, 600.0)),
        ],
        active_tab_ids: vec![],
        workspace_rect: None,
        surface_owners: Vec::new(),
        tab_content_rects: Vec::new(),
    }
}

/// 창이 키 사건 하나를 받는 경로(`view::main::feed_egui_keyboard` → `keyboard::handle_keyboard_input`)를 창과 같은
/// 판정 함수(단계 4 판정, K9 게이트 `window_feeds_key`, 터미널 게이트 `window_key_holds_terminal`)로 밟는다. egui 로 보낼 키만 `pending`(그 키를 실은 프레임의 egui 입력)에 싣는다. egui 로 보내지 않은 Esc
/// 뗌은 그 몫의 패스를 닫을 때 egui 의 Escape 눌림 기록을 풀도록 남긴다(`MainView::note_unfed_key`). 뗌은 처리하지 않고, Esc 누름은 창의 Esc 처리를
/// 거친다(`ctx` 의 직전 패스 Escape 눌림을 넘긴다). 터미널(PTY)로 가면 참이다. 창 호출부를 부르지 않으므로 호출부
/// 우회는 소스 가드 몫이다.
fn window_key(
    ctx: &egui::Context,
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    pending: &mut Vec<egui::Event>,
    event: egui::Event,
) -> bool {
    // 글자 사건은 그 키 누름이 만든다.
    let (escape, pressed) = match &event {
        egui::Event::Key { key, pressed, .. } => (*key == egui::Key::Escape, *pressed),
        _ => (false, true),
    };
    let decision = super::key_input::window_input_test_support::window_key_decision_of(
        state, engine, &event, false,
    );
    let fed = state.window_feeds_key(decision, false, true).is_some();
    if fed {
        pending.push(event.clone());
    } else if escape && !pressed {
        state.popups.note_unfed_escape_release();
    }
    if !pressed {
        return false;
    }
    if escape
        && state.apply_escape_decision(
            decision,
            fed,
            pending,
            ctx.input(|i| i.key_down(egui::Key::Escape)),
        )
    {
        return false;
    }
    !state.window_key_holds_terminal(decision)
}

fn enter() -> egui::Event {
    key(egui::Key::Enter)
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 창의 한 프레임: 이번 프레임 범위·표시 판정 → 키 주인 결정 → host 팝업 그리기(`frame::draw_popup_layer` 순서).
/// 본문에서 Enter 를 읽은 인스턴스를 돌려준다.
fn frame(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
) -> Vec<PopupInstanceId> {
    frame_reading(ctx, state, events, egui::Key::Enter)
}

/// [`frame`]과 같고, 본문에서 `read` 키를 읽은 인스턴스를 돌려준다.
fn frame_reading(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
    read: egui::Key,
) -> Vec<PopupInstanceId> {
    frame_calls(ctx, state, events, read).1
}

/// [`frame_reading`]과 같고, 본문 콜백이 불린 인스턴스도 함께 돌려준다(불림, 키를 읽음).
fn frame_calls(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
    read: egui::Key,
) -> (Vec<PopupInstanceId>, Vec<PopupInstanceId>) {
    let layout = layout();
    let mut called = Vec::new();
    let mut seen = Vec::new();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    state
        .popups
        .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
    ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        state.popups.draw(
            ctx,
            &mut |cx, ui| {
                if !called.contains(&cx.instance) {
                    called.push(cx.instance);
                }
                if ui.input(|i| i.key_pressed(read)) && !seen.contains(&cx.instance) {
                    seen.push(cx.instance);
                }
            },
            Some(&layout),
            &[],
        );
    })
    .textures_delta
    .clear();
    state.close_input_pass(ctx);
    (called, seen)
}

struct Scene {
    state: RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    ctx: egui::Context,
    /// surface 2 범위의 접힌 팝업. 포커스를 주며 열었지만 X 를 연 뒤로 포커스 위치가 아니다.
    g: PopupInstanceId,
    /// surface 1 범위의 키 주인(맨 위, 포커스). 바깥 클릭에 닫히지 않는다.
    x: PopupInstanceId,
}

fn open(state: &mut RequestContext, scope: u32, focused: bool) -> PopupInstanceId {
    let req = OpenRequest::new(ID, PopupScope::Surface(scope));
    let req = if focused { req.focused() } else { req };
    state.popups.open_request(&req, focused).unwrap()
}

/// G(surface 2, 접힘, 포커스) → X(surface 1, 포커스) → `extra` 순서로 연다. 포커스 위치는 창에 하나라 X 가 키
/// 주인이고 G 는 열린 채 포커스가 없다.
fn open_scene(extra: impl FnOnce(&mut RequestContext)) -> Scene {
    crate::i18n::init("en");
    let (mut state, session) = crate::state::tests::test_state();
    state.popups.register(
        PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
            .with_instances(PopupInstances::PerScopeTarget),
    );
    let g = open(&mut state, 2, true);
    let x = open(&mut state, 1, true);
    extra(&mut state);
    // 필요 크기를 고정한다. G 만 surface 2 범위보다 커서 접힌다.
    for p in state.popups.popups.iter_mut() {
        p.close_on_outside_click = false;
        p.arrange.fit = super::PopupFit::Collapse;
        p.size_user_overridden = true;
        let needed = if p.instance == g {
            (400.0, 300.0)
        } else {
            (240.0, 200.0)
        };
        p.set_needed_size(egui::vec2(needed.0, needed.1));
    }
    let ctx = tasty_egui_theme::new_context();
    assert!(frame(&ctx, &mut state, Vec::new()).is_empty());
    let gp = state.popups.instance(g).unwrap();
    assert!(
        gp.open && gp.collapsed() && !state.popups.is_instance_focused(g),
        "G 는 접힌 채 열려 있고 포커스가 없다"
    );
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(x),
        "X 가 키 주인이다"
    );
    Scene {
        state,
        session,
        ctx,
        g,
        x,
    }
}

/// Given 키 주인 X 와 다른 범위에 열린 접힌 G 가 있을 때, When 창이 Esc 로 X 의 포커스를 풀고 같은 프레임에
/// Enter 가 함께 오면, Then X 본문 하나만 Enter 를 읽고 G 의 접힌 보기 버튼은 Enter 로 펼쳐지지 않는다.
#[test]
fn a_key_after_the_window_released_the_owner_reaches_only_that_owner() {
    let Scene {
        mut state,
        mut session,
        ctx,
        g,
        x,
    } = open_scene(|_| {});
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    assert!(
        !state.popups.is_instance_focused(x),
        "창이 X 의 포커스를 푼다"
    );
    assert!(
        !window_key(
            &ctx,
            &mut state,
            &session.borrow_mut().read(),
            &mut pending,
            enter()
        ),
        "같은 프레임의 Enter 는 터미널로 가지 않는다"
    );
    // 창은 그 Esc 를 egui 입력에서 뺐다. 같은 프레임의 Enter 만 egui 로 간다.
    assert_eq!(pending, [enter()]);
    let seen = frame(&ctx, &mut state, pending);
    assert_eq!(seen, [x], "Enter 는 X 본문만 읽는다");
    assert!(
        state.popups.instance(g).unwrap().collapsed(),
        "G 의 접힌 보기 버튼은 Enter 를 받지 않는다"
    );
}

/// Given 키 주인 X 와 그 위에 포커스 없는 A(다른 범위)가 있을 때, When A 를 누른 프레임에 Enter 가 오면, Then 그
/// 프레임 키 주인은 창이 입력 시점에 묶은 X(누름을 반영하기 전 값)라 X 본문 하나만 Enter 를 읽는다. 누름은 그리기
/// 앞부분에서 A 에 포커스를 주고(포커스 표시는 A), A 는 다음 키부터 받는다.
#[test]
fn a_key_in_the_frame_of_a_press_reaches_only_the_owner_before_the_press() {
    let mut a = None;
    let Scene {
        mut state,
        session: _session,
        ctx,
        g,
        x,
    } = open_scene(|state| a = Some(open(state, 3, false)));
    let a = a.unwrap();
    let at = state.popups.instance(a).unwrap().content_rect().center();
    assert!(
        state.bind_window_key_owner(),
        "창이 Enter 의 키 주인을 묶는다"
    );
    let seen = frame(
        &ctx,
        &mut state,
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            enter(),
        ],
    );
    assert!(
        state.popups.is_instance_focused(a),
        "누름이 A 에 포커스를 준다"
    );
    assert_eq!(seen, [x], "Enter 는 X 본문만 읽는다");
    assert!(state.popups.instance(g).unwrap().collapsed());

    assert!(state.bind_window_key_owner());
    let seen = frame(&ctx, &mut state, vec![enter()]);
    assert_eq!(seen, [a], "다음 키부터 A 가 받는다");
}

/// Given 키 주인 X 가 바깥 클릭에 닫히는 팝업이고 포커스를 받지 않는 팝업 N(복원 안내 같은)이 함께 보일 때, When
/// 창이 Esc 를 처리한 뒤 그리기 전에 X 가 닫히면, Then 그 Esc 는 처리한 X 에서 멈춘다. 키 주인이 사라졌어도
/// 그 프레임은 키 주인이 있는 프레임이라 N 의 본문은 그 Esc 를 읽지 않는다.
#[test]
fn an_escape_bound_to_an_owner_that_closed_does_not_reach_a_popup_below() {
    let mut n = None;
    let Scene {
        mut state,
        mut session,
        ctx,
        g: _,
        x,
    } = open_scene(|state| {
        let iid = open(state, 3, false);
        let p = state.popups.instance_mut(iid).unwrap();
        // 포커스를 받지 않는 선언과 같게 두 값을 함께 바꾼다(`takes_focus == (keyboard != None)`).
        p.arrange.takes_focus = false;
        p.keyboard = super::PopupKeyboard::None;
        n = Some(iid);
    });
    let n = n.unwrap();
    state.popups.instance_mut(x).unwrap().close_on_outside_click = true;
    assert!(frame_reading(&ctx, &mut state, Vec::new(), egui::Key::Escape).is_empty());
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    assert!(pending.is_empty(), "닫은 주인의 Esc 는 egui 입력에서 뺀다");
    // 창 Esc 는 닫기 의도를 만들지 않는다. 그 Esc 뒤·그리기 전에 X 를 따로 닫는다. 아래에서는 Esc 가 egui 에
    // 남았다고 쳐도 N 이 읽지 않는지 본다.
    state
        .popups
        .close_instance(x, super::PopupCloseReason::Command);
    assert!(
        !state.popups.instance(x).is_some_and(|p| p.open),
        "X 가 닫혔다"
    );
    let (called, seen) = frame_calls(
        &ctx,
        &mut state,
        vec![key(egui::Key::Escape)],
        egui::Key::Escape,
    );
    assert!(called.contains(&n), "N({n:?})의 본문이 불렸다: {called:?}");
    assert!(!seen.contains(&n), "N({n:?})은 그 Esc 를 읽지 않는다");
    assert!(
        seen.is_empty(),
        "아래 N({n:?})은 그 Esc 를 읽지 않는다: {seen:?}"
    );
}

/// 사건 시점 bare Esc 의 단계 4 판정(창이 그 Esc 를 받기 전).
fn escape_decision(
    state: &RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> crate::adapters::ui::input::key_nodes::KeyDecision {
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(state, engine);
    crate::adapters::ui::input::key_nodes::bare_escape_decision(state, engine, egui_surface)
}

/// Given 키 주인 X 와 다른 범위에 열린 G(바깥 클릭에 닫힘)가 있을 때, When 그리기 전에 Esc 가 두 번 오면(사건
/// 입구 하네스), Then 첫 Esc 는 X 가 받아 포커스를 풀고 자기 몫을 끝낸다. 두 번째 Esc 는 새 몫에서 사건 시점 노드(X 가
/// 아니다)로 처리돼 X 것이 아니고 경로를 따라 아래로 간다. G 는 열린 채고 포커스를 얻지 않는다. X 본문은 첫 Esc 만 본다.
#[test]
fn a_second_escape_before_the_draw_starts_from_its_own_node() {
    use crate::adapters::ui::input::key_nodes::KeyDecision;
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    let Scene {
        mut state,
        mut session,
        ctx,
        g,
        x,
    } = open_scene(|_| {});
    state.popups.instance_mut(g).unwrap().close_on_outside_click = true;
    let engine = session.borrow_mut();
    let read = engine.read();
    let mut input = WindowInput::default();
    assert!(
        input.escape(&ctx, &mut state, &read, true),
        "첫 Esc 는 X 가 받는다"
    );
    assert!(!state.popups.is_instance_focused(x));
    assert!(
        !input.escape(&ctx, &mut state, &read, true),
        "두 번째 Esc 는 창의 Esc 적용이 처리하지 않고 다음 단계로 간다"
    );
    // 두 번째 누름이 끊은 몫에서 본 사건 시점 판정(끊기 전 판정은 첫 몫의 결속 주인 X 에서 시작한다).
    let second = escape_decision(&state, &read);
    assert!(
        matches!(second, KeyDecision::Path(routed) if !routed.receiver.is_egui()),
        "두 번째 Esc 는 X 가 아닌 사건 시점 경로로 간다: {second:?}"
    );
    assert!(
        !state.window_key_holds_terminal(second),
        "두 번째 Esc 는 터미널 게이트에 막히지 않는다"
    );
    assert!(state.take_pending_intents().is_empty(), "G 를 닫지 않는다");
    let gp = state.popups.instance(g).unwrap();
    assert!(
        gp.open && !state.popups.is_instance_focused(g),
        "G 는 열린 채고 포커스를 얻지 않는다"
    );
    let seen = drain_escapes(&ctx, &mut state, &mut input);
    assert_eq!(seen, [(x, true, false)], "X 본문은 첫 Esc 만 본다");
}

/// Given 팝업이 X 하나뿐일 때, When 창이 Esc 로 X 의 포커스를 푼 뒤 같은 프레임에 Enter 가 오면, Then 창의 터미널
/// 게이트(`window_key_holds_terminal`)는 그 프레임 동안 닫혀 있어 Enter 가 터미널로 가지 않는다. 그 프레임을 그린
/// 뒤에는 열린다. 판정 함수(`window_feeds_key`·`window_key_holds_terminal`)의 변이는 이 시험이 잡고, 창 호출부가
/// 그 함수를 우회하는 변이는 잡지 못한다.
#[test]
fn a_key_after_the_window_released_the_only_popup_does_not_reach_the_terminal() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    state.popups.register(
        PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
            .with_instances(PopupInstances::PerScopeTarget),
    );
    let x = open(&mut state, 1, true);
    {
        let p = state.popups.instance_mut(x).unwrap();
        p.close_on_outside_click = false;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(240.0, 200.0));
    }
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, Vec::new());
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    assert!(!state.popups.has_focused(), "X 의 포커스가 풀렸다");
    assert!(
        !window_key(
            &ctx,
            &mut state,
            &session.borrow_mut().read(),
            &mut pending,
            enter()
        ),
        "같은 프레임의 Enter 는 터미널로 가지 않는다"
    );
    assert_eq!(pending, [enter()], "그 Enter 는 egui 로 간다");
    let seen = frame(&ctx, &mut state, pending);
    assert_eq!(seen, [x], "그 Enter 는 X 본문이 읽는다");
    let mut pending = Vec::new();
    assert!(
        window_key(
            &ctx,
            &mut state,
            &session.borrow_mut().read(),
            &mut pending,
            enter()
        ),
        "다음 키부터 터미널로 간다"
    );
    assert!(pending.is_empty(), "다음 키는 egui 로 가지 않는다");
}

/// 포커스된 host 팝업 X(Esc 선언 Close)가 키 주인인 장면. X 가 키 주인임을 먼저 단정한다.
fn focused_close_owner() -> (
    RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
    egui::Context,
    PopupInstanceId,
) {
    crate::i18n::init("en");
    let (mut state, session) = crate::state::tests::test_state();
    state.popups.register(
        PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
            .with_instances(PopupInstances::PerScopeTarget),
    );
    let x = open(&mut state, 1, true);
    {
        let p = state.popups.instance_mut(x).unwrap();
        p.close_on_outside_click = false;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(240.0, 200.0));
    }
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, Vec::new());
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(x),
        "X 가 키 주인이다"
    );
    (state, session, ctx, x)
}

/// 수식키 Esc 는 창 Esc 가 아니다: 창이 처리하지 않고(Pass), X(`Keys`)가 소비하지 않는 수식키 조합이라 키 경로를
/// 올라가 egui 큐에 실리지 않는다. X 는 열린 채 포커스를 유지한다.
fn modified_escape_is_not_a_window_escape(modifiers: egui::Modifiers) {
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    let (mut state, mut session, ctx, x) = focused_close_owner();
    let engine = session.borrow_mut();
    let mut input = WindowInput::default();
    let handled = input.escape_with(&ctx, &mut state, &engine.read(), true, modifiers);
    assert!(
        !input.escape_fed(),
        "그 누름은 egui 큐에 실리지 않는다: {modifiers:?}"
    );
    assert!(!handled, "창이 처리하지 않는다: {modifiers:?}");
    assert!(
        !input
            .queue_mut()
            .iter()
            .any(super::key_input::body_keys::is_escape_press),
        "egui 큐에 Esc 누름이 없다: {modifiers:?}"
    );
    assert!(state.popups.instance(x).is_some_and(|p| p.open));
    assert!(
        state.popups.is_instance_focused(x),
        "X 는 포커스를 유지한다"
    );
}

/// T-4a3-15a: Shift+Esc 는 창 Esc 가 아니다(공유 판정 `tasty_key_match::is_window_escape` 는 정확 일치).
#[test]
fn shift_escape_is_not_a_window_escape() {
    modified_escape_is_not_a_window_escape(egui::Modifiers::SHIFT);
}

/// T-4a3-15b: Ctrl+Esc 도 창 Esc 가 아니다.
#[test]
fn ctrl_escape_is_not_a_window_escape() {
    modified_escape_is_not_a_window_escape(egui::Modifiers::CTRL);
}

/// T-4a3-15c: Alt+Esc 도 창 Esc 가 아니다.
#[test]
fn alt_escape_is_not_a_window_escape() {
    modified_escape_is_not_a_window_escape(egui::Modifiers::ALT);
}

/// T-4a3-15d: 수식키 없는 Esc 는 창이 처리하고 이번에 실린 그 사건을 egui 큐에서 뺀다.
#[test]
fn bare_escape_is_a_window_escape() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    let (mut state, mut session, ctx, _x) = focused_close_owner();
    let engine = session.borrow_mut();
    let mut input = WindowInput::default();
    let handled = input.escape_with(
        &ctx,
        &mut state,
        &engine.read(),
        true,
        egui::Modifiers::NONE,
    );
    assert!(input.escape_fed(), "그 누름이 egui 큐에 실렸다");
    assert!(handled, "창이 처리한다");
    assert!(
        !input
            .queue_mut()
            .iter()
            .any(super::key_input::body_keys::is_escape_press),
        "창이 처리한 누름은 egui 큐에서 빠졌다"
    );
}

/// T-4a3-15e: 이번 사건이 큐에 실리지 않았으면(단계 8 적재 결과가 거짓) 창은 앞 사건으로 남은 Esc 누름을 빼지 않는다.
#[test]
fn an_unloaded_escape_leaves_an_older_press_in_the_queue() {
    let (mut state, mut session, _ctx, _x) = focused_close_owner();
    let engine = session.borrow_mut();
    let read = engine.read();
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(&state, &read);
    let decision =
        crate::adapters::ui::input::key_nodes::bare_escape_decision(&state, &read, egui_surface);
    let mut pending = vec![key(egui::Key::Escape)];
    assert!(
        state.apply_escape_decision(decision, false, &mut pending, false),
        "키 주인이 있어 창이 처리한다"
    );
    assert_eq!(
        pending
            .iter()
            .filter(|e| super::key_input::body_keys::is_escape_press(e))
            .count(),
        1,
        "앞 사건으로 남은 누름은 그대로다"
    );
}

/// T-4a3-8: Given 덮지 않는 검색 바가 키 주인일 때, When 한 창 사건 묶음 [Esc, 글자] 가 오면(창이 Esc 를 egui 입력에서
/// 빼고 사건 시점에 포커스를 푼다), Then 다음 글자는 아래 surface(터미널)로 가고 egui 입력에 실리지 않는다.
#[test]
fn next_key_after_escape_on_a_non_covering_popup_goes_below() {
    use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    let screen = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(0.0),
        y: tasty_model::PhysicalPx(0.0),
        width: tasty_model::PhysicalPx(1280.0),
        height: tasty_model::PhysicalPx(720.0),
    };
    for _ in 0..3 {
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(rect(0.0, 0.0, 1280.0, 720.0)),
                ..Default::default()
            },
            |ctx| {
                drop(crate::adapters::ui::draw_popups(
                    ctx,
                    &mut state,
                    &read,
                    &[],
                    screen,
                    1.0,
                ));
            },
        )
        .textures_delta
        .clear();
        state.close_input_pass(&ctx);
    }
    assert!(
        state.popups.is_focused(SEARCH_BAR_POPUP_ID),
        "검색 바가 키 주인이다"
    );
    assert!(
        !state.popups.covers_scope(SEARCH_BAR_POPUP_ID),
        "덮지 않는 팝업이다"
    );
    // 한 묶음: [Esc, 글자]. redraw 없이 창이 차례로 받는다(사건마다 끊기 → egui 게이트 → 창 판정).
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(
        input.escape(&ctx, &mut state, &read, true),
        "창이 Esc 를 처리하고 사건 시점에 포커스를 푼다"
    );
    assert!(
        input.queue_mut().is_empty(),
        "창이 그 Esc 를 egui 입력에서 뺐다"
    );
    assert_eq!(input.cut_count(), 0, "Esc 까지는 한 몫이다");
    assert_eq!(
        input.key(&mut state, &read, false, key(egui::Key::A)),
        None,
        "다음 글자는 egui 로 가지 않는다"
    );
    // 끊은 자리는 글자 앞이다. 빈 준비 패스 자리가 하나 더 생길 수 있다.
    assert!(
        input.cut_count() >= 1,
        "포커스 노드가 바뀌어 글자 앞에서 몫을 끊는다"
    );
    // 창의 뒤 단계는 그 사건에 내린 판정을 읽는다(다시 계산하지 않는다).
    assert!(
        !state.window_key_holds_terminal(input.last_decision()),
        "다음 글자는 아래 surface(터미널)로 간다"
    );
    assert!(
        !matches!(
            state.focus_node(&read),
            crate::state::focusing::focus_node::FocusNode::Popup(_)
        ),
        "포커스 노드가 팝업이 아니다"
    );
}

/// 이번 프레임 키 주인의 egui 사건을 버튼이 가져가는지 본다. `focus` 위젯에 egui 키 포커스를 주고 Enter 를 넣는다.
fn enter_on_focused(ctx: &egui::Context, state: &mut RequestContext, focus: egui::Id) {
    ctx.memory_mut(|m| m.request_focus(focus));
    frame(ctx, state, Vec::new());
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(focus),
        "위젯이 키 포커스를 가진다"
    );
    assert!(state.bind_window_key_owner());
    frame(ctx, state, vec![enter()]);
}

/// Given 다른 범위 팝업 X 가 키 주인이고 접힌 G 의 보기 버튼에 egui 키 포커스가 남았을 때, When Enter 가 오면, Then
/// G 는 펼쳐지지 않는다(키로 생긴 클릭은 키 주인 버튼만 받는다).
#[test]
fn enter_on_a_focused_collapsed_button_of_another_scope_does_not_expand_it() {
    let Scene {
        mut state,
        session: _session,
        ctx,
        g,
        x: _,
    } = open_scene(|_| {});
    // G 의 보기 버튼에 이를 때까지 Tab 으로 egui 키 포커스를 옮긴다.
    let button = state
        .popups
        .instance(g)
        .unwrap()
        .collapsed_frame()
        .expect("G 는 접힌 프레임이 있다")
        .rect;
    let mut focused = None;
    for _ in 0..8 {
        frame(&ctx, &mut state, vec![key(egui::Key::Tab)]);
        focused = ctx.memory(|m| m.focused()).filter(|id| {
            ctx.read_response(*id)
                .is_some_and(|r| button.contains_rect(r.rect))
        });
        if focused.is_some() {
            break;
        }
    }
    let focused = focused.expect("Tab 으로 G 의 보기 버튼이 키 포커스를 얻는다");
    enter_on_focused(&ctx, &mut state, focused);
    assert!(
        state.popups.instance(g).unwrap().collapsed(),
        "G 는 접힌 채다"
    );
}

/// Given 다른 범위 팝업 X 가 키 주인이고 펼친 G 의 제목줄 접기 버튼에 egui 키 포커스가 남았을 때, When Enter 가
/// 오면, Then G 는 다시 접히지 않는다.
#[test]
fn enter_on_a_focused_collapse_button_of_another_scope_does_not_refold_it() {
    let Scene {
        mut state,
        session: _session,
        ctx,
        g,
        x,
    } = open_scene(|_| {});
    state.popups.expand(g);
    // 펼치면 G 가 포커스·맨 앞을 얻는다. 키 주인을 X 로 되돌린다.
    state.popups.set_instance_focused(x, true);
    frame(&ctx, &mut state, Vec::new());
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(x)
    );
    assert!(state.popups.instance(g).unwrap().expanded());
    enter_on_focused(
        &ctx,
        &mut state,
        egui::Id::unique("popup.collapse_button").with(g.0),
    );
    assert!(
        state.popups.instance(g).unwrap().expanded(),
        "G 는 펼친 채다"
    );
}

/// 팝업 층보다 먼저 그리는 화면(탐색기 찾기 입력란)과 팝업 층을 창의 한 프레임 순서대로 그린다
/// (`egui_bridge::run_egui_frame`: 화면은 `surfaces_take_keys` 문 안에서 그린다).
fn surface_frame(
    ctx: &egui::Context,
    state: &mut RequestContext,
    query: &mut String,
    events: Vec<egui::Event>,
    focus: bool,
) -> (tasty_ui_widgets::ExplorerFindEvents, bool) {
    let layout = layout();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    let th = crate::theme::theme();
    let mut out = tasty_ui_widgets::ExplorerFindEvents::default();
    let mut escape_after = false;
    ctx.run_pass(raw, |ctx| {
        let take = state.surfaces_take_keys();
        super::key_input::body_keys::with_body_keys(ctx, take, || {
            egui::Area::new(egui::Id::unique("explorer_find_test"))
                .fixed_pos(egui::pos2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(400.0);
                    out = tasty_ui_widgets::explorer_find_bar(
                        ui,
                        &th,
                        tasty_ui_widgets::ExplorerFindBar {
                            query,
                            subfolders: None,
                            status: tasty_ui_widgets::ExplorerFindStatus::Text(""),
                            labels: tasty_ui_widgets::ExplorerFindLabels {
                                placeholder: "",
                                subfolders: "",
                                close: "",
                            },
                            focus,
                        },
                    );
                });
        });
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        state.popups.draw(ctx, &mut |_, _| {}, Some(&layout), &[]);
        // 팝업 층 뒤에 그리는 것(plugin 팝업 렌더 등)이 볼 Esc 가 남았는지.
        escape_after = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        ..
                    }
                )
            })
        });
    })
    .textures_delta
    .clear();
    (out, escape_after)
}

/// Given 탐색기 찾기 입력란에 egui 키 포커스와 검색어가 있을 때, When 창이 Esc 로 팝업 키 주인의 포커스를 풀거나
/// 닫으면, Then 찾기 입력란은 그 Esc 를 보지 않아 검색어·포커스가 그대로다.
#[test]
fn an_escape_the_popup_handled_does_not_reach_a_surface_field() {
    for closes in [false, true] {
        crate::i18n::init("en");
        let (mut state, mut session) = crate::state::tests::test_state();
        state.popups.register(
            PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
                .with_instances(PopupInstances::PerScopeTarget),
        );
        let ctx = tasty_egui_theme::new_context();
        let mut query = String::from("abc");
        // 처음 여는 찾기 바처럼 입력란에 egui 키 포커스를 준다.
        surface_frame(&ctx, &mut state, &mut query, Vec::new(), true);
        let (focused, _) = surface_frame(&ctx, &mut state, &mut query, Vec::new(), false);
        assert!(focused.field_focused, "입력란이 키 포커스를 얻는다");
        let x = open(&mut state, 3, true);
        {
            let p = state.popups.instance_mut(x).unwrap();
            p.close_on_outside_click = closes;
            p.size_user_overridden = true;
            p.set_needed_size(egui::vec2(240.0, 200.0));
        }
        let (before, _) = surface_frame(&ctx, &mut state, &mut query, Vec::new(), false);
        assert!(before.field_focused, "찾기 입력란이 키 포커스를 가진다");
        let mut events = Vec::new();
        assert!(!window_key(
            &ctx,
            &mut state,
            &session.borrow_mut().read(),
            &mut events,
            key(egui::Key::Escape)
        ));
        {
            let mut engine = session.borrow_mut();
            for intent in state.take_pending_intents() {
                crate::intent::popup::handle(&mut state, &mut engine, &intent);
            }
        }
        // 같은 프레임에 이어 온 글자도 창이 묶은 키 주인 것이다. 찾기 입력란에 들어가지 않는다.
        assert!(!window_key(
            &ctx,
            &mut state,
            &session.borrow_mut().read(),
            &mut events,
            egui::Event::Text("z".into())
        ));
        let (after, escape_after) = surface_frame(&ctx, &mut state, &mut query, events, false);
        assert!(
            !escape_after,
            "팝업 층 뒤에 그리는 것은 그 Esc 를 보지 않는다(closes={closes})"
        );
        assert!(
            !after.escape,
            "찾기 입력란은 Esc 를 보지 않는다(closes={closes})"
        );
        assert!(after.field_focused, "포커스가 그대로다(closes={closes})");
        assert_eq!(query, "abc", "검색어가 그대로다(closes={closes})");
    }
}

fn escape_release() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// [`frame`]과 같은 창의 한 프레임. 본문마다 본 Escape 사건(인스턴스, 눌림, 반복)을 순서대로 돌려준다.
fn frame_escapes(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
) -> Vec<(PopupInstanceId, bool, bool)> {
    let layout = layout();
    let mut seen = Vec::new();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    state
        .popups
        .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
    ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        state.popups.draw(
            ctx,
            &mut |cx, ui| {
                ui.input(|i| {
                    for e in &i.events {
                        if let egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed,
                            repeat,
                            ..
                        } = e
                        {
                            seen.push((cx.instance, *pressed, *repeat));
                        }
                    }
                })
            },
            Some(&layout),
            &[],
        );
    })
    .textures_delta
    .clear();
    state.close_input_pass(ctx);
    seen
}

/// 하네스 큐의 몫을 모두 그리고(창이 넘긴 Esc 만 든 빈 몫도 한 패스) 본문마다 본 Escape 사건을 순서대로 돌려준다.
fn drain_escapes(
    ctx: &egui::Context,
    state: &mut RequestContext,
    input: &mut crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput,
) -> Vec<(PopupInstanceId, bool, bool)> {
    let mut seen = Vec::new();
    loop {
        let events = input.take_pass(state, ctx);
        seen.extend(frame_escapes(ctx, state, events));
        if input.is_empty() {
            break;
        }
    }
    seen
}

/// Given 키 주인 X 와 다른 범위에 열린 G 가 있을 때, When 그리기 전에 Esc 누름 → 뗌 → 누름이 오면(사건 입구
/// 하네스), Then 첫 누름은 X 가 받아 포커스를 풀고 자기 몫을 끝낸다. 뗌과 두 번째 누름은 새 몫에서 사건 시점 노드(X 가
/// 아니다)로 처리돼 egui 로 가지 않는다(두 번째 누름은 경로를 따라 아래로 간다). X 본문은 첫 누름만 보고, 그 몫을 닫을
/// 때 egui 에 보내지 않은 뗌이 Escape 눌림을 풀어 다음 프레임에 눌린 채 남지 않는다. G 는 열린 채고 포커스를 얻지 않는다.
#[test]
fn a_release_between_two_escapes_ends_the_owner_press_and_the_second_press_goes_below() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    let Scene {
        mut state,
        mut session,
        ctx,
        g,
        x,
    } = open_scene(|_| {});
    let engine = session.borrow_mut();
    let read = engine.read();
    let mut input = WindowInput::default();
    assert!(input.escape(&ctx, &mut state, &read, true));
    assert!(!state.popups.is_instance_focused(x));
    assert!(!input.escape(&ctx, &mut state, &read, false));
    assert!(
        !input.escape(&ctx, &mut state, &read, true),
        "두 번째 누름은 X 것이 아니다"
    );
    let seen = drain_escapes(&ctx, &mut state, &mut input);
    assert_eq!(seen, [(x, true, false)], "X 본문만 첫 누름을 본다");
    assert!(
        state.popups.instance(g).unwrap().open && !state.popups.is_instance_focused(g),
        "G 는 열린 채고 포커스를 얻지 않는다"
    );
    assert!(frame_escapes(&ctx, &mut state, Vec::new()).is_empty());
    assert!(
        !ctx.input(|i| i.key_down(egui::Key::Escape)),
        "다음 프레임에 Escape 가 눌린 채 남지 않는다"
    );
}

/// Given 팝업이 X 하나뿐일 때, When 창이 첫 Esc 누름으로 X 의 포커스를 풀어 X 에 넘기고 그 뗌이 다음 프레임에 터미널
/// 경로(egui 로 보내지 않음)로 가면, Then 그 뗌이 실린 몫의 패스를 닫을 때 egui 의 Escape 눌림 기록이 풀린다. X 에 다시 포커스를 주고 새로 누른 Esc 는
/// 반복이 아니다.
#[test]
fn an_escape_release_that_went_to_the_terminal_does_not_make_the_next_press_a_repeat() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    state.popups.register(
        PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
            .with_instances(PopupInstances::PerScopeTarget),
    );
    let x = open(&mut state, 1, true);
    {
        let p = state.popups.instance_mut(x).unwrap();
        p.close_on_outside_click = false;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(240.0, 200.0));
    }
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, Vec::new());
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    let seen = frame_escapes(&ctx, &mut state, pending);
    assert_eq!(seen, [(x, true, false)]);
    assert!(
        ctx.input(|i| i.key_down(egui::Key::Escape)),
        "넘긴 누름은 egui 처럼 눌림으로 남는다"
    );

    let mut pending = Vec::new();
    assert!(!state.popups.has_focused(), "키 오버레이가 없다");
    window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        escape_release(),
    );
    assert!(pending.is_empty(), "그 뗌은 egui 로 가지 않는다");
    assert!(frame_escapes(&ctx, &mut state, pending).is_empty());
    assert!(
        !ctx.input(|i| i.key_down(egui::Key::Escape)),
        "그 뗌이 실린 몫의 패스를 닫으면 egui 의 Escape 눌림 기록이 풀린다"
    );

    state.popups.set_instance_focused(x, true);
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    let seen = frame_escapes(&ctx, &mut state, pending);
    assert_eq!(seen, [(x, true, false)], "새 누름은 반복이 아니다");
}

/// J5(시험용 덮는 팝업). Given 알림 목록이 열려 있고 창을 덮는 passive Window 범위 시험용 팝업이 그 위에 있을 때, When
/// 글자와 Esc 를 창의 키 경로로 보내면, Then 덮는 팝업이 포커스 노드라 글자와 첫 Esc 는 그 팝업 본문이 읽고 덮인 알림
/// 목록은 그 Esc 로 닫히지 않는다. 실제 파일 피커 본문으로 잰 같은 장면은
/// `adapters::ipc::handler::file_picker` 의 범위 시험(`file_picker_scope_tests.rs`)에 있다.
#[test]
fn a_covering_window_popup_takes_the_first_escape_before_an_open_notification_list() {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    use crate::state::focusing::focus_node::FocusNode;
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    for def in super::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state.popups.register(PopupState::new(
        ID,
        "test",
        egui::vec2(200.0, 100.0),
        PopupScope::Window,
    ));
    state
        .popups
        .open_request(&OpenRequest::new("notifications", PopupScope::Window), true)
        .unwrap();
    let mut req = OpenRequest::new(ID, PopupScope::Window).centered();
    req.covers_scope = Some(true);
    let picker = state.popups.open_request(&req, false).unwrap();
    for p in state
        .popups
        .popups
        .iter_mut()
        .filter(|p| p.instance == picker)
    {
        p.close_on_outside_click = false;
    }
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, Vec::new());
    let engine = session.borrow_mut();
    state.normalize_focus(&engine.read());
    assert_eq!(
        state.focus_node(&engine.read()),
        FocusNode::Popup(PopupNode::Host(picker)),
        "덮는 passive 팝업이 포커스 노드다"
    );

    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &engine.read(),
        &mut pending,
        egui::Event::Text("a".into())
    ));
    let layout = layout();
    let mut texts = Vec::new();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events: pending,
        ..Default::default()
    };
    ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        state.popups.draw(
            ctx,
            &mut |cx, ui| {
                let typed = ui.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::Text(t) if t == "a"))
                });
                if typed {
                    texts.push(cx.instance);
                }
            },
            Some(&layout),
            &[],
        );
    })
    .textures_delta
    .clear();
    assert_eq!(texts, [picker], "글자는 덮는 팝업 본문이 읽는다");

    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &engine.read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    assert_eq!(
        frame_reading(&ctx, &mut state, pending, egui::Key::Escape),
        [picker],
        "첫 Esc 는 덮는 팝업 본문이 읽는다"
    );
    assert!(
        state.popups.is_open("notifications"),
        "덮인 알림 목록은 그 Esc 로 닫히지 않는다"
    );
    let closes_notifications = state.pending_intents.iter().any(|i| {
        matches!(
            &i.body,
            crate::intent::Intent::Ui(crate::intent::UiIntent::ClosePopup {
                id: "notifications"
            })
        )
    });
    assert!(!closes_notifications, "알림 목록 닫기 요청이 없다");
}

/// [`frame_escapes`]와 같은 창의 한 프레임. 배치한 팝업을 다음 누름의 포인터 대상으로 남긴다(`frame::draw_popup_layer`
/// 처럼). 본문마다 본 Escape 사건(인스턴스, 눌림, 반복)을 돌려준다.
fn frame_escapes_with_hits(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
) -> Vec<(PopupInstanceId, bool, bool)> {
    let layout = layout();
    let mut seen = Vec::new();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    let mut hits = Vec::new();
    state
        .popups
        .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
    ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        let result = state.popups.draw(
            ctx,
            &mut |cx, ui| {
                ui.input(|i| {
                    for e in &i.events {
                        if let egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed,
                            repeat,
                            ..
                        } = e
                        {
                            seen.push((cx.instance, *pressed, *repeat));
                        }
                    }
                })
            },
            Some(&layout),
            &[],
        );
        hits = result.hit_rects;
    })
    .textures_delta
    .clear();
    state.popup_paint.host.boxes = hits;
    state.close_input_pass(ctx);
    seen
}

/// (e) Given 키 주인 X 가 직전 패스에서 Esc 누름을 받아 egui 가 Escape 를 눌린 채로 볼 때, When 한 묶음에 [Esc 뗌, 다른
/// 범위 팝업 Y 누름, 새 Esc 누름]이 오면, Then 창은 Y 누름과 그 뒤 Esc 에서 끊고, 뗌을 실은 앞 패스 뒤의 패스에서 Y 가
/// 받는 새 Esc 는 반복이 아니다(뒤 몫의 반복 판정은 앞 몫의 뗌을 반영한 상태에서 시작한다).
#[test]
fn a_new_escape_after_a_press_that_cut_the_frame_is_not_a_repeat() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    state.popups.register(
        PopupState::new(ID, "test", egui::vec2(200.0, 100.0), PopupScope::Window)
            .with_instances(PopupInstances::PerScopeTarget),
    );
    let y = open(&mut state, 3, false);
    let x = open(&mut state, 1, true);
    for p in state.popups.popups.iter_mut() {
        p.close_on_outside_click = false;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(240.0, 200.0));
    }
    let ctx = tasty_egui_theme::new_context();
    frame_escapes_with_hits(&ctx, &mut state, Vec::new());
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    assert_eq!(
        frame_escapes_with_hits(&ctx, &mut state, pending),
        [(x, true, false)]
    );
    assert!(
        ctx.input(|i| i.key_down(egui::Key::Escape)),
        "넘긴 누름은 egui 처럼 눌림으로 남는다"
    );
    state.popups.set_instance_focused(x, true);
    let y_at = state
        .popup_paint
        .host
        .boxes
        .iter()
        .map(|o| o.rect)
        .find(|r| rect(600.0, 100.0, 600.0, 600.0).contains(r.center()))
        .expect("Y 가 그려진다")
        .center();

    let mut input = WindowInput::default();
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        input.queue_mut(),
        escape_release()
    ));
    {
        let engine = session.borrow_mut();
        input.press(&mut state, &engine.read(), y_at);
    }
    assert!(
        state.popups.is_instance_focused(y),
        "누름이 Y 로 포커스를 옮긴다"
    );
    {
        // 창은 누름 뒤 키를 받기 전에 그 키 자리에서 끊는다(`MainView::cut_input_segment`).
        let engine = session.borrow_mut();
        crate::view::main::keys::input_segment::key_focus(&mut state, &engine.read(), &mut input);
    }
    assert!(!window_key(
        &ctx,
        &mut state,
        &session.borrow_mut().read(),
        input.queue_mut(),
        key(egui::Key::Escape)
    ));
    let first = input.take_pass(&mut state, &ctx);
    assert_eq!(
        frame_escapes_with_hits(&ctx, &mut state, first),
        [(x, false, false)],
        "앞 패스는 X 가 뗌을 본다"
    );
    assert!(!ctx.input(|i| i.key_down(egui::Key::Escape)));
    let press = input.take_pass(&mut state, &ctx);
    assert_eq!(frame_escapes_with_hits(&ctx, &mut state, press), []);
    let second = input.take_pass(&mut state, &ctx);
    assert_eq!(
        frame_escapes_with_hits(&ctx, &mut state, second),
        [(y, true, false)],
        "새 Esc 는 Y 가 받고 반복이 아니다"
    );
    assert!(input.is_empty());
}

/// [`frame`]과 같은 순서로 한 프레임을 그리고, 그 출력과 그린 상자(접힌 팝업은 버튼 프레임) 사각형을 돌려준다.
fn drawn_pass(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Vec<(PopupInstanceId, egui::Rect)>) {
    drawn_pass_with(ctx, state, events, None)
}

/// [`drawn_pass`]와 같고, 누름은 창처럼 누름 스냅샷(`frame::frame_press`, 누르기 직전 포커스 노드)으로 판정한다.
/// 스냅샷은 패스 끝에 지운다.
fn drawn_snapshot_pass(
    ctx: &egui::Context,
    state: &mut RequestContext,
    core: &crate::core::CoreState,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Vec<(PopupInstanceId, egui::Rect)>) {
    let drawn = drawn_pass_with(ctx, state, events, Some(core));
    state.press_snapshot = None;
    drawn
}

fn drawn_pass_with(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
    core: Option<&crate::core::CoreState>,
) -> (egui::FullOutput, Vec<(PopupInstanceId, egui::Rect)>) {
    let layout = layout();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    state
        .popups
        .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
    let mut drawn = None;
    let mut out = ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        drawn = Some(match core {
            None => state.popups.draw(ctx, &mut |_, _| {}, Some(&layout), &[]),
            Some(core) => {
                let press = super::frame::frame_press(ctx, state, core, Some(&layout));
                state.popups.draw_routed(
                    ctx,
                    &mut |_, _| PopupAction::None,
                    Some(&layout),
                    &crate::adapters::ui::input::edit_key::EditBindings::default(),
                    &[],
                    press.as_ref(),
                )
            }
        });
    });
    out.textures_delta.clear();
    state.close_input_pass(ctx);
    // 창의 포인터 판정은 직전에 그린 상자·덮는 범위를 읽는다(`popup/frame.rs`가 하는 일).
    if let Some(drawn) = drawn {
        state.popup_paint.host.boxes = drawn.hit_rects;
        state.popup_paint.host.covers = drawn.covers;
    }
    let boxes = state
        .popups
        .popups
        .iter()
        .filter(|p| p.open)
        .filter_map(|p| p.box_rect().map(|r| (p.instance, r)))
        .collect();
    (out, boxes)
}

/// [`frame`]과 같은 순서로 한 프레임을 그리고, 그 패스에 그린 모든 상자의 팝업 포커스 막대 수를 센다.
fn focus_bars(ctx: &egui::Context, state: &mut RequestContext) -> usize {
    let (out, boxes) = drawn_pass(ctx, state, Vec::new());
    let frames: Vec<egui::Rect> = boxes.into_iter().map(|(_, r)| r).collect();
    super::focus_bar_count(&out, &frames)
}

/// 어느 프레임에도 옛 위쪽 막대는 없다. 좁은 범위 키 주인은 셸 테두리로만 포커스를 보인다. 창 위로 펼친 팝업이 키를
/// 가진 프레임과 그 팝업이 연 자식이 키를 가진 프레임에는 키 포커스 surface도 없어 surface 띠·바탕이 켜지지 않는다
/// (정본 RULES 4절 "Shown over the window"). 선택 surface는 띠를 예약하는 로컬 mesh라(`surface_focus_edge::scene_tests`와
/// 같은 꾸밈) 띠 계수가 실제로 센다. 둘을 닫아 키가 surface로 돌아오면 그 띠가 켜진다.
#[test]
fn a_popup_shown_over_the_window_and_its_child_light_nothing() {
    const CHILD: PopupId = "window_key_gate_test_child";
    let Scene {
        mut state,
        mut session,
        ctx,
        g,
        x,
    } = open_scene(|state| {
        state.popups.register(PopupState::new(
            CHILD,
            "test",
            egui::vec2(120.0, 80.0),
            PopupScope::Window,
        ));
    });
    let selected = state
        .focused_surface_id(&session.core_state)
        .expect("a selected surface");
    session.install_surface_object(
        selected,
        Box::new(
            crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
                selected,
                "demo",
                "com.example.demo".into(),
                "Mesh".into(),
                None,
            ),
        ),
    );
    assert_eq!(
        focus_bars(&ctx, &mut state),
        0,
        "the narrow owner X draws no bar"
    );
    assert_eq!(state.key_focus_surface(&session.borrow_mut().read()), None);
    let (listed, edges, beds) = surface_marks(&mut state, &mut session);
    assert!(listed > 0, "the mesh leaf reserves an edge");
    assert_eq!((edges, beds), (0, 0), "X: no surface lit");

    state.popups.close_instance(x, PopupCloseReason::Command);
    state.popups.expand(g);
    focus_bars(&ctx, &mut state);
    assert!(state.popups.instance(g).unwrap().expanded());
    assert_eq!(
        state.popups.instance(g).unwrap().placement_scope(),
        PopupScope::Window
    );
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(g),
        "the expanded G holds the keys"
    );
    assert_eq!(focus_bars(&ctx, &mut state), 0, "G draws no bar");
    let (listed, edges, beds) = surface_marks(&mut state, &mut session);
    assert!(listed > 0, "the edge leaf is still listed");
    assert_eq!((edges, beds), (0, 0), "G: no edge or bed lit");

    let mut request = OpenRequest::new(CHILD, PopupScope::Surface(2)).focused();
    request.parent = Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(g));
    let child = state.popups.open_request(&request, true).expect("child");
    focus_bars(&ctx, &mut state);
    assert!(state.popups.instance(g).unwrap().expanded());
    assert_eq!(
        state.popups.instance(child).unwrap().placement_scope(),
        PopupScope::Window,
        "the child is shown over the window with its parent"
    );
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(child)
    );
    assert_eq!(focus_bars(&ctx, &mut state), 0, "the child draws no bar");
    let (listed, edges, beds) = surface_marks(&mut state, &mut session);
    assert!(listed > 0, "the edge leaf is still listed");
    assert_eq!((edges, beds), (0, 0), "the child: no edge or bed lit");

    state
        .popups
        .close_instance(child, PopupCloseReason::Command);
    state.popups.close_instance(g, PopupCloseReason::Command);
    focus_bars(&ctx, &mut state);
    let (listed, edges, _) = surface_marks(&mut state, &mut session);
    assert!(listed > 0, "the edge leaf is listed");
    assert!(edges >= 1, "keys back on the surface light its edge");
}

/// 알림 목록을 Window 범위에 연 장면. `focused` 면 포커스를 주며 연다(사이드바 클릭), 아니면 포커스 없이 연다(단축키).
fn notifications_scene(
    focused: bool,
) -> (
    RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
    egui::Context,
    PopupInstanceId,
) {
    crate::i18n::init("en");
    let (mut state, session) = crate::state::tests::test_state();
    for def in super::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let req = OpenRequest::new("notifications", PopupScope::Window);
    let req = if focused { req.focused() } else { req };
    let iid = state.popups.open_request(&req, focused).unwrap();
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, Vec::new());
    assert_eq!(state.popups.is_instance_focused(iid), focused);
    (state, session, ctx, iid)
}

/// [`frame`]과 같은 창의 한 프레임이고, 본문 결과 가운데 닫기를 창처럼 적용한다(`frame::draw_popup_layer`).
fn frame_applying_closes(
    ctx: &egui::Context,
    state: &mut RequestContext,
    events: Vec<egui::Event>,
) {
    let layout = layout();
    let raw = egui::RawInput {
        screen_rect: Some(rect(0.0, 0.0, 1200.0, 700.0)),
        events,
        ..Default::default()
    };
    state
        .popups
        .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
    let mut actions = Vec::new();
    ctx.run_pass(raw, |ctx| {
        state.popups.prepare_frame_for_draw(ctx, Some(&layout));
        state.decide_frame_key_owner(Some(&layout));
        actions = state
            .popups
            .draw(ctx, &mut |_, _| {}, Some(&layout), &[])
            .actions;
    })
    .textures_delta
    .clear();
    state.close_input_pass(ctx);
    for (iid, action) in actions {
        if let PopupAction::CloseBy(reason) = action {
            state.popups.close_instance(iid, reason);
        }
    }
}

/// 처리하지 않은 요청을 적용한다(알림 목록 닫기 요청 등).
fn apply_intents(
    state: &mut RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
) {
    let mut engine = session.borrow_mut();
    for intent in state.take_pending_intents() {
        crate::intent::popup::handle(state, &mut engine, &intent);
    }
}

/// Given 터미널이 포커스이고 알림 목록이 포커스 없이 열려 있을 때, When bare Esc 를
/// 누르면, Then Esc 는 터미널(PTY)로 가고 창은 그 Esc 를 처리하지 않으며 알림 목록은 열린 채 남는다.
#[test]
fn escape_on_the_terminal_goes_to_the_pty_with_notifications_open() {
    let (mut state, mut session, ctx, _) = notifications_scene(false);
    let engine = session.borrow_mut();
    state.normalize_focus(&engine.read());
    let sid = state.focused_surface_id(&engine.read()).expect("터미널");
    let decision = super::key_input::window_input_test_support::window_key_decision_of(
        &state,
        &engine.read(),
        &key(egui::Key::Escape),
        false,
    );
    assert!(matches!(
        decision,
        crate::adapters::ui::input::key_nodes::KeyDecision::Path(r)
            if r.receiver == crate::adapters::ui::input::key_route::KeyReceiver::Surface(sid)
    ));
    let mut pending = Vec::new();
    assert!(
        window_key(
            &ctx,
            &mut state,
            &engine.read(),
            &mut pending,
            key(egui::Key::Escape)
        ),
        "Esc 는 터미널(PTY)로 간다"
    );
    frame_applying_closes(&ctx, &mut state, pending);
    apply_intents(&mut state, &mut session);
    assert!(
        state.popups.is_open("notifications"),
        "알림 목록은 열린 채 남는다"
    );
}

/// Given 알림 목록이 포커스일 때, When bare Esc 를 누르면, Then 알림 목록(선언 Close)이 그 Esc 를 받아
/// 닫힌다.
#[test]
fn escape_on_a_focused_notification_closes_it() {
    let (mut state, mut session, ctx, iid) = notifications_scene(true);
    let engine = session.borrow_mut();
    state.normalize_focus(&engine.read());
    let mut pending = Vec::new();
    assert!(!window_key(
        &ctx,
        &mut state,
        &engine.read(),
        &mut pending,
        key(egui::Key::Escape)
    ));
    frame_applying_closes(&ctx, &mut state, pending);
    apply_intents(&mut state, &mut session);
    assert!(
        state.popups.instance(iid).is_none_or(|p| !p.open),
        "알림 목록이 닫힌다"
    );
}

/// Given 덮는 명령 팔레트가 포커스인 창과 그 팔레트가 받은 Esc(사건 입구 하네스), When Esc 몫을 그리기 전과 그 패스가
/// 팔레트를 닫은 뒤에 다음 키 a 의 수신자를 보면, Then 그리기 전에는 팔레트이고 패스 뒤에는 그 패스가 남긴 노드(터미널
/// surface)다. 이 시험은 패스 뒤 노드에서 다음 키의 수신자만 본다. 키를 그 패스 뒤로 미루는 보류 줄은
/// `edit_keys_hold_tests.rs`의 `a_key_after_unsettled_egui_input_waits_for_its_pass` 가 잰다.
#[test]
fn the_next_key_after_a_focus_moving_pass_is_received_at_the_node_it_left() {
    use crate::adapters::ui::input::key_nodes::path_receiver;
    use crate::adapters::ui::input::key_route::KeyReceiver;
    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        WindowInput, typed_decision,
    };
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    for def in super::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let palette = state
        .popups
        .open_centered_focused(
            super::kinds::command_palette::COMMAND_PALETTE_POPUP_ID,
            PopupScope::Window,
        )
        .expect("팔레트가 열린다");
    state.normalize_focus(&read);
    let sid = state.focused_surface_id(&read).expect("포커스 surface");
    let mut input = WindowInput::default();
    assert!(
        input.escape(&ctx, &mut state, &read, true),
        "팔레트가 Esc 를 받는다"
    );
    state.normalize_focus(&read);
    assert_eq!(
        path_receiver(typed_decision(&state, &read, "a")),
        Some(KeyReceiver::Popup(palette)),
        "그리기 전의 a 는 팔레트 노드에서 시작한다"
    );
    let screen = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(0.0),
        y: tasty_model::PhysicalPx(0.0),
        width: tasty_model::PhysicalPx(1600.0),
        height: tasty_model::PhysicalPx(900.0),
    };
    loop {
        let events = input.take_pass(&mut state, &ctx);
        let raw = egui::RawInput {
            screen_rect: Some(rect(0.0, 0.0, 1600.0, 900.0)),
            events,
            ..Default::default()
        };
        ctx.run_pass(raw, |ctx| {
            crate::adapters::ui::draw_popups(ctx, &mut state, &read, &[], screen, 1.0);
        })
        .textures_delta
        .clear();
        state.close_input_pass(&ctx);
        if input.is_empty() {
            break;
        }
    }
    assert!(
        !state.popups.instance(palette).is_some_and(|p| p.open),
        "Esc 몫의 패스가 팔레트를 닫는다"
    );
    state.normalize_focus(&read);
    input.key(&mut state, &read, false, egui::Event::Text("a".into()));
    assert_eq!(
        path_receiver(input.last_decision()),
        Some(KeyReceiver::Surface(sid)),
        "그 패스 뒤의 a 는 터미널 surface 가 받는다"
    );
}

/// 그 패스에 `frame`(그린 상자)에 그린 바깥 1px 테두리 색. 바깥 테두리는 정확히 한 번 그려진다.
fn outline(out: &egui::FullOutput, frame: egui::Rect) -> egui::Color32 {
    let painted = crate::painted_test_support::Painted::from_output(out);
    let outer: Vec<egui::Color32> = painted
        .strokes_on(frame)
        .into_iter()
        .filter(|(kind, _)| *kind == egui::StrokeKind::Outside)
        .map(|(_, color)| color)
        .collect();
    assert_eq!(outer.len(), 1, "one outline on {frame:?}: {outer:?}");
    outer[0]
}

/// `iid`가 그 패스에 그린 상자.
fn box_of(boxes: &[(PopupInstanceId, egui::Rect)], iid: PopupInstanceId) -> egui::Rect {
    boxes
        .iter()
        .find(|(i, _)| *i == iid)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("{iid:?} was drawn"))
}

/// 좁은 범위 키 주인 X는 테두리를 popup-border-focused로 칠하고 막대를 그리지 않는다. 키가 surface로 가면 X는 열린
/// 채 popup-border-unfocused다(셸 자기 토큰 border-frame과 다른 값이다).
#[test]
fn a_narrow_key_owner_shows_focus_with_its_border_and_loses_it_with_the_keys() {
    let Scene {
        mut state, ctx, x, ..
    } = open_scene(|_| {});
    let th = crate::theme::theme();
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    let x_box = box_of(&boxes, x);
    assert_eq!(outline(&out, x_box), th.popup_border_focused().to_egui());
    assert_eq!(super::focus_bar_count(&out, &[x_box]), 0, "X draws no bar");

    state.popups.set_instance_focused(x, false);
    drawn_pass(&ctx, &mut state, Vec::new());
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert!(state.popups.instance(x).unwrap().open, "X stays open");
    assert_eq!(
        state.popups.focused_dismissal_target(),
        None,
        "no popup holds keys"
    );
    assert_eq!(
        outline(&out, box_of(&boxes, x)),
        th.popup_border_unfocused().to_egui()
    );
}

/// 키를 받지 않는 좁은 범위 셸은 테두리를 그려도 키 소유를 따지지 않고 자기 토큰(Raised 셸의 border-frame)이다.
#[test]
fn a_narrow_shell_that_takes_no_keys_keeps_its_own_border() {
    let mut n = None;
    let Scene { mut state, ctx, .. } = open_scene(|state| {
        let iid = open(state, 3, false);
        let p = state.popups.instance_mut(iid).unwrap();
        // 포커스를 받지 않는 선언과 같게 두 값을 함께 바꾼다(`takes_focus == (keyboard != None)`).
        p.arrange.takes_focus = false;
        p.keyboard = super::PopupKeyboard::None;
        n = Some(iid);
    });
    let n = n.unwrap();
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert_eq!(
        outline(&out, box_of(&boxes, n)),
        crate::theme::theme().border_frame().to_egui()
    );
}

/// 창 범위 메뉴(Tools)는 키를 가져도 자기 토큰 menu-border다.
#[test]
fn a_window_scope_menu_keeps_its_own_border_while_it_holds_keys() {
    crate::i18n::init("en");
    let (mut state, _session) = crate::state::tests::test_state();
    let menu = state
        .popups
        .open_request(
            &OpenRequest::new("tools_menu", PopupScope::Window).focused(),
            true,
        )
        .expect("tools menu");
    let ctx = tasty_egui_theme::new_context();
    drawn_pass(&ctx, &mut state, Vec::new());
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(menu)
    );
    assert_eq!(
        outline(&out, box_of(&boxes, menu)),
        crate::theme::theme().menu_border().to_egui()
    );
}

/// 배너 더보기는 열린 동안 키를 가져 popup-border-focused다. 다른 surface(3) 본문을 실제로 누르면(창 누름 순서:
/// 포커스 노드 전이 → 누름·뗌 사건) 메뉴는 자기 배치 범위 밖 누름이라 닫히지 않고 키만 옮겨 가며, 같은 인스턴스가
/// popup-border-unfocused를 그린다. 두 값 모두 셸 자기 토큰(banner-more-menu-border)과 다르다.
#[test]
fn the_banner_more_menu_shows_focus_with_its_border() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
    crate::i18n::init("en");
    let (mut state, session) = crate::state::tests::test_state();
    let id = crate::adapters::ui::menus::mouse_capture_menu::MOUSE_CAPTURE_BANNER_MENU_POPUP_ID;
    let menu = state
        .popups
        .open_request(
            &OpenRequest::new(id, PopupScope::Surface(1)).focused(),
            true,
        )
        .expect("banner more menu");
    let ctx = tasty_egui_theme::new_context();
    let th = crate::theme::theme();
    drawn_pass(&ctx, &mut state, Vec::new());
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert!(state.popups.instance(menu).unwrap().open);
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(menu),
        "the menu holds keys"
    );
    assert_eq!(
        outline(&out, box_of(&boxes, menu)),
        th.popup_border_focused().to_egui()
    );

    let elsewhere = egui::pos2(900.0, 400.0);
    assert!(
        !box_of(&boxes, menu).contains(elsewhere),
        "the press lands outside the menu"
    );
    let mut input = WindowInput::default();
    input.press(&mut state, &session.core_state, elsewhere);
    let pressed = std::mem::take(input.queue_mut());
    // 누르기 직전 키는 메뉴에 있었으므로 들어오는 첫 클릭이 아니다. 닫히지 않는 것은 배치 범위 밖 누름이라서다.
    drawn_snapshot_pass(&ctx, &mut state, &session.core_state, pressed);
    drawn_pass(&ctx, &mut state, press_at(elsewhere, false));
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert!(
        state.popups.instance(menu).is_some_and(|p| p.open),
        "a press on another surface leaves the menu open"
    );
    assert_eq!(
        state.popups.focused_dismissal_target(),
        None,
        "the press takes the keys away from the menu"
    );
    assert_eq!(
        outline(&out, box_of(&boxes, menu)),
        th.popup_border_unfocused().to_egui()
    );
}

fn press_at(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// 좁은 X를 연 채로 G를 창 위로 펼친다. 펼치기 전 X 상자 안의 점 A는 X가 받고(누르면 X가 다시 키를 가진다), 팝업
/// 밖의 점 B는 아래 내용이 받는다. 펼친 뒤에는 G가 창을 덮어 A·B 모두 G가 대상이고 A를 눌러도 X는 키를 얻지
/// 못한다. G의 자식을 열면 자식이 대상이다. 그동안 G·자식은 자기 토큰(Raised border-frame)을, 아래 X는
/// popup-border-unfocused를 그리고 창 안에 켜진 surface 표지는 없다.
#[test]
fn a_popup_shown_over_the_window_takes_the_points_of_the_open_popup_below() {
    const CHILD: PopupId = "window_key_gate_test_cover_child";
    let Scene {
        mut state,
        mut session,
        ctx,
        g,
        x,
    } = open_scene(|state| {
        state.popups.register(PopupState::new(
            CHILD,
            "test",
            egui::vec2(120.0, 80.0),
            PopupScope::Window,
        ));
    });
    let selected = state
        .focused_surface_id(&session.core_state)
        .expect("a selected surface");
    session.install_surface_object(
        selected,
        Box::new(
            crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
                selected,
                "demo",
                "com.example.demo".into(),
                "Mesh".into(),
                None,
            ),
        ),
    );
    let th = crate::theme::theme();
    let (_, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    let x_box = box_of(&boxes, x);
    let a = egui::pos2(x_box.left() + 4.0, x_box.center().y);
    let b = egui::pos2(10.0, 10.0);
    assert!(
        !boxes.iter().any(|(_, r)| r.contains(b)),
        "B is outside every popup"
    );

    // 펼치기 전: A는 X, B는 아래 내용. X의 키를 놓았다가 A를 누르면 X가 다시 키를 가진다.
    x_takes_point_a_before_the_cover(&mut state, &ctx, x, [a, b]);

    // G를 펼치고 덮은 프레임을 한 번 그린 뒤 같은 점을 본다.
    state.popups.expand(g);
    drawn_pass(&ctx, &mut state, Vec::new());
    assert_eq!(
        state.popups.instance(g).unwrap().placement_scope(),
        PopupScope::Window
    );
    let g_z = state.popups.instance(g).unwrap().z_seq;
    assert_eq!(state.popup_pointer_target(a).map(|o| o.z_seq), Some(g_z));
    assert_eq!(state.popup_pointer_target(b).map(|o| o.z_seq), Some(g_z));
    drawn_pass(&ctx, &mut state, press_at(a, true));
    drawn_pass(&ctx, &mut state, press_at(a, false));
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(g),
        "a press on A stays with G"
    );
    let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
    assert!(state.popups.instance(x).unwrap().open, "X stays open below");
    assert_eq!(
        outline(&out, box_of(&boxes, g)),
        th.border_frame().to_egui()
    );
    assert_eq!(
        outline(&out, box_of(&boxes, x)),
        th.popup_border_unfocused().to_egui()
    );
    let frames: Vec<egui::Rect> = boxes.iter().map(|(_, r)| *r).collect();
    assert_eq!(super::focus_bar_count(&out, &frames), 0);
    let (listed, edges, beds) = surface_marks(&mut state, &mut session);
    assert!(listed > 0, "the edge leaf is listed");
    assert_eq!((edges, beds), (0, 0), "G: no surface lit");

    // G의 자식은 G와 함께 창 위에 있고 맨 위라 대상이다.
    the_child_over_the_window_takes_both_points(
        &mut state,
        &mut session,
        &ctx,
        [g, x],
        [a, b],
        CHILD,
    );
}

/// 창을 덮기 전에는 X 상자 안의 점 A가 X, 팝업 밖의 점 B가 아래 내용의 대상이다. X의 키를 놓았다가 A를 누르면
/// X가 다시 키를 가진다.
fn x_takes_point_a_before_the_cover(
    state: &mut RequestContext,
    ctx: &egui::Context,
    x: PopupInstanceId,
    [a, b]: [egui::Pos2; 2],
) {
    assert_eq!(
        state.popup_pointer_target(a).map(|o| o.z_seq),
        Some(state.popups.instance(x).unwrap().z_seq)
    );
    assert_eq!(
        state.popup_pointer_target(b).map(|o| o.z_seq),
        None,
        "B reaches the content below"
    );
    state.popups.set_instance_focused(x, false);
    drawn_pass(ctx, state, Vec::new());
    drawn_pass(ctx, state, press_at(a, true));
    drawn_pass(ctx, state, press_at(a, false));
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(x),
        "a press on A reaches X before G covers the window"
    );
}

/// 창 위로 펼친 G가 연 자식은 G와 함께 창 위에 있고 맨 위라 점 A·B의 대상이다. 자식과 G는 자기 토큰, 아래 X는
/// popup-border-unfocused이고 켜진 surface 표지는 없다.
fn the_child_over_the_window_takes_both_points(
    state: &mut RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    ctx: &egui::Context,
    [g, x]: [PopupInstanceId; 2],
    [a, b]: [egui::Pos2; 2],
    child_id: PopupId,
) {
    let th = crate::theme::theme();
    let mut request = OpenRequest::new(child_id, PopupScope::Surface(2)).focused();
    request.parent = Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(g));
    let child = state.popups.open_request(&request, true).expect("child");
    drawn_pass(ctx, state, Vec::new());
    let child_z = state.popups.instance(child).unwrap().z_seq;
    assert_eq!(
        state.popup_pointer_target(a).map(|o| o.z_seq),
        Some(child_z)
    );
    assert_eq!(
        state.popup_pointer_target(b).map(|o| o.z_seq),
        Some(child_z)
    );
    let (out, boxes) = drawn_pass(ctx, state, Vec::new());
    assert_eq!(
        outline(&out, box_of(&boxes, child)),
        th.border_frame().to_egui(),
        "the child keeps its own border while it holds keys"
    );
    assert_eq!(
        outline(&out, box_of(&boxes, g)),
        th.border_frame().to_egui(),
        "G keeps its own border without keys"
    );
    assert_eq!(
        outline(&out, box_of(&boxes, x)),
        th.popup_border_unfocused().to_egui()
    );
    let (listed, edges, beds) = surface_marks(state, session);
    assert!(listed > 0);
    assert_eq!((edges, beds), (0, 0), "the child: no surface lit");
    the_child_without_the_keys_keeps_its_own_border(state, ctx, child);
}

/// 창 위의 자식이 손자를 열면 덮는 맨 위 노드인 손자가 키를 갖고, 자식은 열린 채 키 없이 창 배치다. 그 안정 패스에도
/// 자식은 자기 토큰이다. 키 소유로 고르는 쌍이었다면 popup-border-unfocused였다. 창 위로 펼친 자식은 덮는 노드라 맨 위
/// 하나일 때는 정규화가 키를 늘 그 자식에게 둔다(그래서 손자로 자식의 키를 옮긴다).
fn the_child_without_the_keys_keeps_its_own_border(
    state: &mut RequestContext,
    ctx: &egui::Context,
    child: PopupInstanceId,
) {
    const GRANDCHILD: PopupId = "window_key_gate_test_cover_grandchild";
    let th = crate::theme::theme();
    state.popups.register(PopupState::new(
        GRANDCHILD,
        "test",
        egui::vec2(80.0, 60.0),
        PopupScope::Window,
    ));
    let mut request = OpenRequest::new(GRANDCHILD, PopupScope::Surface(2)).focused();
    request.parent = Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(child));
    let grandchild = state
        .popups
        .open_request(&request, true)
        .expect("grandchild");
    drawn_pass(ctx, state, Vec::new());
    let (out, boxes) = drawn_pass(ctx, state, Vec::new());
    assert_eq!(
        state.popups.focused_dismissal_target().map(|t| t.1),
        Some(grandchild),
        "the grandchild on top holds the keys"
    );
    let c = state.popups.instance(child).unwrap();
    assert!(c.open, "the child stays open");
    assert_eq!(c.placement_scope(), PopupScope::Window);
    assert_eq!(
        outline(&out, box_of(&boxes, child)),
        th.border_frame().to_egui(),
        "the child keeps its own border without the keys"
    );
    assert_ne!(
        th.border_frame().to_egui(),
        th.popup_border_unfocused().to_egui()
    );
}

/// 접힌 G가 키를 가지면 프레임 안쪽 선은 popup-border-focused, 버튼 링 하나, 막대 0이다. 키가 X로 가면 G는 열린 채
/// 안쪽 선이 popup-border-unfocused이고 링이 없다. 접힌 Area의 첫 크기 측정·페이드인 패스는 건너뛰고 본다.
#[test]
fn a_collapsed_frame_shows_focus_with_its_inner_line_and_its_ring() {
    let Scene {
        mut state,
        ctx,
        g,
        x,
        ..
    } = open_scene(|_| {});
    let th = crate::theme::theme();
    let mut seen = Vec::new();
    for (label, owner) in [("T7a G owns", g), ("T7b X owns", x)] {
        state.popups.set_instance_focused(owner, true);
        // 접힌 프레임은 Area 안에 그려 페이드인이 끝난 패스에서 색을 본다.
        for _ in 0..30 {
            drawn_pass(&ctx, &mut state, Vec::new());
        }
        let (out, boxes) = drawn_pass(&ctx, &mut state, Vec::new());
        assert_eq!(
            state.popups.focused_dismissal_target().map(|t| t.1),
            Some(owner),
            "{label}: the owner"
        );
        assert!(state.popups.instance(g).unwrap().collapsed(), "{label}");
        let marks =
            super::key_input::window_input_test_support::collapsed_marks(&out, box_of(&boxes, g));
        seen.push((label, marks));
    }
    assert_eq!(
        seen,
        vec![
            (
                "T7a G owns",
                (vec![th.popup_border_focused().to_egui()], 1, 0)
            ),
            (
                "T7b X owns",
                (vec![th.popup_border_unfocused().to_egui()], 0, 0)
            ),
        ]
    );
}
