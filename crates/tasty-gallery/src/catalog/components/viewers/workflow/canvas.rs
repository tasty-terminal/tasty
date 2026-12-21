//! 본체와 같은 공통 그래프 캔버스(`tasty_ui_widgets::draw_graph_canvas`)에 표본 그래프를 넣는 workflow 예제.
use tasty_dag_layout::{FrameEdgeTarget, GraphLayout, Orientation};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    EdgeInk, GraphCanvasProps, GraphChromeAction, GraphChromeLabels, GraphFrameVisual,
    GraphNodeVisual, GraphPainter, GraphView, draw_graph_canvas, paint_workflow_card,
};

use super::chrome;
use super::node;
use super::{Graph, Node, Plot, PlotEdge};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::t;

/// 표본 그래프의 카드·간선 잉크. 본체 workflow painter의 규칙을 표본 상태로 다시 쓴 것이다.
pub struct SamplePainter<'a> {
    /// 실행의 job 층. 틀과 job 선이 읽는다.
    pub run: Option<&'a super::run::Run>,
}

impl GraphPainter<Plot<'_>> for SamplePainter<'_> {
    fn dimmed_nodes(&self, plot: &Plot<'_>) -> Vec<bool> {
        plot.graph.nodes.iter().map(|n| n.status.is_dim()).collect()
    }

    fn edge_dimmed(&self, plot: &Plot<'_>, edge: &PlotEdge) -> bool {
        plot.graph.edge_is_dim(edge.from, edge.to)
    }

    fn edge_ink(&self, theme: &Theme, edge: &PlotEdge, dim: bool, highlight: bool) -> EdgeInk {
        let color = if highlight {
            theme.workflow_edge_highlight()
        } else if dim {
            theme.workflow_edge_dim()
        } else {
            edge.rel.color(theme)
        };
        EdgeInk {
            color: color.to_egui(),
            width: theme.workflow_edge_width(),
            dash: edge.rel.dash(),
        }
    }

    fn paint_node(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        theme: &Theme,
        rect: egui::Rect,
        n: &Node,
        vis: &GraphNodeVisual,
    ) {
        node::with_card(n, |card| {
            paint_workflow_card(ui, painter, theme, rect, card, vis)
        });
    }

    fn hover_text(&self, n: &Node) -> String {
        n.hover_text()
    }

    fn minimap_color(&self, theme: &Theme, node: &Node) -> egui::Color32 {
        if node.status.is_dim() {
            theme.workflow_minimap_node_dim().to_egui()
        } else {
            node::with_card(node, |card| {
                tasty_ui_widgets::workflow_card_colors(theme, card.status, card.awaiting)
                    .0
                    .to_egui()
            })
        }
    }

    fn frame_edge_ink(
        &self,
        theme: &Theme,
        plot: &Plot<'_>,
        from: usize,
        to: FrameEdgeTarget,
        highlight: bool,
    ) -> EdgeInk {
        // needs 는 depends_on 모양이고, 결과를 읽는 선은 binding 색에 점이 하나 더 있는 파선이다.
        let (color, dash, dim) = match to {
            FrameEdgeTarget::Frame(job) => (
                theme.workflow_edge_depends(),
                None,
                self.run.is_some_and(|run| run.needs_blocked(from, job)),
            ),
            FrameEdgeTarget::Node(node) => (
                theme.workflow_edge_from_job(),
                Some(super::run::FROM_JOB_DASH),
                plot.graph
                    .nodes
                    .get(node)
                    .is_some_and(|n| n.status.is_dim()),
            ),
        };
        let color = if highlight {
            theme.workflow_edge_highlight()
        } else if dim {
            theme.workflow_edge_dim()
        } else {
            color
        };
        EdgeInk {
            color: color.to_egui(),
            width: theme.workflow_edge_width(),
            dash,
        }
    }

    fn paint_frame(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        rect: egui::Rect,
        frame: usize,
        vis: &GraphFrameVisual,
    ) {
        if let Some(job) = self.run.and_then(|run| run.jobs.get(frame)) {
            super::run::paint_frame(painter, theme, rect, job, vis);
        }
    }

    fn frame_hover_text(&self, frame: usize) -> String {
        self.run
            .map(|run| run.hover_text(frame))
            .unwrap_or_default()
    }
}

