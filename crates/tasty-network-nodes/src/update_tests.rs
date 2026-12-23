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

/// 마스터 아래 허브 a와 b, a 아래 x, a와 b 아래 y. y의 흐름은 기기 ID가 작은 a다.
fn two_hubs() -> Graph {
    established(
        None,
        "c1",
        &[
            hub("a", vec![leaf("x"), leaf("y")]),
            hub("b", vec![leaf("y")]),
        ],
    )
}

#[test]
fn after_a_hub_rejects_the_node_only_it_reached_has_no_flow_and_the_other_takes_the_other_way() {
    let graph = two_hubs();
    assert_eq!(graph.node("y").unwrap().parent.as_deref(), Some("a"));
    let (next, lost) = departed(&graph, "a", Gone::Rejected, &[]);
    assert_eq!(lost, ["x", "y"].map(String::from).into());
    assert_eq!(state(&next, "a"), NodeState::Rejected);
    assert_eq!(next.node("a").unwrap().gone, Some(Gone::Rejected));
    assert_eq!(next.node("a").unwrap().depth, None);
    // 거부한 허브로만 닿던 노드는 흐름이 없다. 다른 길이 있는 노드는 그 길이 흐름이 된다.
    assert_eq!(state(&next, "x"), NodeState::NoFlow);
    assert_eq!(state(&next, "y"), NodeState::Connected);
    assert_eq!(next.node("y").unwrap().parent.as_deref(), Some("b"));
    // 그 허브 아래에 있던 노드는 소속을 잃었다. 적용한 config_id를 지운다.
    for id in ["a", "x", "y"] {
        assert_eq!(next.node(id).unwrap().applied_config_id, None, "{id}");
    }
    assert_eq!(
        next.node("b").unwrap().applied_config_id.as_deref(),
        Some("c1")
    );
    // 연결선은 그대로 남고 구성 기록도 앞의 것이다.
    assert_eq!(next.links, graph.links);
    assert_eq!(next.config, graph.config);
    // 값이 바뀌지 않은 노드는 다시 적용할 대상이 아니고, 허브 아래에 있던 "연결됨" 노드는 대상이다.
    let again = crate::plan::applies_after_change(&graph, &next, "c2", &lost);
    let ids: Vec<&str> = again.iter().map(|step| step.device_id.as_str()).collect();
    assert_eq!(ids, ["b", "y"]);
}

#[test]
fn a_node_that_left_or_has_no_membership_is_shown_so_until_it_answers_a_configure_again() {
    let graph = two_hubs();
    for (gone, shown) in [
        (Gone::Left, NodeState::Left),
        (Gone::NoMembership, NodeState::NoMembership),
    ] {
        let (next, lost) = departed(&graph, "x", gone, &["z".to_string()]);
        assert!(lost.is_empty());
        assert_eq!(state(&next, "x"), shown);
        assert_eq!(next.node("x").unwrap().undelivered, ["z"]);
        assert_eq!(state(&next, "y"), NodeState::Connected);
        // 다른 노드가 답하지 못한 구성에서는 표시가 남는다.
        let kept = again(
            &next,
            &[
                failed("a", LinkResult::NoResponse),
                hub("b", vec![leaf("y")]),
            ],
        );
        assert_eq!(state(&kept, "x"), shown);
        // 그 노드가 구성 요청에 다시 답하면 그 답대로다.
        let back = again(
            &next,
            &[
                hub("a", vec![leaf("x"), leaf("y")]),
                hub("b", vec![leaf("y")]),
            ],
        );
        assert_eq!(state(&back, "x"), NodeState::Connected);
        assert_eq!(back.node("x").unwrap().gone, None);
        assert!(back.node("x").unwrap().undelivered.is_empty());
    }
}

