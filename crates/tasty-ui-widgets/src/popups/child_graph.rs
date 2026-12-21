//! Child graph cards shared by the live viewer and gallery.
use crate::{
    EdgeInk, GraphData, GraphEdgeData, GraphLod, GraphNodeData, GraphNodeKind, GraphNodeVisual,
    GraphPainter,
};
use tasty_type_appearance::theme::Theme;
pub struct Card {
    pub id: String,
    pub surface: Option<u32>,
    pub remote_id: Option<u32>,
    pub profile: Option<String>,
    pub workspace: Option<String>,
    pub base: bool,
    pub base_label: String,
    pub kind: GraphNodeKind,
    pub name: String,
    pub role: Option<String>,
    pub cwd: Option<String>,
    pub label: String,
    pub state: String,
    pub evidence: String,
    pub last_report: Option<u64>,
}

pub struct Plot {
    pub key: String,
    pub nodes: Vec<Card>,
    pub edges: Vec<Link>,
}
pub struct Link {
    pub parent: usize,
    pub child: usize,
    pub gap: bool,
}
impl GraphEdgeData for Link {
    fn ends(&self) -> (usize, usize) {
        (self.parent, self.child)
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
    fn compute_layout(
        ids: &[String],
        edges: &[(usize, usize)],
        cfg: &tasty_dag_layout::LayoutConfig,
    ) -> tasty_dag_layout::GraphLayout {
        tasty_dag_layout::layout_ordered_tree(ids, edges, cfg)
    }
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
pub struct Painter;
fn color(theme: &Theme, node: &Card) -> egui::Color32 {
    match node.state.as_str() {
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
    fn edge_ink(&self, theme: &Theme, edge: &Link, _dim: bool, highlight: bool) -> EdgeInk {
        EdgeInk {
            color: if highlight {
                theme.workflow_edge_highlight()
            } else {
                theme.workflow_edge_depends()
            }
            .to_egui(),
            width: theme.workflow_edge_width(),
            // The design uses a 4 / 4 dashed stroke on either side of a gap.
            dash: edge.gap.then_some(&[4.0, 4.0]),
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
                th.workflow_node_bg().to_egui()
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
        let right = if node.base && v.lod == GraphLod::Full {
            let badge = crate::label_font(th.font_size_micro.value() * v.zoom);
            let width = crate::graph_text_width(&p, &node.base_label, &badge).value()
                + th.graph_base_chip_padding_x().value() * v.zoom * 2.0;
            let max = rect.right() - th.spacing_xs.value() * v.zoom;
            let h = th.graph_base_chip_height().value() * v.zoom;
            let r = egui::Rect::from_min_size(
                egui::pos2(max - width, rect.top() + (rect.height() / 3.0) - h / 2.0),
                egui::vec2(width, h),
            );
            p.rect_filled(r, radius, th.bg_sidebar().to_egui());
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                &node.base_label,
                badge,
                th.text_muted().to_egui(),
            );
            r.left() - th.graph_base_chip_gap().value() * v.zoom
        } else {
            rect.right()
        };
        let name = crate::graph_ellipsize(
            &p,
            &node.name,
            &font,
            tasty_type_geometry::length::LogicalPx(right - left - th.spacing_xs.value() * v.zoom),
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
            let ident = node
                .remote_id
                .or(node.surface)
                .map(|s| format!(" · #{s}"))
                .unwrap_or_default();
            let mut text = format!("{}{ident}", node.label);
            if let Some(host) = &node.profile {
                text.push_str(" · ");
                text.push_str(host);
            }
            p.text(
                egui::pos2(left, rect.bottom() - rect.height() / 4.0),
                egui::Align2::LEFT_CENTER,
                text,
                crate::label_font(th.font_size_caption.value() * v.zoom),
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
