//! 구성 요청에는 답했지만 구성 적용이 닿지 않은 노드의 복귀.

use tasty_network_nodes::results::WorkflowResults;
use tasty_network_nodes::{APPLY_METHOD, PullResponse, RELEASE_METHOD, StopCause};

use super::leave::{network, rejecting, state};
use super::membership::membership;
use super::placement::Programs;
use super::poll::{eventually, fast, intervals};
use super::results::{Hop, entrust, received};
use super::stored::file;
use super::*;
use crate::store::{GRAPH_FILE, load_graph};

fn direct() -> (Arc<Net>, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    (net, master, leaf)
}

fn sent(net: &Net) -> Vec<String> {
    lock(&net.applies).get("x").cloned().unwrap_or_default()
}

fn miss(net: &Net, master: &NetworkNodes, leaf: &NetworkNodes) -> String {
    net.swap("x", Peer::Without(leaf.clone(), APPLY_METHOD));
    let done = configure(master);
    assert_eq!(done["state"], "completed", "{done}");
    let graph = load_graph(&file(net, "m", GRAPH_FILE))
        .expect("read")
        .expect("graph");
    assert!(graph.applying.is_empty());
    assert_eq!(graph.unreached.len(), 1);
    let left = &graph.unreached[0];
    assert_eq!(left.device_id, "x");
    assert_eq!(left.config_id, done["config_id"]);
    left.config_id.clone()
}

fn applied(master: &NetworkNodes, leaf: &NetworkNodes, target: &str, parent: &str) {
    eventually("only the latest apply reaches x", || {
        let own = membership(leaf);
        let graph = master.show(false).expect("graph");
        own["config_id"] == target
            && own["parent"] == parent
            && graph["unreached"].is_null()
            && node(&graph, "x")["applied_config_id"] == target
    });
}

#[test]
fn a_direct_leaf_gets_the_missed_apply_on_its_next_reply() {
    let (net, master, leaf) = direct();
    assert_eq!(configure(&master)["state"], "completed");
    let target = miss(&net, &master, &leaf);
    assert_ne!(membership(&leaf)["config_id"], target);
    net.swap("x", Peer::Node(leaf.clone()));
    master.start_polling();
    applied(&master, &leaf, &target, "m");
}

#[test]
fn a_leaf_returns_via_the_other_hub_after_its_parent_left() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["a", "c"]),
            ("a", NetworkRole::Hub, &["x"]),
            ("c", NetworkRole::Hub, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, a, leaf) = (&nodes[0], &nodes[1], &nodes[3]);
    assert_eq!(membership(leaf)["parent"], "a");
    net.swap("x", Peer::Down);
    assert_eq!(a.leave().expect("leave")["left"], true);
    eventually("the new apply is pending", || {
        master.show(false).expect("graph")["unreached"][0]["device_id"] == "x"
    });
    let graph = master.show(false).expect("graph");
    let target = graph["unreached"][0]["config_id"].as_str().expect("config");
    net.swap("x", Peer::Node(leaf.clone()));
    applied(master, leaf, target, "c");
}

/// 허브 자신의 적용을 받는 동안 다음 중계(leaf의 적용)의 답만 잃게 한다.
fn lost_leaf_reply() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    let gate = crate::seam::hold(&hub, "apply_checked");
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
        .expect("started");
    gate.wait_reached();
    // 열어 둔 채널이 끊기면 한 번 다시 보내므로 그 답도 잃는다.
    let again = Arc::clone(&net);
    lock(&net.lost).insert(
        "h".into(),
        Box::new(move || {
            lock(&again.lost).insert("h".into(), Box::new(|| {}));
        }),
    );
    gate.release();
    let done = ended(&master);
    assert_eq!(done["state"], "completed", "{done}");
    let graph = master.show(false).expect("graph");
    let target = &done["config_id"];
    assert_eq!(graph["unreached"][0]["device_id"], "x");
    assert_eq!(graph["unreached"][0]["config_id"], *target);
    assert_ne!(node(&graph, "x")["applied_config_id"], *target);
    assert_eq!(membership(&hub)["below"][0]["config_id"], *target);
    assert_eq!(membership(&leaf)["config_id"], *target);
    lock(&net.applies).clear();
    (net, master, hub, leaf)
}

