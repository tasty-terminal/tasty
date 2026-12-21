//! 상세 화면의 Esc. 창이 키 주인 팝업의 포커스를 풀어도(바깥 클릭 Unfocus 선언) 같은 Esc 는 입력 시점의 키
//! 주인 본문이 받아 상세에서 목록으로 돌아간다.

use super::{DrillDownView, WORKFLOW_LIST_POPUP_ID, WorkflowListState};
use crate::adapters::ui::popup::{PopupPayload, defs};

fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) {
    let term = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(0.0),
        y: tasty_model::PhysicalPx(0.0),
        width: tasty_model::PhysicalPx(1600.0),
        height: tasty_model::PhysicalPx(900.0),
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_popups(ctx, state, engine, &[], term, 1.0);
    })
    .textures_delta
    .clear();
}

fn view(state: &crate::state::MainViewState) -> Option<DrillDownView> {
    state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .find_map(|p| match &p.payload {
            PopupPayload::WorkflowList(workflow) => Some(workflow.view),
            _ => None,
        })
}

/// Given 상세 화면을 보는 키 주인 workflow 목록 팝업, When 창이 Esc 를 처리하면(포커스 해제, 닫지 않음), Then 같은
/// Esc 로 본문이 목록으로 돌아가고 팝업은 열려 있다.
#[test]
fn one_escape_on_the_detail_view_returns_to_the_list() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state.popups.open_at_focused(
        WORKFLOW_LIST_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &read, Vec::new());
    for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        p.payload = PopupPayload::WorkflowList(Box::new(WorkflowListState {
            view: DrillDownView::Detail,
            ..Default::default()
        }));
    }
    assert_eq!(
        view(&state),
        Some(DrillDownView::Detail),
        "준비: 상세 화면이다"
    );

    // 창의 Esc 판정(포커스 해제 갈래). 바깥 클릭 Unfocus 선언이라 닫지 않는다.
    let mut events = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    assert!(
        crate::adapters::ui::popup::key_input::window_input_test_support::window_escape_step(
            &mut state,
            &read,
            &mut events,
            false
        )
    );
    assert!(
        state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "첫 Esc 뒤 팝업은 열려 있다"
    );
    // 창은 그 Esc 를 egui 입력에서 뺐다. 팝업 층이 묶인 키 주인 본문에 넘긴다.
    assert!(events.is_empty());
    frame(&ctx, &mut state, &read, events);
    assert!(
        state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "Esc 뒤 팝업은 열려 있다"
    );
    assert_eq!(
        view(&state),
        Some(DrillDownView::List),
        "Esc 뒤 목록으로 돌아간다"
    );
}

#[test]
fn bare_escape_closes_the_drawer_before_returning_to_the_list() {
    let (mut state, mut session, ctx) = detail_scene();
    let engine = session.borrow_mut();
    let read = engine.read();
    for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        if let PopupPayload::WorkflowList(workflow) = &mut p.payload {
            workflow.graph.canvas.selected = Some("selected".into());
        }
    }
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(input.escape(&ctx, &mut state, &read, true));
    window_frame(&ctx, &mut state, &read, &mut input);
    assert_eq!(view(&state), Some(DrillDownView::Detail));
    assert!(state.popups.instances_of(WORKFLOW_LIST_POPUP_ID).any(
        |p| matches!(&p.payload, PopupPayload::WorkflowList(workflow) if workflow.graph.canvas.selected.is_none())
    ));
}

/// 상세 화면을 보는 키 주인 workflow 목록 팝업 장면. 한 번 그린 뒤 상세로 바꾼다.
fn detail_scene() -> (
    crate::state::MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
    egui::Context,
) {
    crate::i18n::init("en");
    let (mut state, session) = crate::state::tests::test_state();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state.popups.open_at_focused(
        WORKFLOW_LIST_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    let ctx = tasty_egui_theme::new_context();
    {
        let mut session = session;
        let engine = session.borrow_mut();
        frame(&ctx, &mut state, &engine.read(), Vec::new());
        for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
            p.payload = PopupPayload::WorkflowList(Box::new(WorkflowListState {
                view: DrillDownView::Detail,
                ..Default::default()
            }));
        }
        assert_eq!(
            view(&state),
            Some(DrillDownView::Detail),
            "준비 장면: 상세 화면이다"
        );
        (state, session, ctx)
    }
}

/// 창 입력 큐의 다음 패스를 꺼내 그린다(`WindowInput::take_pass` → 팝업 층 → 패스 닫기).
fn window_frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    input: &mut crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput,
) {
    let events = input.take_pass(state, ctx);
    frame(ctx, state, engine, events);
    state.close_input_pass(ctx);
}

fn workflow_instance(
    state: &crate::state::MainViewState,
) -> crate::adapters::ui::popup::PopupInstanceId {
    state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .next()
        .expect("workflow 목록 팝업")
        .instance
}

