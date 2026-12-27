//! 프로필 기록과 프로필 설정이 바뀌는 때, 그리고 소속 파일의 잠금 안에서 하는 판정을 여러 노드로 돌려 본다.

use super::leave::{chain, eventually, fast, network, rejecting, state};
use super::membership::membership;
use super::*;

fn targets(node: &NetworkNodes) -> Vec<String> {
    node.undelivered()
        .into_iter()
        .map(|record| record.target)
        .collect()
}

fn apply_from_master(config_id: &str) -> Value {
    json!({"master": "m", "config_id": config_id, "parent": "m", "depth": 1, "below": []})
}

#[test]
fn a_kept_release_whose_profile_record_is_gone_is_dropped() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    net.swap("l", Peer::Down);
    hub.apply(&rejecting("m", &hub.settings()));
    eventually("the hub keeps the release it could not pass", || {
        targets(&hub) == ["l"]
    });
    // 접속하지 못하는 동안에는 기록이 남는다.
    tasty_utils::time::sleep(Duration::from_millis(600));
    assert_eq!(targets(&hub), ["l"]);
    // 그 프로필이 다른 기기를 가리키게 고쳐진다. 그 기기로 가는 프로필 기록이 없어진다.
    let _z = net.add_with("z", NetworkRole::Leaf, &[], fast());
    net.repoint("h", "l", "z");
    eventually("the release that has no way any more is dropped", || {
        targets(&hub).is_empty()
    });
    // 해제는 전해지지 않았다.
    assert_eq!(membership(&leaf)["parent"], "h");
}

#[test]
fn a_changed_profile_that_is_not_on_the_flow_is_opened_once_to_see_its_device() {
    // x의 흐름은 a다. c의 프로필은 x를 가리키지만 흐름에 쓰이지 않아 열어 둔 채널이 없다.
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
    let (master, c, x) = (&nodes[0], &nodes[2], &nodes[3]);
    let z = net.add_with("z", NetworkRole::Leaf, &[], fast());
    assert_eq!(membership(x)["parent"], "a");
    let known = || {
        let graph = master.show(false).expect("graph");
        ids(&graph).iter().any(|id| id == "z")
    };
    net.repoint("c", "x", "z");
    tasty_utils::time::sleep(Duration::from_millis(600));
    // 그 프로필로 여는 채널이 없어 바뀐 것만으로는 알 수 없다.
    assert!(!known());
    // 프로필 설정이 바뀐 자리가 알린다.
    c.profile_changed("x");
    eventually("the new device becomes a node below that hub", || {
        known() && state(master, "z") == "connected"
    });
    eventually("the new device has that hub above it", || {
        membership(&z)["parent"] == "c"
    });
    assert_eq!(membership(x)["parent"], "a");
}

#[test]
fn a_changed_profile_is_not_opened_by_a_node_that_belongs_to_no_network() {
    let net = Net::new();
    let alone = net.add("h", NetworkRole::Hub, &["x"]);
    let _x = net.add("x", NetworkRole::Leaf, &[]);
    alone.profile_changed("x");
    tasty_utils::time::sleep(Duration::from_millis(300));
    let peers = super::stored::file(&net, "h", crate::store::PEERS_FILE);
    assert!(!peers.exists());
}

#[test]
fn a_changed_profile_is_not_opened_by_a_leaf_of_the_network() {
    // leaf에도 머신 목록과 프로필이 있을 수 있지만 네트워크는 그것을 쓰지 않는다.
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["l"]),
            ("l", NetworkRole::Leaf, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let leaf = &nodes[1];
    assert_eq!(membership(leaf)["parent"], "m");
    leaf.profile_changed("x");
    tasty_utils::time::sleep(Duration::from_millis(300));
    let peers = super::stored::file(&net, "l", crate::store::PEERS_FILE);
    assert!(!peers.exists());
}

#[test]
fn an_apply_that_overlaps_a_reject_of_its_master_leaves_no_membership() {
    let net = Net::new();
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    // 구성 적용이 거부 목록을 본 직후에 그 마스터가 거부 목록에 든다.
    let gate = crate::seam::hold(&leaf, "apply_checked");
    let applying = {
        let leaf = leaf.clone();
        std::thread::spawn(move || leaf.answer_apply("m", apply_from_master("c1")))
    };
    gate.wait_reached();
    leaf.apply(&rejecting("m", &leaf.settings()));
    gate.release();
    let refused = applying.join().expect("joined").expect_err("refused");
    assert_eq!(refused["data"]["reason"], "rejected");
    assert_eq!(membership(&leaf), Value::Null);
}

#[test]
fn an_apply_that_overlaps_a_leave_is_not_answered_as_left() {
    let net = Net::new();
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    leaf.answer_apply("m", apply_from_master("c1"))
        .expect("applied");
    // 소속을 지운 직후, 벗은 뒤의 일을 하기 전에 새 구성 적용이 온다.
    let gate = crate::seam::hold(&leaf, "membership_dropped");
    let leaving = {
        let leaf = leaf.clone();
        std::thread::spawn(move || leaf.leave())
    };
    gate.wait_reached();
    leaf.answer_apply("m", apply_from_master("c2"))
        .expect("applied");
    gate.release();
    let left = leaving.join().expect("joined").expect("left");
    assert_eq!(left["left"], true);
    assert_eq!(membership(&leaf)["config_id"], "c2");
    // 산 소속 위에 벗은 기억이 남지 않는다.
    assert_eq!(leaf.notice_for("m", None).expect("a notice").departed, None);
}