#[test]
fn a_hub_departure_for_a_lost_apply_reply_marks_the_entrusted_run_left() {
    let (net, master, hub, leaf) = lost_leaf_reply();
    Programs::install(&net);
    entrust(&master, "x", "k");
    assert_eq!(master.stop_cause("k"), Ok(None));
    assert_eq!(leaf.leave().expect("leave")["left"], true);
    hub.start_polling();
    eventually("the hub reports the pending config", || {
        let item = &hub.pending().expect("pending")["items"][0];
        item["kind"] == "below_left" && item["body"]["config_id"] == membership(&hub)["config_id"]
    });
    // 항목만 먼저 처리해 unapplied에서 온 이탈이 누락을 가리지 않게 한다.
    Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    master.handle_changes();
    eventually("the departure is recorded", || {
        state(&master, "x") == "left"
    });
    assert_eq!(master.stop_cause("k"), Ok(Some(StopCause::Left)));
    assert!(sent(&net).is_empty());
}

fn departure_reply(hub: &NetworkNodes, children: &[&str]) -> PullResponse {
    hub.start_polling();
    eventually("the hub heard every child", || {
        let pulls = hub.pulls();
        children
            .iter()
            .all(|id| pulls.get(*id).is_some_and(|p| p.status.is_some()))
    });
    let params = json!({"master":"m", "config_id":membership(hub)["config_id"]});
    let answer = hub.answer_pull("m", params).expect("pull");
    serde_json::from_value(answer).expect("reply")
}

#[test]
fn unapplied_ignores_departures_when_only_another_node_missed_its_apply() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h", "x"], fast());
    let children = ["r", "l", "n"];
    let hub = net.add_with("h", NetworkRole::Hub, &children, fast());
    let [r, l, n] = children.map(|id| net.add_with(id, NetworkRole::Leaf, &[], fast()));
    let x = net.add_with("x", NetworkRole::Leaf, &[], fast());
    miss(&net, &master, &x);
    lock(&net.applies).clear();
    r.apply(&rejecting("m", &r.settings()));
    l.leave().expect("leave");
    n.leave().expect("leave");
    net.restart("n");
    let reply = departure_reply(&hub, &children);
    assert_eq!(reply.items.len(), children.len());
    assert_eq!(reply.status.unapplied.len(), children.len());
    // 이탈 항목은 아직 받지 않고 소속 보고만 판정한다.
    master.check_rejoins("h", &reply.status, true);
    assert!(lock(&master.inner.apply_retries).is_empty());
    for id in children {
        assert_eq!(state(&master, id), "connected");
    }
    assert!(lock(&net.applies).is_empty());
}

#[test]
fn a_rejection_in_both_unapplied_and_an_item_changes_the_graph_once() {
    let (net, master, hub, leaf) = lost_leaf_reply();
    leaf.apply(&rejecting("m", &leaf.settings()));
    let reply = departure_reply(&hub, &["x"]);
    assert_eq!(reply.items[0].kind, "below_rejected");
    assert_eq!(reply.status.unapplied[0].device_id, "x");
    master.check_rejoins("h", &reply.status, true);
    eventually("unapplied alone records the rejection", || {
        state(&master, "x") == "rejected"
    });
    // 그래프를 저장할 때마다 새 사본이 생긴다. 첫 갱신이 끝난 뒤 항목을 처리해 비교한다.
    let before = {
        let _work = crate::view::lock_io(&master.inner.graph_work);
        master.shown_graph().expect("read").expect("graph")
    };
    master
        .with_inbox(|inbox| (inbox.take("h", &reply), true))
        .expect("kept");
    master.handle_changes();
    eventually("the item is handled", || {
        !received(&master, "handled").is_empty()
    });
    let after = master.shown_graph().expect("read").expect("graph");
    assert!(Arc::ptr_eq(&before, &after));
    assert!(after.unreached.is_empty());
    assert!(sent(&net).is_empty());
}

