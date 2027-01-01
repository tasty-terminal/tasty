//! A surface-scoped child graph with a shared child → workflow list → workflow navigation stack.
pub(crate) mod catalog;
mod plot;
mod reconnect;

use crate::adapters::ui::surface::{
    graph_source::GraphSource,
    workflow_graph::{
        self, WorkflowChrome, WorkflowTarget,
        view::{WorkflowGraphView, WorkflowSourceTarget},
    },
};
use crate::i18n::{t, t_fmt};
use crate::runtime::engine::engine_read::EngineRead;
use crate::runtime::workflow_query::summary::RunRow;
use crate::runtime::workflow_query::{HostRef, WorkflowScope};
use tasty_model::WorkflowDirection;

use std::time::{Duration, Instant};
use tasty_ui_widgets::{GraphChromeAction, GraphData, GraphView};

#[derive(Default)]
enum Page {
    #[default]
    Children,
    Workflows(u32),
    Workflow {
        creator: u32,
        host: HostRef,
        id: Option<String>,
        direction: WorkflowDirection,
        view: Box<WorkflowGraphView>,
    },
}
pub struct ChildView {
    pub base: Option<u32>,
    pub full_tree: bool,
    filter: String,
    reconnect: reconnect::Reconnect,
    direction: WorkflowDirection,
    graph: GraphView,
    plot: Option<(u32, bool, Instant, tasty_ui_widgets::ChildGraphPlot)>,
    page: Page,
    workflow_rows: Vec<(HostRef, RunRow)>,
    query: Option<crate::runtime::workflow_query::WorkflowQuery>,
    pub(crate) visible_until: Option<Instant>,
    next_read: Option<Instant>,
}

