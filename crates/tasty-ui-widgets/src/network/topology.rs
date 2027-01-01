//! 네트워크의 실제 흐름을 트리로 놓고 나머지 링크는 카드 밖으로 돌린다.
//! 관측값은 이 배치와 캐시 키에 들어가지 않는다.
use super::model::*;
use std::collections::{HashMap, HashSet};
use tasty_dag_layout::{EdgeRoute, GraphLayout, LayoutConfig, NodePosition};
use tasty_type_geometry::length::LogicalPx as Px;

// network_model.js의 보조 경로 간격과 세 갈래 포트. 별도 치수 토큰이 없다.
const LANE: Px = Px(12.);
const PORT_OFFSET: Px = Px(28.);
const PORT_GAP: Px = Px(16.);
const TURN_STEP: Px = Px(4.);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    Flow,
    Link,
    Failed,
}
#[derive(Debug, Hash)]
pub struct NetworkEdge {
    pub from: usize,
    pub to: usize,
    pub kind: EdgeKind,
    straight: bool,
}
pub struct Topology {
    pub list: Vec<Machine>,
    pub edges: Vec<NetworkEdge>,
    pub up: Vec<Option<usize>>,
    cycle: bool,
    key: String,
}

pub fn topology(g: &NetworkGraph) -> Topology {
    let list = machines(g);
    let by: HashMap<_, _> = list
        .iter()
        .enumerate()
        .map(|(i, m)| (m.key.as_str(), i))
        .collect();
    let links: Vec<_> = g
        .links
        .iter()
        .filter_map(|l| {
            let from = *by.get(l.from.as_str())?;
            let to = *by.get(link_target(l).as_str())?;
            (from != to).then_some((from, to, matches!(l.result, LinkResult::Failed(_))))
        })
        .collect();
    let mut up: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(i, n)| {
            if is_self(n) {
                return None;
            }
            n.parent
                .as_deref()
                .and_then(|p| by.get(p).copied())
                .or_else(|| links.iter().find(|(_, to, _)| *to == i).map(|l| l.0))
        })
        .collect();
    let mut done = vec![false; list.len()];
    let mut cycle = false;
    for start in 0..list.len() {
        let mut seen = HashSet::new();
        let mut k = start;
        while !done[k] {
            done[k] = true;
            seen.insert(k);
            let Some(next) = up[k] else { break };
            if seen.contains(&next) {
                up[k] = None;
                cycle = true;
                break;
            }
            k = next;
        }
    }
    let mut edges = vec![];
    for (i, &parent) in up.iter().enumerate() {
        if let Some(p) = parent
            && list[i].parent.as_ref() == Some(&list[p].key)
        {
            edges.push(NetworkEdge {
                from: p,
                to: i,
                kind: EdgeKind::Flow,
                straight: true,
            });
        }
    }
    let mut seen = HashSet::new();
    for (from, to, failed) in links {
        let flow = list[to].parent.as_ref() == Some(&list[from].key);
        if (flow && !failed) || !seen.insert((from, to, failed)) {
            continue;
        }
        edges.push(NetworkEdge {
            from,
            to,
            kind: if failed {
                EdgeKind::Failed
            } else {
                EdgeKind::Link
            },
            straight: !flow && up[to] == Some(from),
        });
    }
    Topology {
        list,
        edges,
        up,
        cycle,
        key: g.config_id.clone().unwrap_or_default(),
    }
}

