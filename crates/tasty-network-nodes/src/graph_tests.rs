use super::*;
use crate::wire::{ConfigureResponse, ROLE_LEAF, Stop};

fn config() -> ConfigRecord {
    ConfigRecord {
        config_id: "c1".into(),
        configured_at_ms: 1,
        max_depth: 5,
        exclude: Vec::new(),
        timeout_ms: 10_000,
        max_response_bytes: 1024 * 1024,
        outcome: Outcome::Completed,
    }
}

fn info(id: &str, role: &str) -> NodeInfo {
    NodeInfo {
        device_id: id.into(),
        role: role.into(),
        version: Some("0.1.0".into()),
        labels: Some(vec![format!("label.{id}")]),
        stop: None,
    }
}

fn reached(machine: &str, id: &str, role: &str, links: Vec<LinkReport>) -> LinkReport {
    LinkReport {
        machine: machine.into(),
        result: LinkResult::Reached,
        to: Some(id.into()),
        detail: None,
        response: Some(ConfigureResponse {
            node: info(id, role),
            too_large: false,
            links_unread: false,
            links,
        }),
    }
}

fn failed(machine: &str, to: Option<&str>, result: LinkResult) -> LinkReport {
    LinkReport {
        machine: machine.into(),
        result,
        to: to.map(str::to_string),
        detail: Some("why".into()),
        response: None,
    }
}

fn node<'a>(graph: &'a Graph, id: &str) -> &'a Node {
    graph
        .nodes
        .iter()
        .find(|node| node.device_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no node {id}"))
}

#[test]
fn a_master_that_never_configured_has_only_itself() {
    let graph = Graph::of_master_alone(config(), &info("m", ROLE_MASTER), 7);
    assert_eq!(graph.nodes.len(), 1);
    assert_eq!(graph.links, Vec::new());
    let master = node(&graph, "m");
    assert_eq!(master.state, NodeState::Connected);
    assert_eq!((master.depth, master.parent.clone()), (Some(0), None));
    assert_eq!(graph.config.outcome, Outcome::Completed);
}

#[test]
fn one_hop_answers_become_depth_one_nodes_under_the_master() {
    let links = [
        reached("alpha", "a", ROLE_LEAF, Vec::new()),
        reached("beta", "b", ROLE_HUB, Vec::new()),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 9);
    assert_eq!(graph.nodes.len(), 3);
    assert_eq!(graph.links.len(), 2);
    for (id, role, machine) in [("a", ROLE_LEAF, "alpha"), ("b", ROLE_HUB, "beta")] {
        let node = node(&graph, id);
        assert_eq!(node.state, NodeState::Connected);
        assert_eq!(node.depth, Some(1));
        assert_eq!(node.parent.as_deref(), Some("m"));
        assert_eq!(node.role.as_deref(), Some(role));
        assert_eq!(node.labels, vec![format!("label.{id}")]);
        assert_eq!(node.labels_read_at_ms, Some(9));
        assert_eq!(
            node.names,
            vec![NodeName {
                hub: "m".into(),
                machine: machine.into()
            }]
        );
    }
    assert!(
        graph
            .links
            .iter()
            .all(|edge| edge.result == LinkResult::Reached)
    );
}

#[test]
fn two_machine_names_for_one_device_become_one_node_with_two_links() {
    let links = [
        reached("alpha", "a", ROLE_LEAF, Vec::new()),
        reached("alias", "a", ROLE_LEAF, Vec::new()),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.links.len(), 2);
    assert_eq!(node(&graph, "a").names.len(), 2);
}

#[test]
fn a_recorded_device_that_is_down_stays_as_an_unreachable_node() {
    let links = [failed("alpha", Some("a"), LinkResult::Unreachable)];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let down = node(&graph, "a");
    assert_eq!(down.state, NodeState::Unreachable);
    assert_eq!(
        (down.depth, down.parent.clone(), down.role.clone()),
        (None, None, None)
    );
    assert_eq!(down.labels_read_at_ms, None);
    assert_eq!(graph.links[0].detail.as_deref(), Some("why"));
    assert_eq!(graph.config.outcome, Outcome::Completed);
}

