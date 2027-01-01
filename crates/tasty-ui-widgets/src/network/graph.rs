use super::*;
use crate::{
    EdgeInk, GraphCanvasProps, GraphChromeAction, GraphChromeLabels, GraphData, GraphLod,
    GraphNavigation, GraphNodeVisual, GraphPainter, GraphTransform,
};
use tasty_dag_layout::{EdgeRoute, LayoutConfig, Orientation};

struct Cards<'a> {
    view: MapView,
    copy: NetworkWindowCopy<'a>,
    list: &'a [Machine],
    reach: Option<&'a ReachMap>,
}
impl Cards<'_> {
    fn kind(&self, m: &Machine) -> ReachKind {
        judge_on(self.view, m, self.reach)
            .map(|j| j.kind)
            .unwrap_or(if m.state == NodeConfigState::Connected {
                ReachKind::Local
            } else {
                ReachKind::Outside
            })
    }
}
fn edge_color(t: &Theme, k: EdgeKind) -> Color32 {
    match k {
        EdgeKind::Flow => t.network_edge_flow(),
        EdgeKind::Link => t.network_edge_link(),
        EdgeKind::Failed => t.network_edge_failed(),
    }
    .to_egui()
}
fn cross(ui: &Ui, t: &Theme, p: egui::Pos2, zoom: f32) {
    let size = t.icon_glyph_size_sm.value() * zoom;
    let r = Rect::from_center_size(p, egui::Vec2::splat(size));
    ui.painter()
        .rect_filled(r, 0., t.workflow_canvas_bg().to_egui());
    tasty_icons::CLOSE
        .image(size, t.network_edge_failed().to_egui())
        .paint_at(ui, r);
}
impl GraphPainter<Topology> for Cards<'_> {
    fn dimmed_nodes(&self, g: &Topology) -> Vec<bool> {
        vec![false; g.list.len()]
    }
    fn show_minimap(&self, g: &Topology) -> bool {
        g.list.len() > 8
    }
    fn edge_ink(&self, t: &Theme, e: &NetworkEdge, _: bool, _: bool) -> EdgeInk {
        EdgeInk {
            color: edge_color(t, e.kind),
            width: t.workflow_edge_width(),
            dash: None,
        }
    }
    fn dash_pattern(&self, t: &Theme, e: &NetworkEdge) -> Option<[f32; 2]> {
        (e.kind != EdgeKind::Flow).then(|| {
            [
                t.network_edge_dash().value(),
                t.network_edge_dash_gap().value(),
            ]
        })
    }
    fn edge_mark(&self, ui: &Ui, t: &Theme, tr: &GraphTransform, r: &EdgeRoute, e: &NetworkEdge) {
        if e.kind != EdgeKind::Failed {
            return;
        }
        let pts = &r.points;
        let p = if pts.len() == 6 {
            (pts[2].0, (pts[2].1 + pts[3].1) * 0.5)
        } else {
            let end = pts[pts.len() - 1];
            (end.0, end.1 - t.network_layer_gap() * 0.25 - t.spacing_xs)
        };
        cross(ui, t, tr.to_screen(p.0, p.1), tr.zoom);
    }
    fn minimap_color(&self, t: &Theme, n: &Machine) -> Color32 {
        marks::ink(t, self.kind(n), MarkGround::Base)
    }
    fn hover_text(&self, m: &Machine) -> String {
        let c = self.copy;
        let mut parts = vec![c.name(m)];
        if let Some(role) = m.role {
            parts.push(c.role(role).into())
        }
        if m.id.is_none() {
            parts.push(c.unidentified.into())
        }
        if let Some(j) = judge_on(self.view, m, self.reach) {
            parts.push(c.status(self.list, j))
        }
        if m.state != NodeConfigState::Connected || self.view == MapView::Attempt {
            parts.push(c.result(m.state).into())
        }
        parts.join(" · ")
    }
    fn paint_node(
        &self,
        ui: &Ui,
        p: &egui::Painter,
        t: &Theme,
        r: Rect,
        m: &Machine,
        vis: &GraphNodeVisual,
    ) {
        let z = vis.zoom;
        let c = self.copy;
        let k = self.kind(m);
        let radius = t.workflow_node_radius().value() * z;
        let color = marks::ink(t, k, MarkGround::Raised);
        if vis.lod == GraphLod::Block {
            p.rect_filled(r, radius, color);
            return;
        }
        p.rect_filled(r, radius, t.workflow_node_bg().to_egui());
        if vis.hovered {
            p.rect_filled(
                r,
                radius,
                t.workflow_node_hover_bg().to_egui_premultiplied(),
            );
        }
        let bar = t.workflow_node_bar_width().value() * z;
        p.rect_filled(r.with_max_x(r.left() + bar), 0., color);
        if m.id.is_none() {
            crate::paint_dashed_outline(p, t, r, radius, t.border_control_raised().to_egui())
        } else {
            p.rect_stroke(
                r,
                radius,
                Stroke::new(t.border_width.value(), t.workflow_node_border().to_egui()),
                egui::StrokeKind::Inside,
            );
        }
        let gap = t.spacing_xs.value() * z;
        let x = r.left() + bar + t.workflow_node_padding_x().value() * z;
        let right = r.right() - t.workflow_node_padding_x().value() * z;
        let full = vis.lod == GraphLod::Full;
        let dy = if full {
            (t.workflow_node_meta_font_size() + t.workflow_node_row_gap()).value() * z * 0.6
        } else {
            0.
        };
        let top = r.center().y - dy;
        let bottom = r.center().y + dy;
        let side = t.icon_glyph_size_sm.value() * z;
        let ground = if vis.hovered {
            MarkGround::Hot
        } else {
            MarkGround::Raised
        };
        let meta = crate::label_font(t.workflow_node_meta_font_size().value() * z);
        let muted = if vis.hovered {
            t.text_on_active()
        } else {
            t.workflow_node_meta_fg()
        }
        .to_egui();
        let name_font = egui::FontId::proportional(t.workflow_node_name_font_size().value() * z);
        let role = if m.id.is_none() {
            c.unidentified
        } else {
            m.role.map(|r| c.role(r)).unwrap_or_default()
        };
        let role = if m.names.len() > 1 {
            format!("+{}  {role}", m.names.len() - 1)
        } else {
            role.into()
        };
        let meta_box = p.text(
            pos2(right, top),
            egui::Align2::RIGHT_CENTER,
            role,
            meta.clone(),
            muted,
        );
        let left = if full { x } else { x + side + gap };
        let name =
            crate::graph_ellipsize(p, &c.name(m), &name_font, Px(meta_box.left() - gap - left));
        p.text(
            pos2(left, top),
            egui::Align2::LEFT_CENTER,
            name,
            name_font,
            if vis.hovered {
                t.text_on_active()
            } else {
                t.workflow_node_fg()
            }
            .to_egui(),
        );
        marks::paint(
            ui,
            Rect::from_center_size(pos2(x + side * 0.5, bottom), egui::Vec2::splat(side)),
            t,
            k,
            ground,
        );
        if full {
            let label = if self.view == MapView::Attempt || k == ReachKind::Outside {
                c.result(m.state)
            } else {
                c.reach(k)
            };
            let left = x + side + gap;
            let words = crate::graph_ellipsize(p, label, &meta, Px(right - left));
            p.text(
                pos2(left, bottom),
                egui::Align2::LEFT_CENTER,
                words,
                meta,
                muted,
            );
        }
    }
}
fn step(g: &Topology, layout: &tasty_dag_layout::GraphLayout, i: usize, k: Key) -> Option<usize> {
    step_from(
        g,
        layout,
        i,
        match k {
            Key::Home => Step::Home,
            Key::End => Step::End,
            Key::ArrowLeft => Step::Left,
            Key::ArrowRight => Step::Right,
            Key::ArrowDown => Step::Down,
            Key::ArrowUp => Step::Up,
            _ => return None,
        },
    )
}
pub(super) fn show(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    narrow: bool,
    out: &mut NetworkWindowOutput,
    end: f32,
) {
    let c = v.copy;
    let view = s.view;
    let (graph, state) = if view == MapView::Attempt {
        (
            v.attempt.and_then(|a| a.graph.as_ref()).unwrap_or(v.graph),
            &mut s.attempt,
        )
    } else {
        (v.graph, &mut s.current)
    };
    let cfg = LayoutConfig {
        orientation: Orientation::TopDown,
        node_size: (t.workflow_node_width(), t.workflow_node_height()),
        layer_gap: t.network_layer_gap(),
        sibling_gap: t.workflow_sibling_gap(),
        ..Default::default()
    };
    let g = topology(graph);
    let cards = Cards {
        view,
        copy: c,
        list: &g.list,
        reach: v.reach,
    };
    let labels = GraphChromeLabels {
        zoom_in: c.zoom_in,
        zoom_out: c.zoom_out,
        fit: c.zoom_fit,
        direction: c.direction_fixed,
        direction_fixed: true,
        lod_compact: c.lod_names,
        lod_block: c.lod_blocks,
    };
    // 지도마다 이동과 배율은 따로 두고, 양쪽에 있는 머신은 같은 선택을 가리킨다.
    let selected = s.selected.clone().filter(|id| g.index_of(id).is_some());
    if state.selected != selected {
        state.selected = selected.clone();
        if let Some(id) = &selected {
            state.reveal_node(id)
        }
    }
    let jump = std::mem::take(&mut s.jump);
    if jump
        && !narrow
        && let Some(id) = &selected
    {
        state.focus_node(id)
    }
    let cover = narrow && selected.is_some();
    let focus_close = cover && (!s.covered || jump);
    let legend_h = t.icon_glyph_size_sm + t.spacing_xs * 2. + t.border_width;
    let height =
        (end - ui.cursor().top() - legend_h.value()).max(t.network_canvas_min_height().value());
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    out.canvas = Some(area);
    let mut panel = child(ui, area, ("map", view == MapView::Attempt));
    let mut go = false;
    let layout = state.layout(Some(&g), &cfg);
    let split = crate::graph_with_drawer(
        &mut panel,
        t,
        selected.as_deref(),
        Some(narrow),
        |ui, id| {
            let Some(i) = g.index_of(id) else {
                return false;
            };
            let m = &g.list[i];
            let close = crate::lists::graph_view::drawer_heading_focus(
                ui,
                t,
                &c.name(m),
                c.close_details,
                focus_close,
            );
            crate::drawer_body(ui, t, |ui| {
                nodes::facts(ui, t, v, &g.list, m, Some(view), out);
                if view == MapView::Current {
                    let r = Button::new(c.view_in_nodes)
                        .size(ControlSize::Sm)
                        .show(ui, t);
                    out.jump_rect = Some(r.rect);
                    go = r.clicked();
                }
            });
            close
        },
        |ui, full_width| {
            crate::draw_graph_canvas(
                ui,
                t,
                state,
                &g,
                &cards,
                &GraphCanvasProps {
                    canvas_bg: t.workflow_canvas_bg().to_egui(),
                    full_width,
                    layout: &layout,
                    orientation: cfg.orientation,
                    node_size: vec2(cfg.node_size.0.value(), cfg.node_size.1.value()),
                    own_zoom_cluster: true,
                    labels: &labels,
                    navigation: Some(GraphNavigation {
                        cover: Some(narrow),
                        label: c.graph_label,
                        step: &|i, k| step(&g, &layout, i, k),
                        pinned: v.preview.card_focus,
                    }),
                },
            )
        },
    );
    match split.canvas {
        Some(GraphChromeAction::Zoom(by)) => state.zoom_by(by, split.viewport * 0.5),
        Some(GraphChromeAction::Fit) => state.fit(
            vec2(layout.width.value(), layout.height.value()),
            split.viewport,
            t.workflow_canvas_padding(),
        ),
        _ => {}
    }
    s.covered = cover && split.drawer.is_some();
    if let Some(id) = &selected
        && (split.drawer == Some(true) || graph_escape(&panel))
    {
        state.selected = None;
        state.focus_node(id);
        s.covered = false
    }
    if state.selected != selected {
        s.selected = state.selected.clone();
    }
    if go {
        s.tab = NetworkTab::Nodes;
        s.drilled = true;
        s.jump = true;
    }
    rule(ui, t, area.bottom());
    egui::Frame::NONE
        .inner_margin(crate::margin_sym(t.spacing_lg, t.spacing_xs))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (k, text) in [
                    (EdgeKind::Flow, c.legend_flow),
                    (EdgeKind::Link, c.legend_link),
                    (EdgeKind::Failed, c.legend_failed),
                ] {
                    if k != EdgeKind::Flow && !g.edges.iter().any(|e| e.kind == k) {
                        continue;
                    }
                    let (r, _) = ui.allocate_exact_size(
                        vec2(
                            t.network_legend_line_width().value(),
                            t.icon_glyph_size_sm.value(),
                        ),
                        Sense::hover(),
                    );
                    let stroke = Stroke::new(t.border_width.value(), edge_color(t, k));
                    if k == EdgeKind::Flow {
                        ui.painter().hline(r.x_range(), r.center().y, stroke);
                    } else {
                        ui.painter().add(egui::Shape::dashed_line(
                            &[r.left_center(), r.right_center()],
                            stroke,
                            t.network_edge_dash().value(),
                            t.network_edge_dash_gap().value(),
                        ));
                    }
                    if k == EdgeKind::Failed {
                        cross(ui, t, r.center(), 1.);
                    }
                    ui.label(caption(t, text));
                }
            });
        });
}

fn graph_escape(panel: &Ui) -> bool {
    if !panel.input(|i| i.key_pressed(Key::Escape)) {
        return false;
    }
    let Some(mut id) = panel.memory(|m| m.focused()) else {
        return false;
    };
    while let Some(response) = panel.ctx().read_response(id) {
        let parent = response.parent_id();
        if parent == panel.unique_id() {
            return key(panel, Key::Escape);
        }
        if parent == id {
            break;
        }
        id = parent;
    }
    false
}
