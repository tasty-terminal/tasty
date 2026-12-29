//! 맡은 노드가 네트워크에서 벗으면 맡았던 task를 멈추고, 마스터가 멈춘 것을 확인한 뒤에 새 회차를 맡기는지를 실제
//! 호스트 사이에서 확인한다. 도우미는 `network_nodes_common::placed`에 있다.
#![cfg(unix)]

use crate::network_nodes_common;

use std::time::Duration;

use network_nodes_common::placed::*;
use network_nodes_common::restartable::Restartable;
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

/// 끝난 결과가 허브에만 있을 때 그 허브가 벗고 꺼져도, 다시 돌리지 않고 맡은 머신에서 읽는다.
#[test]
fn a_result_left_on_a_hub_that_leaves_and_goes_off_is_not_run_again() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    work.release();
    net.result_reaches_the_hub();
    let hub_id = device_id(&net.hub);
    net.hub.call("network.membership_leave", json!({}));
    net.hub.quit();
    boot(&mut net.master);
    // 허브는 돌아오지 않고, leaf는 마스터에 바로 이어진다.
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
    net.ran_once(&placed, &work);
}

/// "위로 올릴 목록"에 끝난 결과가 있다.
fn holds_a_result(host: &Restartable) -> bool {
    let pending = host.call("network.pending", json!({}));
    let mut items = pending["items"].as_array().expect("items").iter();
    items.any(|item| item["body"]["ended"] == true)
}

/// 끝난 결과가 허브에만 있을 때 그 허브가 벗으면, 허브가 통지 기간 동안 그 결과를 마스터에 올린다.
#[test]
fn a_hub_that_leaves_hands_over_the_result_it_holds() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    work.release();
    net.result_reaches_the_hub();
    net.hub.call("network.membership_leave", json!({}));
    boot(&mut net.master);
    start_runner(&net.master);
    net.ran_once(&placed, &work);
    // 마스터가 꺼진 동안 허브로 올라온 끝나지 않은 상태 항목은 옛 상위에 싣지 않으므로 남는다.
    eventually("the hub hands the result over", || {
        !holds_a_result(&net.hub)
    });
}

/// 실행이 스스로 끝난 직후, 마스터가 결과를 당기기 전에 그 머신을 제외한다. 결과가 올라오므로 다시 돌지 않는다.
#[test]
fn a_result_that_was_not_pulled_before_the_exclusion_is_not_run_again() {
    // 끝난 뒤 제외할 틈이 있게 당기는 간격을 넓힌다.
    let master = started_master_with("poll_interval_ms = 8000\n");
    let leaf = Restartable::start_restoring("");
    leaf.call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    leaf.call("agent.budget_set", json!({"cpu": "2"}));
    register(&master, leaf.ipc_port(), &leaf.record(), "leaf-direct");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let leaf_id = device_id(&leaf);
    let work = Work::new();
    let placed = place(&master, &work, &[LEAF_ONLY]);
    master.call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    work.release();
    eventually("the leaf holds the result", || holds_a_result(&leaf));
    master.call("network.exclude_add", json!({"device_id": leaf_id}));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    succeeded(&master, &placed);
    assert_eq!(unconfirmed(&master, &placed), Vec::<Value>::new());
    assert_eq!(work.runs(), 1);
}

/// leaf가 그 방법으로 네트워크에서 벗는다. 답을 받으면 바로 돌아온다.
fn leave_by(net: &Net, way: &str) {
    let params = match way {
        "network.reject_add" => json!({"device_id": device_id(&net.master)}),
        _ => json!({}),
    };
    net.leaf.call(way, params);
}

const WAYS_OUT: [&str; 2] = ["network.membership_leave", "network.reject_add"];

/// 벗는 명령의 답을 받자마자 꺼도, 다시 켜지면 이어받지 않고 남은 명령을 끝낸 뒤 마스터에 알린다.
#[test]
fn a_leaf_that_goes_off_right_after_it_left_does_not_go_on_with_the_run() {
    let ways_off: [fn(&mut Restartable); 2] = [Restartable::quit, Restartable::crash];
    for way in WAYS_OUT {
        for off in ways_off {
            let mut net = Net::new();
            let (work, own) = (Work::new(), Work::new());
            let placed = place_watched(&net, &work);
            submit_local(&net.leaf, &own);
            master_can_take_it(&net);
            leave_by(&net, way);
            off(&mut net.leaf);
            net.boot_leaf();
            runs_again_on_the_master(&net, &work, &placed);
            own.stays_running();
            assert_eq!(own.runs(), 1, "{way}");
        }
    }
}

/// 마스터가 듣기 전에 꺼진 노드는 갑자기 꺼진 것과 같게 보인다. 마스터는 새 회차를 열지 않고 기다리다가, 그 노드가
/// 다시 켜져 멈춘 것을 알리면 새 회차를 맡긴다.
#[test]
fn a_master_that_did_not_hear_of_the_leave_waits_until_the_leaf_is_back() {
    for way in WAYS_OUT {
        let mut net = Net::new();
        let work = Work::new();
        let placed = place_watched(&net, &work);
        master_can_take_it(&net);
        net.hub.crash();
        leave_by(&net, way);
        net.leaf.quit();
        net.boot_hub();
        tasty_utils::time::sleep(Duration::from_secs(8));
        assert_eq!(work.runs(), 1, "{way}");
        assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
        net.boot_leaf();
        runs_again_on_the_master(&net, &work, &placed);
    }
}
