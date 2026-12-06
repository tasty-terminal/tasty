//! A surface-scoped child graph with a shared child → DAG list → DAG navigation stack.
pub(crate) mod catalog;
mod plot;
mod reconnect;

use crate::adapters::ui::surface::{
    dag_graph::{
        self, DagChrome, DagTarget,
        view::{DagGraphView, DagSourceTarget},
    },
    graph_source::GraphSource,
};
use crate::i18n::{t, t_fmt};
use crate::model::DagDirection;
use crate::runtime::engine_read::EngineRead;

use std::time::{Duration, Instant};
use tasty_ui_widgets::{GraphChromeAction, GraphData, GraphView};

#[derive(Default)]
enum Page {
    #[default]
    Children,
    Dags(u32),
    Dag {
        creator: u32,
        workspace: u32,
        id: Option<String>,
        direction: DagDirection,
        view: Box<DagGraphView>,
    },
}
pub struct ChildView {
    pub base: Option<u32>,
    pub full_tree: bool,
    filter: String,
    reconnect: reconnect::Reconnect,
    direction: DagDirection,
    graph: GraphView,
    plot: Option<(u32, bool, Instant, tasty_ui_widgets::ChildGraphPlot)>,
    page: Page,
    dag_rows: Vec<tasty_agent::DagSummary>,
    query: Option<crate::runtime::dag_query::DagQuery>,
    pub(crate) visible_until: Option<Instant>,
    next_read: Option<Instant>,
}

