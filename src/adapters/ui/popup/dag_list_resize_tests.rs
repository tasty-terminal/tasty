//! 작업 DAG 팝업의 크기 조절. 목록과 상세에서 테두리를 끌면 팝업 사각형이 포인터를 따라가고, 크기는 같은
//! 인스턴스 안에서 이어지며 다시 열면 기본 크기다. 판정은 `debug.host_popup.list`가 읽는 것과 같은 팝업 사각형이다.

use super::{DAG_LIST_POPUP_ID, DagListState, DrillDownView, back_to_list};
use crate::adapters::ui::popup::{PopupPayload, defs};
use crate::adapters::ui::surface::dag_graph::model::{
    DagData, DagEdgeData, DagGraphData, DagNodeData, DagRelation, DagStatus, RunnerBadgeData,
};
use crate::model::popup_kind::PopupScope;

const SCREEN: egui::Vec2 = egui::vec2(1600.0, 900.0);

fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) -> crate::adapters::ui::LayoutContext {
    let term = crate::model::PhysicalRect {
        x: crate::model::PhysicalPx(0.0),
        y: crate::model::PhysicalPx(0.0),
        width: crate::model::PhysicalPx(SCREEN.x),
        height: crate::model::PhysicalPx(SCREEN.y),
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let mut draw_ctx = None;
    drop(ctx.run(raw, |ctx| {
        draw_ctx = Some(crate::adapters::ui::draw_popups(
            ctx,
            state,
            engine,
            &[],
            term,
            1.0,
        ));
    }));
    draw_ctx.expect("drawn")
}

fn node(id: &str) -> DagNodeData {
    DagNodeData {
        id: id.to_string(),
        name: id.to_string(),
        status: DagStatus::Succeeded,
        command_kind: "agent",
        on_failure_kind: "abort",
        command_text: String::new(),
        started_at: None,
        finished_at: None,
        exit_code: None,
        error_tail: None,
        output_tail: None,
        incoming: Vec::new(),
        skip: None,
        phase: None,
        unknown_reason: None,
    }
}

/// 그래프를 그리는 상세 화면. 워크스페이스를 정하지 않아 조회가 넣은 그래프를 지우지 않는다.
fn detail_payload() -> PopupPayload {
    let mut down = node("downstream");
    down.incoming = vec![(0, DagRelation::DependsOn)];
    let mut dag = DagListState {
        view: DrillDownView::Detail,
        open_dag: Some("d:resize".to_string()),
        ..Default::default()
    };
    dag.graph.source.data = Some(DagData {
        workspace_id: 1,
        dags: Vec::new(),
        current: Some(DagGraphData {
            id: "d:resize".to_string(),
            name: "resize".to_string(),
            nodes: vec![node("upstream"), down],
            edges: vec![DagEdgeData {
                from: 0,
                to: 1,
                relation: DagRelation::DependsOn,
                selection: None,
            }],
            cycle: None,
            done: 2,
        }),
        runner: RunnerBadgeData::default(),
        target_missing: false,
    });
    PopupPayload::DagList(Box::new(dag))
}

fn dag(state: &crate::state::MainViewState) -> &DagListState {
    state
        .popups
        .instances_of(DAG_LIST_POPUP_ID)
        .find_map(|p| match &p.payload {
            PopupPayload::DagList(dag) => Some(&**dag),
            _ => None,
        })
        .expect("DAG 목록 팝업 데이터")
}

fn popup_rect(state: &crate::state::MainViewState) -> egui::Rect {
    state
        .popups
        .instances_of(DAG_LIST_POPUP_ID)
        .next()
        .expect("DAG 목록 팝업")
        .popup_rect()
}

fn set_payload(state: &mut crate::state::MainViewState, payload: impl Fn() -> PopupPayload) {
    for p in state.popups.entries_of_mut(DAG_LIST_POPUP_ID) {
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
    engine: &crate::runtime::engine_read::EngineRead<'_>,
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
        .open_at_focused(DAG_LIST_POPUP_ID, scope, egui::pos2(100.0, 100.0));
    state
        .popups
        .instances_of(DAG_LIST_POPUP_ID)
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
    let ctx = egui::Context::default();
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
            before.max + egui::vec2(60.0, 40.0),
            "안쪽 {inset}px 모서리를 끌어 크기가 바뀌어야 한다"
        );
    }
    assert_eq!(dag(&state).view, DrillDownView::Detail);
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
    let ctx = egui::Context::default();
    frame(&ctx, &mut state, &read, Vec::new());
    let default_rect = popup_rect(&state);
    set_payload(&mut state, detail_payload);
    frame(&ctx, &mut state, &read, Vec::new());
    drag(
        &ctx,
        &mut state,
        &read,
        default_rect.max - egui::vec2(2.0, 2.0),
        egui::vec2(80.0, 50.0),
    );
    let grown = popup_rect(&state);
    assert_eq!(grown.size(), default_rect.size() + egui::vec2(80.0, 50.0));

    for p in state.popups.entries_of_mut(DAG_LIST_POPUP_ID) {
        if let PopupPayload::DagList(dag) = &mut p.payload {
            back_to_list(dag);
        }
    }
    frame(&ctx, &mut state, &read, Vec::new());
    frame(&ctx, &mut state, &read, Vec::new());
    assert_eq!(dag(&state).view, DrillDownView::List);
    assert_eq!(popup_rect(&state), grown, "목록으로 돌아가도 크기가 같다");

    drag(
        &ctx,
        &mut state,
        &read,
        grown.max - egui::vec2(2.0, 2.0),
        egui::vec2(-30.0, -20.0),
    );
    assert_eq!(
        popup_rect(&state).size(),
        grown.size() - egui::vec2(30.0, 20.0),
        "목록 모서리를 끌어 줄인다"
    );

    state.popups.close(DAG_LIST_POPUP_ID);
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
    let ctx = egui::Context::default();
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
