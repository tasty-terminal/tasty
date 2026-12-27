//! 주기 통신과 "위로 올릴 목록"을 여러 노드로 돌려 본다.

use tasty_network_nodes::PULL_METHOD;

use super::membership::no_host;

use super::*;

/// 시험에서 쓰는 당기는 간격.
const INTERVAL_MS: u64 = 100;

pub(super) fn fast() -> NetworkSettings {
    NetworkSettings {
        poll_interval_ms: INTERVAL_MS,
        ..Default::default()
    }
}

/// 마스터 → 허브 → leaf. 구성까지 마친다.
pub(super) fn chain() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    (net, master, hub, leaf)
}

pub(super) fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !holds() {
        assert!(Instant::now() < until, "not in time: {what}");
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
}

pub(super) fn intervals(count: u64) {
    tasty_utils::time::sleep(Duration::from_millis(INTERVAL_MS * count));
}

/// 목록에 남은 항목의 `(처음 만든 기기 ID, 순번, 표시)`.
fn items(node: &NetworkNodes) -> Vec<(String, u64, String)> {
    node.pending().expect("pending")["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            (
                item["origin"].as_str().expect("origin").to_string(),
                item["seq"].as_u64().expect("seq"),
                item["state"].as_str().expect("state").to_string(),
            )
        })
        .collect()
}

/// 마스터가 처리한 항목의 `(처음 만든 기기 ID, 순번)`.
fn handled(master: &NetworkNodes) -> Vec<(String, u64)> {
    master.pending().expect("pending")["received"]["handled"]
        .as_array()
        .expect("handled")
        .iter()
        .map(|item| {
            (
                item["origin"].as_str().expect("origin").to_string(),
                item["seq"].as_u64().expect("seq"),
            )
        })
        .collect()
}