/// 본체와 같은 번역 키로 만든 캔버스 조작 문구.
pub fn chrome_labels() -> GraphChromeLabels<'static> {
    GraphChromeLabels {
        zoom_in: t("workflow.zoom.in"),
        zoom_out: t("workflow.zoom.out"),
        fit: t("workflow.zoom.fit"),
        direction: t("workflow.zoom.direction"),
        direction_fixed: false,
        lod_compact: t("workflow.lod.compact"),
        lod_block: t("workflow.lod.block"),
    }
}

/// 레이아웃에 넘긴 카드 크기.
pub fn node_size(theme: &Theme) -> egui::Vec2 {
    egui::vec2(
        theme.workflow_node_width().value(),
        theme.workflow_node_height().value(),
    )
}

pub(super) fn apply_action(
    view: &mut GraphView,
    dir: &mut Orientation,
    action: GraphChromeAction,
    layout: &GraphLayout,
    size: egui::Vec2,
    theme: &Theme,
) {
    match action {
        GraphChromeAction::Zoom(steps) => view.zoom_by(steps, size / 2.0),
        GraphChromeAction::Fit => view.fit_nodes(
            GraphView::node_bounds(layout, node_size(theme)),
            size,
            theme.workflow_canvas_padding(),
        ),
        GraphChromeAction::ToggleDirection => {
            *dir = match dir {
                Orientation::TopDown => Orientation::LeftRight,
                Orientation::LeftRight => Orientation::TopDown,
            }
        }
    }
}

/// 캔버스 한 장. `selected` 는 호출자가 소유한 선택 상태다.
// 이유: 본체 surface·팝업이 넘기는 틀 값(줌 버튼 소유·바탕)을 표본마다 인자로 고른다.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    graph: &Graph,
    dir: Orientation,
    selected: &mut Option<String>,
    // 팝업 상세에서는 뒤로 가기 바에 조작 도구가 있으므로 false로 둔다.
    zoom_cluster: bool,
    // 탭 surface는 포커스 바탕을 넘긴다. 워크스페이스 팝업은 surface가 아니라 None이다.
    bed: Option<egui::Color32>,
) {
    let mut layer = canvas_child(ui, rect, &graph.id);
    let key = layer.scope_id().with("view");
    let mut view: GraphView = layer.data(|d| d.get_temp(key)).unwrap_or_default();
    view.selected = selected.clone();
    paint_view(
        &mut layer,
        theme,
        graph,
        dir,
        &mut view,
        zoom_cluster,
        bed,
        LogicalPx(rect.width()),
    );
    *selected = view.selected.clone();
    layer.data_mut(|d| d.insert_temp(key, view));
}

/// `rect` 에 갇힌 캔버스용 Ui.
fn canvas_child(ui: &mut egui::Ui, rect: egui::Rect, salt: &str) -> egui::Ui {
    let mut layer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("workflow_canvas", salt))
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    layer.shrink_clip_rect(rect);
    layer
}

/// 남은 자리 전체에 공통 캔버스를 그린다. 뷰 상태는 호출자가 정한다.
#[expect(
    clippy::too_many_arguments,
    reason = "the gallery supplies the drawing frame and graph state separately"
)]
fn paint_view(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &Graph,
    dir: Orientation,
    view: &mut GraphView,
    zoom_cluster: bool,
    bed: Option<egui::Color32>,
    full_width: LogicalPx,
) {
    let rect = ui.available_rect_before_wrap();
    let dir_key = ui
        .scope_id()
        .with(("orientation", dir == Orientation::TopDown));
    let mut dir = ui.data(|d| d.get_temp(dir_key)).unwrap_or(dir);
    let plot = Plot::new(graph);
    let layout = view.layout(Some(&plot), &super::layout_config(theme, dir));
    let labels = chrome_labels();
    let painter = SamplePainter {
        run: graph.run.as_ref(),
    };
    let props = GraphCanvasProps {
        full_width,
        canvas_bg: bed.unwrap_or_else(|| theme.workflow_canvas_bg().to_egui()),
        layout: &layout,
        orientation: dir,
        node_size: node_size(theme),
        own_zoom_cluster: zoom_cluster,
        labels: &labels,
    };
    if let Some(action) = draw_graph_canvas(ui, theme, view, &plot, &painter, &props) {
        apply_action(
            view,
            &mut dir,
            action,
            &layout,
            egui::vec2(full_width.value(), rect.height()),
            theme,
        );
        ui.data_mut(|d| d.insert_temp(dir_key, dir));
    }
    if let Some(cycle) = &graph.cycle {
        chrome::paint_cycle_banner(ui, theme, rect, cycle);
    }
}

