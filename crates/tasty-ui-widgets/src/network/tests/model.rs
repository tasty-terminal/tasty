use super::*;
use ReachKind::*;
fn map(r: Reach) -> ReachMap {
    ReachMap::from([("a".into(), Some(r))])
}
#[test]
fn first_matching_state_wins() {
    let mut n = node("a", 0);
    n.state = NodeConfigState::Rejected;
    let mut r = Reach {
        reachable: true,
        ..Default::default()
    };
    assert_eq!(judge(&n, Some(&map(r.clone()))).kind, Local);
    n.depth = Some(1);
    assert_eq!(judge(&n, None).kind, Outside);
    n.state = NodeConfigState::Connected;
    assert_eq!(judge(&n, None).kind, Unknown);
    assert_eq!(judge(&n, Some(&map(r.clone()))).kind, First);
    r.since = Some("09:30".into());
    assert_eq!(judge(&n, Some(&map(r.clone()))).kind, Retry);
    n.depth = Some(2);
    assert_eq!(judge(&n, Some(&map(r.clone()))).kind, Ok);
    r.reachable = false;
    assert_eq!(judge(&n, Some(&map(r.clone()))).kind, Silent);
    r.behind = Some("hub".into());
    assert_eq!(judge(&n, Some(&map(r))).kind, Blocked);
}
#[test]
fn current_reach_none_empty_and_missing_are_unknown() {
    let mut outside = node("x", 1);
    outside.state = NodeConfigState::Left;
    let list = machines(&NetworkGraph {
        nodes: vec![node("root", 0), node("a", 1), outside],
        ..Default::default()
    });
    for reach in [
        None,
        Some(ReachMap::new()),
        Some(ReachMap::from([("root".into(), None)])),
        Some(ReachMap::from([("a".into(), None)])),
    ] {
        let kinds = list
            .iter()
            .map(|m| judge_on(MapView::Current, m, reach.as_ref()).unwrap().kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, [Local, Unknown, Outside]);
        let counts = tally(&list, reach.as_ref());
        assert_eq!(counts[5].1, ["a"]);
        assert_eq!(counts[6].1, ["x"]);
        assert!(counts[..5].iter().all(|(_, ids)| ids.is_empty()));
    }
    assert_eq!(judge(&list[1], Some(&map(Reach::default()))).kind, Silent);
}
#[test]
fn failed_map_never_uses_reach() {
    for reach in [None, Some(ReachMap::new()), Some(map(Reach::default()))] {
        for n in [node("root", 0), node("a", 1)] {
            assert!(judge_on(MapView::Attempt, &n, reach.as_ref()).is_none())
        }
    }
}
#[test]
fn merges_device_aliases_but_preserves_unknown_targets() {
    let named = |hub: &str, name: &str, id: Option<&str>| NetworkNode {
        id: id.map(String::from),
        names: vec![NodeName {
            hub: hub.into(),
            machine: name.into(),
        }],
        ..Default::default()
    };
    let list = machines(&NetworkGraph {
        nodes: vec![
            named("a", "box", Some("x")),
            named("b", "gpu", Some("x")),
            named("a", "box", Some("y")),
            named("a", "nas", None),
            named("b", "nas", None),
        ],
        ..Default::default()
    });
    assert_eq!(list.len(), 4);
    assert_eq!(list[0].names.len(), 2);
    assert_ne!(list[2].key, list[3].key);
}
#[test]
fn cycles_are_cut_only_for_placement() {
    let mut a = node("a", 1);
    a.parent = Some("b".into());
    let mut b = node("b", 2);
    b.parent = Some("a".into());
    let g = NetworkGraph {
        nodes: vec![a, b],
        ..Default::default()
    };
    let tree = topology(&g);
    let layout = tree.layout(&Default::default());
    assert!(layout.has_cycle);
    assert_eq!(tree.up, [Some(1), None]);
    assert!(path_to(&tree.list, "a").is_none());
    assert_eq!(step_from(&tree, &layout, 0, Step::Up), Some(1));
    assert_eq!(step_from(&tree, &layout, 1, Step::Down), Some(0));
}
#[test]
fn paths_keys_and_positions_follow_shape_only() {
    let mut g = NetworkGraph {
        nodes: vec![node("root", 0), node("a", 1), node("b", 1)],
        ..Default::default()
    };
    let tree = topology(&g);
    let layout = tree.layout(&Default::default());
    assert_eq!(path_to(&tree.list, "b").unwrap(), ["root", "b"]);
    for (i, k, j) in [
        (0, Step::Down, 1),
        (1, Step::Right, 2),
        (2, Step::Left, 1),
        (2, Step::Home, 0),
        (0, Step::End, 2),
    ] {
        assert_eq!(step_from(&tree, &layout, i, k), Some(j));
    }
    g.nodes[1].state = NodeConfigState::Left;
    assert_eq!(layout, topology(&g).layout(&Default::default()));
}
#[test]
fn amounts_add_reserved_and_direct_once() {
    let cpu = axis_use(
        Resource::Cpu,
        Axis {
            budget: Some(8000),
            used: 2000,
            direct: 1000,
        },
    );
    assert_eq!(cpu.amount, "3 / 8");
    assert_eq!(cpu.unit, Some("cores"));
    assert_eq!(cpu.ratio, Some(0.375));
    let mem = axis_use(
        Resource::Memory,
        Axis {
            budget: Some(16384),
            used: 4096,
            direct: 2048,
        },
    );
    assert_eq!(mem.amount, "6 / 16");
    assert_eq!(mem.unit, Some("GiB"));
}
#[test]
fn unlimited_zero_over_mixed_units_and_small_amounts() {
    let cpu = |budget, used| {
        axis_use(
            Resource::Cpu,
            Axis {
                budget,
                used,
                direct: 0,
            },
        )
    };
    assert_eq!(cpu(None, 1000).ratio, None);
    assert!(cpu(None, 1000).one);
    assert_eq!(cpu(Some(0), 1000).ratio, None);
    assert_eq!(cpu(Some(0), 1000).amount, "1 / 0");
    assert_eq!(cpu(Some(8000), 9000).over.as_deref(), Some("1"));
    assert_eq!(cpu(Some(8000), 9000).ratio, Some(1.));
    assert_eq!(cpu(None, 1).amount, "0.001");
    let mem = |used| {
        axis_use(
            Resource::Memory,
            Axis {
                budget: Some(4096),
                used,
                direct: 0,
            },
        )
    };
    assert_eq!(mem(512).amount, "512 MiB / 4 GiB");
    assert_eq!(mem(512).unit, None);
    assert_eq!(mem(0).amount, "0 / 4");
}
#[test]
fn read_state_distinguishes_earlier_values() {
    let data = BudgetValues {
        at: "09:40".into(),
        cpu: Axis::default(),
        memory: Axis::default(),
    };
    use BudgetState::*;
    assert_eq!(budget_state(None), Loading);
    for (b, state) in [
        (BudgetRead::Loading(None), Loading),
        (BudgetRead::Loading(Some(data.clone())), Refreshing),
        (BudgetRead::Ready(data.clone()), Ok),
        (
            BudgetRead::Failed {
                reason: String::new(),
                previous: Some(data),
            },
            Stale,
        ),
        (
            BudgetRead::Failed {
                reason: String::new(),
                previous: None,
            },
            Failed,
        ),
    ] {
        assert_eq!(budget_state(Some(&b)), state);
    }
}
#[test]
fn limits_reject_out_of_range_without_clamping() {
    for l in LIMITS {
        for bad in [
            "",
            "1.5",
            "+10",
            " 10",
            &(l.min - 1).to_string(),
            &(l.max + 1).to_string(),
        ] {
            assert_eq!(field_value(l, bad), None)
        }
        for n in [l.min, l.max, l.initial] {
            assert_eq!(field_value(l, &n.to_string()), Some(n))
        }
    }
    let mut v = "6s0-1".to_string();
    digits_only(&mut v);
    assert_eq!(v, "601");
}

#[test]
fn cached_coordinates_change_with_parent_and_link_kind_only() {
    let mut view = crate::GraphView::default();
    let mut graph = NetworkGraph {
        nodes: vec![node("root", 0), node("a", 1), node("b", 1)],
        links: vec![NetworkLink {
            from: "a".into(),
            to: Some("b".into()),
            machine: "gpu".into(),
            result: LinkResult::Reached,
            detail: None,
        }],
        ..Default::default()
    };
    let mut cached =
        |graph: &NetworkGraph| view.layout(Some(&topology(graph)), &Default::default());
    let a = cached(&graph);
    graph.nodes[1].state = NodeConfigState::Left;
    assert!(std::sync::Arc::ptr_eq(&a, &cached(&graph)));
    graph.links[0].result = LinkResult::Failed(NodeConfigState::NoResponse);
    let b = cached(&graph);
    assert!(!std::sync::Arc::ptr_eq(&a, &b));
    graph.nodes[2].parent = Some("a".into());
    let c = cached(&graph);
    assert_ne!(b.nodes[2].layer, c.nodes[2].layer);
}
