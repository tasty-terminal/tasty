//! workflow 실행(run)의 두 단 레이아웃. job 을 `needs` 로 층에 놓고, job 마다 자기 task 그래프를
//! [`layout_dag`] 로 배치해 틀(머리 띠 + 안쪽 여백) 안에 넣는다.
//!
//! job 사이 선은 층 사이 틈에서만 꺾인다. `needs` 선은 틀 가운데에서 가운데로 가고 먼저 놓는다.
//! job 결과를 읽는 task 로 가는 선(`from_job`)은 이미 놓인 선과 [`RunLayoutConfig::port_gap`] 이상
//! 떨어진 자리를 고른다. 층을 건너뛰는 선은 지나는 층의 틀에서 [`RunLayoutConfig::frame_gap`] 이상
//! 떨어진 통로로 간다. 입력은 모양(식별자·needs·소속)뿐이라 상태가 바뀌어도 좌표는 그대로다.

use tasty_type_geometry::length::LogicalPx;

use crate::{EdgeRoute, GraphLayout, LayoutConfig, NodePosition, Orientation, layout_dag};

/// 틀과 job 선의 치수. 기본값은 디자인 토큰 `workflow-job-*`·`workflow-edge-lane-*` 와 같다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunLayoutConfig {
    /// 틀 테두리와 task 그래프 사이 여백.
    pub job_padding: LogicalPx,
    /// 틀 머리 띠 높이.
    pub job_head_height: LogicalPx,
    /// `needs` 선이 꺾이는 자리: 층의 먼 쪽 끝에서 이만큼.
    pub lane_needs: LogicalPx,
    /// `from_job` 선의 첫 꺾임 자리.
    pub lane_from_job: LogicalPx,
    /// `from_job` 선과 나란한 다른 선 사이 최소 거리이자 끝점을 옮기는 걸음.
    pub port_gap: LogicalPx,
    /// 층을 건너뛰는 선과 지나는 틀 사이 최소 거리.
    pub frame_gap: LogicalPx,
    /// 한 틈 안 `from_job` 꺾임 자리 사이 간격.
    pub lane_step: LogicalPx,
}

impl Default for RunLayoutConfig {
    fn default() -> Self {
        Self {
            job_padding: LogicalPx(12.0),
            job_head_height: LogicalPx(24.0),
            lane_needs: LogicalPx(12.0),
            lane_from_job: LogicalPx(20.0),
            port_gap: LogicalPx(8.0),
            frame_gap: LogicalPx(8.0),
            lane_step: LogicalPx(8.0),
        }
    }
}

/// job 하나의 모양. 인덱스는 각각 job 목록과 노드 목록의 것이다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RunJob {
    pub needs: Vec<usize>,
    pub nodes: Vec<usize>,
}

/// 실행의 모양: job 들과 `(결과를 주는 job, 읽는 노드)` 쌍.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RunShape {
    pub jobs: Vec<RunJob>,
    pub from_job: Vec<(usize, usize)>,
}

/// job 틀 하나. [`GraphLayout::frames`] 는 job 목록과 같은 순서다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameBox {
    pub x: LogicalPx,
    pub y: LogicalPx,
    pub w: LogicalPx,
    pub h: LogicalPx,
    pub layer: u32,
}

/// 틀에서 나가는 선의 도착지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameEdgeTarget {
    /// `needs`: 다른 틀.
    Frame(usize),
    /// `from_job`: 노드.
    Node(usize),
}

/// 틀에서 나가는 선 하나. 꺾임점은 직교로 이어진다.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameEdgeRoute {
    pub from: usize,
    pub to: FrameEdgeTarget,
    pub points: Vec<(LogicalPx, LogicalPx)>,
}

/// 흐름 방향(`a`)과 가로지르는 방향(`c`)으로 본 상자.
#[derive(Clone, Copy)]
struct Span {
    a0: f32,
    a1: f32,
    c0: f32,
    c1: f32,
}

#[derive(Clone, Copy)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    layer: usize,
}

