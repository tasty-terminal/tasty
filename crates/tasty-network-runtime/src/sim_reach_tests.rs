//! 소속이 있는 노드가 답하지 않게 되고 다시 답할 때, 마스터의 그래프 조회와 알림을 본다.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use tasty_network_nodes::upward::Status;

use super::poll::{chain, eventually, fast, intervals, polled};
use super::*;

/// 마스터와 허브의 주기 통신까지 켠 마스터 → 허브 → leaf. 마스터가 허브를 한 번은 당겼다.
fn polling_chain() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let (net, master, hub, leaf) = chain();
    master.start_polling();
    hub.start_polling();
    eventually("the hub is pulled", || {
        reach(&master, "h")["last_pulled_at_ms"].is_u64()
    });
    (net, master, hub, leaf)
}

fn reach(master: &NetworkNodes, id: &str) -> Value {
    node(&master.show(false).expect("graph"), id)["reach"].clone()
}

fn becomes(master: &NetworkNodes, id: &str, reachable: bool) {
    eventually("the reach of the node changes", || {
        reach(master, id)["reachable"] == reachable
    });
}

/// 지금까지 알린 변화의 `(기기 ID, 닿는가)`.
fn told(net: &Net) -> Vec<(String, bool)> {
    lock(&net.reach)
        .iter()
        .map(|change| (change.device_id.clone(), change.reachable))
        .collect()
}

fn lost(id: &str) -> (String, bool) {
    (id.to_string(), false)
}

fn back(id: &str) -> (String, bool) {
    (id.to_string(), true)
}

#[test]
fn a_node_that_stops_answering_is_shown_and_told_once_and_the_node_behind_it_only_shown() {
    let (net, master, _hub, _leaf) = polling_chain();
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "m")["reach"], Value::Null);
    for id in ["h", "l"] {
        let reach = &node(&graph, id)["reach"];
        assert_eq!(reach["reachable"], true, "{id}: {reach}");
        assert_eq!(reach["failing_since_ms"], Value::Null, "{id}: {reach}");
    }

    net.swap("h", Peer::Down);
    becomes(&master, "h", false);
    becomes(&master, "l", false);
    intervals(10);
    let graph = master.show(false).expect("graph");
    let hub = node(&graph, "h");
    assert_eq!(hub["state"], "connected");
    assert!(hub["reach"]["failing_since_ms"].is_u64(), "{hub}");
    assert!(hub["reach"]["last_pulled_at_ms"].is_u64(), "{hub}");
    assert_eq!(hub["reach"]["reason"], "the machine is down");
    assert_eq!(hub["reach"]["behind"], Value::Null);
    assert_eq!(
        polled(&graph, "h")["failing_since_ms"],
        hub["reach"]["failing_since_ms"]
    );
    let leaf = node(&graph, "l");
    assert_eq!(leaf["state"], "connected");
    assert_eq!(leaf["reach"]["behind"], "h");
    assert!(leaf["reach"]["failing_since_ms"].is_u64(), "{leaf}");
    assert_eq!(told(&net), [lost("h")]);
    let change = lock(&net.reach)[0].clone();
    assert_eq!(change.name, "to-h");
    assert_eq!(hub["reach"]["failing_since_ms"], change.since_ms);
}

#[test]
fn a_node_that_answers_again_is_told_once() {
    let (net, master, hub, _leaf) = polling_chain();
    net.swap("h", Peer::Down);
    becomes(&master, "h", false);
    net.swap("h", Peer::Node(hub));
    becomes(&master, "h", true);
    becomes(&master, "l", true);
    intervals(10);
    let shown = reach(&master, "h");
    assert_eq!(shown["failing_since_ms"], Value::Null);
    assert_eq!(shown["reason"], Value::Null);
    assert!(shown["last_pulled_at_ms"].is_u64(), "{shown}");
    assert_eq!(told(&net), [lost("h"), back("h")]);
}

