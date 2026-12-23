//! 다시 구성할 때 앞 그래프의 값을 옮겨 오는 경우를 여러 노드로 돌려 본다: 순환 안의 부분 갱신, 답하지
//! 못한 노드, 머신 목록을 읽지 못한 허브.

use super::membership::{membership, pairs, results};
use super::*;

#[test]
fn a_partial_configure_in_a_cycle_does_not_release_the_other_branch_of_the_master() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["a", "b"]);
    // 허브 a가 마스터를 목록에 두고 있다.
    net.add("a", NetworkRole::Hub, &["m"]);
    let leaf = net.add("b", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    let before = master.show(false).expect("graph");
    let stored = membership(&leaf);

    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, Some("a"))
        .expect("started");
    let ended = ended(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(results(&ended, "released"), pairs(&[]), "{ended}");
    assert_eq!(membership(&leaf)["parent"], stored["parent"]);
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "b")["state"], "connected");
    assert_eq!(link(&graph, "m", "b"), link(&before, "m", "b"));
    assert_eq!(node(&graph, "m")["labels"], node(&before, "m")["labels"]);
    assert_eq!(node(&graph, "m")["version"], node(&before, "m")["version"]);
}

#[test]
fn a_node_that_did_not_answer_is_released_when_it_is_taken_off_the_list_later() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["l"]);
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    let stored = membership(&leaf);

    // l이 답하지 않는 동안 다시 구성한다. 적용한 값은 그래프에 남는다.
    net.set("l", Peer::Down);
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(results(&ended, "released"), pairs(&[]));
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["state"], "unreachable");
    assert_eq!(node(&graph, "l")["applied_config_id"], stored["config_id"]);
    assert_eq!(membership(&leaf), stored);

    // l이 돌아온 뒤 목록에서 빼고 구성하면 소속이 풀린다.
    net.set("l", Peer::Node(leaf.clone()));
    net.relist("m", &[]);
    let ended = configure(&master);
    assert_eq!(
        results(&ended, "released"),
        pairs(&[("l", "released")]),
        "{ended}"
    );
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(ids(&master.show(false).expect("graph")), ["m"]);
}

#[test]
fn a_hub_that_cannot_read_its_machine_list_keeps_the_node_below_it() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    let stored = membership(&leaf);
    let before = master.show(false).expect("graph");

    lock(&net.unreadable).push("h".into());
    let answer = hub
        .answer_configure(
            "m",
            json!({"config_id": "c", "master": "m", "path": ["m"], "depth": 3,
                   "remaining_ms": 5_000, "max_response_bytes": DEFAULT_MAX_RESPONSE_BYTES}),
        )
        .expect("answered");
    assert_eq!(answer["links_unread"], true, "{answer}");
    assert!(answer.get("links").is_none(), "{answer}");

    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(results(&ended, "released"), pairs(&[]), "{ended}");
    assert_eq!(membership(&leaf)["master"], "m");
    assert_eq!(membership(&leaf)["parent"], stored["parent"]);
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["state"], "connected");
    assert_eq!(link(&graph, "h", "l"), link(&before, "h", "l"));

    // 읽은 목록이 비어 있으면 뺀 것이다.
    lock(&net.unreadable).clear();
    net.relist("h", &[]);
    let ended = configure(&master);
    assert_eq!(
        results(&ended, "released"),
        pairs(&[("l", "released")]),
        "{ended}"
    );
    assert_eq!(membership(&leaf), Value::Null);
}
