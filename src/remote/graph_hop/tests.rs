use super::*;
use routing::{Destination, Router, Target};
use tasty_ipc::graph_hop::{Address, Alias, Node, NodeKey, Piece, Query};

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
            id: NodeKey::Surface(at(a)),
            parent: parent.map(|p| NodeKey::Surface(at(p))),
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
        }],
        frontiers: vec![],
    });
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, NodeKey::Surface(at("c")));
    assert_eq!(nodes[0].parent, Some(NodeKey::Surface(at("a"))));
}
