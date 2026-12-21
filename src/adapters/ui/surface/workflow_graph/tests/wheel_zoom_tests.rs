//! 캔버스 위 Ctrl(macOS Cmd)+휠이 그린 카드의 크기를 포인터 기준으로 바꾸는지 headless egui로 확인한다.
//! 판정은 그린 노드 이름 글자의 위치와 크기다. 휠 조작 표는 docs/surfaces/workflow-graph/screens/graph.md에 있다.

use egui::{Event, Modifiers, MouseWheelUnit, Pos2, RawInput, Rect, vec2};
use tasty_model::WorkflowDirection;
use tasty_ui_widgets::{GRAPH_ZOOM_MAX, GRAPH_ZOOM_STEP};

use super::model::{
    RunnerBadgeData, WorkflowData, WorkflowEdgeData, WorkflowGraphData, WorkflowNodeData,
    WorkflowRelation, WorkflowStatus,
};
use super::view::WorkflowGraphView;
use super::{WorkflowChrome, WorkflowTarget, draw_workflow_graph};

const NAMES: [&str; 2] = ["upstream", "downstream"];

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

/// `upstream` → `downstream` 두 노드.
fn two_node_view() -> WorkflowGraphView {
    let mut down = node(NAMES[1]);
    down.incoming = vec![(0, WorkflowRelation::DependsOn)];
    let graph = WorkflowGraphData {
        id: "m:wheel".to_string(),
        name: "wheel".to_string(),
        nodes: vec![node(NAMES[0]), down],
        edges: vec![WorkflowEdgeData {
            from: 0,
            to: 1,
            relation: WorkflowRelation::DependsOn,
            selection: None,
        }],
        cycle: None,
        done: 2,
        run: None,
    };
    let mut view = WorkflowGraphView::default();
    view.source.data = Some(WorkflowData {
        workspace_id: 1,
        workflows: Vec::new(),
        current: Some(graph),
        runner: RunnerBadgeData::default(),
        target_missing: false,
    });
    view
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::default()
    }
}

fn wheel(unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) -> Event {
    Event::MouseWheel {
        unit,
        delta: vec2(0.0, dy),
        modifiers,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }
}

/// 한 프레임을 그리고 그려진 노드 이름 글자의 사각형을 [`NAMES`] 순서로 돌려준다.
/// 이 장면에는 상세가 없으므로 이름 글자는 카드에만 있다.
fn frame(
    ctx: &egui::Context,
    view: &mut WorkflowGraphView,
    pointer: Pos2,
    modifiers: Modifiers,
    events: Vec<Event>,
) -> Vec<Rect> {
    let mut workflow_id = None;
    let mut direction = WorkflowDirection::LeftRight;
    let mut all = vec![Event::PointerMoved(pointer)];
    all.extend(events);
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
        focused: true,
        events: {
            let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
            with_modifiers.extend(all);
            with_modifiers
        },
        ..Default::default()
    };
    let mut out = ctx.run_pass(raw, |c| {
        c.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    let target = WorkflowTarget {
                        workflow_id: &mut workflow_id,
                        direction: &mut direction,
                    };
                    draw_workflow_graph(
                        ui,
                        target,
                        view,
                        WorkflowChrome::Surface { bed_focused: true },
                    );
                })
        });
    });
    out.textures_delta.clear();
    let texts: Vec<(String, Rect)> = out
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    NAMES
        .iter()
        .map(|name| {
            texts
                .iter()
                .find(|(t, _)| t == name)
                .unwrap_or_else(|| panic!("{name:?} 가 그려지지 않았다: {texts:?}"))
                .1
        })
        .collect()
}

