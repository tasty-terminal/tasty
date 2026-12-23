//! 네트워크 노드의 주기 통신과 "위로 올릴 목록"을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 둘 이상 띄우고 일부는 껐다 켜므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::{Duration, Instant};

use common::TastyInstance;
use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node, chain, configure, device_id, register};
use serde_json::{Value, json};

const CALL_WAIT: Duration = Duration::from_secs(30);

fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(60),
            Duration::from_millis(50),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

fn push(node: &impl Node, text: &str) -> Value {
    node.call("network.debug_outbox_push", json!({"body": {"text": text}}))
}

fn pending(node: &impl Node) -> Value {
    node.call("network.pending", json!({}))
}

/// 목록에 남은 항목의 `(처음 만든 기기 ID, 순번, 표시)`.
fn items(node: &impl Node) -> Vec<(String, u64, String)> {
    pending(node)["items"]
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

/// 마스터가 처리한 항목의 `(처음 만든 기기 ID, 순번, 실린 글)`.
fn handled(master: &impl Node) -> Vec<(String, u64, String)> {
    pending(master)["received"]["handled"]
        .as_array()
        .expect("handled")
        .iter()
        .map(|item| {
            (
                item["origin"].as_str().expect("origin").to_string(),
                item["seq"].as_u64().expect("seq"),
                item["body"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

/// leaf 의 항목이 허브를 거쳐 마스터에 한 번 닿는다. 마스터가 꺼진 동안의 항목은 허브의 목록에서 기다리고,
/// 허브를 껐다 켜도 남아 있다가 마스터가 켜지면 올라간다.
#[test]
fn an_item_goes_up_through_the_hub_once_and_waits_in_the_hub_across_a_restart() {
    let mut master = Restartable::start("");
    let mut hub = Restartable::start("");
    let leaf = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    assert_eq!(push(&leaf, "one")["origin"], leaf_id.as_str());
    let one = (leaf_id.clone(), 1, "one".to_string());
    eventually("the master handles the first item", || {
        handled(&master) == [one.clone()]
    });
    eventually("the lists below are empty", || {
        items(&leaf).is_empty() && items(&hub).is_empty()
    });
    // 그래프 조회에 하위의 주기 통신 상태가 붙는다.
    let graph = master.call("network.show", json!({}));
    assert_eq!(graph["poll"][0]["device_id"], hub_id.as_str(), "{graph}");
    assert!(graph["poll"][0]["last_pulled_at_ms"].is_u64(), "{graph}");
    assert_eq!(graph["poll"][0]["status"]["role"], "hub");
    assert_eq!(pending(&hub)["received"], Value::Null);

    // 마스터가 꺼진 동안 올린 항목은 허브의 목록까지만 간다.
    master.crash();
    push(&leaf, "two");
    eventually("the hub holds the second item", || {
        items(&hub)
            .iter()
            .any(|item| item.0 == leaf_id && item.1 == 2)
            && items(&leaf).is_empty()
    });
    hub.crash();
    hub.boot();
    assert!(
        items(&hub)
            .iter()
            .any(|item| item.0 == leaf_id && item.1 == 2),
        "{}",
        pending(&hub)
    );

    // 허브의 포트가 바뀌었으므로 마스터의 프로필을 다시 잇고 마스터를 켠다.
    register(&master, hub.ipc_port(), &hub.record(), "hub-a");
    master.boot();
    let two = (leaf_id.clone(), 2, "two".to_string());
    eventually("the master handles the second item", || {
        handled(&master) == [one.clone(), two.clone()]
    });
    eventually("the hub's list is empty", || items(&hub).is_empty());
    tasty_utils::time::sleep(Duration::from_secs(3));
    assert_eq!(handled(&master), [one, two]);
}

/// 한 번 실어 보낸 뒤 상위가 꺼지면 그 항목은 "상위가 가져가지 않음"이고 실어 보낸 횟수는 1이다. 실은 적이
/// 없는 항목은 "아직 묻지 않음"이다.
#[test]
fn an_item_carried_once_is_not_taken_after_the_node_above_goes_down() {
    // 다음 당기기(ack)가 오기 전에 상위를 끌 틈을 둔다.
    let mut master =
        Restartable::start("\n[network]\nrole = \"master\"\npoll_interval_ms = 8000\n");
    let leaf = TastyInstance::spawn();
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-a",
    );
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let leaf_id = device_id(&leaf);

    push(&leaf, "one");
    eventually("the node above carries the item once", || {
        items(&leaf) == [(leaf_id.clone(), 1, "not_taken".to_string())]
    });
    master.crash();
    push(&leaf, "two");
    tasty_utils::time::sleep(Duration::from_secs(1));
    let shown = pending(&leaf);
    assert_eq!(shown["items"][0]["state"], "not_taken", "{shown}");
    assert_eq!(shown["items"][0]["sent"]["count"], 1, "{shown}");
    assert!(shown["items"][0]["sent"]["first_ms"].is_u64());
    assert_eq!(shown["items"][1]["state"], "not_asked");
    assert_eq!(shown["items"][1]["sent"], Value::Null);
    assert!(shown["last_pulled_at_ms"].is_u64());
}

/// 소속 정보의 상위가 아닌 머신이 당기면 `status`만 받는다. 항목은 실리지 않고 그 `ack`도 듣지 않는다.
#[test]
fn a_machine_that_is_not_the_node_above_gets_no_items() {
    let master = TastyInstance::spawn_with_config(
        "\n[network]\nrole = \"master\"\npoll_interval_ms = 600000\n",
    );
    let leaf = TastyInstance::spawn();
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-a",
    );
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let (master_id, leaf_id) = (device_id(&master), device_id(&leaf));
    push(&leaf, "one");

    // 시험 프로세스는 기기 키가 달라 leaf 의 상위가 아니다.
    let stranger = attach_common::open_request_channel(leaf.port());
    let request = json!({"master": master_id, "config_id": "c", "ack": 9});
    let response = stranger
        .call("network.pull", request, CALL_WAIT)
        .expect("answered");
    assert_eq!(response["items"], json!([]), "{response}");
    assert_eq!(response["status"]["role"], "leaf");
    assert!(response["status"]["config_id"].is_string());
    // 그 `ack`(9)를 들었다면 지워졌을 항목이 남아 있다.
    let left = items(&leaf);
    assert_eq!(
        (left.len(), left[0].0.as_str(), left[0].1),
        (1, leaf_id.as_str(), 1)
    );
}

/// 주기 통신은 하위마다 채널 하나를 열어 계속 쓴다. 당기기를 여러 번 한 뒤에도 연 횟수가 그대로다.
#[test]
fn the_poll_channel_is_opened_once_and_kept() {
    let fast = "\n[network]\npoll_interval_ms = 200\n";
    let master = TastyInstance::spawn_with_config(fast);
    let hub = TastyInstance::spawn_with_config(fast);
    let leaf = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    let pulls = |node: &TastyInstance, below: &str| {
        let shown = pending(node);
        let state = shown["pulling"]
            .as_array()
            .expect("pulling")
            .iter()
            .find(|polled| polled["device_id"] == below)
            .cloned()
            .unwrap_or(Value::Null);
        (
            state["opens"].as_u64(),
            state["failures"].as_u64(),
            state["last_pulled_at_ms"].as_u64(),
        )
    };
    eventually("both pull", || {
        pulls(&master, &hub_id).2.is_some() && pulls(&hub, &leaf_id).2.is_some()
    });
    let (first_master, first_hub) = (pulls(&master, &hub_id), pulls(&hub, &leaf_id));
    // 200ms 주기로 100번쯤 당긴다.
    tasty_utils::time::sleep(Duration::from_secs(20));
    let (last_master, last_hub) = (pulls(&master, &hub_id), pulls(&hub, &leaf_id));
    assert_eq!((last_master.0, last_master.1), (Some(1), Some(0)));
    assert_eq!((last_hub.0, last_hub.1), (Some(1), Some(0)));
    assert!(last_master.2 > first_master.2 && last_hub.2 > first_hub.2);
    // 마지막으로 당긴 때가 지금에서 몇 주기 안쪽이다.
    let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map_or(0, |ms| u64::try_from(ms).unwrap_or(u64::MAX));
    assert!(now.saturating_sub(last_master.2.expect("pulled")) < 5_000);
}