/// Gallery surfaces and popup graph steps share the application's drawer layout.
pub(super) fn draw_with_details(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &Graph,
    view: &mut GraphView,
    cluster: bool,
    bed: Option<egui::Color32>,
    dir: Orientation,
) {
    let selected = view.selected.clone();
    let frame = tasty_ui_widgets::graph_with_drawer(
        ui,
        theme,
        selected.as_deref(),
        |ui, id| {
            let title = graph
                .node(id)
                .map(|n| n.name.as_str())
                .or_else(|| super::run::job_of_key(graph, id).map(|j| j.name.as_str()))?;
            if tasty_ui_widgets::drawer_heading(ui, theme, title, t("workflow.detail.close")) {
                return Some(None);
            }
            tasty_ui_widgets::drawer_body(ui, theme, |ui| {
                super::detail::draw_any_body(ui, theme, graph, id)
            })
            .flatten()
            .map(Some)
        },
        |ui, width| paint_view(ui, theme, graph, dir, view, cluster, bed, width),
    );
    if let Some(selection) = frame.drawer.flatten() {
        view.selected = selection;
    }
}

/// 상태별 표본 한 칸의 뷰. `zoom` 이 있으면 자동 맞춤 대신 그 배율로 고정한다.
fn specimen_view(
    graph: &Graph,
    dir: Orientation,
    viewport: egui::Vec2,
    zoom: Option<f32>,
    selected: Option<&str>,
    theme: &Theme,
) -> GraphView {
    let mut view = GraphView::default();
    view.selected = selected.map(str::to_owned);
    if let Some(z) = zoom {
        // 같은 키로 맞춤을 먼저 소비해 캔버스가 배율을 덮어쓰지 않게 한다.
        if view.take_fit(&graph.id, dir, viewport) {
            let pad = theme.workflow_canvas_padding().value();
            view.zoom = z;
            view.offset = egui::vec2(pad, pad);
        }
    }
    view
}

/// 상태 표본 한 칸 — 캡션 아래에 공통 그래프 뷰 한 장. 선택이 있으면 상세 Drawer 를 붙인다.
fn state_tile(
    ui: &mut egui::Ui,
    theme: &Theme,
    caption: &str,
    graph: &Graph,
    size: egui::Vec2,
    zoom: Option<f32>,
    selected: Option<&str>,
) {
    spec::cluster(ui, theme, caption, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let mut tile = canvas_child(ui, rect, caption);
        let dir = if graph.id == "small" {
            Orientation::LeftRight
        } else {
            Orientation::TopDown
        };
        let key = tile.scope_id().with("specimen_view");
        let mut view = tile
            .data(|d| d.get_temp(key))
            .unwrap_or_else(|| specimen_view(graph, dir, rect.size(), zoom, selected, theme));
        draw_with_details(&mut tile, theme, graph, &mut view, true, None, dir);
        tile.data_mut(|d| d.insert_temp(key, view));
    });
}

/// `graph-view` 섹션 Spec — 공통 그래프 뷰의 상태별 모습.
pub fn draw_states(ui: &mut egui::Ui, theme: &Theme) {
    let large = super::dense_workflow();
    let mut small = super::build_workflow();
    small.id = "small".into();
    small.nodes.truncate(3);
    let mut empty = super::build_workflow();
    empty.id = "empty".into();
    empty.nodes.clear();
    let wide = theme.workflow_popup_width().value();
    let h = theme.measure_sm.value();
    let narrow = super::surface::NARROW_STAGE_WIDTH.value();

    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let tile = egui::vec2(narrow, h);
        state_tile(ui, theme, "empty", &empty, tile, None, None);
        state_tile(ui, theme, "small graph", &small, tile, None, None);
        state_tile(
            ui,
            theme,
            "large graph",
            &large,
            egui::vec2(wide, h),
            None,
            None,
        );
        for (caption, zoom) in [
            ("lod full 100%", 1.0),
            ("lod compact 50%", 0.5),
            ("lod block 30%", 0.3),
        ] {
            state_tile(ui, theme, caption, &small, tile, Some(zoom), None);
        }
    });
    spec::note(
        ui,
        theme,
        "The host workflow surface, the workflow popup and these specimens all draw through the shared graph \
         view in tasty-ui-widgets. Only the data source, card content and drawer body differ.",
    );
}

