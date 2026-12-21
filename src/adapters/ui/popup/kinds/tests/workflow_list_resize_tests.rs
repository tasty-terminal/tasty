//! workflow 팝업의 크기 조절. 목록과 상세에서 테두리를 끌면 잡은 변이 놓은 포인터 자리로 오고, 크기는 같은
//! 인스턴스 안에서 이어지며 다시 열면 기본 크기다. 판정은 `debug.host_popup.list`가 읽는 것과 같은 팝업 사각형이다.
//! 상세 캔버스 밖(back bar·팝업 밖·캔버스를 가린 상위 팝업)의 Ctrl+휠이 배율을 바꾸지 않는지도 같은 틀로 본다.

use super::{DrillDownView, WORKFLOW_LIST_POPUP_ID, WorkflowListState, back_to_list};
use crate::adapters::ui::popup::{PopupPayload, defs};
use crate::adapters::ui::surface::workflow_graph::model::{
    RunnerBadgeData, WorkflowData, WorkflowEdgeData, WorkflowGraphData, WorkflowNodeData,
    WorkflowRelation, WorkflowStatus,
};
use tasty_model::popup_kind::PopupScope;

const SCREEN: egui::Vec2 = egui::vec2(1600.0, 900.0);

fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) -> crate::adapters::ui::LayoutContext {
    let term = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(0.0),
        y: tasty_model::PhysicalPx(0.0),
        width: tasty_model::PhysicalPx(SCREEN.x),
        height: tasty_model::PhysicalPx(SCREEN.y),
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let mut draw_ctx = None;
    ctx.run_pass(raw, |ctx| {
        draw_ctx = Some(crate::adapters::ui::draw_popups(
            ctx,
            state,
            engine,
            &[],
            term,
            1.0,
        ));
    })
    .textures_delta
    .clear();
    // 앱은 프레임 끝에 누름 스냅샷을 지운다(`egui_bridge`). 남기면 다음 누름이 이 누름의 좌표로 판정된다.
    state.press_snapshot = None;
    draw_ctx.expect("drawn")
}

fn node(id: &str) -> WorkflowNodeData {
    WorkflowNodeData {
        id: id.to_string(),
        name: id.to_string(),
        status: WorkflowStatus::Succeeded,
        command_kind: "agent",
        on_failure_kind: "abort",
        command_text: String::new(),
        activity: None,
        started_at: None,
        finished_at: None,
        exit_code: None,
        error_tail: None,
        output_tail: None,
        incoming: Vec::new(),
        skip: None,
        phase: None,
        unknown_reason: None,
        job: None,
        wait: None,
        wait_closed: None,
        budget: None,
    }
}

/// 그래프를 그리는 상세 화면. 워크스페이스를 정하지 않아 조회가 넣은 그래프를 지우지 않는다.
fn detail_payload() -> PopupPayload {
    let mut down = node("downstream");
    down.incoming = vec![(0, WorkflowRelation::DependsOn)];
    let mut workflow = WorkflowListState {
        view: DrillDownView::Detail,
        open_workflow: Some("m:resize".to_string()),
        ..Default::default()
    };
    workflow.graph.source.data = Some(WorkflowData {
        workspace_id: 1,
        workflows: Vec::new(),
        current: Some(WorkflowGraphData {
            id: "m:resize".to_string(),
            name: "resize".to_string(),
            nodes: vec![node("upstream"), down],
            edges: vec![WorkflowEdgeData {
                from: 0,
                to: 1,
                relation: WorkflowRelation::DependsOn,
                selection: None,
            }],
            cycle: None,
            done: 2,
            run: None,
        }),
        runner: RunnerBadgeData::default(),
        target_missing: false,
    });
    PopupPayload::WorkflowList(Box::new(workflow))
}

fn workflow(state: &crate::state::MainViewState) -> &WorkflowListState {
    state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .find_map(|p| match &p.payload {
            PopupPayload::WorkflowList(workflow) => Some(&**workflow),
            _ => None,
        })
        .expect("workflow 목록 팝업 데이터")
}

