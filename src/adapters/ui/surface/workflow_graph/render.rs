//! 최상위 조립 — 헤더 + 공통 그래프 캔버스 + 상세.
//!
//! 상세는 넓은 화면에서 우측 고정폭 패널, 좁은 화면에서 하단 시트다. 자리는 공통
//! 그래프 뷰가 나누고 **콘텐츠는 어느 쪽이든 [`super::detail::draw_detail`] 하나**다.

use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    GraphCanvasProps, GraphData as _, GraphFrame, draw_graph_canvas, graph_with_drawer,
};

use super::canvas::WorkflowPainter;
use super::chrome::{self, ChromeAction, graph_chrome_labels};
use super::detail::{DetailAction, draw_detail, draw_job_detail};
use super::view::{WorkflowGraphView, WorkflowTarget, layout_config};
use crate::adapters::ui::surface::graph_source::GraphSource as _;

/// workflow 그래프를 담는 틀. surface는 자체 헤더·줌 버튼을 그리고 팝업은 back bar의 버튼 동작을 넘긴다.
pub type WorkflowChrome = GraphFrame<ChromeAction>;

pub enum WorkflowAction {
    OpenSession(u32),
    Answer(Box<crate::intent::Intent>),
}

/// 공용 그래프 렌더링. 상세는 캔버스 오른쪽에서 겹쳐 열린다.
/// 호출부가 세션을 열거나 답변 요청을 보낼 수 있도록 상세에서 나온 조작을 돌려준다.
pub fn draw_workflow_graph(
    ui: &mut egui::Ui,
    target: WorkflowTarget<'_>,
    view: &mut WorkflowGraphView,
    frame: WorkflowChrome,
) -> Option<WorkflowAction> {
    view.clear_input_focus();
    if view.answers.poll() {
        view.source.invalidate_poll();
        ui.ctx().request_repaint();
    }
    let remote = view.source.remote();
    let th = crate::theme::theme();
    let theme = &th;
    ui.set_min_size(ui.available_size());
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let canvas_bg = frame.canvas_bg(theme);
    let own_zoom_cluster = frame.owns_zoom_cluster();
    if matches!(frame, GraphFrame::Surface { .. })
        && view.canvas.selected.is_some()
        && crate::adapters::ui::popup::key_input::body_keys::take_graph_escape(ui)
    {
        view.canvas.selected = None;
    }

    let Some(data) = view.source.data.clone() else {
        ui.painter().rect_filled(ui.max_rect(), 0.0, canvas_bg);
        if let Some(err) = &view.source.error {
            ui.label(err);
        }
        return None;
    };

    let surface_width = ui.available_width();
    let now = now_ms();

    let chrome_action = match frame {
        GraphFrame::Surface { .. } => chrome::draw_header(ui, theme, &data, surface_width),
        GraphFrame::Popup(pending) => pending,
    };

    if chrome::is_empty(data.current.as_ref()) {
        chrome::draw_empty(ui, theme, canvas_bg, &data, target.workflow_id.as_deref());
        apply_chrome(
            target,
            view,
            chrome_action,
            egui::Rect::NOTHING,
            egui::Vec2::ZERO,
            theme,
        );
        return None;
    }
    let graph = data
        .current
        .as_ref()
        .expect("non-empty graph checked above");

    let cfg = layout_config(theme, *target.direction);
    let layout = view.canvas.layout(Some(graph), &cfg);
    let bounds = tasty_ui_widgets::GraphView::node_bounds(
        &layout,
        egui::vec2(cfg.node_size.0.value(), cfg.node_size.1.value()),
    );

    // 선택은 노드이거나 job 틀이다. 둘 다 아니면(사라진 id) 상세를 열지 않는다.
    let selected = view
        .canvas
        .selected
        .clone()
        .filter(|id| graph.index_of(id).is_some() || graph.frame_index_of(id).is_some());

    let labels = graph_chrome_labels();
    let painter = WorkflowPainter::new(graph, now);
    let props = GraphCanvasProps {
        navigation: None,
        canvas_bg,
        full_width: LogicalPx(surface_width),
        layout: &layout,
        orientation: cfg.orientation,
        node_size: egui::vec2(cfg.node_size.0.value(), cfg.node_size.1.value()),
        own_zoom_cluster,
        labels: &labels,
    };
    let canvas_view = &mut view.canvas;
    let split = graph_with_drawer(
        ui,
        theme,
        selected.as_deref(),
        None,
        |ui, key| match (graph.index_of(key), graph.frame_index_of(key)) {
            (Some(i), _) => {
                let (action, focused) = draw_detail(
                    ui,
                    theme,
                    graph,
                    &graph.nodes[i],
                    now,
                    &mut view.answers,
                    remote,
                );
                view.answer_focused = focused;
                action
            }
            (None, Some(j)) => graph
                .run
                .jobs
                .get(j)
                .and_then(|job| draw_job_detail(ui, theme, graph, &graph.run, job)),
            _ => None,
        },
        |ui, full_width| {
            draw_graph_canvas(
                ui,
                theme,
                canvas_view,
                graph,
                &painter,
                &GraphCanvasProps {
                    full_width,
                    ..props
                },
            )
        },
    );
    let viewport = split.viewport;
    let canvas_action = split.canvas.map(ChromeAction::from);

    let mut result = None;
    match split.drawer.flatten() {
        Some(DetailAction::Select(id)) => view.canvas.selected = Some(id),
        Some(DetailAction::Close) => view.canvas.selected = None,
        Some(DetailAction::OpenSession(surface)) => {
            result = Some(WorkflowAction::OpenSession(surface))
        }
        Some(DetailAction::Answer(task)) => {
            result = view
                .answers
                .send(task, selected?)
                .map(|intent| WorkflowAction::Answer(Box::new(intent)));
            ui.ctx().request_repaint();
        }
        None => {}
    }
    apply_chrome(
        target,
        view,
        canvas_action.or(chrome_action),
        bounds,
        viewport,
        theme,
    );
    result
}

fn apply_chrome(
    target: WorkflowTarget<'_>,
    view: &mut WorkflowGraphView,
    action: Option<ChromeAction>,
    bounds: egui::Rect,
    viewport: egui::Vec2,
    theme: &tasty_type_appearance::theme::Theme,
) {
    match action {
        Some(ChromeAction::SelectWorkflow(id)) => {
            // 사용자가 고른 workflow로 대상을 고정하고 다음 프레임에 즉시 조회한다.
            *target.workflow_id = Some(id);
            view.canvas.selected = None;
            view.source.invalidate_poll();
        }
        Some(ChromeAction::ToggleDirection) => {
            // 방향이 바뀌어도 선택은 유지하고 자동 맞춤은 다음 프레임에 다시 계산한다.
            *target.direction = target.direction.toggled();
        }
        Some(ChromeAction::Fit) => {
            view.canvas
                .fit_nodes(bounds, viewport, theme.workflow_canvas_padding());
        }
        Some(ChromeAction::Zoom(steps)) => {
            view.canvas.zoom_by(steps, viewport / 2.0);
        }
        Some(ChromeAction::Refresh) => {
            view.source.invalidate_poll();
        }
        None => {}
    }
}

fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map(|value| value as u64)
        .unwrap_or(0)
}
