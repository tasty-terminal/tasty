//! Convert the terminal tree to stable card and edge identities.
use crate::i18n::t;
use crate::runtime::{
    child_graph::{ChildGraph, NodeId},
    engine_read::EngineRead,
};
use std::collections::HashMap;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    EdgeInk, GraphData, GraphEdgeData, GraphLod, GraphNodeData, GraphNodeKind, GraphNodeVisual,
    GraphPainter,
};

pub(super) struct Card {
    pub id: String,
    pub surface: Option<u32>,
    pub kind: GraphNodeKind,
    pub name: String,
    pub role: Option<String>,
    pub cwd: Option<String>,
    pub state: &'static str,
    pub evidence: &'static str,
    pub last_report: Option<u64>,
}

fn identity(node: &NodeId) -> String {
    match node {
        NodeId::Local(sid) => format!("surface:{sid}"),
        NodeId::External(key) => format!("external:{key}"),
        NodeId::RemoteFrontier { key, .. } => format!("frontier:{key}"),
    }
}

pub(super) struct Plot {
    key: String,
    pub nodes: Vec<Card>,
    edges: Vec<Link>,
}
pub(super) struct Link(usize, usize);
impl GraphEdgeData for Link {
    fn ends(&self) -> (usize, usize) {
        (self.0, self.1)
    }
}
impl GraphNodeData for Card {
    fn node_id(&self) -> &str {
        &self.id
    }
    fn node_kind(&self) -> GraphNodeKind {
        self.kind
    }
}
impl GraphData for Plot {
    type Node = Card;
    type Edge = Link;
    fn graph_key(&self) -> &str {
        &self.key
    }
    fn nodes(&self) -> &[Card] {
        &self.nodes
    }
    fn edges(&self) -> &[Link] {
        &self.edges
    }
}
impl Plot {
    pub fn new(tree: ChildGraph, engine: &EngineRead<'_>) -> Self {
        let key = identity(&tree.base);
        let indices: HashMap<_, _> = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();
        let mut edges = Vec::new();
        let mut nodes = Vec::new();
        for (i, node) in tree.nodes.into_iter().enumerate() {
            if let Some(parent) = node.parent.and_then(|p| indices.get(&p).copied()) {
                edges.push(Link(parent, i));
            }
            let id = identity(&node.id);
            let (surface, kind, fallback) = match node.id {
                NodeId::Local(sid) => (Some(sid), GraphNodeKind::Regular, format!("#{sid}")),
                NodeId::External(key) => (None, GraphNodeKind::External, key),
                NodeId::RemoteFrontier { key, .. } => (None, GraphNodeKind::Gap, key),
            };
            let evidence = surface.map(|sid| engine.child_evidence(sid));
            let entry = node.entry;
            let name = entry
                .as_ref()
                .and_then(|e| e.nickname.clone())
                .unwrap_or(fallback);
            nodes.push(Card {
                id,
                surface,
                kind,
                name,
                role: entry.as_ref().and_then(|e| e.role.clone()),
                cwd: entry.and_then(|e| e.cwd),
                state: evidence
                    .as_ref()
                    .map_or("unknown", |(v, _)| v.state.as_str()),
                evidence: evidence.as_ref().map_or("", |(v, _)| v.evidence.as_str()),
                last_report: evidence.and_then(|(_, at)| at),
            });
        }
        Self { key, nodes, edges }
    }
}
pub(super) struct Painter;
fn color(theme: &Theme, node: &Card) -> egui::Color32 {
    match node.state {
        "active" => theme.accent_primary(),
        "needs_input" => theme.accent_warning(),
        _ => theme.text_muted(),
    }
    .to_egui()
}
impl GraphPainter<Plot> for Painter {
    fn dimmed_nodes(&self, graph: &Plot) -> Vec<bool> {
        vec![false; graph.nodes.len()]
    }
    fn edge_ink(&self, theme: &Theme, _edge: &Link, _dim: bool, highlight: bool) -> EdgeInk {
        EdgeInk {
            color: if highlight {
                theme.dag_edge_highlight()
            } else {
                theme.dag_edge_depends()
            }
            .to_egui(),
            width: theme.dag_edge_width(),
            dash: None,
        }
    }
    fn paint_node(
        &self,
        _ui: &egui::Ui,
        p: &egui::Painter,
        th: &Theme,
        rect: egui::Rect,
        node: &Card,
        v: &GraphNodeVisual,
    ) {
        let p = p.with_clip_rect(p.clip_rect().intersect(rect));
        let radius = th.corner_radius_sm.value() * v.zoom;
        let ink = color(th, node);
        p.rect_filled(
            rect,
            radius,
            if v.lod == GraphLod::Block {
                ink
            } else {
                th.bg_panel().to_egui()
            },
        );
        let border = if v.selected {
            th.accent_primary().to_egui()
        } else {
            ink
        };
        p.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(th.border_width.value() * v.zoom, border),
            egui::StrokeKind::Inside,
        );
        if v.lod == GraphLod::Block {
            return;
        }
        let left = rect.left() + th.spacing_sm.value() * v.zoom;
        let font = egui::FontId::proportional(th.font_size_body.value() * v.zoom);
        let name = tasty_ui_widgets::graph_ellipsize(
            &p,
            &node.name,
            &font,
            tasty_type_geometry::length::LogicalPx(
                rect.right() - left - th.spacing_xs.value() * v.zoom,
            ),
        );
        p.text(
            egui::pos2(
                left,
                if v.lod == GraphLod::Compact {
                    rect.center().y
                } else {
                    rect.top() + rect.height() / 3.0
                },
            ),
            egui::Align2::LEFT_CENTER,
            name,
            font,
            th.text_primary().to_egui(),
        );
        if v.lod == GraphLod::Full {
            let state_key = format!("child_graph.state.{}", node.state);
            let text = match node.kind {
                GraphNodeKind::External => t("child_graph.card.external"),
                GraphNodeKind::Gap => t("child_graph.card.not_attached"),
                _ => t(&state_key),
            };
            p.text(
                egui::pos2(left, rect.bottom() - rect.height() / 4.0),
                egui::Align2::LEFT_CENTER,
                text,
                egui::FontId::proportional(th.font_size_caption.value() * v.zoom),
                ink,
            );
        }
    }
    fn hover_text(&self, node: &Card) -> String {
        node.name.clone()
    }
    fn minimap_color(&self, theme: &Theme, node: &Card) -> egui::Color32 {
        color(theme, node)
    }
}