#[test]
fn a_node_that_answers_that_it_rejects_the_master_is_shown_as_rejecting() {
    let mut rejecting = leaf("x");
    rejecting.result = LinkResult::Rejected;
    if let Some(response) = rejecting.response.as_mut() {
        response.node.stop = Some(crate::Stop::Rejected);
        response.node.version = None;
        response.node.labels = None;
    }
    assert_eq!(
        LinkResult::of_answer(rejecting.response.as_ref().unwrap()),
        LinkResult::Rejected
    );
    let graph = established(None, "c1", &[hub("a", vec![rejecting, leaf("y")])]);
    assert_eq!(state(&graph, "x"), NodeState::Rejected);
    assert_eq!(graph.node("x").unwrap().applied_config_id, None);
    assert_eq!(graph.config.outcome, crate::Outcome::Completed);
    assert_eq!(state(&graph, "y"), NodeState::Connected);
}

#[test]
fn another_device_on_a_connection_becomes_a_new_node_and_the_old_one_stays() {
    // a와 b가 같은 기기 x를 지정했다. a의 그 연결에 다른 기기 z가 나타났다.
    let graph = established(
        None,
        "c1",
        &[hub("a", vec![leaf("x")]), hub("b", vec![leaf("x")])],
    );
    let mut link = leaf("z");
    link.machine = "x".into();
    let next = new_device(&graph, config("c2"), "a", &link, 9);
    assert_eq!(state(&next, "z"), NodeState::Connected);
    assert_eq!(next.node("z").unwrap().parent.as_deref(), Some("a"));
    // 옛 기기는 다른 허브 아래에 그대로 남는다.
    assert_eq!(state(&next, "x"), NodeState::Connected);
    assert_eq!(next.node("x").unwrap().parent.as_deref(), Some("b"));
    assert_eq!(
        next.node("x").unwrap().applied_config_id.as_deref(),
        Some("c1")
    );
    let to_x: Vec<LinkResult> = next
        .links
        .iter()
        .filter(|edge| edge.from == "a" && edge.to.as_deref() == Some("x"))
        .map(|edge| edge.result)
        .collect();
    assert_eq!(to_x, [LinkResult::Unreachable]);

    // 닿는 다른 길이 없는 옛 기기는 "연결 불가"로 그래프에 남는다.
    let alone = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let next = new_device(&alone, config("c2"), "a", &link, 9);
    assert_eq!(state(&next, "x"), NodeState::Unreachable);
    assert_eq!(
        next.node("x").unwrap().applied_config_id.as_deref(),
        Some("c1")
    );
    assert_eq!(state(&next, "z"), NodeState::Connected);
    // 새 연결의 요청이 답을 얻지 못하면 그 연결선의 결과만 그렇게 적힌다.
    let mut silent = failed("z", LinkResult::NoResponse);
    silent.machine = "x".into();
    let next = new_device(&alone, config("c2"), "a", &silent, 9);
    assert_eq!(state(&next, "z"), NodeState::NoResponse);
    assert_eq!(state(&next, "a"), NodeState::Connected);
}

#[test]
fn a_node_put_on_the_exclude_list_is_excluded_even_when_the_hub_above_it_did_not_answer() {
    let graph = established(None, "c1", &[hub("a", vec![hub("h", vec![leaf("x")])])]);
    let mut excluding = config("c2");
    excluding.exclude = vec!["x".into()];
    // a는 답했지만 h는 답하지 못했다. h에서 나가던 연결선은 앞 그래프의 값이다.
    let links = [hub("a", vec![failed("h", LinkResult::Unreachable)])];
    let next = reconfigured(Some(&graph), excluding, &master(), &links, 9);
    assert_eq!(state(&next, "x"), NodeState::Excluded);
    assert_eq!(next.node("x").unwrap().applied_config_id, None);
    // 해제는 앞 그래프의 흐름으로 간다.
    let steps = crate::plan::releases(&graph, &next);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].device_id, "x");
    assert_eq!(
        steps[0].route.as_deref(),
        Some(&["a", "h", "x"].map(String::from)[..])
    );
}