struct Placed {
    frames: Vec<Frame>,
    pos: Vec<(f32, f32)>,
    starts: Vec<f32>,
    ends: Vec<f32>,
}

/// 실행 레이아웃. job 이 없거나 job 에 속하지 않은 노드가 있으면 [`layout_dag`] 결과를 돌려준다.
///
/// `edges` 는 노드 사이 선이고 결과의 [`GraphLayout::edges`] 는 입력과 같은 길이·순서다.
#[must_use]
pub fn layout_run(
    node_ids: &[String],
    edges: &[(usize, usize)],
    shape: &RunShape,
    cfg: &LayoutConfig,
) -> GraphLayout {
    let run = &cfg.run;
    let mut job_of = vec![usize::MAX; node_ids.len()];
    for (j, job) in shape.jobs.iter().enumerate() {
        for &n in &job.nodes {
            if let Some(slot) = job_of.get_mut(n) {
                *slot = j;
            }
        }
    }
    if shape.jobs.is_empty() || job_of.contains(&usize::MAX) {
        return layout_dag(node_ids, edges, cfg);
    }
    let td = cfg.orientation == Orientation::TopDown;
    let pad = run.job_padding.value();
    let head = run.job_head_height.value();

    // job 마다 자기 그래프.
    let mut local = vec![0usize; node_ids.len()];
    let mut inner = Vec::with_capacity(shape.jobs.len());
    for j in 0..shape.jobs.len() {
        let members: Vec<usize> = (0..node_ids.len()).filter(|n| job_of[*n] == j).collect();
        for (k, n) in members.iter().enumerate() {
            local[*n] = k;
        }
        let ids: Vec<String> = members.iter().map(|n| node_ids[*n].clone()).collect();
        let own: Vec<(usize, usize)> = edges
            .iter()
            .filter(|(a, b)| job_of.get(*a) == Some(&j) && job_of.get(*b) == Some(&j))
            .map(|(a, b)| (local[*a], local[*b]))
            .collect();
        inner.push((members, layout_dag(&ids, &own, cfg)));
    }
    let size: Vec<(f32, f32)> = inner
        .iter()
        .map(|(_, g)| {
            (
                g.width.value() + 2.0 * pad,
                head + g.height.value() + 2.0 * pad,
            )
        })
        .collect();

    let n_jobs = shape.jobs.len();
    let layer = layers_by_needs(&shape.jobs);
    let mut keys: Vec<usize> = layer.clone();
    keys.sort_unstable();
    keys.dedup();
    let rows: Vec<Vec<usize>> = keys
        .iter()
        .map(|k| (0..n_jobs).filter(|j| layer[*j] == *k).collect())
        .collect();
    let row_of: Vec<usize> = layer
        .iter()
        .map(|l| keys.iter().position(|k| k == l).unwrap_or(0))
        .collect();
    let along = |j: usize| if td { size[j].1 } else { size[j].0 };
    let across = |j: usize| if td { size[j].0 } else { size[j].1 };
    let sib = cfg.sibling_gap.value();
    let span_of = |row: &[usize]| {
        row.iter().map(|j| across(*j)).sum::<f32>() + row.len().saturating_sub(1) as f32 * sib
    };
    let span = rows.iter().map(|r| span_of(r)).fold(0.0f32, f32::max);

    let place = |gaps: &[f32]| -> Placed {
        let mut frames = vec![
            Frame {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
                layer: 0
            };
            n_jobs
        ];
        let mut pos = vec![(0.0f32, 0.0f32); node_ids.len()];
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let mut d = 0.0f32;
        for (li, row) in rows.iter().enumerate() {
            let mut a = (span - span_of(row)) / 2.0;
            for &j in row {
                let (w, h) = size[j];
                let (x, y) = if td { (a, d) } else { (d, a) };
                frames[j] = Frame {
                    x,
                    y,
                    w,
                    h,
                    layer: li,
                };
                let (members, g) = &inner[j];
                for (k, n) in members.iter().enumerate() {
                    if let Some(p) = g.nodes.get(k) {
                        pos[*n] = (x + pad + p.x.value(), y + head + pad + p.y.value());
                    }
                }
                a += across(j) + sib;
            }
            let end = d + row.iter().map(|j| along(*j)).fold(0.0f32, f32::max);
            starts.push(d);
            ends.push(end);
            d = end + gaps[li];
        }
        Placed {
            frames,
            pos,
            starts,
            ends,
        }
    };

    // 넉넉한 틈으로 한 번 놓아 틈마다 필요한 꺾임 자리 수를 얻고, 그 폭으로 다시 놓는다.
    let layer_gap = cfg.layer_gap.value();
    let lane0 = run.lane_from_job.value();
    let reach_gap = |r: f32| layer_gap.max(r + layer_gap - lane0);
    let turns = shape.from_job.len() as f32 * 2.0;
    let wide = reach_gap(lane0 + turns * run.lane_step.value());
    let router = Router {
        shape,
        row_of: &row_of,
        node_size: (cfg.node_size.0.value(), cfg.node_size.1.value()),
        layer_gap,
        run,
        td,
    };
    let first = place(&vec![wide; rows.len()]);
    let (_, reach) = router.route(&first);
    let gaps: Vec<f32> = reach.iter().map(|r| reach_gap(*r)).collect();
    let placed = place(&gaps);
    let (mut routes, _) = router.route(&placed);

    let Placed {
        mut frames,
        mut pos,
        ends,
        ..
    } = placed;
    let depth = ends.last().copied().unwrap_or(0.0);
    // 틀 밖으로 도는 통로는 가로 범위를 벗어날 수 있다. 그만큼 전체를 옮긴다.
    let (mut lo, mut hi) = (0.0f32, span);
    for route in &routes {
        for p in &route.points {
            let c = if td { p.0 } else { p.1 };
            lo = lo.min(c);
            hi = hi.max(c);
        }
    }
    let shift = |p: (f32, f32)| if td { (p.0 - lo, p.1) } else { (p.0, p.1 - lo) };
    if lo < 0.0 {
        for f in &mut frames {
            (f.x, f.y) = shift((f.x, f.y));
        }
        for p in &mut pos {
            *p = shift(*p);
        }
        for route in &mut routes {
            for p in &mut route.points {
                *p = shift(*p);
            }
        }
    }
    let cross = hi - lo;

    let px = |p: (f32, f32)| (LogicalPx(p.0), LogicalPx(p.1));
    let nodes: Vec<NodePosition> = node_ids
        .iter()
        .enumerate()
        .map(|(n, id)| NodePosition {
            id: id.clone(),
            x: LogicalPx(pos[n].0),
            y: LogicalPx(pos[n].1),
            layer: frames[job_of[n]].layer as u32,
        })
        .collect();
    let offsets: Vec<(f32, f32)> = frames
        .iter()
        .map(|f| (f.x + pad, f.y + head + pad))
        .collect();
    let out_edges = node_edges(edges, &job_of, &local, &inner, &offsets, &pos, cfg);
    GraphLayout {
        nodes,
        edges: out_edges,
        width: LogicalPx(if td { cross } else { depth }),
        height: LogicalPx(if td { depth } else { cross }),
        has_cycle: inner.iter().any(|(_, g)| g.has_cycle),
        frames: frames
            .iter()
            .map(|f| FrameBox {
                x: LogicalPx(f.x),
                y: LogicalPx(f.y),
                w: LogicalPx(f.w),
                h: LogicalPx(f.h),
                layer: f.layer as u32,
            })
            .collect(),
        frame_edges: routes
            .into_iter()
            .map(|r| FrameEdgeRoute {
                from: r.from,
                to: r.to,
                points: r.points.into_iter().map(px).collect(),
            })
            .collect(),
    }
}