/// 자동 맞춤을 끝내고 배율을 100%(줌 단계 격자 위)로 둔 장면과 첫 카드 이름 글자 안쪽의 포인터 위치.
fn settled(ctx: &egui::Context, view: &mut WorkflowGraphView) -> (Pos2, Vec<Rect>) {
    let rest = Pos2::new(5.0, 790.0);
    frame(ctx, view, rest, Modifiers::NONE, Vec::new());
    view.canvas.zoom = 1.0;
    let names = frame(ctx, view, rest, Modifiers::NONE, Vec::new());
    let at = names[0].min + vec2(2.0, 2.0);
    let names = frame(ctx, view, at, Modifiers::NONE, Vec::new());
    (at, names)
}

/// 이름 글자들이 `anchor`를 중심으로 `k`배 된 자리에 있는지. 글자 배치의 반올림을 1.5px까지 허용한다.
fn assert_scaled_about(before: &[Rect], after: &[Rect], anchor: Pos2, k: f32, what: &str) {
    for (b, a) in before.iter().zip(after) {
        let want = anchor + (b.min - anchor) * k;
        assert!(
            (a.min - want).length() <= 1.5,
            "{what}: 글자 {b:?} 가 포인터 {anchor:?} 기준 {k}배 자리 {want:?} 가 아니라 {a:?} 에 그려졌다"
        );
    }
}

/// macOS에서 egui-winit이 Cmd를 넣는 꼴. Ctrl은 눌리지 않았다.
fn mac_cmd() -> Modifiers {
    Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::default()
    }
}

/// Given 자동 맞춤된 그래프, When macOS 꼴 수정자(Cmd, Ctrl 아님)로 휠을 위로 한 노치 돌리면, Then Ctrl+휠과
/// 같이 그래프가 포인터 기준으로 한 단계 커진다.
#[test]
fn a_cmd_wheel_notch_on_macos_zooms_one_step() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = two_node_view();
    let (at, start) = settled(&ctx, &mut view);
    let zoomed = frame(
        &ctx,
        &mut view,
        at,
        mac_cmd(),
        vec![wheel(MouseWheelUnit::Line, 1.0, mac_cmd())],
    );
    assert_scaled_about(
        &start,
        &zoomed,
        at,
        1.0 + GRAPH_ZOOM_STEP,
        "Cmd+휠 위 한 노치",
    );
}

/// Given 자동 맞춤된 그래프, When 카드 위에서 Ctrl+휠을 위로 한 노치 돌리면, Then 그래프가 한 단계(10%) 커지고
/// 포인터 밑 지점은 그 자리에 남는다. 입력 없는 뒤 프레임에서는 더 바뀌지 않는다. 아래로 한 노치는 되돌린다.
/// 키를 뗀 일반 휠은 크기를 바꾸지 않고 그래프를 옮긴다.
#[test]
fn one_ctrl_wheel_notch_zooms_one_step_about_the_pointer() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = two_node_view();
    let (at, start) = settled(&ctx, &mut view);
    let k = 1.0 + GRAPH_ZOOM_STEP;
    assert!(k <= GRAPH_ZOOM_MAX, "준비: 상한 아래에서 시작한다");

    let zoomed = frame(
        &ctx,
        &mut view,
        at,
        ctrl(),
        vec![wheel(MouseWheelUnit::Line, 1.0, ctrl())],
    );
    let gap = |r: &[Rect]| (r[1].min - r[0].min).length();
    assert!(
        gap(&zoomed) > gap(&start) * 1.05,
        "Ctrl+휠 위는 그래프를 키운다: 두 카드 이름 사이 {} → {}",
        gap(&start),
        gap(&zoomed)
    );
    assert_scaled_about(&start, &zoomed, at, k, "Ctrl+휠 위 한 노치");

    // egui는 같은 휠을 여러 프레임에 걸친 줌 값으로도 내보낸다. 그 프레임에서 더 바뀌면 안 된다.
    let mut later = zoomed.clone();
    for _ in 0..8 {
        later = frame(&ctx, &mut view, at, ctrl(), Vec::new());
    }
    assert_eq!(
        later, zoomed,
        "입력이 끝난 뒤 프레임에서 배율·위치가 바뀌었다"
    );

    let back = frame(
        &ctx,
        &mut view,
        at,
        ctrl(),
        vec![wheel(MouseWheelUnit::Line, -1.0, ctrl())],
    );
    assert_scaled_about(&start, &back, at, 1.0, "Ctrl+휠 아래 한 노치");
    for _ in 0..8 {
        frame(&ctx, &mut view, at, ctrl(), Vec::new());
    }

    let mut panned = back.clone();
    frame(
        &ctx,
        &mut view,
        at,
        Modifiers::NONE,
        vec![wheel(MouseWheelUnit::Line, -1.0, Modifiers::NONE)],
    );
    for _ in 0..30 {
        panned = frame(&ctx, &mut view, at, Modifiers::NONE, Vec::new());
    }
    assert!(
        (gap(&panned) - gap(&back)).abs() < 0.01,
        "일반 휠이 크기를 바꿨다"
    );
    assert!(
        (panned[0].min.y - back[0].min.y).abs() > 1.0,
        "일반 휠이 그래프를 옮기지 않았다: {:?} → {:?}",
        back[0],
        panned[0]
    );
}