/// T-4a3-K3a: Given 상세 화면, When 한 몫에 수식키 없는 Esc 가 오고 그 뒤 Super 를 눌러 그리기 시점에 Super 가 눌려
/// 있으면, Then 창이 넘긴 그 Esc 로 목록으로 돌아가고 팝업은 열려 있다. 일치와 소비 집합이 모두 창이 사건 시점에 정한
/// 표지 값을 쓴다.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_bare_escape_returns_from_the_detail_even_if_super_is_down_at_draw() {
    let (mut state, mut session, ctx) = detail_scene();
    let engine = session.borrow_mut();
    let read = engine.read();
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(
        input.escape(&ctx, &mut state, &read, true),
        "창이 그 Esc 를 넘긴다"
    );
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::SUPER);
    assert!(
        tasty_key_match::super_held(&ctx),
        "그리기 시점에 Super 가 눌려 있다"
    );
    window_frame(&ctx, &mut state, &read, &mut input);
    assert!(
        state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "Super Esc 뒤 팝업은 열려 있다"
    );
    assert_eq!(
        view(&state),
        Some(DrillDownView::List),
        "Super 를 쥔 채 그린 Esc 도 목록으로 돌아간다"
    );
}

/// T-4a3-K3b: Given 상세 화면, When Super 를 누른 채 Esc 를 누르고(창 Esc 가 아니다) 그리기 전에 Super 를 떼면,
/// Then 그리기 시점 값으로는 수식키 없는 Esc 로 보여도 상세에 머물고 팝업은 열려 있다.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_super_escape_does_not_leave_the_detail_after_super_is_released() {
    let (mut state, mut session, ctx) = detail_scene();
    let engine = session.borrow_mut();
    let read = engine.read();
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::SUPER);
    input.hold_super(true);
    assert!(
        !input.escape(&ctx, &mut state, &read, true),
        "창이 처리하지 않는다"
    );
    assert!(input.escape_fed(), "그 사건이 egui 큐에 남았다");
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::empty());
    input.hold_super(false);
    assert!(
        !tasty_key_match::super_held(&ctx),
        "그리기 시점에 Super 가 놓였다"
    );
    window_frame(&ctx, &mut state, &read, &mut input);
    assert!(
        state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "Super Esc 뒤 팝업은 열려 있다(K3b)"
    );
    assert_eq!(
        view(&state),
        Some(DrillDownView::Detail),
        "창 Esc 가 아닌 Super Esc 는 상세에 머문다"
    );
}

/// T-4a3-9: Given 상세 화면, When Esc 로 목록으로 돌아오면, Then 키는 계속 workflow 목록이 받고(포커스 노드), 다음 Esc 에
/// 선언대로 닫힌다.
#[test]
fn the_list_keeps_the_keys_after_escape_leaves_the_detail() {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    use crate::state::focusing::focus_node::FocusNode;
    let (mut state, mut session, ctx) = detail_scene();
    let engine = session.borrow_mut();
    let read = engine.read();
    let iid = workflow_instance(&state);
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(input.escape(&ctx, &mut state, &read, true));
    window_frame(&ctx, &mut state, &read, &mut input);
    assert_eq!(view(&state), Some(DrillDownView::List), "목록으로 돌아간다");
    assert_eq!(
        state.focus_node(&read),
        FocusNode::Popup(PopupNode::Host(iid)),
        "목록이 키를 받는다"
    );
    assert!(input.escape(&ctx, &mut state, &read, true));
    window_frame(&ctx, &mut state, &read, &mut input);
    assert!(
        !state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "둘째 Esc 에 닫힌다"
    );
}

/// T-4a3-14: Given 상세 화면에서 그래프 노드가 선택돼 있고 포인터가 그래프 위에 있을 때, When Shift+Esc 를 누르면
/// (창 Esc 가 아니다), Then 상세에 머물고 그래프 hover 읽기가 선택만 푼다.
#[test]
fn shift_escape_over_the_graph_clears_only_the_selection() {
    use crate::adapters::ui::surface::workflow_graph::model::{
        RunnerBadgeData, WorkflowData, WorkflowGraphData, WorkflowNodeData, WorkflowStatus,
    };
    let (mut state, mut session, ctx) = detail_scene();
    let engine = session.borrow_mut();
    let read = engine.read();
    let node = |id: &str| WorkflowNodeData {
        id: id.to_string(),
        name: id.to_string(),
        status: WorkflowStatus::Running,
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
    };
    let data = WorkflowData {
        workspace_id: 1,
        workflows: Vec::new(),
        current: Some(WorkflowGraphData {
            id: "m:esc".to_string(),
            name: "esc".to_string(),
            nodes: vec![node("only")],
            edges: Vec::new(),
            cycle: None,
            done: 0,
            run: None,
        }),
        runner: RunnerBadgeData::default(),
        target_missing: false,
    };
    let set_graph = |state: &mut crate::state::MainViewState, select: bool| {
        for p in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
            if let PopupPayload::WorkflowList(workflow) = &mut p.payload {
                workflow.open_workspace = Some(1);
                workflow.open_workflow = Some("m:esc".to_string());
                workflow.graph.source.data = Some(data.clone());
                if select {
                    workflow.graph.canvas.selected = Some("only".to_string());
                }
            }
        }
    };
    let selected = |state: &crate::state::MainViewState| {
        state
            .popups
            .instances_of(WORKFLOW_LIST_POPUP_ID)
            .find_map(|p| match &p.payload {
                PopupPayload::WorkflowList(workflow) => {
                    Some(workflow.graph.canvas.selected.clone())
                }
                _ => None,
            })
            .flatten()
    };
    // 첫 그리기가 조회 대상을 정한다(그때 데이터를 비운다). 그 뒤 데이터와 선택을 둔다.
    set_graph(&mut state, false);
    frame(&ctx, &mut state, &read, Vec::new());
    set_graph(&mut state, true);
    let rect = state
        .popups
        .instances_of(WORKFLOW_LIST_POPUP_ID)
        .next()
        .unwrap()
        .popup_rect();
    // 포인터는 back bar 아래 그래프 왼쪽 위에 둔다.
    let over_graph = egui::pos2(rect.left() + 40.0, rect.top() + 110.0);
    frame(
        &ctx,
        &mut state,
        &read,
        vec![egui::Event::PointerMoved(over_graph)],
    );
    assert_eq!(selected(&state), Some("only".to_string()), "선택이 있다");
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(
        !input.escape_with(&ctx, &mut state, &read, true, egui::Modifiers::SHIFT),
        "Shift+Esc 는 창 Esc 가 아니다"
    );
    window_frame(&ctx, &mut state, &read, &mut input);
    assert!(
        state.popups.is_open(WORKFLOW_LIST_POPUP_ID),
        "팝업은 열려 있다"
    );
    assert_eq!(view(&state), Some(DrillDownView::Detail), "상세에 머문다");
    assert_eq!(selected(&state), None, "그래프 선택이 풀린다");
}