fn popup_rect(state: &crate::state::MainViewState) -> egui::Rect {
    state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .next()
        .expect("workflow 목록 팝업")
        .popup_rect()
}

fn set_payload(state: &mut crate::state::MainViewState, payload: impl Fn() -> PopupPayload) {
    for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        p.payload = payload();
    }
}

fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// `from`에서 눌러 `by`만큼 끌고 놓는다. 누르기 전에 포인터를 올려 둔 프레임을 하나 그린다.
fn drag(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    from: egui::Pos2,
    by: egui::Vec2,
) {
    let to = from + by;
    frame(ctx, state, engine, vec![egui::Event::PointerMoved(from)]);
    frame(ctx, state, engine, vec![press(from, true)]);
    frame(
        ctx,
        state,
        engine,
        vec![egui::Event::PointerMoved(from + by / 2.0)],
    );
    frame(ctx, state, engine, vec![egui::Event::PointerMoved(to)]);
    frame(ctx, state, engine, vec![press(to, false)]);
}

fn open(
    state: &mut crate::state::MainViewState,
    scope: PopupScope,
) -> crate::adapters::ui::popup::PopupInstanceId {
    state
        .popups
        .open_at_focused(WORKFLOW_LIST_POPUP_ID, scope, egui::pos2(100.0, 100.0));
    state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .next()
        .expect("열렸다")
        .instance
}

/// Given 그래프를 그리는 상세 화면, When 콘텐츠 여백 위 오른쪽 아래 모서리(바깥쪽과 안쪽 두 지점)를 끌면, Then
/// 팝업의 오른쪽·아래 변이 포인터를 따라간다. 여백 바로 안쪽부터 그래프 캔버스가 있어 근접 판정으로 누름을
/// 가져갈 수 있는 자리다.
#[test]
fn dragging_the_detail_corner_resizes_the_popup() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    open(&mut state, PopupScope::Window);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    set_payload(&mut state, detail_payload);
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());

    for inset in [1.0, 3.0] {
        let before = popup_rect(&state);
        let corner = before.max - egui::vec2(inset, inset);
        drag(&ctx, &mut state, &read, corner, egui::vec2(60.0, 40.0));
        let after = popup_rect(&state);
        assert_eq!(after.min, before.min, "안쪽 {inset}px: 왼쪽 위는 그대로다");
        assert_eq!(
            after.max,
            corner + egui::vec2(60.0, 40.0),
            "안쪽 {inset}px 모서리를 끌면 오른쪽·아래 변이 놓은 포인터 자리로 와야 한다"
        );
    }
    assert_eq!(workflow(&state).view, DrillDownView::Detail);
}

/// Given 크기를 키운 상세 화면, When 목록으로 돌아가 그리면, Then 같은 크기다. 목록 모서리를 끌면 다시 바뀐다.
/// When 닫고 다시 열면 Then 기본 크기다.
#[test]
fn the_resized_size_lasts_for_the_instance_and_resets_on_reopen() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    open(&mut state, PopupScope::Window);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    let default_rect = popup_rect(&state);
    set_payload(&mut state, detail_payload);
    frame(&ctx, &mut state, &read, Vec::new());
    let corner = default_rect.max - egui::vec2(2.0, 2.0);
    drag(&ctx, &mut state, &read, corner, egui::vec2(80.0, 50.0));
    let grown = popup_rect(&state);
    assert_eq!(grown.max, corner + egui::vec2(80.0, 50.0));

    for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        if let PopupPayload::WorkflowList(workflow) = &mut p.payload {
            back_to_list(workflow);
        }
    }
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    assert_eq!(workflow(&state).view, DrillDownView::List);
    assert_eq!(popup_rect(&state), grown, "목록으로 돌아가도 크기가 같다");

    let corner = grown.max - egui::vec2(2.0, 2.0);
    drag(&ctx, &mut state, &read, corner, egui::vec2(-30.0, -20.0));
    assert_eq!(
        popup_rect(&state).max,
        corner + egui::vec2(-30.0, -20.0),
        "목록 모서리를 끌어 줄인다"
    );

    state.popups.close(WORKFLOW_LIST_POPUP_ID);
    frame(&ctx, &mut state, &read, Vec::new());
    open(&mut state, PopupScope::Window);
    frame(&ctx, &mut state, &read, Vec::new());
    assert_eq!(
        popup_rect(&state).size(),
        default_rect.size(),
        "다시 열면 기본 크기다"
    );
}