impl ChildView {
    pub fn new(base: Option<u32>, full_tree: bool) -> Self {
        Self {
            base,
            full_tree,
            direction: WorkflowDirection::LeftRight,
            graph: GraphView::default(),
            plot: None,
            filter: String::new(),
            reconnect: Default::default(),
            page: Page::Children,
            workflow_rows: Vec::new(),
            query: None,
            next_read: None,
            visible_until: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn with_workflow(view: WorkflowGraphView) -> Self {
        Self {
            page: Page::Workflow {
                creator: 1,
                host: HostRef::Local,
                id: None,
                direction: WorkflowDirection::TopDown,
                view: Box::new(view),
            },
            ..Self::new(None, false)
        }
    }

    pub(crate) fn take_reconnect(&mut self) -> Option<crate::intent::Intent> {
        self.reconnect.request.take()
    }
    /// 숨긴 그래프가 읽기 큐의 자리를 계속 잡지 않게 한다. 탐색 위치는 보존한다.
    pub(crate) fn hide(&mut self) {
        self.visible_until = None;
        self.next_read = None;
        self.query = None;
        if let Page::Workflow { view, .. } = &mut self.page {
            view.clear_input_focus();
            view.source.invalidate_poll();
        }
    }

    pub(crate) fn text_input_active(&self) -> bool {
        matches!(&self.page, Page::Workflow { view, .. } if view.text_input_active())
    }

    pub fn takes_escape(&self) -> bool {
        !matches!(self.page, Page::Children) || self.graph.selected.is_some()
    }
    pub fn back(&mut self) {
        match &mut self.page {
            Page::Workflow { view, .. } if view.canvas.selected.is_some() => {
                view.canvas.selected = None
            }
            Page::Workflow { creator, .. } => self.page = Page::Workflows(*creator),
            Page::Workflows(_) => self.page = Page::Children,
            Page::Children => self.graph.selected = None,
        }
    }
    fn poll_workflows(&mut self, engine: &EngineRead<'_>) {
        let source = engine.workflow_source();
        if self.query.as_ref().is_some_and(|q| !source.matches(q)) {
            self.query = None;
            self.workflow_rows.clear();
            self.next_read = None;
        }
        if let Some(result) = self.query.as_mut().and_then(|q| q.poll(source)) {
            self.query = None;
            match result {
                Ok(hosts) => {
                    self.workflow_rows = hosts
                        .into_iter()
                        .flat_map(|(host, read)| read.rows.into_iter().map(move |run| (host, run)))
                        .collect()
                }
                Err(err) => {
                    self.workflow_rows.clear();
                    tracing::warn!("child graph workflow lookup: {err}");
                }
            }
        }
        let now = Instant::now();
        if self.query.is_none() && self.next_read.is_none_or(|until| now >= until) {
            self.query =
                Some(source.request(true, engine.mirror_workspaces(), WorkflowScope::Rows));
            self.next_read = Some(now + Duration::from_millis(500));
        }
    }
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        engine: &EngineRead<'_>,
        can_pick: bool,
        catalog: &catalog::Catalog,
    ) -> Option<workflow_graph::WorkflowAction> {
        let th = crate::theme::theme();
        let depth = match self.page {
            Page::Children => 0.0,
            Page::Workflows(_) => 1.0,
            Page::Workflow { .. } => 2.0,
        };
        let duration = if th.reduced_motion {
            0.0
        } else {
            th.graph_push_motion().to_secs_f32()
        };
        let position = ui.ctx().animate_value_with_time(
            ui.scope_id().with("child_graph_depth"),
            depth,
            duration,
        );
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let motion = egui::vec2(rect.width() * (depth - position).clamp(-1.0, 1.0), 0.0);
        let mut page = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("child_graph_page", depth as u8))
                .max_rect(rect.translate(motion)),
        );
        page.shrink_clip_rect(rect);
        self.draw_page(&mut page, engine, can_pick, catalog)
    }
    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        engine: &EngineRead<'_>,
        can_pick: bool,
        catalog: &catalog::Catalog,
    ) -> Option<workflow_graph::WorkflowAction> {
        if self.visible_until.is_none() && catalog.stale() {
            ui.ctx().request_repaint();
        }
        self.visible_until = Some(Instant::now() + Duration::from_millis(500));
        let th = crate::theme::theme();
        if !catalog.ready() {
            if let Page::Workflow { view, .. } = &mut self.page {
                view.clear_input_focus();
            }
            tasty_ui_widgets::Spinner::new().show(ui, &th);
            return None;
        }
        match &mut self.page {
            Page::Workflow {
                host,
                id,
                direction,
                view,
                creator,
            } => {
                let mut back = false;
                let mut action = None;
                ui.horizontal(|ui| {
                    back = ui.button(t("workflow_list.back")).clicked();
                    if let Some(data) = &view.source.data {
                        action = workflow_graph::chrome::draw_detail_backbar_actions(
                            ui,
                            &th,
                            data,
                            &view.canvas,
                            *direction,
                            workflow_graph::chrome::wrap_backbar(ui, &th, &data.runner),
                        );
                    }
                });
                if back {
                    self.page = Page::Workflows(*creator);
                    return None;
                }
                view.source.poll_if_stale(
                    engine,
                    WorkflowSourceTarget {
                        host: *host,
                        workflow_id: id.as_deref(),
                    },
                );
                return workflow_graph::draw_workflow_graph(
                    ui,
                    WorkflowTarget {
                        workflow_id: id,
                        direction,
                    },
                    view,
                    WorkflowChrome::Popup(action),
                );
            }
            Page::Workflows(creator) => {
                let creator = *creator;
                if ui.button(t("child_graph.back")).clicked() {
                    self.page = Page::Children;
                    return None;
                }
                self.poll_workflows(engine);
                ui.heading(t_fmt(
                    "child_graph.workflow_list_title",
                    &creator.to_string(),
                ));
                for (host, run) in self
                    .workflow_rows
                    .iter()
                    .filter(|(_, run)| run.created_by_surface == Some(creator))
                {
                    if ui.button(run.name()).clicked() {
                        self.page = Page::Workflow {
                            creator,
                            host: *host,
                            id: Some(run.run_id.clone()),
                            direction: WorkflowDirection::TopDown,
                            view: Box::default(),
                        };
                    }
                }
                return None;
            }
            Page::Children => {}
        }
        let resolved = self.base.and_then(|id| {
            if !can_pick {
                return catalog.terminals_by_surface.contains_key(&id).then_some(id);
            }
            let (resolved, restarted) = self.reconnect.resolve(id, catalog, engine);
            if restarted {
                self.graph = GraphView::default();
                self.plot = None;
            }
            resolved
        });
        if resolved.is_some() {
            self.base = resolved;
        }
        let valid = resolved.is_some();
        if can_pick {
            ui.horizontal(|ui| {
                if let Some(sid) = catalog.picker(ui, resolved, &mut self.filter) {
                    self.reconnect.clear();
                    self.base = Some(sid);
                    self.graph = GraphView::default();
                    self.filter.clear();
                }
                ui.checkbox(&mut self.full_tree, t("child_graph.show_full_tree"));
            });
        } else {
            ui.checkbox(&mut self.full_tree, t("child_graph.show_full_tree"));
        }
        if can_pick {
            self.reconnect.status(ui, engine, !valid);
        }
        let Some(base) = self.base.filter(|_| valid) else {
            ui.label(t(if self.base.is_some() {
                "child_graph.empty.base_closed"
            } else {
                "child_graph.base_empty"
            }));
            return None;
        };
        let now = Instant::now();
        if self.plot.as_ref().is_none_or(|(last, full, until, _)| {
            (*last, *full) != (base, self.full_tree) || now >= *until
        }) {
            self.plot = Some((
                base,
                self.full_tree,
                now + Duration::from_millis(500),
                plot::snapshot(catalog.tree(base, self.full_tree), catalog, self.full_tree),
            ));
        }
        let selected = self.graph.selected.clone();
        if selected.is_some() {
            self.poll_workflows(engine);
        } else {
            self.query = None;
        }
        let plot = &self.plot.as_ref().expect("current graph snapshot").3;

        if plot.nodes.len() <= 1
            && plot
                .nodes
                .iter()
                .all(|n| n.kind == tasty_ui_widgets::GraphNodeKind::Regular)
        {
            self.graph.selected = None;
            ui.label(t("child_graph.empty.none"));
            ui.label(t("child_graph.empty.none_hint"));
            return None;
        }
        if self
            .graph
            .selected
            .as_deref()
            .is_some_and(|id| plot.index_of(id).is_none())
        {
            self.graph.selected = None;
        }
        let selected = self.graph.selected.clone();
        let config = workflow_graph::view::layout_config(&th, self.direction);
        let layout = self.graph.layout(Some(plot), &config);
        let size = egui::vec2(config.node_size.0.value(), config.node_size.1.value());
        let bounds = GraphView::node_bounds(&layout, size);
        let labels = tasty_ui_widgets::GraphChromeLabels {
            direction_fixed: true,
            direction: t("child_graph.zoom.direction_fixed"),
            ..workflow_graph::chrome::graph_chrome_labels()
        };
        let mut next_base = None;
        let split = tasty_ui_widgets::graph_with_drawer(
            ui,
            &th,
            selected.as_deref(),
            None,
            |ui, key| {
                let card = &plot.nodes[plot.index_of(key)?];
                if tasty_ui_widgets::drawer_heading(ui, &th, &card.name, t("workflow.detail.close"))
                {
                    return Some(None);
                }
                tasty_ui_widgets::drawer_body(ui, &th, |ui| {
                    for (key, value) in [
                        (
                            "surface_id",
                            card.remote_id.or(card.surface).map(|v| v.to_string()),
                        ),
                        ("workspace", card.workspace.clone()),
                        ("attach_profile", card.profile.clone()),
                        (
                            "external_key",
                            (card.kind == tasty_ui_widgets::GraphNodeKind::External)
                                .then(|| card.name.clone()),
                        ),
                        ("role", card.role.clone()),
                        ("cwd", card.cwd.clone()),
                        (
                            "evidence",
                            (!card.evidence.is_empty()).then(|| card.evidence.clone()),
                        ),
                        (
                            "last_report",
                            card.last_report.map(workflow_graph::model::format_clock),
                        ),
                    ] {
                        if let Some(value) = value {
                            tasty_ui_widgets::drawer_row(
                                ui,
                                &th,
                                t(&format!("child_graph.drawer.{key}")),
                                &value,
                            );
                        }
                    }
                    if card.kind == tasty_ui_widgets::GraphNodeKind::Gap {
                        ui.label(t(&format!("child_graph.gap.{}_note", card.state)));
                    } else if card.remote_id.is_some() && card.surface.is_none() {
                        ui.label(t("child_graph.drawer.read_only_note"));
                    }
                    let sid = card.surface?;
                    if !card.base
                        && can_pick
                        && ui.button(t("child_graph.drawer.set_base")).clicked()
                    {
                        next_base = Some(sid);
                        return None;
                    }
                    let count = self
                        .workflow_rows
                        .iter()
                        .filter(|(_, run)| run.created_by_surface == Some(sid))
                        .count();
                    let label = if count > 1 {
                        t_fmt("child_graph.drawer.view_workflows", &count.to_string())
                    } else {
                        t("child_graph.drawer.view_workflow").into()
                    };
                    (count > 0 && ui.button(label).clicked()).then_some(Some(sid))
                })
                .flatten()
            },
            |ui, full_width| {
                tasty_ui_widgets::draw_graph_canvas(
                    ui,
                    &th,
                    &mut self.graph,
                    plot,
                    &tasty_ui_widgets::ChildGraphPainter,
                    &tasty_ui_widgets::GraphCanvasProps {
                        navigation: None,
                        full_width,
                        canvas_bg: th.workflow_canvas_bg().to_egui(),
                        layout: &layout,
                        orientation: config.orientation,
                        node_size: size,
                        own_zoom_cluster: true,
                        labels: &labels,
                    },
                )
            },
        );
        if let Some(sid) = next_base {
            self.base = Some(sid);
            self.reconnect.clear();
            self.graph = GraphView::default();
            return None;
        }
        match split.drawer.flatten() {
            Some(Some(sid)) => self.page = Page::Workflows(sid),
            Some(None) => self.graph.selected = None,
            None => {}
        }
        match split.canvas {
            Some(GraphChromeAction::Zoom(step)) => self.graph.zoom_by(step, split.viewport / 2.0),
            Some(GraphChromeAction::Fit) => {
                self.graph
                    .fit_nodes(bounds, split.viewport, th.workflow_canvas_padding())
            }
            Some(GraphChromeAction::ToggleDirection) => self.direction = self.direction.toggled(),
            None => {}
        }
        None
    }
}

#[cfg(test)]
mod visibility_tests {
    use super::*;

    #[test]
    fn hiding_cancels_the_read_and_reopening_can_refresh_immediately() {
        let (_, engine) = crate::state::tests::test_state();
        let mut graph = ChildView::new(Some(77), true);
        graph.visible_until = Some(Instant::now());
        graph.poll_workflows(&engine.read());
        let take = || {
            engine
                .runtime
                .workflow_reads
                .take(engine.journal_binding.as_ref())
        };
        let first = take().unwrap();
        graph.poll_workflows(&engine.read());
        assert!(take().is_none());
        assert!(first.is_live());
        graph.hide();
        assert!(!first.is_live());
        assert!(graph.visible_until.is_none() && graph.next_read.is_none());
        assert_eq!(graph.base, Some(77));
        graph.poll_workflows(&engine.read());
        let second = take().unwrap();
        assert!(second.is_live());
        drop(graph);
        assert!(!second.is_live());
    }
}
