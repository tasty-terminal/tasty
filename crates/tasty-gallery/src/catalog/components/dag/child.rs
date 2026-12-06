//! Child graph popup specimen using the same cards, canvas and drawer as the application.
use crate::catalog::spec::{self, StageVariant};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ChildGraphCard as Card, ChildGraphLink as Link, ChildGraphPainter as Painter,
    ChildGraphPlot as Plot, GraphData, GraphNodeKind, GraphView,
};
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let card = |id, name: &str, state: &str| Card {
        id: format!("surface:{id}"),
        surface: Some(id),
        base: id == 1,
        base_label: tasty_i18n::t("child_graph.base_badge").into(),
        remote_id: None,
        profile: None,
        workspace: None,
        kind: GraphNodeKind::Regular,
        name: name.into(),
        role: None,
        cwd: None,
        state: state.into(),
        label: tasty_i18n::t(&format!("child_graph.state.{state}")).into(),
        evidence: String::new(),
        last_report: None,
    };
    let graph = Plot {
        key: "child-gallery".into(),
        nodes: vec![
            card(1, "Parent", "active"),
            card(2, "Build", "active"),
            card(3, "Review", "needs_input"),
        ],
        edges: vec![
            Link {
                parent: 0,
                child: 1,
                gap: false,
            },
            Link {
                parent: 0,
                child: 2,
                gap: false,
            },
        ],
    };
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(
                ui.available_width(),
                theme.graph_child_popup_height().value(),
            ),
            egui::Sense::hover(),
        );
        let mut tile = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let key = tile.id().with("view");
        let mut view: GraphView = tile.data(|d| d.get_temp(key)).unwrap_or_default();
        let cfg = super::layout_config(theme, tasty_dag_layout::Orientation::LeftRight);
        let layout = view.layout(Some(&graph), &cfg);
        let selected = view.selected.clone();
        let split = tasty_ui_widgets::graph_with_drawer(
            &mut tile,
            theme,
            selected.as_deref(),
            |ui, id| {
                let n = &graph.nodes[graph.index_of(id)?];
                let close = tasty_ui_widgets::drawer_heading(
                    ui,
                    theme,
                    &n.name,
                    tasty_i18n::t("dag.detail.close"),
                );
                tasty_ui_widgets::drawer_body(ui, theme, |ui| {
                    tasty_ui_widgets::drawer_row(
                        ui,
                        theme,
                        tasty_i18n::t("child_graph.drawer.surface_id"),
                        id,
                    )
                });
                Some(close)
            },
            |ui, full_width| {
                tasty_ui_widgets::draw_graph_canvas(
                    ui,
                    theme,
                    &mut view,
                    &graph,
                    &Painter,
                    &tasty_ui_widgets::GraphCanvasProps {
                        full_width,
                        canvas_bg: theme.dag_canvas_bg().to_egui(),
                        layout: &layout,
                        orientation: cfg.orientation,
                        node_size: egui::vec2(cfg.node_size.0.value(), cfg.node_size.1.value()),
                        own_zoom_cluster: false,
                        labels: &super::canvas::chrome_labels(),
                    },
                )
            },
        );
        if split.drawer.flatten() == Some(true) {
            view.selected = None;
        }
        tile.data_mut(|d| d.insert_temp(key, view));
    });
}