impl Topology {
    /// 공용 그래프 뷰는 모양이나 치수가 바뀔 때만 카드와 간선을 다시 배치한다.
    pub fn layout(&self, cfg: &LayoutConfig) -> GraphLayout {
        let list = &self.list;
        let mut kids = vec![Vec::new(); list.len()];
        for (i, &parent) in self.up.iter().enumerate() {
            if let Some(p) = parent {
                kids[p].push(i);
            }
        }
        let (w, h) = cfg.node_size;
        let mut nodes: Vec<_> = list
            .iter()
            .map(|m| NodePosition {
                id: m.key.clone(),
                x: Px(0.),
                y: Px(0.),
                layer: 0,
            })
            .collect();
        // 깊은 허브 사슬에서도 호출 스택을 늘리지 않는 후위 순회.
        let mut stack: Vec<_> = (0..list.len())
            .rev()
            .filter(|&i| self.up[i].is_none())
            .map(|i| (i, 0, false))
            .collect();
        let (mut cols, mut rows) = (0u32, 0u32);
        while let Some((i, d, placed)) = stack.pop() {
            if !placed && !kids[i].is_empty() {
                stack.push((i, d, true));
                stack.extend(kids[i].iter().rev().map(|&j| (j, d + 1, false)));
                continue;
            }
            rows = rows.max(d + 1);
            nodes[i].layer = d;
            nodes[i].y = (h + cfg.layer_gap) * d as f32;
            nodes[i].x = if let (Some(&a), Some(&b)) = (kids[i].first(), kids[i].last()) {
                (nodes[a].x + nodes[b].x) * 0.5
            } else {
                cols += 1;
                (w + cfg.sibling_gap) * (cols - 1) as f32
            };
        }
        let mut layout = GraphLayout {
            nodes,
            width: (w + cfg.sibling_gap) * cols.max(1) as f32 - cfg.sibling_gap,
            height: (h + cfg.layer_gap) * rows.max(1) as f32 - cfg.layer_gap,
            has_cycle: self.cycle,
            ..Default::default()
        };
        route(&mut layout, &self.edges, cfg);
        layout
    }
}

fn route(layout: &mut GraphLayout, edges: &[NetworkEdge], cfg: &LayoutConfig) {
    let (w, h) = cfg.node_size;
    let (mut extra, mut left, mut top) = (0, Px(0.), Px(0.));
    for e in edges {
        let (from, to) = (e.from, e.to);
        let a = &layout.nodes[from];
        let b = &layout.nodes[to];
        let shift = if e.straight {
            Px(0.)
        } else {
            PORT_OFFSET + PORT_GAP * (extra % 3) as f32
        };
        let s = (a.x + w * 0.5 + shift, a.y + h);
        let t = (b.x + w * 0.5 + shift, b.y);
        let mut points = vec![s];
        if !e.straight {
            let turn = LANE + TURN_STEP * (extra % 3) as f32;
            extra += 1;
            let y = s.1 + turn;
            points.push((s.0, y));
            if b.layer == a.layer + 1 {
                points.push((t.0, y))
            } else {
                left += LANE;
                let end = t.1 - turn;
                points.extend([(Px(0.) - left, y), (Px(0.) - left, end), (t.0, end)]);
                top = top.max(Px(0.) - end);
                layout.height = layout.height.max(s.1 + LANE * 2.);
            }
        }
        points.push(t);
        layout.edges.push(EdgeRoute {
            from,
            to,
            points,
            back: b.layer <= a.layer,
        });
    }
    for n in &mut layout.nodes {
        n.x += left;
        n.y += top
    }
    for (x, y) in layout.edges.iter_mut().flat_map(|e| &mut e.points) {
        *x += left;
        *y += top
    }
    layout.width += left;
    layout.height += top;
}

#[derive(Clone, Copy)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}
pub fn step_from(g: &Topology, layout: &GraphLayout, i: usize, dir: Step) -> Option<usize> {
    let n = layout.nodes.get(i)?;
    match dir {
        Step::Home => Some(0),
        Step::End => g.list.len().checked_sub(1),
        Step::Up => g.up[i],
        Step::Down => g.up.iter().position(|p| *p == Some(i)),
        Step::Left | Step::Right => layout
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.layer == n.layer
                    && if matches!(dir, Step::Left) {
                        m.x < n.x
                    } else {
                        m.x > n.x
                    }
            })
            .min_by(|(_, a), (_, b)| {
                (a.x - n.x)
                    .value()
                    .abs()
                    .total_cmp(&(b.x - n.x).value().abs())
            })
            .map(|(j, _)| j),
    }
}

impl crate::GraphNodeData for Machine {
    fn node_id(&self) -> &str {
        &self.key
    }
}
impl crate::GraphEdgeData for NetworkEdge {
    fn ends(&self) -> (usize, usize) {
        (self.from, self.to)
    }
}
impl crate::GraphData for Topology {
    type Node = Machine;
    type Edge = NetworkEdge;
    fn graph_key(&self) -> &str {
        &self.key
    }
    fn nodes(&self) -> &[Machine] {
        &self.list
    }
    fn edges(&self) -> &[NetworkEdge] {
        &self.edges
    }
    fn own_layout(&self, cfg: &LayoutConfig) -> Option<GraphLayout> {
        Some(self.layout(cfg))
    }
    fn hash_shape(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.cycle.hash(h);
        self.up.hash(h);
        self.edges.hash(h);
    }
}
