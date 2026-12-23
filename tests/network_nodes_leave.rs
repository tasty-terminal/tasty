//! 맡은 노드가 네트워크에서 벗으면 맡았던 task를 멈추고, 마스터가 멈춘 것을 확인한 뒤에 새 회차를 맡기는지를 실제
//! 호스트 사이에서 확인한다. 도우미는 `network_nodes_common::placed`에 있다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use network_nodes_common::placed::*;
use network_nodes_common::{Node as _, configure, device_id, register};
use serde_json::{Value, json};

/// 새 회차를 받을 다른 머신을 둔다. 맡긴 뒤에 붙이므로 첫 회차는 leaf가 맡았다.
fn master_can_take_it(net: &Net) {
    net.master
        .call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
}

/// 멈춘 회차가 하나 있고, 새 회차는 앞 실행이 끝난 뒤에 마스터에서 돌아 성공한다.
fn runs_again_on_the_master(net: &Net, work: &Work, placed: &Placed) {
    eventually("the task runs again", || work.runs() == 2);
    never_overlapped(work);
    let ended = unconfirmed(&net.master, placed);
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["reason"], "run_stopped", "{ended:?}");
    assert_eq!(ended[0]["device_id"], net.leaf_id.as_str());
    work.stays_running();
    let one = net
        .master
        .call("agent.task_get", json!({"id": placed.task}));
    let master_id = device_id(&net.master);
    assert_eq!(one["task"]["placed_on"]["device_id"], master_id.as_str());
    work.release();
    succeeded(&net.master, placed);
    assert_eq!(unconfirmed(&net.master, placed).len(), 1);
    assert_eq!(work.runs(), 2);
}

/// 스스로 벗든, 마스터를 거부하든, 마스터가 제외해 해제를 받든 같다. 그 머신에서만 도는 workflow는 계속된다.
#[test]
fn a_leaf_that_is_out_of_the_network_stops_only_what_the_network_gave_it() {
    for way in [
        "network.membership_leave",
        "network.reject_add",
        "network.exclude_add",
    ] {
        let net = Net::new();
        let (work, own) = (Work::new(), Work::new());
        let placed = place_watched(&net, &work);
        submit_local(&net.leaf, &own);
        master_can_take_it(&net);
        match way {
            "network.membership_leave" => drop(net.leaf.call(way, json!({}))),
            "network.reject_add" => {
                let master_id = device_id(&net.master);
                net.leaf.call(way, json!({"device_id": master_id}));
            }
            _ => {
                net.master.call(way, json!({"device_id": net.leaf_id}));
                assert_eq!(configure(&net.master, json!({}))["state"], "completed");
            }
        }
        runs_again_on_the_master(&net, &work, &placed);
        own.stays_running();
        assert_eq!(own.runs(), 1, "{way}");
    }
}

/// 허브가 벗으면 그 아래의 leaf도 멈추고, 멈춘 확인은 벗은 허브를 거쳐 마스터에 닿는다.
#[test]
fn a_hub_that_leaves_passes_on_the_stop_of_the_leaf_below_it() {
    let net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    master_can_take_it(&net);
    net.hub.call("network.membership_leave", json!({}));
    runs_again_on_the_master(&net, &work, &placed);
}

/// 끝난 결과가 허브에만 있을 때 그 허브가 벗어도, 다시 돌리지 않고 맡은 머신에서 읽는다.
#[test]
fn a_result_left_on_a_hub_that_leaves_is_not_run_again() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    work.release();
    net.result_reaches_the_hub();
    net.hub.call("network.membership_leave", json!({}));
    boot(&mut net.master);
    // 허브는 돌아오지 않고, leaf는 마스터에 바로 이어진다.
    let hub_id = device_id(&net.hub);
    net.master
        .call("network.exclude_add", json!({"device_id": hub_id}));
    register(
        &net.master,
        net.leaf.ipc_port(),
        &net.leaf.record(),
        "leaf-direct",
    );
    start_runner(&net.master);
    assert_eq!(configure(&net.master, json!({}))["state"], "completed");
    succeeded(&net.master, &placed);
    assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
    assert_eq!(work.runs(), 1);
    assert!(left(&net.hub) > 0, "the hub still holds the result");
}