/// 그래프 조회에 붙은 하위 하나의 주기 통신 상태. 아직 없으면 `null`이다.
pub(super) fn polled(graph: &Value, id: &str) -> Value {
    graph["poll"]
        .as_array()
        .expect("poll")
        .iter()
        .find(|polled| polled["device_id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn pull(master: &str, ack: u64) -> Value {
    json!({ "master": master, "config_id": "c", "ack": ack })
}

#[test]
fn an_item_of_a_leaf_goes_up_through_the_hub_and_the_master_handles_it_once() {
    let (_net, master, hub, leaf) = chain();
    master.start_polling();
    hub.start_polling();
    leaf.push_item("debug", json!({"note": "one"}))
        .expect("pushed");

    eventually("the master handles the item", || {
        !handled(&master).is_empty()
    });
    eventually("the lists below are empty", || {
        items(&leaf).is_empty() && items(&hub).is_empty()
    });
    intervals(5);
    assert_eq!(handled(&master), [("l".to_string(), 1)]);
    let received = master.pending().expect("pending")["received"].clone();
    assert_eq!(received["waiting"], json!([]));
    assert_eq!(received["handled"][0]["body"], json!({"note": "one"}));
    // 마스터가 아닌 노드에는 받은 항목 목록이 없다.
    assert_eq!(hub.pending().expect("pending")["received"], Value::Null);

    // 그래프 조회에 하위마다의 주기 통신 상태가 붙는다. 채널은 한 번 열어 계속 쓴다.
    let graph = master.show(false).expect("graph");
    let state = polled(&graph, "h");
    assert!(state["last_pulled_at_ms"].as_u64().is_some(), "{state}");
    assert_eq!(
        (&state["failures"], &state["opens"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(state["status"]["role"], "hub");
    assert_eq!(graph["poll"].as_array().map(Vec::len), Some(1));
    assert!(
        leaf.pending().expect("pending")["last_pulled_at_ms"]
            .as_u64()
            .is_some()
    );
}

#[test]
fn an_item_the_hub_took_survives_a_restart_of_the_hub() {
    let (net, master, hub, leaf) = chain();
    // 마스터는 아직 당기지 않는다. 항목은 허브의 목록까지만 간다.
    hub.start_polling();
    leaf.push_item("debug", json!(1)).expect("pushed");
    eventually("the hub holds the item", || {
        items(&hub) == [("l".to_string(), 1, "not_asked".to_string())] && items(&leaf).is_empty()
    });

    let hub = net.restart("h");
    assert_eq!(items(&hub), [("l".to_string(), 1, "not_asked".to_string())]);
    hub.start_polling();
    master.start_polling();
    eventually("the master handles the item", || {
        handled(&master) == [("l".to_string(), 1)]
    });
    eventually("the hub's list is empty", || items(&hub).is_empty());
}

#[test]
fn an_item_carried_once_and_left_is_not_taken_and_one_never_carried_is_not_asked() {
    let (_net, _master, _hub, leaf) = chain();
    leaf.push_item("debug", json!(1)).expect("pushed");
    assert_eq!(
        items(&leaf),
        [("l".to_string(), 1, "not_asked".to_string())]
    );
    assert_eq!(
        leaf.pending().expect("pending")["last_pulled_at_ms"],
        Value::Null
    );

    // 상위가 한 번 당겨 가고 그 뒤로 오지 않는다.
    let response = leaf
        .answer("h", PULL_METHOD, pull("m", 0), &no_host)
        .expect("pulled");
    assert_eq!(response["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(response["next"], 1);
    let pending = leaf.pending().expect("pending");
    assert_eq!(pending["items"][0]["state"], "not_taken");
    assert_eq!(pending["items"][0]["sent"]["count"], 1);
    assert!(pending["items"][0]["sent"]["first_ms"].as_u64().is_some());
    assert!(pending["last_pulled_at_ms"].as_u64().is_some());
}

#[test]
fn a_machine_that_is_not_the_parent_gets_the_status_without_items() {
    let (_net, _master, _hub, leaf) = chain();
    leaf.push_item("debug", json!(1)).expect("pushed");
    for (sender, master) in [("m", "m"), ("x", "m"), ("h", "other")] {
        let response = leaf
            .answer(sender, PULL_METHOD, pull(master, 9), &no_host)
            .expect("answered");
        assert_eq!(response["items"], json!([]), "{sender} {master}");
        assert_eq!(response["status"]["role"], "leaf");
        assert!(response["status"]["config_id"].is_string());
    }
    assert_eq!(
        items(&leaf),
        [("l".to_string(), 1, "not_asked".to_string())]
    );
    assert_eq!(
        leaf.pending().expect("pending")["last_pulled_at_ms"],
        Value::Null
    );
}

#[test]
fn a_node_without_a_membership_pulls_nobody() {
    let net = Net::new();
    let hub = net.add_with("h", NetworkRole::Hub, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    hub.start_polling();
    intervals(5);
    assert_eq!(
        leaf.pending().expect("pending")["last_pulled_at_ms"],
        Value::Null
    );
}

#[test]
fn a_broken_poll_channel_is_opened_again_and_the_item_still_arrives_once() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    master.start_polling();
    eventually("the master pulls the leaf", || {
        polled(&master.show(false).expect("graph"), "l")["last_pulled_at_ms"].is_u64()
    });

    // leaf가 다시 시작해 채널이 끊긴다.
    let leaf = net.restart("l");
    leaf.push_item("debug", json!(1)).expect("pushed");
    eventually("the master handles the item", || {
        handled(&master) == [("l".to_string(), 1)]
    });
    intervals(3);
    let graph = master.show(false).expect("graph");
    assert_eq!(polled(&graph, "l")["opens"], 2, "{graph}");
    assert_eq!(polled(&graph, "l")["failures"], 0);
    assert_eq!(handled(&master), [("l".to_string(), 1)]);
}

#[test]
fn a_node_taken_out_of_the_flow_is_no_longer_pulled() {
    let (net, master, hub, leaf) = chain();
    master.start_polling();
    hub.start_polling();
    eventually("the hub pulls the leaf", || {
        leaf.pending().expect("pending")["last_pulled_at_ms"].is_u64()
    });
    net.relist("h", &[]);
    assert_eq!(configure(&master)["state"], "completed");
    intervals(15);
    let before = leaf.pending().expect("pending")["last_pulled_at_ms"].clone();
    intervals(5);
    assert_eq!(
        leaf.pending().expect("pending")["last_pulled_at_ms"],
        before
    );
    // 벗은 뒤에 담은 항목은 목록에 남는다.
    leaf.push_item("debug", json!(1)).expect("pushed");
    intervals(5);
    assert_eq!(
        items(&leaf),
        [("l".to_string(), 1, "not_asked".to_string())]
    );
}

#[test]
fn an_item_above_the_frame_is_refused_where_it_is_made() {
    let (_net, _master, _hub, leaf) = chain();
    let refused = leaf
        .push_item("debug", json!("x".repeat(1024 * 1024)))
        .expect_err("refused");
    assert_eq!(refused.reason, "item_too_large");
    assert!(items(&leaf).is_empty());
}

#[test]
fn the_poll_thread_runs_only_on_a_master_or_a_node_with_a_membership() {
    let net = Net::new();
    // 마스터도 벗은 하위를 통지 기간만큼 더 당기므로 leaf와 마스터 모두 기간을 짧게 준다.
    let short = NetworkSettings {
        leave_notice_secs: 1,
        ..fast()
    };
    let master = net.add_with("m", NetworkRole::Master, &["l"], short.clone());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], short.clone());
    master.start_polling();
    leaf.start_polling();
    // 네트워크를 쓰지 않는 노드에는 스레드가 없다.
    assert!(!leaf.polling());
    assert!(master.polling());

    assert_eq!(configure(&master)["state"], "completed");
    assert!(leaf.polling());

    net.relist("m", &[]);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(
        leaf.membership().expect("membership")["membership"],
        Value::Null
    );
    // 벗은 노드의 스레드는 이탈 통지 기간이 끝나면 멈춘다.
    eventually("the released leaf stops polling", || !leaf.polling());

    // 역할이 바뀌면 끄고 켠다.
    master.apply(&short);
    eventually("a master turned leaf stops polling", || !master.polling());
    master.apply(&NetworkSettings {
        role: NetworkRole::Master,
        ..short.clone()
    });
    assert!(master.polling());
}
