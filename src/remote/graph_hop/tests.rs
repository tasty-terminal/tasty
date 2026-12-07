use super::*;
use routing::{Destination, Router, Target};
#[cfg(feature = "gui")]
use tasty_ipc::graph_hop::{Address, Alias, Node, NodeKey};
use tasty_ipc::graph_hop::{Piece, Query};

fn tree(s: u32) -> Query {
    Query::Tree {
        surface: s,
        full_tree: false,
    }
}
#[test]
fn a_route_is_bound_to_its_issuer_epoch_target_and_original_basis() {
    let now = Instant::now();
    let mut r = Router::default();
    let from = Peer::Holder(1, 3);
    let to = Peer::Holder(2, 5);
    r.peers.insert(to, "server".into());
    let id = r
        .grant(
            from,
            &tree(7),
            Target {
                peer: to,
                instance: "server".into(),
                query: tree(2),
            },
            now,
        )
        .unwrap();
    assert!(matches!(
        r.follow(Peer::Holder(1, 4), &id, now),
        Err(Gap::Refused)
    ));
    let (basis, target) = r.follow(from, &id, now).unwrap();
    assert_eq!(basis, tree(7));
    assert_eq!(target.query, tree(2));
    assert!(matches!(
        r.follow(from, &id, now + std::time::Duration::from_secs(31)),
        Err(Gap::Stale)
    ));
    r.peers.remove(&to);
    assert!(matches!(r.follow(from, &id, now), Err(Gap::Disconnected)));
}
#[test]
fn two_peers_can_reuse_a_request_id_and_late_results_do_not_cross_streams() {
    let now = Instant::now();
    let mut r = Router::default();
    let target = Peer::Holder(8, 11);
    r.peers.insert(target, "c".into());
    for owner in [Peer::Holder(1, 1), Peer::Holder(2, 2)] {
        r.send(
            Target {
                peer: target,
                instance: "c".into(),
                query: tree(17),
            },
            1,
            Destination::Relay(owner, 1, tree(7)),
            now,
        )
        .unwrap();
    }
    let sends = std::mem::take(&mut r.outgoing);
    for (i, (_, msg)) in sends.into_iter().enumerate() {
        let GraphHopMsg::GraphHopRequest { request_id, .. } = msg else {
            panic!("request");
        };
        r.finish(
            Peer::Holder(8, 12),
            request_id,
            "c",
            Ok(Piece::default()),
            now,
        );
        assert!(r.outgoing.is_empty());
        r.finish(target, request_id, "c", Ok(Piece::default()), now);
        assert_eq!(
            r.outgoing.pop_front().unwrap().0,
            Peer::Holder(i as u32 + 1, i as u128 + 1)
        );
    }
}
#[cfg(feature = "gui")]
#[test]
fn remote_aliases_keep_the_real_parent_even_when_all_hosts_use_surface_seven() {
    fn at(machine: &str) -> Address {
        Address {
            instance: machine.into(),
            surface: 7,
        }
    }
    fn node(a: &str, parent: Option<&str>) -> Node {
        Node {
            index: None,
            id: NodeKey::Surface(at(a)),
            parent: parent.map(|p| NodeKey::Surface(at(p))),
            workspace: None,
            nickname: None,
            role: None,
            cwd: None,
            state: None,
            evidence: None,
            confidence: None,
            last_report_at: None,
        }
    }
    let nodes = mirrors::canonical_nodes(Piece {
        nodes: vec![node("b", Some("a")), node("c", None)],
        aliases: vec![Alias {
            mirror: at("b"),
            original: at("c"),
            profile: None,
        }],
        frontiers: vec![],
    });
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, NodeKey::Surface(at("c")));
    assert_eq!(nodes[0].parent, Some(NodeKey::Surface(at("a"))));
}