#[test]
fn a_device_reached_by_one_link_is_connected_though_another_link_failed() {
    let links = [
        failed("alias", Some("a"), LinkResult::Unreachable),
        reached("alpha", "a", ROLE_LEAF, Vec::new()),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert_eq!(node(&graph, "a").state, NodeState::Connected);
    assert_eq!(graph.links.len(), 2);
}

#[test]
fn machines_with_no_known_device_are_separate_unidentified_nodes() {
    let links = [
        failed("alpha", None, LinkResult::Unreachable),
        failed("beta", None, LinkResult::Unreachable),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let unknown: Vec<&Node> = graph
        .nodes
        .iter()
        .filter(|node| node.device_id.is_none())
        .collect();
    assert_eq!(unknown.len(), 2);
    assert!(
        unknown
            .iter()
            .all(|node| node.state == NodeState::UnreachableUnidentified)
    );
    assert_eq!(unknown[0].names[0].machine, "alpha");
    assert_eq!(unknown[1].names[0].machine, "beta");
    assert!(graph.links.iter().all(|edge| edge.to.is_none()));
}

#[test]
fn a_timed_out_link_and_an_old_version_are_told_apart() {
    let links = [
        failed("slow", Some("s"), LinkResult::NoResponse),
        failed("old", Some("o"), LinkResult::OldVersion),
        failed("out", Some("x"), LinkResult::Excluded),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert_eq!(node(&graph, "s").state, NodeState::NoResponse);
    assert_eq!(node(&graph, "o").state, NodeState::OldVersion);
    assert_eq!(node(&graph, "x").state, NodeState::Excluded);
}

#[test]
fn another_master_fails_the_configure_and_stays_on_the_map() {
    let other = LinkReport {
        machine: "peer".into(),
        result: LinkResult::OtherMaster,
        to: Some("o".into()),
        detail: None,
        response: Some(ConfigureResponse {
            too_large: false,
            links_unread: false,
            node: NodeInfo {
                device_id: "o".into(),
                role: ROLE_MASTER.into(),
                version: None,
                labels: None,
                stop: Some(Stop::OtherMaster),
            },
            links: Vec::new(),
        }),
    };
    let links = [reached("alpha", "a", ROLE_LEAF, Vec::new()), other];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert!(matches!(graph.config.outcome, Outcome::Failed { .. }));
    assert_eq!(node(&graph, "o").state, NodeState::OtherMaster);
    assert_eq!(node(&graph, "o").depth, None);
    assert_eq!(node(&graph, "a").state, NodeState::Connected);
}

#[test]
fn the_master_coming_back_to_itself_is_not_another_master() {
    let back = LinkReport {
        machine: "self".into(),
        result: LinkResult::AlreadyVisited,
        to: Some("m".into()),
        detail: None,
        response: Some(ConfigureResponse {
            too_large: false,
            links_unread: false,
            node: NodeInfo {
                device_id: "m".into(),
                role: ROLE_MASTER.into(),
                version: None,
                labels: None,
                stop: Some(Stop::AlreadyVisited),
            },
            links: Vec::new(),
        }),
    };
    let graph = merge(config(), &info("m", ROLE_MASTER), &[back], 0);
    assert_eq!(graph.config.outcome, Outcome::Completed);
    assert_eq!(graph.nodes.len(), 1);
    let master = node(&graph, "m");
    assert_eq!(
        (master.state, master.depth),
        (NodeState::Connected, Some(0))
    );
    // 마스터 자신의 정보(버전, 라벨)는 멈춘 답으로 덮이지 않는다.
    assert_eq!(master.version.as_deref(), Some("0.1.0"));
}

#[test]
fn the_device_id_comes_from_the_link_and_not_from_the_answer_body() {
    let mut link = reached("alpha", "a", ROLE_LEAF, Vec::new());
    link.response.as_mut().unwrap().node.device_id = "forged".into();
    let graph = merge(config(), &info("m", ROLE_MASTER), &[link], 0);
    assert_eq!(node(&graph, "a").state, NodeState::Connected);
    assert!(
        graph
            .nodes
            .iter()
            .all(|node| node.device_id.as_deref() != Some("forged"))
    );
}

#[test]
fn a_node_below_a_hub_gets_the_shorter_path_and_the_smaller_parent_on_a_tie() {
    // m → h2 → x, m → h1 → x: 길이가 같으면 부모의 기기 ID가 작은 h1이 부모다. leaf 아래는 따라가지 않는다.
    let links = [
        reached(
            "two",
            "h2",
            ROLE_HUB,
            vec![reached("x", "x", ROLE_LEAF, Vec::new())],
        ),
        reached(
            "one",
            "h1",
            ROLE_HUB,
            vec![reached("x", "x", ROLE_LEAF, Vec::new())],
        ),
        reached(
            "leaf",
            "l",
            ROLE_LEAF,
            vec![reached("y", "y", ROLE_LEAF, Vec::new())],
        ),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let x = node(&graph, "x");
    assert_eq!((x.depth, x.parent.as_deref()), (Some(2), Some("h1")));
    assert_eq!(x.names.len(), 2);
    assert_eq!(node(&graph, "y").state, NodeState::NoFlow);
}

#[test]
fn the_graph_roundtrips_through_its_serialized_form() {
    let links = [
        reached("alpha", "a", ROLE_LEAF, Vec::new()),
        failed("beta", None, LinkResult::Unreachable),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 3);
    let text = serde_json::to_string(&graph).unwrap();
    assert_eq!(serde_json::from_str::<Graph>(&text).unwrap(), graph);
}

fn hub(machine: &str, id: &str, links: Vec<LinkReport>) -> LinkReport {
    reached(machine, id, ROLE_HUB, links)
}

fn leaf(id: &str) -> LinkReport {
    reached(id, id, ROLE_LEAF, Vec::new())
}

#[test]
fn a_chain_of_hubs_gives_each_node_the_node_above_it_as_parent() {
    let links = [hub("a", "a", vec![hub("b", "b", vec![leaf("c")])])];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    for (id, depth, parent) in [("a", 1, "m"), ("b", 2, "a"), ("c", 3, "b")] {
        let found = node(&graph, id);
        assert_eq!(
            (found.depth, found.parent.as_deref(), found.state),
            (Some(depth), Some(parent), NodeState::Connected),
            "{id}"
        );
    }
    assert_eq!(graph.config.outcome, Outcome::Completed);
}

#[test]
fn the_shorter_path_wins_whichever_answer_is_listed_first() {
    // 긴 길(m → a → b → x)의 응답이 짧은 길(m → c → x)보다 먼저 와도 x는 c 아래다.
    let long = hub("a", "a", vec![hub("b", "b", vec![leaf("x")])]);
    let short = hub("c", "c", vec![leaf("x")]);
    for links in [[long.clone(), short.clone()], [short, long]] {
        let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
        let x = node(&graph, "x");
        assert_eq!((x.depth, x.parent.as_deref()), (Some(2), Some("c")));
        assert_eq!(
            graph
                .links
                .iter()
                .filter(|edge| edge.to.as_deref() == Some("x"))
                .count(),
            2
        );
    }
}

#[test]
fn two_hubs_that_name_each_other_end_at_the_node_already_passed() {
    // m → a → b → a(이미 지나온 노드).
    let back = LinkReport {
        machine: "a".into(),
        result: LinkResult::AlreadyVisited,
        to: Some("a".into()),
        detail: None,
        response: Some(ConfigureResponse {
            too_large: false,
            links_unread: false,
            node: NodeInfo {
                device_id: "a".into(),
                role: ROLE_HUB.into(),
                version: None,
                labels: None,
                stop: Some(Stop::AlreadyVisited),
            },
            links: Vec::new(),
        }),
    };
    let links = [hub("a", "a", vec![hub("b", "b", vec![back])])];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert_eq!(graph.nodes.len(), 3);
    assert_eq!(graph.links.len(), 3);
    let a = node(&graph, "a");
    // 멈춘 답보다 평소의 답이 남는다.
    assert_eq!(
        (a.depth, a.state, a.version.as_deref()),
        (Some(1), NodeState::Connected, Some("0.1.0"))
    );
    assert_eq!(node(&graph, "b").parent.as_deref(), Some("a"));
    assert_eq!(graph.config.outcome, Outcome::Completed);
}

#[test]
fn one_device_reached_by_three_paths_is_one_node_with_three_links() {
    let links = [
        leaf("x"),
        hub("a", "a", vec![leaf("x")]),
        hub("b", "b", vec![hub("c", "c", vec![leaf("x")])]),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let x = node(&graph, "x");
    assert_eq!((x.depth, x.parent.as_deref()), (Some(1), Some("m")));
    assert_eq!(x.names.len(), 3);
    assert_eq!(graph.nodes.len(), 5);
    assert_eq!(
        graph
            .links
            .iter()
            .filter(|edge| edge.to.as_deref() == Some("x"))
            .count(),
        3
    );
}

#[test]
fn unidentified_machines_reported_by_different_hubs_are_not_merged() {
    let links = [
        hub(
            "a",
            "a",
            vec![failed("same-name", None, LinkResult::Unreachable)],
        ),
        hub(
            "b",
            "b",
            vec![failed("same-name", None, LinkResult::Unreachable)],
        ),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let unknown: Vec<&Node> = graph
        .nodes
        .iter()
        .filter(|node| node.device_id.is_none())
        .collect();
    assert_eq!(unknown.len(), 2);
    assert_eq!(
        unknown[0].names,
        [NodeName {
            hub: "a".into(),
            machine: "same-name".into()
        }]
    );
    assert_eq!(
        unknown[1].names,
        [NodeName {
            hub: "b".into(),
            machine: "same-name".into()
        }]
    );
}

#[test]
fn a_node_whose_short_link_failed_sits_below_the_hub_that_reached_it() {
    let links = [
        failed("x", Some("x"), LinkResult::Unreachable),
        hub("a", "a", vec![leaf("x")]),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let x = node(&graph, "x");
    assert_eq!(
        (x.depth, x.parent.as_deref(), x.state),
        (Some(2), Some("a"), NodeState::Connected)
    );
}

#[test]
fn a_node_reached_only_through_a_hub_that_did_not_answer_has_no_flow() {
    // 앞 구성에서 본 것이 아니라 이번 응답만으로 정한다: 허브가 시한을 넘기면 그 아래는 응답에 없다.
    let links = [
        failed("a", Some("a"), LinkResult::NoResponse),
        hub(
            "b",
            "b",
            vec![failed("a", Some("a"), LinkResult::NoResponse)],
        ),
    ];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    let a = node(&graph, "a");
    assert_eq!((a.depth, a.state), (None, NodeState::NoResponse));
    assert_eq!(a.names.len(), 2);
}

#[test]
fn an_answer_over_the_size_limit_fails_the_configure_wherever_it_is() {
    let mut over = hub("b", "b", vec![leaf("c")]);
    over.result = LinkResult::TooLarge;
    if let Some(response) = over.response.as_mut() {
        response.too_large = true;
    }
    let links = [hub("a", "a", vec![over]), leaf("l")];
    let graph = merge(config(), &info("m", ROLE_MASTER), &links, 0);
    assert_eq!(
        graph.config.outcome,
        Outcome::Failed {
            reason: "a configure answer exceeded the size limit".into()
        }
    );
    assert_eq!(node(&graph, "b").state, NodeState::TooLarge);
    assert_eq!(node(&graph, "b").depth, None);
    // 그 아래에서 실려 온 노드는 지도에 남지만 흐름이 없다.
    assert_eq!(node(&graph, "c").state, NodeState::NoFlow);
    assert_eq!(node(&graph, "l").state, NodeState::Connected);
}

#[test]
fn another_master_is_the_reason_even_when_an_answer_is_also_too_large() {
    let mut over = leaf("big");
    over.result = LinkResult::TooLarge;
    let other = LinkReport {
        machine: "o".into(),
        result: LinkResult::OtherMaster,
        to: Some("o".into()),
        detail: None,
        response: None,
    };
    let graph = merge(config(), &info("m", ROLE_MASTER), &[over, other], 0);
    assert_eq!(
        graph.config.outcome,
        Outcome::Failed {
            reason: "another master is in the configured range".into()
        }
    );
}
