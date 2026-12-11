//! 실행 레이아웃: 틀과 노드의 포함 관계, job 선의 끝점과 간격, 모양만으로 정해지는 좌표.

use tasty_type_geometry::length::LogicalPx;

use crate::{
    FrameEdgeTarget, GraphLayout, LayoutConfig, Orientation, RunJob, RunLayoutConfig, RunShape,
    layout_run,
};

/// 디자인 표본의 실행: build → (test, review, docs) → publish(test, review), site(docs), notify(docs).
/// review·publish·notify 의 task 하나씩이 앞 job 의 결과를 읽는다.
fn sample() -> (Vec<String>, Vec<(usize, usize)>, RunShape) {
    let ids: Vec<String> = [
        "b_compile",
        "b_pack",
        "t_unit",
        "t_e2e",
        "r_check",
        "d_build",
        "p_upload",
        "p_tag",
        "s_deploy",
        "n_report",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let edges = vec![(0, 1), (6, 7)];
    let job = |needs: &[usize], nodes: &[usize]| RunJob {
        needs: needs.to_vec(),
        nodes: nodes.to_vec(),
    };
    let shape = RunShape {
        jobs: vec![
            job(&[], &[0, 1]),
            job(&[0], &[2, 3]),
            job(&[0], &[4]),
            job(&[0], &[5]),
            job(&[1, 2], &[6, 7]),
            job(&[3], &[8]),
            job(&[3], &[9]),
        ],
        from_job: vec![(0, 4), (1, 6), (3, 9)],
    };
    (ids, edges, shape)
}

fn lay(orientation: Orientation) -> (GraphLayout, RunShape, LayoutConfig) {
    let (ids, edges, shape) = sample();
    let cfg = LayoutConfig {
        orientation,
        ..LayoutConfig::default()
    };
    let out = layout_run(&ids, &edges, &shape, &cfg);
    (out, shape, cfg)
}

fn v(p: LogicalPx) -> f32 {
    p.value()
}

#[test]
fn every_node_sits_inside_its_frame_under_the_header() {
    for orientation in [Orientation::TopDown, Orientation::LeftRight] {
        let (out, shape, cfg) = lay(orientation);
        let run = RunLayoutConfig::default();
        assert_eq!(out.frames.len(), shape.jobs.len());
        for (j, job) in shape.jobs.iter().enumerate() {
            let f = out.frames[j];
            for &n in &job.nodes {
                let p = &out.nodes[n];
                assert!(
                    v(p.x) >= v(f.x) + v(run.job_padding) - 0.01,
                    "{orientation:?} {n}"
                );
                assert!(
                    v(p.y) >= v(f.y) + v(run.job_head_height) + v(run.job_padding) - 0.01,
                    "{orientation:?} {n}"
                );
                assert!(
                    v(p.x) + v(cfg.node_size.0) <= v(f.x) + v(f.w) - v(run.job_padding) + 0.01,
                    "{orientation:?} {n}"
                );
                assert!(
                    v(p.y) + v(cfg.node_size.1) <= v(f.y) + v(f.h) - v(run.job_padding) + 0.01,
                    "{orientation:?} {n}"
                );
            }
        }
    }
}

#[test]
fn frames_do_not_overlap_and_layers_follow_needs() {
    for orientation in [Orientation::TopDown, Orientation::LeftRight] {
        let (out, shape, _) = lay(orientation);
        for a in 0..out.frames.len() {
            for b in a + 1..out.frames.len() {
                let (p, q) = (out.frames[a], out.frames[b]);
                let apart = v(p.x) + v(p.w) <= v(q.x)
                    || v(q.x) + v(q.w) <= v(p.x)
                    || v(p.y) + v(p.h) <= v(q.y)
                    || v(q.y) + v(q.h) <= v(p.y);
                assert!(apart, "{orientation:?} frames {a} and {b} overlap");
            }
        }
        for (j, job) in shape.jobs.iter().enumerate() {
            for &need in &job.needs {
                assert!(out.frames[need].layer < out.frames[j].layer);
            }
        }
    }
}

/// 선은 직교이고, needs 는 틀의 먼 쪽 가운데에서 나와 도착 틀의 가까운 쪽 가운데로 들어간다.
#[test]
fn needs_edges_run_centre_to_centre_and_every_route_is_orthogonal() {
    let (out, shape, _) = lay(Orientation::TopDown);
    let needs: usize = shape.jobs.iter().map(|j| j.needs.len()).sum();
    assert_eq!(out.frame_edges.len(), needs + shape.from_job.len());
    for e in &out.frame_edges {
        for w in e.points.windows(2) {
            assert!(
                v(w[0].0) == v(w[1].0) || v(w[0].1) == v(w[1].1),
                "diagonal segment in {e:?}"
            );
        }
        let (first, last) = (e.points[0], e.points[e.points.len() - 1]);
        let f = out.frames[e.from];
        assert!(
            (v(first.1) - (v(f.y) + v(f.h))).abs() < 0.01,
            "leaves the far side"
        );
        if let FrameEdgeTarget::Frame(to) = e.to {
            let t = out.frames[to];
            assert!((v(first.0) - (v(f.x) + v(f.w) / 2.0)).abs() < 0.01);
            assert!((v(last.0) - (v(t.x) + v(t.w) / 2.0)).abs() < 0.01);
            assert!((v(last.1) - v(t.y)).abs() < 0.01);
        }
    }
}

/// from_job 선은 task 의 가까운 변으로 들어가고, 나란한 다른 선과 같은 줄을 쓰지 않는다.
#[test]
fn from_job_edges_enter_the_task_and_share_no_line_with_another_edge() {
    for orientation in [Orientation::TopDown, Orientation::LeftRight] {
        let (out, _, cfg) = lay(orientation);
        let td = orientation == Orientation::TopDown;
        let run = RunLayoutConfig::default();
        // 흐름 방향으로 뻗은 구간: (가로지르는 좌표, 시작, 끝, 선 번호)
        let mut stretches = Vec::new();
        for (i, e) in out.frame_edges.iter().enumerate() {
            for w in e.points.windows(2) {
                let (a0, c0) = if td {
                    (v(w[0].1), v(w[0].0))
                } else {
                    (v(w[0].0), v(w[0].1))
                };
                let (a1, c1) = if td {
                    (v(w[1].1), v(w[1].0))
                } else {
                    (v(w[1].0), v(w[1].1))
                };
                if c0 == c1 && a0 != a1 {
                    stretches.push((c0, a0.min(a1), a0.max(a1), i));
                }
            }
            if let FrameEdgeTarget::Node(n) = e.to {
                let p = &out.nodes[n];
                let last = e.points[e.points.len() - 1];
                let (along, across, lo, size) = if td {
                    (v(last.1), v(last.0), v(p.x), v(cfg.node_size.0))
                } else {
                    (v(last.0), v(last.1), v(p.y), v(cfg.node_size.1))
                };
                assert!((along - if td { v(p.y) } else { v(p.x) }).abs() < 0.01);
                assert!(across >= lo + v(run.port_gap) - 0.01, "{orientation:?}");
                assert!(
                    across <= lo + size - v(run.port_gap) + 0.01,
                    "{orientation:?}"
                );
            }
        }
        for a in 0..stretches.len() {
            for b in a + 1..stretches.len() {
                let (p, q) = (stretches[a], stretches[b]);
                let from_job = |i: usize| matches!(out.frame_edges[i].to, FrameEdgeTarget::Node(_));
                if p.3 == q.3 || !(from_job(p.3) || from_job(q.3)) {
                    continue;
                }
                let overlap = p.2.min(q.2) - p.1.max(q.1);
                if overlap > 0.0 {
                    assert!(
                        (p.0 - q.0).abs() >= v(run.port_gap) - 0.01,
                        "{orientation:?} edges {} and {} run within the port gap",
                        p.3,
                        q.3
                    );
                }
            }
        }
    }
}

/// 층을 건너뛰는 선은 지나는 층의 틀 안으로 들어가지 않는다.
#[test]
fn a_skipping_edge_stays_clear_of_the_frames_it_passes() {
    let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    let job = |needs: &[usize], nodes: &[usize]| RunJob {
        needs: needs.to_vec(),
        nodes: nodes.to_vec(),
    };
    // a → b → c 이고 c 는 a 도 필요로 하며 a 의 결과를 읽는다.
    let shape = RunShape {
        jobs: vec![job(&[], &[0]), job(&[0], &[1]), job(&[0, 1], &[2])],
        from_job: vec![(0, 2)],
    };
    let cfg = LayoutConfig {
        orientation: Orientation::TopDown,
        ..LayoutConfig::default()
    };
    let out = layout_run(&ids, &[], &shape, &cfg);
    let mid = out.frames[1];
    for e in out.frame_edges.iter().filter(|e| e.from == 0) {
        let to_last = matches!(e.to, FrameEdgeTarget::Frame(2) | FrameEdgeTarget::Node(2));
        if !to_last {
            continue;
        }
        for w in e.points.windows(2) {
            let (x0, x1) = (v(w[0].0).min(v(w[1].0)), v(w[0].0).max(v(w[1].0)));
            let (y0, y1) = (v(w[0].1).min(v(w[1].1)), v(w[0].1).max(v(w[1].1)));
            let inside = x1 > v(mid.x)
                && x0 < v(mid.x) + v(mid.w)
                && y1 > v(mid.y)
                && y0 < v(mid.y) + v(mid.h);
            assert!(!inside, "segment {w:?} enters the middle frame");
        }
    }
    assert!(
        out.nodes.iter().all(|n| v(n.x) >= 0.0),
        "밖으로 도는 통로만큼 전체가 옮겨진다"
    );
    assert!(
        out.frame_edges
            .iter()
            .all(|e| e.points.iter().all(|p| v(p.0) >= -0.01))
    );
}

/// 노드 사이 선은 입력과 같은 수·순서이고, job 이 없으면 일반 레이아웃이다.
#[test]
fn node_edges_keep_their_order_and_a_shape_without_jobs_is_a_plain_layout() {
    let (out, _, _) = lay(Orientation::TopDown);
    assert_eq!(
        out.edges.iter().map(|e| (e.from, e.to)).collect::<Vec<_>>(),
        vec![(0, 1), (6, 7)]
    );
    let (ids, edges, _) = sample();
    let plain = layout_run(&ids, &edges, &RunShape::default(), &LayoutConfig::default());
    assert!(plain.frames.is_empty() && plain.frame_edges.is_empty());
    assert_eq!(plain.nodes.len(), ids.len());
}