/// Given 워크스페이스 범위로 연 팝업, When 왼쪽 위와 오른쪽 아래 모서리를 차례로 범위 밖까지 끌면, Then 팝업은
/// 범위 안에서 가장 커지고 보기 버튼으로 접히지 않는다.
#[test]
fn resizing_to_the_scope_edge_does_not_collapse_the_popup() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let ctx = tasty_egui_theme::new_context();
    let layout = frame(&ctx, &mut state, &read, Vec::new());
    let iid = open(
        &mut state,
        PopupScope::Workspace(layout.active_workspace_id),
    );
    frame(&ctx, &mut state, &read, Vec::new());
    let before = popup_rect(&state);
    assert!(
        !state.popups.instance(iid).expect("열림").collapsed(),
        "준비: 처음에는 펼친 상자다"
    );

    // 두 모서리를 범위 밖까지 끌어 범위 전체를 덮으려 한다.
    drag(
        &ctx,
        &mut state,
        &read,
        before.min + egui::vec2(2.0, 2.0),
        -SCREEN,
    );
    frame(&ctx, &mut state, &read, Vec::new());
    let top_left = popup_rect(&state);
    drag(
        &ctx,
        &mut state,
        &read,
        top_left.max - egui::vec2(2.0, 2.0),
        SCREEN,
    );
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());

    let popup = state.popups.instance(iid).expect("열림");
    assert!(
        popup.popup_rect().size().x > before.size().x + 500.0,
        "끌어서 커졌다: {:?} → {:?}",
        before,
        popup.popup_rect()
    );
    assert!(
        !popup.collapsed(),
        "범위 끝까지 키운 팝업이 보기 버튼으로 접혔다: {:?}",
        popup.popup_rect()
    );
}

fn window_body_bounds() -> egui::Rect {
    let theme = crate::theme::theme();
    let mut room = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    room.min.y += theme.titlebar_height.value();
    room.shrink(theme.border_width.value())
}

/// 왼쪽 위와 오른쪽 아래 모서리를 차례로 화면 밖까지 끈다.
fn drag_both_corners_off_screen(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    let start = popup_rect(state);
    drag(
        ctx,
        state,
        engine,
        start.min + egui::vec2(2.0, 2.0),
        -SCREEN,
    );
    frame(ctx, state, engine, Vec::new());
    let top_left = popup_rect(state);
    drag(
        ctx,
        state,
        engine,
        top_left.max - egui::vec2(2.0, 2.0),
        SCREEN,
    );
    frame(ctx, state, engine, Vec::new());
}

/// Given 창 범위로 연 팝업, When 두 모서리를 화면 밖까지 끌면, Then 타이틀바 아래 테두리 안쪽까지 커진다. 창 범위 팝업은 접힘
/// 판정이 없어 접힘 경계에서 멈추지 않는다.
#[test]
fn a_window_scope_popup_grows_to_the_window_edge() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let iid = open(&mut state, PopupScope::Window);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    drag_both_corners_off_screen(&ctx, &mut state, &read);
    assert_eq!(
        popup_rect(&state),
        window_body_bounds(),
        "창 범위 팝업은 타이틀바 아래 테두리 안쪽까지 커진다"
    );
    assert!(!state.popups.instance(iid).expect("열림").collapsed());
}