struct RawFrameEdge {
    from: usize,
    to: FrameEdgeTarget,
    points: Vec<(f32, f32)>,
}

/// 이미 놓인, 흐름 방향으로 뻗은 구간.
struct Run {
    c: f32,
    lo: f32,
    hi: f32,
}

/// 한 틈 안의 `from_job` 꺾임 하나.
struct Lane {
    k: usize,
    lo: f32,
    hi: f32,
}

struct Router<'a> {
    shape: &'a RunShape,
    row_of: &'a [usize],
    node_size: (f32, f32),
    layer_gap: f32,
    run: &'a RunLayoutConfig,
    td: bool,
}

impl Router<'_> {
    fn span(&self, f: &Frame) -> Span {
        if self.td {
            Span {
                a0: f.y,
                a1: f.y + f.h,
                c0: f.x,
                c1: f.x + f.w,
            }
        } else {
            Span {
                a0: f.x,
                a1: f.x + f.w,
                c0: f.y,
                c1: f.y + f.h,
            }
        }
    }

    /// 선들과 틈마다 가장 먼 꺾임 자리(틈의 폭을 정한다).
    fn route(&self, placed: &Placed) -> (Vec<RawFrameEdge>, Vec<f32>) {
        let g = self.run.port_gap.value();
        let fg = self.run.frame_gap.value();
        let lane0 = self.run.lane_from_job.value();
        let Placed {
            frames,
            pos,
            starts,
            ends,
        } = placed;
        let mut by_layer: Vec<Vec<Span>> = ends.iter().map(|_| Vec::new()).collect();
        for f in frames {
            by_layer[f.layer].push(self.span(f));
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut lanes: Vec<Vec<Lane>> = ends.iter().map(|_| Vec::new()).collect();
        let mut reach = vec![lane0; ends.len()];
        let mut out = Vec::new();

        let over = |runs: &[Run], lo: f32, hi: f32| -> Vec<f32> {
            runs.iter()
                .filter(|r| hi.min(r.hi) - lo.max(r.lo) > 0.0)
                .map(|r| r.c)
                .collect()
        };
        let dist = |v: f32, cs: &[f32]| cs.iter().fold(f32::INFINITY, |m, c| m.min((c - v).abs()));
        // base, base ± g, base ± 2g … 중 [lo, hi] 안에서 cs 와 g 이상 떨어진 첫 값. 없으면 가장 먼 값.
        let pick = |base: f32, lo: f32, hi: f32, cs: &[f32], first: usize| -> f32 {
            let mut k = first;
            while k as f32 * g <= hi - lo {
                let step = k as f32 * g;
                let candidates: &[f32] = if k == 0 {
                    &[base]
                } else {
                    &[base + step, base - step]
                };
                for &v in candidates {
                    if v >= lo && v <= hi && dist(v, cs) >= g {
                        return v;
                    }
                }
                k += 1;
            }
            let (mut best, mut far, mut v) = (lo, -1.0f32, lo);
            while v <= hi {
                let n = dist(v, cs);
                if n > far {
                    far = n;
                    best = v;
                }
                v += 1.0;
            }
            best
        };
        // li 와 lj 사이 층을 가로지르는 통로: 막힌 범위(틀 ± fg, 구간 ± g)를 합친 뒤 양 끝에 가장 가까운 빈 자리.
        let corridor = |li: usize, lj: usize, cs: f32, ct: f32, keep: &[f32]| -> f32 {
            let mut spans: Vec<(f32, f32)> = Vec::new();
            for layer in by_layer.iter().take(lj).skip(li + 1) {
                for f in layer {
                    spans.push((f.c0 - fg, f.c1 + fg));
                }
            }
            for c in keep {
                spans.push((c - g, c + g));
            }
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f32, f32)> = Vec::new();
            for s in spans {
                match merged.last_mut() {
                    Some(m) if s.0 < m.1 => m.1 = m.1.max(s.1),
                    _ => merged.push(s),
                }
            }
            let free = |v: f32| !merged.iter().any(|(a, b)| v > *a && v < *b);
            let mut best = cs;
            let mut cost = f32::INFINITY;
            let ends_of = merged.iter().flat_map(|(a, b)| [*a, *b]);
            for v in [cs, ct].into_iter().chain(ends_of) {
                if !free(v) {
                    continue;
                }
                let own = v == cs || v == ct;
                let c = (v - cs).abs() + (v - ct).abs() + if own { 0.0 } else { 0.5 };
                if c < cost {
                    cost = c;
                    best = v;
                }
            }
            best
        };
        let clean = |q: Vec<(f32, f32)>| -> Vec<(f32, f32)> {
            let mut q = q;
            q.dedup();
            let n = q.len();
            (0..n)
                .filter(|&i| {
                    i == 0
                        || i == n - 1
                        || !((q[i - 1].0 == q[i].0 && q[i].0 == q[i + 1].0)
                            || (q[i - 1].1 == q[i].1 && q[i].1 == q[i + 1].1))
                })
                .map(|i| q[i])
                .collect()
        };
        let keep_runs = |runs: &mut Vec<Run>, q: &[(f32, f32)]| {
            for w in q.windows(2) {
                if w[0].1 == w[1].1 {
                    runs.push(Run {
                        c: w[0].1,
                        lo: w[0].0.min(w[1].0),
                        hi: w[0].0.max(w[1].0),
                    });
                }
            }
        };
        let screen = |q: &[(f32, f32)]| -> Vec<(f32, f32)> {
            q.iter()
                .map(|&(a, c)| if self.td { (c, a) } else { (a, c) })
                .collect()
        };

        let lane_needs = self.run.lane_needs.value();
        for (j, job) in self.shape.jobs.iter().enumerate() {
            for &need in &job.needs {
                if need >= frames.len() || need == j {
                    continue;
                }
                let (fa, fb) = (&frames[need], &frames[j]);
                let (a, b) = (self.span(fa), self.span(fb));
                let (cs, ct) = ((a.c0 + a.c1) / 2.0, (b.c0 + b.c1) / 2.0);
                let x1 = ends[fa.layer] + lane_needs;
                let q = if fb.layer <= fa.layer + 1 {
                    if (cs - ct).abs() < 1.0 {
                        vec![(a.a1, cs), (b.a0, ct)]
                    } else {
                        vec![(a.a1, cs), (x1, cs), (x1, ct), (b.a0, ct)]
                    }
                } else {
                    let cc = corridor(fa.layer, fb.layer, cs, ct, &[]);
                    let x2 = ends[fb.layer - 1] + lane_needs;
                    vec![
                        (a.a1, cs),
                        (x1, cs),
                        (x1, cc),
                        (x2, cc),
                        (x2, ct),
                        (b.a0, ct),
                    ]
                };
                let q = clean(q);
                keep_runs(&mut runs, &q);
                out.push(RawFrameEdge {
                    from: need,
                    to: FrameEdgeTarget::Frame(j),
                    points: screen(&q),
                });
            }
        }

        let step = self.run.lane_step.value();
        let mut lane = |gi: usize, p: f32, q: f32, reach: &mut [f32]| -> f32 {
            let (lo, hi) = (p.min(q), p.max(q));
            let mut k = 0;
            while lanes[gi]
                .iter()
                .any(|t| t.k == k && hi.min(t.hi) - lo.max(t.lo) > -g)
            {
                k += 1;
            }
            lanes[gi].push(Lane { k, lo, hi });
            let off = lane0 + k as f32 * step;
            reach[gi] = reach[gi].max(off);
            ends[gi] + off
        };
        for &(from, node) in &self.shape.from_job {
            let (Some(f), Some(p)) = (frames.get(from), pos.get(node)) else {
                continue;
            };
            let s = self.span(f);
            let li = f.layer;
            let target_job = self
                .shape
                .jobs
                .iter()
                .position(|job| job.nodes.contains(&node));
            let lj = target_job.map_or(li + 1, |j| self.row_of[j]);
            let (ta, t0) = if self.td { (p.1, p.0) } else { (p.0, p.1) };
            let t1 = t0
                + if self.td {
                    self.node_size.0
                } else {
                    self.node_size.1
                };
            if lj <= li {
                // 앞 층이나 같은 층으로 가는 선은 제출 검사가 막는다. 그려야 하면 곧게 잇는다.
                let ct = (t0 + t1) / 2.0;
                out.push(RawFrameEdge {
                    from,
                    to: FrameEdgeTarget::Node(node),
                    points: screen(&[(s.a1, ct.clamp(s.c0, s.c1)), (ta, ct)]),
                });
                continue;
            }
            let skip = lj > li + 1;
            let before = ends[lj - 1];
            let ct = pick((t0 + t1) / 2.0, t0 + g, t1 - g, &over(&runs, before, ta), 1);
            let next_start = starts
                .get(li + 1)
                .copied()
                .unwrap_or(ends[li] + self.layer_gap);
            let base = ct.min(s.c1 - g).max(s.c0 + g);
            let cs = pick(base, s.c0 + g, s.c1 - g, &over(&runs, s.a1, next_start), 0);
            let q = if !skip {
                if (cs - ct).abs() < 1.0 {
                    vec![(s.a1, cs), (ta, ct)]
                } else {
                    let x1 = lane(li, cs, ct, &mut reach);
                    vec![(s.a1, cs), (x1, cs), (x1, ct), (ta, ct)]
                }
            } else {
                let keep = over(&runs, ends[li], starts[lj]);
                let cc = corridor(li, lj, cs, ct, &keep);
                let x1 = lane(li, cs, cc, &mut reach);
                let x2 = lane(lj - 1, cc, ct, &mut reach);
                vec![(s.a1, cs), (x1, cs), (x1, cc), (x2, cc), (x2, ct), (ta, ct)]
            };
            let q = clean(q);
            keep_runs(&mut runs, &q);
            out.push(RawFrameEdge {
                from,
                to: FrameEdgeTarget::Node(node),
                points: screen(&q),
            });
        }
        (out, reach)
    }
}

