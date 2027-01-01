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
        let key = tile.scope_id().with("view");
        let mut view: GraphView = tile.data(|d| d.get_temp(key)).unwrap_or_default();
        let cfg = super::layout_config(theme, tasty_dag_layout::Orientation::LeftRight);
        let layout = view.layout(Some(&graph), &cfg);
        let selected = view.selected.clone();
        let split = tasty_ui_widgets::graph_with_drawer(
            &mut tile,
            theme,
            selected.as_deref(),
            None,
            |ui, id| {
                let n = &graph.nodes[graph.index_of(id)?];
                let close = tasty_ui_widgets::drawer_heading(
                    ui,
                    theme,
                    &n.name,
                    tasty_i18n::t("workflow.detail.close"),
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
                        navigation: None,
                        full_width,
                        canvas_bg: theme.workflow_canvas_bg().to_egui(),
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

pub fn picker(ui: &mut egui::Ui, theme: &Theme) {
    use tasty_i18n::{t, t_fmt};
    use tasty_ui_widgets::{GraphPickerLabels, GraphPickerRow, graph_base_picker};
    let id = ui.scope_id().with("child_picker_specimen");
    let (mut selected, mut filter): (Option<u32>, String) = ui
        .data(|d| d.get_temp(id))
        .unwrap_or((Some(23), String::new()));
    let rows = [
        (1, "notes", 1, "README", 7),
        (2, "nightly", 2, "build", 16),
        (3, "tasty", 3, "shell", 23),
        (3, "tasty", 4, "logs", 24),
    ]
    .into_iter()
    .map(|(window, workspace, pane, tab, sid)| {
        let mut name = t_fmt("child_graph.picker.window", &window.to_string());
        if window == 3 {
            name.push_str(" · ");
            name.push_str(t("child_graph.picker.this_window"));
        }
        GraphPickerRow {
            window,
            window_label: Some(name),
            category: Some("Development"),
            workspace,
            workspace_id: window as u32,
            pane,
            pane_label: t_fmt("child_graph.picker.pane", &pane.to_string()),
            tab,
            tab_id: sid,
            sid,
        }
    });
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        if let Some(sid) = graph_base_picker(
            ui,
            theme,
            selected,
            &mut filter,
            rows,
            GraphPickerLabels {
                base: t("child_graph.base_label"),
                search: t("child_graph.picker.search"),
                empty: t("child_graph.base_empty"),
                no_match: t("child_graph.picker.no_match"),
            },
        ) {
            selected = Some(sid);
            filter.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(id, (selected, filter)));
}