impl ChildView {
    pub fn new(base: Option<u32>, full_tree: bool) -> Self {
        Self {
            base,
            full_tree,
            direction: DagDirection::LeftRight,
            graph: GraphView::default(),
            plot: None,
            filter: String::new(),
            reconnect: Default::default(),
            page: Page::Children,
            dag_rows: Vec::new(),
            query: None,
            next_read: None,
            visible_until: None,
        }
    }
    pub(crate) fn take_reconnect(&mut self) -> Option<u32> {
        self.reconnect.request.take()
    }
    pub fn takes_escape(&self) -> bool {
        !matches!(self.page, Page::Children) || self.graph.selected.is_some()
    }
    pub fn back(&mut self) {
        match &mut self.page {
            Page::Dag { view, .. } if view.canvas.selected.is_some() => view.canvas.selected = None,
            Page::Dag { creator, .. } => self.page = Page::Dags(*creator),
            Page::Dags(_) => self.page = Page::Children,
            Page::Children => self.graph.selected = None,
        }
    }
    fn poll_dags(&mut self, engine: &EngineRead<'_>, workspaces: &[u32]) {
        let source = engine.dag_source();
        if self.query.as_ref().is_some_and(|q| !source.matches(q)) {
            self.query = None;
            self.dag_rows.clear();
            self.next_read = None;
        }
        if let Some(result) = self.query.as_mut().and_then(|q| q.poll(source)) {
            self.query = None;
            match result {
                Ok(snap) => self.dag_rows = snap.into_iter().flat_map(|ws| ws.dags).collect(),
                Err(err) => {
                    self.dag_rows.clear();
                    tracing::warn!("child graph DAG lookup: {err}");
                }
            }
        }
        let now = Instant::now();
        if self.query.is_none() && self.next_read.is_none_or(|until| now >= until) {
            let ids = crate::app::task_completion::dag_workspaces(workspaces.iter().copied(), None);
            self.query = Some(engine.request_dags(ids));
            self.next_read = Some(now + Duration::from_millis(500));
        }
    }
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        engine: &EngineRead<'_>,
        can_pick: bool,
        catalog: &catalog::Catalog,
    ) -> Option<u32> {
        let th = crate::theme::theme();
        let depth = match self.page {
            Page::Children => 0.0,
            Page::Dags(_) => 1.0,
            Page::Dag { .. } => 2.0,
        };
        let duration = if th.reduced_motion {
            0.0
        } else {
            th.graph_push_motion().to_secs_f32()
        };
        let position =
            ui.ctx()
                .animate_value_with_time(ui.id().with("child_graph_depth"), depth, duration);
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
    ) -> Option<u32> {
        if self.visible_until.is_none() && catalog.stale() {
            ui.ctx().request_repaint();
        }
        self.visible_until = Some(Instant::now() + Duration::from_millis(500));
        if !catalog.ready() {
            ui.spinner();
            return None;
        }
        let th = crate::theme::theme();
        match &mut self.page {
            Page::Dag {
                workspace,
                id,
                direction,
                view,
                creator,
            } => {
                let mut back = false;
                let mut action = None;
                ui.horizontal(|ui| {
                    back = ui.button(t("dag_list.back")).clicked();
                    if let Some(data) = &view.source.data {
                        action = dag_graph::chrome::draw_detail_backbar_actions(
                            ui,
                            &th,
                            data,
                            &view.canvas,
                            *direction,
                        );
                    }
                });
                if back {
                    self.page = Page::Dags(*creator);
                    return None;
                }
                view.source.poll_if_stale(
                    engine,
                    DagSourceTarget {
                        workspace_id: *workspace,
                        dag_id: id.as_deref(),
                    },
                );
                return dag_graph::draw_dag_graph(
                    ui,
                    DagTarget {
                        dag_id: id,
                        direction,
                    },
                    view,
                    DagChrome::Popup(action),
                );
            }
            Page::Dags(creator) => {
                let creator = *creator;
                if ui.button(t("child_graph.back")).clicked() {
                    self.page = Page::Children;
                    return None;
                }
                self.poll_dags(engine, &catalog.workspaces);
                ui.heading(t_fmt("child_graph.dag_list_title", &creator.to_string()));
                for row in self
                    .dag_rows
                    .iter()
                    .filter(|row| row.created_by_surfaces.contains(&creator))
                {
                    if ui.button(&row.name).clicked() {
                        self.page = Page::Dag {
                            creator,
                            workspace: row.workspace_id,
                            id: Some(row.id.clone()),
                            direction: DagDirection::TopDown,
                            view: Box::default(),
                        };
                    }
                }
                return None;
            }
            Page::Children => {}
        }
        if can_pick {
            if let Some(sid) = self.base.filter(|s| catalog.terminals.contains_key(s)) {
                self.reconnect.observe(sid);
            } else if let Some(sid) = self.reconnect.restore(catalog) {
                self.base = Some(sid);
            }
        }
        let valid = self
            .base
            .is_some_and(|sid| catalog.terminals.contains_key(&sid));
        if can_pick {
            ui.horizontal(|ui| {
                tasty_egui_theme::with_popover_frame(ui, &th, |ui| {
                    egui::ComboBox::from_id_salt("child_base")
                        .selected_text(self.base.filter(|_| valid).map_or_else(
                            || t("child_graph.base_label").to_owned(),
                            |s| format!("#{s}"),
                        ))
                        .show_ui(ui, |ui| {
                            if let Some(sid) = catalog.picker(ui, self.base, &mut self.filter) {
                                self.reconnect.clear();
                                self.base = Some(sid);
                                self.graph = GraphView::default();
                                self.filter.clear();
                            }
                        })
                });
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
            self.poll_dags(engine, &catalog.workspaces);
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
        let config = dag_graph::view::layout_config(&th, self.direction);
        let layout = self.graph.layout(Some(plot), &config);
        let size = egui::vec2(config.node_size.0.value(), config.node_size.1.value());
        let bounds = GraphView::node_bounds(&layout, size);
        let labels = tasty_ui_widgets::GraphChromeLabels {
            direction_fixed: true,
            direction: t("child_graph.zoom.direction_fixed"),
            ..dag_graph::chrome::graph_chrome_labels()
        };
        let mut next_base = None;
        let split = tasty_ui_widgets::graph_with_drawer(
            ui,
            &th,
            selected.as_deref(),
            |ui, key| {
                let card = &plot.nodes[plot.index_of(key)?];
                if tasty_ui_widgets::drawer_heading(ui, &th, &card.name, t("dag.detail.close")) {
                    return Some(None);
                }
                tasty_ui_widgets::drawer_body(ui, &th, |ui| {
                    for (key, value) in [
                        (
                            "surface_id",
                            card.remote_id.or(card.surface).map(|v| v.to_string()),
                        ),
                        (
                            "workspace",
                            card.surface
                                .and_then(|sid| catalog.terminals.get(&sid))
                                .map(|t| t.workspace.clone()),
                        ),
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
                            card.last_report.map(dag_graph::model::format_clock),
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
                        .dag_rows
                        .iter()
                        .filter(|row| row.created_by_surfaces.contains(&sid))
                        .count();
                    let label = if count > 1 {
                        t_fmt("child_graph.drawer.view_dags", &count.to_string())
                    } else {
                        t("child_graph.drawer.view_dag").into()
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
                        full_width,
                        canvas_bg: th.dag_canvas_bg().to_egui(),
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
            Some(Some(sid)) => self.page = Page::Dags(sid),
            Some(None) => self.graph.selected = None,
            None => {}
        }
        match split.canvas {
            Some(GraphChromeAction::Zoom(step)) => self.graph.zoom_by(step, split.viewport / 2.0),
            Some(GraphChromeAction::Fit) => {
                self.graph
                    .fit_nodes(bounds, split.viewport, th.dag_canvas_padding())
            }
            Some(GraphChromeAction::ToggleDirection) => self.direction = self.direction.toggled(),
            None => {}
        }
        None
    }
}