/// needs 의 가장 긴 경로로 정한 job 의 층. 반복은 job 수로 막아 순환에서도 끝난다.
fn layers_by_needs(jobs: &[RunJob]) -> Vec<usize> {
    let mut layer = vec![0usize; jobs.len()];
    for _ in 0..jobs.len() {
        let mut moved = false;
        for (j, job) in jobs.iter().enumerate() {
            for &need in &job.needs {
                if need < jobs.len() && need != j && layer[j] <= layer[need] {
                    layer[j] = layer[need] + 1;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    layer
}

/// 노드 사이 선을 입력 순서대로. 같은 job 안의 선은 안쪽 그래프의 경로를 틀 안 자리(`offsets`)로
/// 옮기고, 그 밖의 선은 카드 가운데를 곧게 잇는다.
fn node_edges(
    edges: &[(usize, usize)],
    job_of: &[usize],
    local: &[usize],
    inner: &[(Vec<usize>, GraphLayout)],
    offsets: &[(f32, f32)],
    pos: &[(f32, f32)],
    cfg: &LayoutConfig,
) -> Vec<EdgeRoute> {
    let (nw, nh) = (cfg.node_size.0.value(), cfg.node_size.1.value());
    let centre = |n: usize| {
        pos.get(n).map_or((LogicalPx(0.0), LogicalPx(0.0)), |p| {
            (LogicalPx(p.0 + nw / 2.0), LogicalPx(p.1 + nh / 2.0))
        })
    };
    edges
        .iter()
        .map(|&(a, b)| {
            let inside = job_of
                .get(a)
                .zip(job_of.get(b))
                .filter(|(x, y)| x == y)
                .and_then(|(j, _)| {
                    let (members, g) = &inner[*j];
                    let (la, lb) = (local[a], local[b]);
                    let route = g.edges.iter().find(|r| r.from == la && r.to == lb)?;
                    debug_assert_eq!(members.get(la), Some(&a));
                    let (dx, dy) = offsets[*j];
                    let points = route
                        .points
                        .iter()
                        .map(|(x, y)| (LogicalPx(x.value() + dx), LogicalPx(y.value() + dy)))
                        .collect();
                    Some((points, route.back))
                });
            let (points, back) = inside.unwrap_or_else(|| (vec![centre(a), centre(b)], false));
            EdgeRoute {
                from: a,
                to: b,
                points,
                back,
            }
        })
        .collect()
}