/// Given 워크스페이스 범위에서 접혔다가 창 위로 펼친 팝업, When 두 모서리를 화면 밖까지 끌면, Then 타이틀바 아래 테두리 안쪽까지
/// 커지고 펼친 채다. 펼친 팝업은 접힘 판정을 건너뛰어 워크스페이스 경계에서 멈추지 않는다.
#[test]
fn an_expanded_popup_grows_to_the_window_edge() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let ctx = tasty_egui_theme::new_context();
    let layout = frame(&ctx, &mut state, &read, Vec::new());
    let iid = open(
        &mut state,
        PopupScope::Workspace(layout.active_workspace_id),
    );
    if let Some(p) = state.popups.instance_mut(iid) {
        p.size_user_overridden = true;
        p.set_needed_size(SCREEN - egui::vec2(100.0, 10.0));
    }
    frame(&ctx, &mut state, &read, Vec::new());
    assert!(
        state.popups.instance(iid).expect("열림").collapsed(),
        "준비: 워크스페이스보다 커서 접힌다"
    );
    state.popups.expand(iid);
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    assert!(
        state.popups.instance(iid).expect("열림").expanded(),
        "준비: 펼쳤다"
    );

    drag_both_corners_off_screen(&ctx, &mut state, &read);
    assert_eq!(
        popup_rect(&state),
        window_body_bounds(),
        "펼친 팝업은 타이틀바 아래 테두리 안쪽까지 커진다"
    );
    assert!(
        state.popups.instance(iid).expect("열림").expanded(),
        "펼친 채다"
    );
}

/// `at`에서 Ctrl+휠을 위로 한 노치 돌리고 몇 프레임 그린 뒤 상세 캔버스 배율.
fn zoom_after_ctrl_wheel(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    at: egui::Pos2,
) -> f32 {
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    frame(ctx, state, engine, vec![egui::Event::PointerMoved(at)]);
    // 한 노치는 앱이 쓰는 런타임 설정값만큼의 점 단위로 보낸다.
    let notch = ctx.options(|o| o.input_options.line_scroll_speed);
    frame(
        ctx,
        state,
        engine,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, notch),
            modifiers: ctrl,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }],
    );
    for _ in 0..4 {
        frame(ctx, state, engine, Vec::new());
    }
    workflow(state).graph.canvas.zoom
}

/// Given 그래프를 그리는 상세 화면, When back bar 위·팝업 밖·캔버스를 가린 상위 팝업 위에서 Ctrl+휠을 돌리면,
/// Then 캔버스 배율이 그대로다. 대조로 캔버스 위 Ctrl+휠은 배율을 바꾼다.
#[test]
fn ctrl_wheel_off_the_canvas_leaves_the_zoom() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let iid = open(&mut state, PopupScope::Window);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    set_payload(&mut state, detail_payload);
    for _ in 0..3 {
        frame(&ctx, &mut state, &read, Vec::new());
    }
    let rect = popup_rect(&state);
    let content = state.popups.instance(iid).expect("열림").content_rect();
    let start = workflow(&state).graph.canvas.zoom;

    let bar = content.min + egui::vec2(120.0, 12.0);
    assert_eq!(
        zoom_after_ctrl_wheel(&ctx, &mut state, &read, bar),
        start,
        "back bar 위 Ctrl+휠이 배율을 바꿨다"
    );
    let outside = rect.max + egui::vec2(40.0, 40.0);
    assert_eq!(
        zoom_after_ctrl_wheel(&ctx, &mut state, &read, outside),
        start,
        "팝업 밖 Ctrl+휠이 배율을 바꿨다"
    );
    let canvas = rect.center();
    let zoomed = zoom_after_ctrl_wheel(&ctx, &mut state, &read, canvas);
    assert!(
        zoomed > start,
        "대조: 캔버스 위 Ctrl+휠은 키운다 {start} → {zoomed}"
    );

    state.popups.open_request(
        &crate::intent::OpenRequest::new("notifications", PopupScope::Window)
            .at(canvas)
            .focused(),
        true,
    );
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    let cover = state
        .popups
        .visible_rect("notifications")
        .expect("상위 팝업");
    let body = egui::Rect::from_min_max(content.min + egui::vec2(0.0, 40.0), content.max);
    let overlap = cover.intersect(body);
    assert!(overlap.is_positive(), "준비: 상위 팝업이 캔버스를 가린다");
    assert_eq!(
        zoom_after_ctrl_wheel(&ctx, &mut state, &read, overlap.center()),
        zoomed,
        "캔버스를 가린 상위 팝업 위 Ctrl+휠이 배율을 바꿨다"
    );
}