#[cfg(feature = "gui")]
#[test]
fn a_holder_grant_is_rechecked_after_the_original_surface_changes_holder() {
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    let sid = engine.workspace_at(0).unwrap().all_surface_ids()[0];
    let hub = StreamHub::new();
    let _sink = hub.register(7654);
    let peer = holder(&hub, 7654).unwrap();
    let next = Peer::Holder(7655, 77);
    let route = {
        let mut st = state();
        st.router.peers.insert(next, "downstream".into());
        st.router
            .grant(
                peer,
                &tree(sid),
                Target {
                    peer: next,
                    instance: "downstream".into(),
                    query: tree(99),
                },
                Instant::now(),
            )
            .unwrap()
    };
    engine.live.occupancy.acquire(sid, 7656).unwrap();
    let world = world::World::capture([engine.as_ref()]);
    assert!(answer(
        &mut engine,
        peer,
        44,
        &Query::Follow { route },
        2,
        &hub,
        &world
    ));
    let mut st = state();
    let at = st
        .router
        .outgoing
        .iter()
        .position(|(p, m)| {
            *p == peer && matches!(m, GraphHopMsg::GraphHopResult { request_id: 44, .. })
        })
        .unwrap();
    assert!(matches!(
        st.router.outgoing.remove(at).unwrap().1,
        GraphHopMsg::GraphHopResult {
            result: Err(Gap::Refused),
            ..
        }
    ));
    st.router.peers.remove(&next);
}

#[cfg(feature = "gui")]
#[test]
fn aggregate_limit_marks_the_rejected_link_and_keeps_previously_reached_nodes() {
    use tasty_ipc::graph_hop::MAX_NODES;
    let now = Instant::now();
    let peer = Peer::Holder(1, 1);
    let addr = |i| Address {
        instance: "remote".into(),
        surface: i,
    };
    let node = |i| Node {
        id: NodeKey::Surface(addr(i)),
        index: None,
        parent: None,
        workspace: None,
        nickname: None,
        role: None,
        cwd: None,
        state: None,
        evidence: None,
        confidence: None,
        last_report_at: None,
    };
    let mut merged = HashMap::new();
    let mut aliases = Vec::new();
    let mut more = node(1);
    more.parent = Some(NodeKey::Surface(addr(0)));
    more.index = Some(3);
    for n in [node(1), more] {
        routing::merge_piece(
            &mut merged,
            &mut aliases,
            Piece {
                nodes: vec![n],
                ..Default::default()
            },
        )
        .unwrap();
    }
    assert_eq!(merged[&NodeKey::Surface(addr(1))].index, Some(3));
    assert_eq!(
        merged[&NodeKey::Surface(addr(1))].parent,
        Some(NodeKey::Surface(addr(0)))
    );
    let mut router = Router::default();
    router.peers.insert(peer, "remote".into());
    let mut walk = routing::Walk::new();
    for i in 0..MAX_NODES as u32 {
        let n = node(i);
        walk.nodes.insert(n.id.clone(), n);
    }
    router.roots.insert(1, walk);
    let via = Frontier {
        at: addr(0),
        upward: false,
        route: None,
        gap: None,
        profile: None,
    };
    router
        .send(
            Target {
                peer,
                instance: "remote".into(),
                query: tree(0),
            },
            2,
            Destination::Root(1, 2, Some(via.clone())),
            now,
        )
        .unwrap();
    let id = *router.calls.keys().next().unwrap();
    router.finish(
        peer,
        id,
        "remote",
        Ok(Piece {
            nodes: vec![node(0), node(MAX_NODES as u32)],
            ..Default::default()
        }),
        now,
    );
    let walk = &router.roots[&1];
    assert!(walk.done && walk.error.is_none());
    assert_eq!(walk.nodes.len(), MAX_NODES);
    assert!(
        !walk
            .nodes
            .contains_key(&NodeKey::Surface(addr(MAX_NODES as u32)))
    );
    assert_eq!(
        walk.gaps,
        vec![Frontier {
            gap: Some(Gap::Limit),
            ..via
        }]
    );
}