/// 포커스 surface 에서 좁아 접힌 뒤 펼친 키 주인 workflow 목록 팝업(목록 화면).
fn expanded_list(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> crate::adapters::ui::popup::PopupInstanceId {
    use crate::adapters::ui::popup::key_input::window_input_test_support::layer_frame;
    crate::i18n::init("en");
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let surface = state.focused_surface_id(engine).expect("포커스 surface");
    let iid = state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(
                WORKFLOW_LIST_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Surface(surface),
            )
            .centered()
            .focused(),
            true,
        )
        .expect("workflow 목록 팝업");
    if let Some(p) = state.popups.instance_mut(iid) {
        p.arrange.fit = crate::adapters::ui::popup::PopupFit::Collapse;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(800.0, 1600.0));
    }
    layer_frame(ctx, state, engine, Vec::new());
    assert!(
        state.popups.instance(iid).unwrap().collapsed(),
        "좁아 접힌다"
    );
    state.popups.expand(iid);
    layer_frame(ctx, state, engine, Vec::new());
    assert!(state.popups.instance(iid).unwrap().expanded(), "펼쳤다");
    iid
}

/// T-4a4-1: Given 펼친 키 주인 workflow 목록 팝업(목록 화면), When Esc 가 오면, Then 닫히지 않고 다시 접힌다.
#[test]
fn escape_folds_the_expanded_list() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        layer_escape, layer_frame,
    };
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let iid = expanded_list(&ctx, &mut state, &read);
    layer_escape(&ctx, &mut state, &read);
    layer_frame(&ctx, &mut state, &read, Vec::new());
    let p = state.popups.instance(iid).unwrap();
    assert!(p.open, "닫히지 않는다");
    assert!(p.collapsed(), "다시 접힌다");
}

/// T-4a4-2: Given 상태 필터가 열린 펼친 키 주인 workflow 목록 팝업, When Esc 가 두 패스에 하나씩 오면, Then 첫 Esc 는
/// 필터만 닫고 팝업은 펼친 채이며, 둘째 Esc 에 다시 접힌다.
#[test]
fn escape_on_an_expanded_list_closes_the_status_filter_first() {
    use crate::adapters::ui::popup::child_popup_ids::child_popup_open;
    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        layer_click, layer_escape, layer_frame, painted_at,
    };
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let iid = expanded_list(&ctx, &mut state, &read);
    let texts = layer_frame(&ctx, &mut state, &read, Vec::new());
    let filter =
        painted_at(&texts, crate::i18n::t("workflow_list.status_any")).expect("상태 필터 버튼");
    layer_click(&ctx, &mut state, &read, filter.center());
    assert!(child_popup_open(&ctx, iid), "상태 필터가 열렸다");
    assert!(state.popups.instance(iid).unwrap().expanded());

    layer_escape(&ctx, &mut state, &read);
    layer_frame(&ctx, &mut state, &read, Vec::new());
    assert!(!child_popup_open(&ctx, iid), "첫 Esc 에 필터가 닫힌다");
    let p = state.popups.instance(iid).unwrap();
    assert!(p.open && p.expanded(), "팝업은 펼친 채다");

    layer_escape(&ctx, &mut state, &read);
    layer_frame(&ctx, &mut state, &read, Vec::new());
    let p = state.popups.instance(iid).unwrap();
    assert!(p.open, "닫히지 않는다");
    assert!(p.collapsed(), "둘째 Esc 에 다시 접힌다");
}