/// 캔버스 위에서 일반 휠을 한 번 굴리고 몇 프레임 그린 뒤 그래프가 움직였는지.
fn wheel_pans_the_graph(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    at: egui::Pos2,
) -> bool {
    frame(ctx, state, engine, vec![egui::Event::PointerMoved(at)]);
    let before = workflow(state).graph.canvas.offset;
    // 한 노치는 앱이 쓰는 런타임 설정값만큼의 점 단위로 보낸다.
    let notch = ctx.options(|o| o.input_options.line_scroll_speed);
    frame(
        ctx,
        state,
        engine,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -notch),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }],
    );
    for _ in 0..20 {
        frame(ctx, state, engine, Vec::new());
    }
    workflow(state).graph.canvas.offset != before
}

/// Given 덮는 범위로 연 상세 화면, When 제목줄을 누르고 떼거나 테두리를 끌어 크기를 바꾸면, Then 그 뒤에도 본문
/// 캔버스가 휠을 받아 그래프가 움직인다. 제목줄과 테두리는 콘텐츠 Area 밖이라 egui가 그 아래 막는 레이어를 올린다.
#[test]
fn the_body_keeps_the_pointer_after_a_title_press_or_a_resize() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let ctx = tasty_egui_theme::new_context();
    let layout = frame(&ctx, &mut state, &read, Vec::new());
    open(
        &mut state,
        PopupScope::Workspace(layout.active_workspace_id),
    );
    frame(&ctx, &mut state, &read, Vec::new());
    set_payload(&mut state, detail_payload);
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    let rect = popup_rect(&state);
    let body = rect.center();
    assert!(
        wheel_pans_the_graph(&ctx, &mut state, &read, body),
        "준비: 처음에는 휠이 그래프를 옮긴다"
    );

    let title = egui::pos2(rect.left() + 40.0, rect.top() + 10.0);
    frame(
        &ctx,
        &mut state,
        &read,
        vec![egui::Event::PointerMoved(title)],
    );
    frame(&ctx, &mut state, &read, vec![press(title, true)]);
    frame(&ctx, &mut state, &read, vec![press(title, false)]);
    assert!(
        wheel_pans_the_graph(&ctx, &mut state, &read, body),
        "제목줄을 누른 뒤 본문이 휠을 받지 못한다"
    );

    drag(
        &ctx,
        &mut state,
        &read,
        rect.max - egui::vec2(2.0, 2.0),
        egui::vec2(60.0, 40.0),
    );
    assert_ne!(popup_rect(&state), rect, "준비: 크기가 바뀌었다");
    assert!(
        wheel_pans_the_graph(&ctx, &mut state, &read, body),
        "테두리로 크기를 바꾼 뒤 본문이 휠을 받지 못한다"
    );
}

/// Given 상세 화면, When 한 프레임 안에 누르고 뗀 제목줄 클릭(프레임이 느릴 때의 짧은 클릭) 뒤 모서리를 끌면,
/// Then 크기만 바뀌고 왼쪽 위는 그 자리다. 클릭이 이동을 시작한 채로 남으면 모서리 끌기가 팝업을 옮긴다.
#[test]
fn a_title_click_within_one_frame_leaves_no_move_behind() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    open(&mut state, PopupScope::Window);
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    set_payload(&mut state, detail_payload);
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    let rect = popup_rect(&state);

    let title = egui::pos2(rect.left() + 40.0, rect.top() + 10.0);
    frame(
        &ctx,
        &mut state,
        &read,
        vec![egui::Event::PointerMoved(title)],
    );
    frame(
        &ctx,
        &mut state,
        &read,
        vec![press(title, true), press(title, false)],
    );
    frame(&ctx, &mut state, &read, Vec::new());
    let corner = rect.max - egui::vec2(2.0, 2.0);
    drag(&ctx, &mut state, &read, corner, egui::vec2(60.0, 40.0));

    let after = popup_rect(&state);
    assert_eq!(after.min, rect.min, "모서리 끌기가 팝업을 옮겼다");
    assert_eq!(after.max, corner + egui::vec2(60.0, 40.0));
}