fn rejoin_below_a_moved_hub(reply: &str) {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["a", "b"], fast());
    let a = net.add_with("a", NetworkRole::Hub, &["c"], fast());
    let b = net.add_with("b", NetworkRole::Hub, &["c"], fast());
    let c = net.add_with("c", NetworkRole::Hub, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    let old = configure(&master)["config_id"].clone();
    assert_eq!(membership(&c)["parent"], "a");
    net.swap("c", Peer::Down);
    net.swap("x", Peer::Down);
    assert_eq!(a.leave().expect("leave")["left"], true);
    master.start_polling();
    b.start_polling();
    eventually("both applies were missed", || {
        let graph = master.shown_graph().expect("read").expect("graph");
        ["c", "x"]
            .iter()
            .all(|id| graph.unreached.iter().any(|p| p.device_id == *id))
    });
    // a가 뒤늦게 다시 보내는 해제보다 b를 거친 적용을 먼저 받는다.
    net.swap("c", Peer::Without(c.clone(), RELEASE_METHOD));
    eventually("only the leaf is still waiting", || {
        let graph = master.shown_graph().expect("read").expect("graph");
        membership(&c)["parent"] == "b"
            && graph.unreached.len() == 1
            && graph.unreached[0].device_id == "x"
    });
    let graph = master.show(false).expect("graph");
    let target = graph["unreached"][0]["config_id"].as_str().expect("config");
    assert_ne!(old, target);
    assert_eq!(membership(&c)["below"][0]["config_id"], old);
    assert!(node(&graph, "x")["applied_config_id"].is_null());
    lock(&net.applies).clear();
    if reply == "rejected" {
        leaf.apply(&rejecting("m", &leaf.settings()));
    } else {
        assert_eq!(leaf.leave().expect("leave")["left"], true);
    }
    net.swap("x", Peer::Node(leaf.clone()));
    if reply == "no_membership" {
        let leaf = net.restart("x");
        c.start_polling();
        applied(&master, &leaf, target, "c");
        assert_eq!(sent(&net), [target]);
    } else {
        c.start_polling();
        eventually("the master records the departure", || {
            state(&master, "x") == reply
        });
        assert!(master.show(false).expect("graph")["unreached"].is_null());
        assert!(sent(&net).is_empty());
    }
}

#[test]
fn a_moved_hub_reports_a_rejection_despite_remembering_the_old_apply() {
    rejoin_below_a_moved_hub("rejected");
}

#[test]
fn a_moved_hub_reports_a_leave_despite_remembering_the_old_apply() {
    rejoin_below_a_moved_hub("left");
}

#[test]
fn a_leaf_without_membership_gets_the_missed_apply_through_a_moved_hub() {
    rejoin_below_a_moved_hub("no_membership");
}

#[test]
fn an_old_membership_known_to_both_hub_and_leaf_is_updated_through_two_hubs() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["a"], fast());
    let a = net.add_with("a", NetworkRole::Hub, &["b"], fast());
    let b = net.add_with("b", NetworkRole::Hub, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    let target = miss(&net, &master, &leaf);
    assert_eq!(
        membership(&leaf)["config_id"],
        membership(&b)["below"][0]["config_id"]
    );
    net.swap("x", Peer::Node(leaf.clone()));
    for node in [&master, &a, &b] {
        node.start_polling();
    }
    applied(&master, &leaf, &target, "b");
}

#[test]
fn a_hub_can_miss_a_change_to_its_children_while_its_parent_keeps_the_old_id() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["a"], fast());
    let a = net.add_with("a", NetworkRole::Hub, &["x"], fast());
    let hub = net.add_with("x", NetworkRole::Hub, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    net.swap("x", Peer::Without(hub.clone(), APPLY_METHOD));
    assert_eq!(leaf.leave().expect("leave")["left"], true);
    for node in [&master, &a, &hub] {
        node.start_polling();
    }
    eventually("the change to the hub was missed", || {
        master.show(false).expect("graph")["unreached"][0]["device_id"] == "x"
    });
    let graph = master.show(false).expect("graph");
    let target = graph["unreached"][0]["config_id"].as_str().expect("config");
    assert_eq!(membership(&a)["config_id"], membership(&hub)["config_id"]);
    net.swap("x", Peer::Node(hub.clone()));
    applied(&master, &hub, target, "a");
    assert_eq!(membership(&hub)["below"], json!([]));
}

#[test]
fn a_reconfigure_replaces_the_missed_apply() {
    let (net, master, leaf) = direct();
    let first = miss(&net, &master, &leaf);
    let second = miss(&net, &master, &leaf);
    assert_ne!(first, second);
    lock(&net.applies).clear();
    net.swap("x", Peer::Node(leaf.clone()));
    master.start_polling();
    applied(&master, &leaf, &second, "m");
    assert_eq!(sent(&net), [second]);
}

#[test]
fn a_reply_while_reconfiguring_cannot_restore_the_old_flow() {
    let (net, master, leaf) = direct();
    miss(&net, &master, &leaf);
    net.swap("x", Peer::Node(leaf.clone()));
    lock(&net.applies).clear();
    let gate = crate::seam::hold(&master, "left_marked");
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
        .expect("started");
    gate.wait_reached();
    master.start_polling();
    eventually("the old retry waits for the configure", || {
        lock(&master.inner.apply_retries).contains_key("x")
    });
    gate.release();
    let done = ended(&master);
    let target = done["config_id"].as_str().expect("config");
    applied(&master, &leaf, target, "m");
    intervals(3);
    assert_eq!(sent(&net), [target]);
}