/// Given 한 노치를 잘게 나눠 보내는 고해상도 휠, When 노치에 못 미친 양을 보내면, Then 크기가 그대로이고
/// 모은 양이 한 노치가 되는 이벤트에서 한 단계 커진다.
#[test]
fn a_high_resolution_wheel_zooms_once_per_accumulated_notch() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = two_node_view();
    let (at, start) = settled(&ctx, &mut view);
    let notch = ctx.options(|o| o.input_options.line_scroll_speed);

    for i in 0..3 {
        let seen = frame(
            &ctx,
            &mut view,
            at,
            ctrl(),
            vec![wheel(MouseWheelUnit::Point, notch / 4.0, ctrl())],
        );
        assert_eq!(seen, start, "노치의 {}/4 에서 크기가 바뀌었다", i + 1);
    }
    let seen = frame(
        &ctx,
        &mut view,
        at,
        ctrl(),
        vec![wheel(MouseWheelUnit::Point, notch / 4.0, ctrl())],
    );
    assert_scaled_about(
        &start,
        &seen,
        at,
        1.0 + GRAPH_ZOOM_STEP,
        "모은 양이 한 노치",
    );
}

/// Given 상한 배율, When Ctrl+휠을 위로 더 돌리면, Then 그린 카드의 크기와 위치가 그대로다.
#[test]
fn ctrl_wheel_at_the_zoom_limit_leaves_the_graph_still() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = two_node_view();
    let (at, _) = settled(&ctx, &mut view);
    view.canvas.zoom = GRAPH_ZOOM_MAX;
    let at_max = frame(&ctx, &mut view, at, Modifiers::NONE, Vec::new());

    let after = frame(
        &ctx,
        &mut view,
        at,
        ctrl(),
        vec![wheel(MouseWheelUnit::Line, 1.0, ctrl())],
    );

    assert_eq!(after, at_max, "상한에서 Ctrl+휠이 그래프를 움직였다");
}

/// Given 노드를 골라 오른쪽에 상세가 열린 장면, When 상세 위에서 Ctrl+휠을 돌리면, Then 그린 카드가 그대로다.
#[test]
fn ctrl_wheel_over_the_open_node_detail_does_not_zoom() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = two_node_view();
    view.canvas.selected = Some(NAMES[1].to_string());
    let (_, start) = settled(&ctx, &mut view);
    // 넓은 장면이라 상세는 오른쪽 패널이다. 오른쪽 가장자리 바로 안쪽은 패널 위다.
    let on_detail = Pos2::new(1190.0, 400.0);
    frame(&ctx, &mut view, on_detail, Modifiers::NONE, Vec::new());

    let after = frame(
        &ctx,
        &mut view,
        on_detail,
        ctrl(),
        vec![wheel(MouseWheelUnit::Line, 1.0, ctrl())],
    );

    assert_eq!(after, start, "상세 위 Ctrl+휠이 그래프 배율을 바꿨다");
}
