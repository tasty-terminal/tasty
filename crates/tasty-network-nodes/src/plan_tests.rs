use super::*;
use crate::fixtures::{config, established, failed, hub, leaf, master};
use crate::update::{marked_other_network, reconfigured};
use crate::wire::LinkResult;

fn ids(steps: &[ReleaseStep]) -> Vec<&str> {
    steps.iter().map(|step| step.device_id.as_str()).collect()
}

fn again(prev: &Graph, links: &[crate::LinkReport]) -> Graph {
    reconfigured(Some(prev), config("c2"), &master(), links, 9)
}

#[test]
fn every_connected_node_gets_an_apply_from_the_shallow_ones_down() {
    let graph = established(
        None,
        "c1",
        &[hub("b", vec![hub("c", vec![leaf("x")])]), leaf("a")],
    );
    let steps = applies(&graph, "c7");
    let order: Vec<&str> = steps.iter().map(|step| step.device_id.as_str()).collect();
    assert_eq!(order, ["a", "b", "c", "x"]);
    let x = &steps[3];
    assert_eq!(x.route, ["b", "c", "x"]);
    assert_eq!(
        x.request,
        ApplyRequest {
            master: "m".into(),
            config_id: "c7".into(),
            parent: "c".into(),
            depth: 3,
            below: Vec::new(),
        }
    );
    assert_eq!(steps[1].route, ["b"]);
    assert_eq!(steps[1].request.below, ["c"]);
    assert_eq!(steps[1].request.parent, "m");
}

#[test]
fn a_hub_and_the_node_below_it_taken_out_together_are_released_deepest_first() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")]), leaf("y")]);
    let steps = releases(&prev, &again(&prev, &[leaf("y")]));
    assert_eq!(ids(&steps), ["x", "a"]);
    assert_eq!(
        steps[0].route.as_deref(),
        Some(&["a".to_string(), "x".to_string()][..])
    );
    assert_eq!(steps[0].config_id, "c1");
    assert_eq!(steps[1].route.as_deref(), Some(&["a".to_string()][..]));
}

#[test]
fn excluding_a_hub_releases_it_and_the_node_below_it() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")])]);
    let next = again(&prev, &[failed("a", LinkResult::Excluded)]);
    assert_eq!(ids(&releases(&prev, &next)), ["x", "a"]);
    // 이미 해제한 노드에 다음 구성에서 또 보내지 않는다.
    let third = again(&next, &[failed("a", LinkResult::Excluded)]);
    assert_eq!(ids(&releases(&next, &third)), Vec::<&str>::new());
}

#[test]
fn a_leaf_below_a_hub_that_did_not_answer_is_not_released() {
    let prev = established(None, "c1", &[hub("a", vec![leaf("x")]), leaf("y")]);
    let next = again(&prev, &[failed("a", LinkResult::NoResponse), leaf("y")]);
    assert_eq!(ids(&releases(&prev, &next)), Vec::<&str>::new());
    // 흐름이 없는 노드에는 구성 적용도 가지 않는다.
    let order: Vec<String> = applies(&next, "c2")
        .into_iter()
        .map(|s| s.device_id)
        .collect();
    assert_eq!(order, ["y"]);
    // 그 허브가 다음 구성에서 그 leaf 없이 답하면 그때 해제한다. 앞 그래프에 흐름이 없어 길은 없다.
    let third = again(&next, &[hub("a", Vec::new()), leaf("y")]);
    let steps = releases(&next, &third);
    assert_eq!(ids(&steps), ["x"]);
    assert_eq!(
        (steps[0].route.clone(), steps[0].config_id.as_str()),
        (None, "c1")
    );
}

#[test]
fn a_node_that_was_never_applied_is_not_released() {
    let prev = reconfigured(None, config("c1"), &master(), &[leaf("y")], 5);
    assert_eq!(
        ids(&releases(&prev, &again(&prev, &[]))),
        Vec::<&str>::new()
    );
}

#[test]
fn after_a_change_only_the_nodes_whose_place_changed_get_an_apply_again() {
    let before = established(
        None,
        "c1",
        &[
            hub("a", vec![leaf("x"), leaf("z")]),
            hub("b", vec![leaf("z")]),
            leaf("y"),
        ],
    );
    let after = marked_other_network(&before, "a");
    let steps = applies_after_change(&before, &after, "c2", &BTreeSet::new());
    // z는 상위가 a에서 b로, b는 흐름상 하위 목록이 바뀌었다. y는 그대로다.
    let order: Vec<&str> = steps.iter().map(|step| step.device_id.as_str()).collect();
    assert_eq!(order, ["b", "z"]);
    assert_eq!(steps[0].request.below, ["z"]);
    assert_eq!(
        (
            steps[1].request.parent.as_str(),
            steps[1].request.config_id.as_str()
        ),
        ("b", "c2")
    );
    let also = BTreeSet::from(["y".to_string()]);
    assert_eq!(applies_after_change(&before, &after, "c2", &also).len(), 3);
}