#[test]
fn leaving_while_a_retry_waits_cancels_the_queued_apply() {
    let (net, master, leaf) = direct();
    assert_eq!(configure(&master)["state"], "completed");
    miss(&net, &master, &leaf);
    net.swap("x", Peer::Node(leaf.clone()));
    lock(&net.applies).clear();
    let gate = crate::seam::hold(&master, "retry_unreached");
    master.start_polling();
    gate.wait_reached();
    assert_eq!(leaf.leave().expect("leave")["left"], true);
    eventually("the leave cancels the retry", || {
        !lock(&master.inner.apply_retries).contains_key("x")
    });
    gate.release();
    eventually("the departure is recorded", || {
        state(&master, "x") == "left"
    });
    assert_eq!(membership(&leaf), Value::Null);
    assert!(sent(&net).is_empty());
}

#[test]
fn a_rejection_before_the_first_apply_is_final_even_through_a_hub() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    miss(&net, &master, &leaf);
    lock(&net.applies).clear();
    leaf.apply(&rejecting("m", &fast()));
    net.swap("x", Peer::Node(leaf.clone()));
    hub.start_polling();
    master.start_polling();
    eventually("the rejection is recorded", || {
        state(&master, "x") == "rejected"
    });
    leaf.apply(&fast());
    intervals(4);
    assert!(sent(&net).is_empty());
    assert_eq!(membership(&leaf), Value::Null);
    assert!(master.show(false).expect("graph")["unreached"].is_null());
}

#[test]
fn a_leave_or_another_master_prevents_the_first_apply() {
    for (owner, expected) in [("m", "left"), ("other", "no_membership")] {
        let (net, master, leaf) = direct();
        miss(&net, &master, &leaf);
        leaf.answer_apply(
            owner,
            json!({"master":owner, "config_id":"different","parent":owner,"depth":1}),
        )
        .expect("membership");
        if owner == "m" {
            assert_eq!(leaf.leave().expect("leave")["left"], true);
        }
        lock(&net.applies).clear();
        net.swap("x", Peer::Node(leaf.clone()));
        master.start_polling();
        eventually("the departure is recorded", || {
            state(&master, "x") == expected
        });
        assert!(sent(&net).is_empty());
        assert!(master.show(false).expect("graph")["unreached"].is_null());
    }
}

#[test]
fn a_previously_applied_leaf_without_membership_stays_out() {
    let (net, master, leaf) = direct();
    assert_eq!(configure(&master)["state"], "completed");
    miss(&net, &master, &leaf);
    assert_eq!(leaf.leave().expect("leave")["left"], true);
    // 다시 시작해 이탈 통지가 끝난 뒤처럼 소속 없이 답한다.
    let leaf = net.restart("x");
    lock(&net.applies).clear();
    master.start_polling();
    eventually("no membership", || state(&master, "x") == "no_membership");
    assert_eq!(membership(&leaf), Value::Null);
    assert!(sent(&net).is_empty());
    assert!(master.show(false).expect("graph")["unreached"].is_null());
}

#[test]
fn pulls_do_not_flood_a_leaf_that_only_misses_applies() {
    let (net, master, leaf) = direct();
    let target = miss(&net, &master, &leaf);
    master.start_polling();
    eventually("one retry", || sent(&net).len() >= 2);
    intervals(8);
    assert_eq!(sent(&net), [target.clone(), target]);
}

#[test]
fn a_restarted_master_waits_for_a_reply_before_retrying() {
    let (net, master, leaf) = direct();
    let target = miss(&net, &master, &leaf);
    net.swap("x", Peer::Down);
    let master = net.restart("m");
    master.start_polling();
    eventually("the master tried to pull", || {
        master
            .pulls()
            .get("x")
            .is_some_and(|pull| pull.failures >= 3)
    });
    assert_eq!(sent(&net), [target.as_str()]);
    assert!(lock(&master.inner.apply_retries).is_empty());
    net.swap("x", Peer::Node(leaf.clone()));
    applied(&master, &leaf, &target, "m");
}

#[test]
fn an_unapplied_report_while_configuring_does_not_duplicate_the_apply() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["x"], fast());
    let leaf = net.add_with("x", NetworkRole::Leaf, &[], fast());
    let gate = crate::seam::hold(&leaf, "apply_checked");
    hub.start_polling();
    master.start_polling();
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
        .expect("started");
    gate.wait_reached();
    eventually("the hub reports the leaf", || {
        master
            .pulls()
            .get("h")
            .and_then(|pull| pull.status.as_ref())
            .is_some_and(|status| status.unapplied.iter().any(|seen| seen.device_id == "x"))
    });
    gate.release();
    assert_eq!(ended(&master)["state"], "completed");
    intervals(3);
    assert_eq!(sent(&net).len(), 1);
}
