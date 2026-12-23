use super::*;
use crate::NodeState;
use crate::fixtures::{config, established, failed, hub, leaf, master, state, visited};
use crate::wire::{ConfigureResponse, ROLE_HUB, Stop};

fn again(prev: &Graph, links: &[LinkReport]) -> Graph {
    reconfigured(Some(prev), config("c2"), &master(), links, 9)
}

#[test]
fn with_no_graph_before_it_is_the_plain_merge() {
    let links = [hub("a", vec![leaf("x")])];
    assert_eq!(
        reconfigured(None, config("c1"), &master(), &links, 5),
        crate::merge(config("c1"), &master(), &links, 5)
    );
}

#[test]
fn a_hub_taken_off_the_list_leaves_the_graph_with_the_nodes_below_it() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")]), leaf("y")]);
    let next = again(&prev, &[leaf("y")]);
    assert!(next.node("a").is_none() && next.node("x").is_none());
    assert_eq!(state(&next, "y"), NodeState::Connected);
    assert_eq!(next.links.len(), 1);
}

#[test]
fn an_excluded_hub_stays_as_a_node_and_the_nodes_below_it_go() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let next = again(&prev, &[failed("a", LinkResult::Excluded)]);
    assert_eq!(state(&next, "a"), NodeState::Excluded);
    assert_eq!(
        next.node("a").and_then(|a| a.applied_config_id.clone()),
        None
    );
    assert!(next.node("x").is_none());
    // 다시 구성해도 그 아래 노드가 "흐름 없음"으로 돌아오지 않는다.
    let third = again(&next, &[failed("a", LinkResult::Excluded)]);
    assert!(third.node("x").is_none());
}

#[test]
fn the_nodes_below_a_hub_that_did_not_answer_are_carried_over_with_no_flow() {
    let prev = established(
        None,
        "c1",
        &[hub("a", vec![hub("b", vec![leaf("x")])]), leaf("y")],
    );
    let next = again(&prev, &[failed("a", LinkResult::NoResponse), leaf("y")]);
    assert_eq!(state(&next, "a"), NodeState::NoResponse);
    assert_eq!(state(&next, "b"), NodeState::NoFlow);
    assert_eq!(state(&next, "x"), NodeState::NoFlow);
    // 뺀 것이 아니다. 소속도, 앞에 읽은 라벨도 그대로다.
    let x = next.node("x").expect("x");
    assert_eq!(x.applied_config_id.as_deref(), Some("c1"));
    assert_eq!(
        (x.labels.as_slice(), x.labels_read_at_ms),
        (&["label.x".to_string()][..], Some(5))
    );
    assert_eq!(
        next.node("b").and_then(|b| b.role.as_deref()),
        Some(ROLE_HUB)
    );
    assert_eq!(next.links.len(), 4);
}

#[test]
fn a_hub_that_answers_with_no_links_drops_what_it_pointed_to() {
    // depth 상한에 닿은 허브는 연결선을 싣지 않고 답한다.
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let next = again(&prev, &[hub("a", Vec::new())]);
    assert_eq!(state(&next, "a"), NodeState::Connected);
    assert!(next.node("x").is_none());
}

#[test]
fn a_node_dropped_by_one_hub_stays_while_another_hub_points_to_it() {
    let prev = established(
        None,
        "c1",
        &[hub("a", vec![leaf("x")]), hub("b", vec![leaf("x")])],
    );
    assert_eq!(prev.node("x").and_then(|x| x.parent.as_deref()), Some("a"));
    let next = again(&prev, &[hub("a", Vec::new()), hub("b", vec![leaf("x")])]);
    let x = next.node("x").expect("x");
    assert_eq!(
        (x.state, x.parent.as_deref()),
        (NodeState::Connected, Some("b"))
    );
    assert_eq!(x.names.len(), 1);
}

#[test]
fn a_partial_update_changes_only_what_is_below_that_node() {
    let prev = established(
        None,
        "c1",
        &[
            hub("a", vec![leaf("x"), leaf("z")]),
            hub("b", vec![leaf("z"), leaf("w")]),
        ],
    );
    // a 아래에 새 머신 n이 올라왔고 x와 z가 목록에서 빠졌다.
    let next = reconfigured_under(&prev, config("c2"), "m", &hub("a", vec![leaf("n")]), 9);
    assert_eq!(next.config.config_id, "c2");
    assert_eq!(state(&next, "n"), NodeState::Connected);
    assert_eq!(next.node("n").and_then(|n| n.parent.as_deref()), Some("a"));
    assert!(next.node("x").is_none());
    // 다른 길로 닿는 노드는 남는다.
    assert_eq!(next.node("z").and_then(|z| z.parent.as_deref()), Some("b"));
    // b 아래는 그대로다: 연결선도, 앞에 읽은 시각도.
    assert_eq!(state(&next, "w"), NodeState::Connected);
    assert_eq!(next.node("w").and_then(|w| w.labels_read_at_ms), Some(5));
    assert_eq!(next.node("n").and_then(|n| n.labels_read_at_ms), Some(9));
    assert_eq!(next.links.iter().filter(|edge| edge.from == "b").count(), 2);
    assert_eq!(next.links.iter().filter(|edge| edge.from == "m").count(), 2);
}