#[test]
fn the_master_hears_from_the_hub_that_a_leaf_does_not_answer() {
    let (net, master, _hub, leaf) = polling_chain();
    net.swap("l", Peer::Down);
    becomes(&master, "l", false);
    let shown = reach(&master, "l");
    assert_eq!(shown["last_pulled_at_ms"], Value::Null);
    assert_eq!(shown["behind"], Value::Null);
    assert!(shown["failing_since_ms"].is_u64(), "{shown}");
    let reason = shown["reason"].as_str().expect("reason");
    assert!(reason.contains("the hub to-h"), "{reason}");
    assert_eq!(reach(&master, "h")["reachable"], true);
    intervals(5);
    assert_eq!(told(&net), [lost("l")]);

    net.swap("l", Peer::Node(leaf));
    becomes(&master, "l", true);
    intervals(5);
    assert_eq!(told(&net), [lost("l"), back("l")]);
}

/// 허브가 꺼졌다 돌아오는 동안에도 leaf는 계속 답하지 않는다. leaf에 대해 다시 알리지 않는다.
#[test]
fn a_leaf_that_stays_silent_while_its_hub_goes_and_returns_is_not_told_again() {
    let (net, master, hub, _leaf) = polling_chain();
    net.swap("l", Peer::Down);
    becomes(&master, "l", false);
    net.swap("h", Peer::Down);
    eventually("the leaf is behind the hub", || {
        reach(&master, "l")["behind"] == "h"
    });
    net.swap("h", Peer::Node(hub));
    becomes(&master, "h", true);
    intervals(10);
    let shown = reach(&master, "l");
    assert_eq!(
        (&shown["reachable"], &shown["behind"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(told(&net), [lost("l"), lost("h"), back("h")]);
}

/// `id`에 대해 알린 변화만.
fn told_of(net: &Net, id: &str) -> Vec<(String, bool)> {
    let mut told = told(net);
    told.retain(|(told, _)| told == id);
    told
}

/// 마스터가 마지막으로 받은 허브의 답에서 `field`가 `["l"]`이 될 때까지 기다린다.
fn hub_tells_of_the_leaf(master: &NetworkNodes, field: &str) {
    eventually("the hub tells of the leaf", || {
        polled(&master.show(false).expect("graph"), "h")["status"][field] == json!(["l"])
    });
}

/// 허브가 다시 시작하면 실패를 처음부터 센다. 그동안 꺼진 leaf를 다시 닿은 것으로 보지 않는다.
#[test]
fn a_leaf_that_stays_silent_while_its_hub_restarts_is_not_told_again() {
    let (net, master, _hub, leaf) = polling_chain();
    net.swap("l", Peer::Down);
    becomes(&master, "l", false);
    eventually("the leaf is told to be lost", || {
        told_of(&net, "l") == [lost("l")]
    });

    let hub = net.restart("h");
    hub_tells_of_the_leaf(&master, "unheard");
    intervals(5);
    assert_eq!(reach(&master, "l")["reachable"], false);
    assert_eq!(told_of(&net, "l"), [lost("l")]);

    hub.start_polling();
    hub_tells_of_the_leaf(&master, "silent");
    intervals(5);
    assert_eq!(reach(&master, "l")["reachable"], false);
    assert_eq!(told_of(&net, "l"), [lost("l")]);

    net.swap("l", Peer::Node(leaf));
    becomes(&master, "l", true);
    intervals(5);
    assert_eq!(told_of(&net, "l"), [lost("l"), back("l")]);
}

/// 허브가 답하지 않는 노드가 될 만큼 오래 꺼졌다가 새 프로세스로 돌아온다.
#[test]
fn a_leaf_that_stays_silent_while_its_hub_is_long_gone_and_restarts_is_not_told_again() {
    let (net, master, _hub, _leaf) = polling_chain();
    net.swap("l", Peer::Down);
    becomes(&master, "l", false);
    let hub = net.restart("h");
    net.swap("h", Peer::Down);
    eventually("the leaf is behind the hub", || {
        reach(&master, "l")["behind"] == "h"
    });

    net.swap("h", Peer::Node(hub.clone()));
    becomes(&master, "h", true);
    intervals(5);
    assert_eq!(reach(&master, "l")["reachable"], false);
    hub.start_polling();
    hub_tells_of_the_leaf(&master, "silent");
    intervals(5);
    let shown = reach(&master, "l");
    assert_eq!(
        (&shown["reachable"], &shown["behind"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(told_of(&net, "l"), [lost("l")]);
}

/// 두 번까지의 실패는 시각과 까닭만 보인다.
#[test]
fn a_node_is_reachable_until_the_third_failure_in_a_row() {
    let (net, master, _hub, _leaf) = polling_chain();
    let (calls, released) = (AtomicU32::new(0), Arc::new(AtomicBool::new(false)));
    let go = Arc::clone(&released);
    // 끊긴 채널이 첫 실패고, 첫 요청이 둘째 실패다. 셋째 실패는 `released`까지 나지 않는다.
    let failure = move || {
        if calls.fetch_add(1, Ordering::SeqCst) > 0 {
            eventually("the test goes on", || go.load(Ordering::SeqCst));
        }
        RequestError::TimedOut
    };
    net.swap("h", Peer::Fails(Arc::new(failure)));
    eventually("two pulls failed", || {
        polled(&master.show(false).expect("graph"), "h")["failures"] == 2
    });
    intervals(5);
    let shown = reach(&master, "h");
    assert_eq!(shown["reachable"], true, "{shown}");
    assert!(shown["failing_since_ms"].is_u64(), "{shown}");
    assert!(shown["reason"].is_string(), "{shown}");
    assert_eq!(told(&net), []);
    released.store(true, Ordering::SeqCst);
    becomes(&master, "h", false);
    assert_eq!(
        reach(&master, "h")["failing_since_ms"],
        shown["failing_since_ms"]
    );
}

#[test]
fn a_silent_node_that_leaves_the_graph_is_not_told_to_be_back() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    master.start_polling();
    net.swap("l", Peer::Down);
    becomes(&master, "l", false);
    net.relist("m", &[]);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(ids(&master.show(false).expect("graph")), ["m"]);
    net.swap("l", Peer::Node(leaf));
    intervals(10);
    assert_eq!(told(&net), [lost("l")]);
}

/// 답 한 번과 그다음 실패가 두 판정 사이에 들어와도 앞 기간이 끝난 것으로 알리고, 이어지는 실패는 새 기간으로
/// 다시 알린다. 순서를 정하려고 주기 통신을 켜지 않고 당긴 결과를 직접 적는다.
#[test]
fn one_answer_between_two_outages_ends_the_first_and_the_second_is_told() {
    let (net, master, _hub, _leaf) = chain();
    let fail = |times: u32| {
        for _ in 0..times {
            master.pull_failed("h", "the machine is down".to_string());
        }
    };
    fail(3);
    master.mind_reach();
    assert_eq!(told(&net), [lost("h")]);

    intervals(1);
    master.pull_answered("h", Status::default());
    intervals(1);
    fail(1);
    master.mind_reach();
    assert_eq!(told(&net), [lost("h"), back("h")]);
    let first = lock(&net.reach)[0].since_ms;
    let shown = reach(&master, "h");
    assert_eq!(shown["reachable"], true, "{shown}");
    let second = shown["failing_since_ms"].as_u64().expect("failing since");
    assert!(second > first, "{second} is not after {first}");

    fail(2);
    master.mind_reach();
    master.mind_reach();
    assert_eq!(told(&net), [lost("h"), back("h"), lost("h")]);
    assert_eq!(lock(&net.reach)[2].since_ms, second);
}

/// 답 한 번과 실패 세 번이 두 판정 사이에 모두 들어와도 앞 기간과 새 기간을 가른다. 판정은 당긴 결과를 한 번만
/// 읽으므로 한 판정의 도중에 답이 끼어드는 순서는 없다. 그 순서가 만들던, 앞 기간의 침묵과 새 실패의 시작이 함께
/// 보이는 상태를 여기서 만든다.
#[test]
fn a_whole_new_outage_between_two_checks_is_told_apart_from_the_first() {
    let (net, master, _hub, _leaf) = chain();
    let fail_three_times = || {
        for _ in 0..3 {
            master.pull_failed("h", "the machine is down".to_string());
        }
    };
    fail_three_times();
    master.mind_reach();
    assert_eq!(told(&net), [lost("h")]);

    // 기간은 밀리초 시각으로 가른다.
    intervals(1);
    master.pull_answered("h", Status::default());
    intervals(1);
    fail_three_times();
    master.mind_reach();
    master.mind_reach();
    assert_eq!(told(&net), [lost("h"), back("h"), lost("h")]);
    let (first, second) = {
        let changes = lock(&net.reach);
        (changes[0].since_ms, changes[2].since_ms)
    };
    assert!(second > first, "{second} is not after {first}");
    assert_eq!(reach(&master, "h")["failing_since_ms"], second);
}