pub fn draw_overlay(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::build_workflow();
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let size = egui::vec2(ui.available_width(), theme.measure_sm.value());
        state_tile(
            ui,
            theme,
            "Select a task to inspect it",
            &graph,
            size,
            None,
            Some("unit"),
        );
    });
}

pub fn draw_narrow(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::build_workflow();
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let (min_w, min_h) = tasty_ui_widgets::GRAPH_POPUP_MINIMUM;
        for (label, width, height) in [
            ("Popup minimum", min_w, min_h),
            (
                "Drawer breakpoint",
                theme.graph_drawer_cover_below(),
                theme.measure_sm,
            ),
            ("Popup", theme.workflow_popup_width(), theme.measure_sm),
        ] {
            state_tile(
                ui,
                theme,
                label,
                &graph,
                egui::vec2(width.value(), height.value()),
                None,
                Some("unit"),
            );
        }
    });
}

/// Tight 예제 영역에 지정한 높이로 캔버스를 그린다.
pub fn stage(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, dir: Orientation, height: f32) {
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let key = ui.scope_id().with(("workflow_sel", &graph.id));
        let mut sel: Option<String> = ui.data(|d| d.get_temp(key)).unwrap_or(None);
        paint(ui, theme, rect, graph, dir, &mut sel, true, None);
        ui.data_mut(|d| d.insert_temp(key, sel));
    });
}

/// 캔버스 무대의 표준 높이 — 시안 460.
fn tall(theme: &Theme) -> f32 {
    theme.workflow_popup_height().value()
}

/// `canvas` 섹션 Spec — 읽기 전용 관찰 캔버스.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::build_workflow();
    stage(ui, theme, &graph, Orientation::TopDown, tall(theme));
    spec::meta(
        ui,
        theme,
        &[
            ("node box", "168 × 48 (fixed at every zoom)"),
            ("layer gap", "32 along flow · 24 across"),
            ("zoom", "20% – 150%, 10% steps"),
            ("fit", "auto on open, capped at 100%"),
            ("background", "dot grid · 16px"),
            ("poll", "0.5s — colour only, never re-layout"),
        ],
        &[
            TokenChip::new(
                "workflow-canvas-bg",
                "canvas bed",
                theme.workflow_canvas_bg().to_egui(),
            ),
            TokenChip::new(
                "workflow-canvas-dot",
                "grid mark",
                theme.workflow_canvas_dot().to_egui(),
            ),
            TokenChip::without_color("workflow-layer-gap", "32 flow depth"),
            TokenChip::without_color("workflow-sibling-gap", "24 across"),
            TokenChip::without_color("workflow-edge-corner-radius", "elbow"),
        ],
    );
    spec::note(
        ui,
        theme,
        "Position stability is the contract that makes a 0.5s poll survivable: layout is computed \
         from ids + dependency edges only — never from status, duration or counts — so a task \
         turning running → succeeded repaints one card and moves nothing.",
    );
    spec::dont(
        ui,
        theme,
        "Never add a connect handle, a port dot, or a drag-to-move affordance. Anything that looks \
         editable promises an edit the host cannot honour — workflows are built by agents over CLI/IPC.",
    );
}

/// LOD Spec 안에 들어가는 55 노드 무대.
pub fn dense_stage(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::dense_workflow();
    stage(
        ui,
        theme,
        &graph,
        Orientation::TopDown,
        theme.measure_sm.value(),
    );
}

/// 사이클 Spec 안에 들어가는 무대 — 배너가 떠도 그래프는 계속 그린다.
pub fn cycle_stage(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::cycle_workflow();
    stage(
        ui,
        theme,
        &graph,
        Orientation::TopDown,
        theme.measure_sm.value(),
    );
}