#[test]
fn a_partial_update_that_finds_another_master_or_an_oversized_answer_fails() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let mut big = hub("a", Vec::new());
    big.result = LinkResult::TooLarge;
    if let Some(response) = big.response.as_mut() {
        response.too_large = true;
    }
    let next = reconfigured_under(&prev, config("c2"), "m", &big, 9);
    assert!(matches!(next.config.outcome, crate::Outcome::Failed { .. }));

    let mut other = leaf("o");
    other.result = LinkResult::OtherMaster;
    other.response = Some(ConfigureResponse {
        node: NodeInfo {
            device_id: "o".into(),
            role: crate::ROLE_MASTER.into(),
            version: None,
            labels: None,
            stop: Some(Stop::OtherMaster),
        },
        too_large: false,
        links_unread: false,
        links: Vec::new(),
    });
    let next = reconfigured_under(&prev, config("c2"), "m", &hub("a", vec![other]), 9);
    assert!(matches!(next.config.outcome, crate::Outcome::Failed { .. }));
    assert_eq!(state(&next, "o"), NodeState::OtherMaster);
}

#[test]
fn a_node_that_refused_the_apply_is_another_networks_and_the_flow_moves_off_it() {
    let prev = established(
        None,
        "c1",
        &[
            hub("a", vec![leaf("x"), leaf("z")]),
            hub("b", vec![leaf("z")]),
        ],
    );
    let next = marked_other_network(&prev, "a");
    assert_eq!(state(&next, "a"), NodeState::OtherNetwork);
    assert_eq!(
        next.node("a").and_then(|a| a.applied_config_id.clone()),
        None
    );
    // a로만 닿던 노드는 흐름이 없고, 다른 길이 있는 노드는 그 길이 흐름이 된다.
    assert_eq!(state(&next, "x"), NodeState::NoFlow);
    let z = next.node("z").expect("z");
    assert_eq!(
        (z.state, z.parent.as_deref(), z.depth),
        (NodeState::Connected, Some("b"), Some(2))
    );
    assert_eq!(next.config, prev.config);
}

#[test]
fn labels_and_the_applied_config_are_written_on_a_known_node_only() {
    let mut graph = established(None, "c1", &[leaf("y")]);
    assert!(set_labels(&mut graph, "y", vec!["gpu".into()], 77));
    assert!(set_applied(&mut graph, "y", "c9"));
    assert!(!set_labels(&mut graph, "q", Vec::new(), 77) && !set_applied(&mut graph, "q", "c9"));
    let y = graph.node("y").expect("y");
    assert_eq!(
        (y.labels.as_slice(), y.labels_read_at_ms),
        (&["gpu".to_string()][..], Some(77))
    );
    assert_eq!(y.applied_config_id.as_deref(), Some("c9"));
    let text = serde_json::to_string(&graph).unwrap();
    assert_eq!(serde_json::from_str::<Graph>(&text).unwrap(), graph);
}

#[test]
fn a_partial_update_in_a_cycle_keeps_the_other_branches_of_a_node_already_passed() {
    // 허브 a가 마스터를 목록에 두고 있다. a 아래만 다시 구성하면 마스터는 "이미 지나온 노드"로 답한다.
    let links = [hub("a", vec![visited("m", crate::ROLE_MASTER)]), leaf("b")];
    let prev = established(None, "c1", &links);
    let next = reconfigured_under(&prev, config("c2"), "m", &links[0], 9);
    assert_eq!(state(&next, "b"), NodeState::Connected);
    assert_eq!(crate::plan::releases(&prev, &next), Vec::new());
    assert_eq!(next.links, prev.links);
    // 멈춘 답이 마스터의 버전과 라벨을 지우지 않는다.
    let (before, after) = (prev.node("m").expect("m"), next.node("m").expect("m"));
    assert_eq!(
        (&after.version, &after.labels),
        (&before.version, &before.labels)
    );
}

#[test]
fn a_hub_that_could_not_read_its_list_keeps_what_was_below_it() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let mut unread = hub("a", Vec::new());
    if let Some(response) = unread.response.as_mut() {
        response.links_unread = true;
    }
    let next = reconfigured(Some(&prev), config("c2"), &master(), &[unread], 9);
    assert_eq!(state(&next, "x"), NodeState::Connected);
    assert_eq!(
        next.node("x").and_then(|x| x.applied_config_id.clone()),
        Some("c1".into())
    );
    assert_eq!(crate::plan::releases(&prev, &next), Vec::new());
    // 목록이 빈 허브는 아래를 뺀 것이다.
    let emptied = reconfigured(
        Some(&prev),
        config("c2"),
        &master(),
        &[hub("a", Vec::new())],
        9,
    );
    assert_eq!(emptied.node("x"), None);
    let released: Vec<String> = crate::plan::releases(&prev, &emptied)
        .into_iter()
        .map(|step| step.device_id)
        .collect();
    assert_eq!(released, ["x"]);
}