#[test]
fn a_node_that_did_not_answer_keeps_its_applied_config_and_is_released_when_taken_out() {
    let prev = established(None, "c1", &[leaf("l"), leaf("y")]);
    // l이 답하지 않는 동안 다시 구성한다. 뺀 것이 아니라 해제는 없고, 적용한 값은 남는다.
    let silent = again(&prev, &[failed("l", LinkResult::Unreachable), leaf("y")]);
    assert_eq!(releases(&prev, &silent), Vec::new());
    assert_eq!(
        silent.node("l").and_then(|l| l.applied_config_id.clone()),
        Some("c1".into())
    );
    // 그 뒤에 목록에서 빼면 해제가 나간다. 흐름이 없으므로 그 노드를 가리키던 마스터에서 바로 간다.
    let steps = releases(&silent, &again(&silent, &[leaf("y")]));
    assert_eq!(ids(&steps), ["l"]);
    assert_eq!(steps[0].config_id, "c1");
    assert_eq!(steps[0].route.as_deref(), Some(&["l".to_string()][..]));
}

#[test]
fn the_applies_left_on_a_graph_keep_their_config_ids() {
    let graph = established(None, "c1", &[hub("a", vec![leaf("x")]), leaf("b")]);
    let mut steps = applies(&graph, "c2");
    steps.retain(|step| step.device_id != "b");
    let mut graph = graph;
    graph.applying = applying_of(&steps);
    graph.applying[1].config_id = "c3".into();
    let left = applies_left(&graph);
    let shown: Vec<(&str, &str)> = left
        .iter()
        .map(|step| (step.device_id.as_str(), step.request.config_id.as_str()))
        .collect();
    assert_eq!(shown, [("a", "c2"), ("x", "c3")]);
    assert_eq!(left[1].route, ["a", "x"]);
    // 그래프에 없는 노드의 것은 없다.
    graph.applying.push(Applying {
        device_id: "gone".into(),
        config_id: "c2".into(),
    });
    assert_eq!(applies_left(&graph).len(), 2);
}

#[test]
fn an_unreached_apply_follows_the_new_flow_and_keeps_only_the_latest_id() {
    let x = hub("x", vec![leaf("y")]);
    let mut before = established(None, "c1", &[hub("a", vec![x.clone()]), hub("b", vec![x])]);
    note_unreached(&mut before, "x", "c2");
    note_unreached(&mut before, "a", "c2");
    let only = BTreeSet::from(["x".into()]);
    let left = unreached_left(&before, &only);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].request.config_id, "c2");
    assert_eq!(left[0].route, ["a", "x"]);

    let mut after = marked_other_network(&before, "a");
    carry_unreached(&before, &mut after);
    assert_eq!(after.unreached.len(), 1);
    note_unreached(&mut after, "x", "c3");
    assert_eq!(after.unreached.len(), 1);
    let left = unreached_left(&after, &only);
    assert_eq!(left[0].route, ["b", "x"]);
    assert_eq!(left[0].request.parent, "b");
    assert_eq!(left[0].request.below, ["y"]);
    assert_eq!(left[0].request.config_id, "c3");
    reached(&mut after, "x");
    assert!(after.unreached.is_empty());
}

#[test]
fn a_reply_after_a_missed_apply_distinguishes_a_release_from_leaving() {
    use Rejoin::{Apply, Departed};
    for applied in [None, Some("old")] {
        assert_eq!(rejoin(Seen::Member, false, applied), Apply);
        assert_eq!(rejoin(Seen::Released, false, applied), Apply);
        assert_eq!(
            rejoin(Seen::Rejected, false, applied),
            Departed(Gone::Rejected)
        );
        assert_eq!(rejoin(Seen::Left, false, applied), Departed(Gone::Left));
        for seen in [Seen::NoMembership, Seen::Released] {
            assert_eq!(rejoin(seen, true, applied), Departed(Gone::NoMembership));
        }
    }
    assert_eq!(rejoin(Seen::NoMembership, false, None), Apply);
    assert_eq!(
        rejoin(Seen::NoMembership, false, Some("old")),
        Departed(Gone::NoMembership)
    );
}
