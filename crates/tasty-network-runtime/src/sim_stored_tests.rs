//! 보낼 것을 저장한 뒤에 상태를 바꾸는지를 여러 노드로 돌려 본다. 꺼짐은 서비스를 버리고 같은 데이터
//! 폴더로 새로 띄워 흉내 낸다. 저장 실패는 그 파일 자리에 폴더를 두어 만든다.

use super::leave::{chain, eventually, fast, network, state};
use super::membership::{membership, results};
use super::results::{Hop, entrust, left, quiet, report};
use super::*;
use crate::store::{
    DIR, GRAPH_FILE, INBOX_FILE, MEMBERSHIP_FILE, OUTBOX_FILE, PEERS_FILE, UNDELIVERED_FILE,
};
use tasty_network_nodes::results::{Progress, WorkflowReports, WorkflowResults};

pub(super) fn file(net: &Net, id: &str, name: &str) -> PathBuf {
    lock(&net.homes)
        .get(id)
        .expect("home")
        .path()
        .join_local(DIR)
        .join_local(name)
}

fn read(path: &std::path::Path) -> Value {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

fn write(path: &std::path::Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec(value).expect("json")).expect("write");
}

/// 그 파일을 쓰지 못하게 그 자리에 폴더를 둔다.
fn block(path: &std::path::Path) {
    if path.is_file() {
        std::fs::remove_file(path).expect("remove");
    }
    std::fs::create_dir_all(path).expect("block");
}

fn unblock(path: &std::path::Path) {
    std::fs::remove_dir(path).expect("unblock");
}

fn targets(node: &NetworkNodes) -> Vec<String> {
    node.undelivered()
        .into_iter()
        .map(|record| record.target)
        .collect()
}

/// 허브가 leaf에 보낼 해제의 기록.
fn release_of(leaf: &NetworkNodes) -> Value {
    json!({
        "target": "l",
        "master": "m",
        "config_id": membership(leaf)["config_id"],
        "route": ["l"],
    })
}

#[test]
fn a_hub_that_cannot_write_down_the_releases_of_its_leave_keeps_its_membership() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    let kept = file(&net, "h", UNDELIVERED_FILE);
    block(&kept);
    let refused = hub.leave().expect_err("the leave is refused");
    assert_eq!(refused.reason, "undelivered_unreadable");
    // 하위에 보낼 해제를 적지 못했으면 소속을 지우지 않는다.
    assert_eq!(membership(&hub)["master"], "m");
    assert_eq!(membership(&leaf)["parent"], "h");
    // 위에서 온 해제도 같은 길을 지난다. 보낸 쪽은 거절을 보고 다시 보낸다.
    let release = json!({"master": "m", "config_id": membership(&hub)["config_id"], "route": []});
    let refused = hub.answer_release("m", release).expect_err("refused");
    assert_eq!(refused["data"]["reason"], "undelivered_unreadable");
    assert_eq!(membership(&hub)["master"], "m");

    unblock(&kept);
    let left = hub.leave().expect("left");
    assert_eq!(left["left"], true, "{left}");
    assert_eq!(membership(&leaf), Value::Null);
    // 하위가 답한 해제는 기록에서 바로 지워진다.
    assert!(targets(&hub).is_empty());
    assert_eq!(read(&kept)["leaving"], Value::Null);
}

#[test]
fn a_hub_that_stopped_after_dropping_its_membership_releases_the_node_below_when_it_starts_again() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    hub.stop_polling();
    // 하위에 보낼 해제를 적고 소속을 지운 직후에 꺼진 허브의 데이터 폴더.
    write(
        &file(&net, "h", UNDELIVERED_FILE),
        &json!({"records": [], "leaving": [release_of(&leaf)]}),
    );
    std::fs::remove_file(file(&net, "h", MEMBERSHIP_FILE)).expect("remove");
    let hub = net.restart("h");
    assert_eq!(membership(&hub), Value::Null);
    eventually("the release reaches the leaf", || {
        membership(&leaf) == Value::Null
    });
    eventually("the record is dropped", || targets(&hub).is_empty());
    assert_eq!(
        read(&file(&net, "h", UNDELIVERED_FILE))["leaving"],
        Value::Null
    );
}

#[test]
fn a_hub_that_stopped_before_dropping_its_membership_sends_no_release_when_it_starts_again() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    hub.stop_polling();
    // 하위에 보낼 해제를 적었지만 소속을 지우기 전에 꺼진 허브의 데이터 폴더.
    write(
        &file(&net, "h", UNDELIVERED_FILE),
        &json!({"records": [], "leaving": [release_of(&leaf)]}),
    );
    let hub = net.restart("h");
    assert_eq!(membership(&hub)["master"], "m");
    assert_eq!(
        read(&file(&net, "h", UNDELIVERED_FILE))["leaving"],
        Value::Null
    );
    assert!(targets(&hub).is_empty());
    tasty_utils::time::sleep(Duration::from_millis(600));
    // 소속이 있는 허브는 하위에 해제를 보내지 않는다.
    assert_eq!(membership(&leaf)["parent"], "h");
}

#[test]
fn a_master_that_stopped_while_sending_applies_sends_them_again_with_the_same_config_id() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    master.stop_polling();
    // 구성 적용을 내려보내기로 적고 보내기 전에 꺼진 마스터의 그래프.
    let path = file(&net, "m", GRAPH_FILE);
    let mut graph = read(&path);
    let before = membership(&leaf)["config_id"].clone();
    graph["applying"] = json!([
        {"device_id": "h", "config_id": "c-left"},
        {"device_id": "l", "config_id": "c-left"},
    ]);
    write(&path, &graph);
    let master = net.restart("m");
    eventually("the nodes get the apply that was left", || {
        membership(&hub)["config_id"] == "c-left" && membership(&leaf)["config_id"] == "c-left"
    });
    assert_ne!(before, "c-left");
    eventually("the master writes what it applied", || {
        let graph = master.show(false).expect("graph");
        node(&graph, "h")["applied_config_id"] == "c-left"
            && node(&graph, "l")["applied_config_id"] == "c-left"
            && read(&path)["applying"] == Value::Null
    });
    assert_eq!(state(&master, "l"), "connected");
}

#[test]
fn the_applies_of_a_flow_computed_again_are_stored_before_they_are_sent() {
    // x는 a 아래에 있다가 a가 연결을 끊으면 c 아래로 옮겨진다. c가 느려 구성 적용이 오래 걸린다.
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
    let (master, a, c, x) = (&nodes[0], &nodes[1], &nodes[2], &nodes[3]);
    assert_eq!(membership(x)["parent"], "a");
    net.swap("c", Peer::Slow(c.clone(), Duration::from_millis(500)));
    assert_eq!(a.leave().expect("left")["left"], true);
    let path = file(&net, "m", GRAPH_FILE);
    let mut stored = Value::Null;
    eventually("the applies are stored on the graph", || {
        stored = read(&path)["applying"].clone();
        stored.as_array().is_some_and(|left| !left.is_empty())
    });
    let of_x = stored
        .as_array()
        .expect("applying")
        .iter()
        .find(|left| left["device_id"] == "x")
        .unwrap_or_else(|| panic!("no apply of x in {stored}"))["config_id"]
        .clone();
    eventually("the node gets the stored apply", || {
        membership(x)["parent"] == "c" && membership(x)["config_id"] == of_x
    });
    eventually("the stored applies are cleared", || {
        read(&path)["applying"] == Value::Null
    });
    // 통지 기간이 지난 뒤에는 "소속 없음"으로 바뀐다.
    assert!(["left", "no_membership"].contains(&state(master, "a").as_str()));
}

#[test]
fn a_release_that_was_neither_passed_nor_kept_stays_on_the_graph() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, x) = (&nodes[0], &nodes[1]);
    let kept = file(&net, "m", UNDELIVERED_FILE);
    block(&kept);
    net.swap("x", Peer::Down);
    master.apply(&NetworkSettings {
        exclude: vec!["x".to_string()],
        ..master.settings()
    });
    let ended = configure(master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(
        results(&ended, "released"),
        [("x".to_string(), "undelivered".to_string())]
    );
    // 전하지도 적어 두지도 못한 해제는 그래프에 남는다.
    let graph = file(&net, "m", GRAPH_FILE);
    assert_eq!(read(&graph)["releasing"][0]["target"], "x");
    assert_eq!(membership(x)["parent"], "m");

    // 다시 켠 마스터가 그것을 기록으로 옮겨 마저 보낸다.
    unblock(&kept);
    net.swap("x", Peer::Node(x.clone()));
    let master = net.restart("m");
    eventually("the release reaches the node", || {
        membership(x) == Value::Null
    });
    eventually("the record is dropped", || targets(&master).is_empty());
    assert_eq!(read(&graph)["releasing"], Value::Null);
}

#[test]
fn an_item_whose_change_cannot_be_written_on_the_graph_waits_and_is_handled_later() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["a"]),
            ("a", NetworkRole::Hub, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, x) = (&nodes[0], &nodes[2]);
    let path = file(&net, "m", GRAPH_FILE);
    let good = std::fs::read(&path).expect("graph");
    std::fs::write(&path, b"{ not a graph").expect("write");
    assert_eq!(x.leave().expect("left")["left"], true);
    let received = || master.pending().expect("pending")["received"].clone();
    eventually("the item waits at the master", || {
        received()["waiting"][0]["kind"] == "below_left"
    });
    tasty_utils::time::sleep(Duration::from_millis(500));
    // 그래프를 읽지 못하는 동안에는 처리한 것으로 적지 않는다.
    let waiting = received();
    assert_eq!(waiting["waiting"][0]["kind"], "below_left", "{waiting}");
    assert_eq!(waiting["handled"], json!([]), "{waiting}");

    std::fs::write(&path, good).expect("write");
    eventually("the change is written on the graph", || {
        state(master, "x") == "left"
    });
    eventually("the item is handled", || {
        let received = received();
        received["waiting"] == json!([]) && received["handled"][0]["kind"] == "below_left"
    });
}

#[test]
fn a_new_device_the_master_saw_is_stored_before_the_device_record_changes() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let master = &nodes[0];
    let z = net.add_with("z", NetworkRole::Leaf, &[], fast());
    let inbox = file(&net, "m", INBOX_FILE);
    let peers = file(&net, "m", PEERS_FILE);
    block(&inbox);
    net.repoint("m", "x", "z");
    tasty_utils::time::sleep(Duration::from_millis(600));
    // 본 것을 저장하지 못했으면 기록을 바꾸지 않는다. 다음에 열 때 같은 차이를 다시 본다.
    assert_eq!(read(&peers)["peers"]["x"], "x");
    assert_eq!(membership(&z), Value::Null);

    unblock(&inbox);
    eventually("the new device is connected", || {
        let graph = master.show(false).expect("graph");
        ids(&graph).iter().any(|id| id == "z") && state(master, "z") == "connected"
    });
    assert_eq!(read(&peers)["peers"]["x"], "z");
    eventually("the item is handled once", || {
        master.pending().expect("pending")["received"]["handled"][0]["kind"] == "below_new_device"
    });

    // 꺼졌다 켜져도 받아 둔 항목은 남는다. 처리하기 전에 꺼진 마스터의 데이터 폴더를 만든다.
    master.stop_polling();
    let w = net.add_with("w", NetworkRole::Leaf, &[], fast());
    net.repoint("m", "x", "w");
    let mut kept = read(&inbox);
    kept["waiting"] = json!([{
        "origin": "m", "seq": 9, "slot": 0, "kind": "below_new_device",
        "body": {"machine": "to-x", "device_id": "w"},
    }]);
    write(&inbox, &kept);
    let master = net.restart("m");
    master.start_polling();
    eventually("the device stored before the stop is connected", || {
        membership(&w)["parent"] == "m" && state(&master, "w") == "connected"
    });
}

#[test]
fn a_device_that_appears_again_after_the_record_went_back_is_told_again() {
    // 허브 a의 프로필이 다른 마스터 o를 가리키게 고쳐진다. a는 o를 당기지 않는다.
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["a"]),
            ("a", NetworkRole::Hub, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let master = &nodes[0];
    let _other = net.add_with("o", NetworkRole::Master, &[], fast());
    let told = || {
        master.pending().expect("pending")["received"]["handled"]
            .as_array()
            .map_or(0, |handled| {
                handled
                    .iter()
                    .filter(|item| item["kind"] == "below_new_device")
                    .count()
            })
    };
    let peers = file(&net, "a", PEERS_FILE);
    net.repoint("a", "x", "o");
    eventually("the new device is told", || told() == 1);
    eventually("the record names the new device", || {
        read(&peers)["peers"]["x"] == "o"
    });
    // 프로필을 되돌리고 구성한다. 기록은 구성이 되돌린다.
    net.repoint("a", "x", "x");
    assert_eq!(configure(master)["state"], "completed");
    assert_eq!(state(master, "x"), "connected");
    assert_eq!(read(&peers)["peers"]["x"], "x");
    // 같은 기기가 다시 나타나면 기록이 다시 바뀌므로 다시 알린다.
    net.repoint("a", "x", "o");
    eventually("the device is told again", || told() == 2);
    assert_eq!(read(&peers)["peers"]["x"], "o");
}

/// 디스크가 가득 차 결과를 적지 못한 노드는 맡은 키를 그대로 둔다. 올리는 쪽은 그 키를 보고 다시 올린다.
#[test]
fn an_end_that_could_not_be_written_is_reported_again_and_arrives_once() {
    let (net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    let kept = file(&net, "l", OUTBOX_FILE);
    block(&kept);
    for _ in 0..2 {
        let refused = leaf.report(report("k", "finished"), &BTreeSet::new());
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));
        assert_eq!(left(&leaf), 0);
    }

    unblock(&kept);
    let end = report("k", "finished");
    assert_eq!(leaf.report(end.clone(), &BTreeSet::new()), Ok(true));
    assert_eq!(leaf.report(end.clone(), &BTreeSet::new()), Ok(false));
    assert_eq!((left(&leaf), leaf.entrusted()), (1, Ok(vec![])));
    Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    master.handle_changes();
    let wait = Duration::from_secs(20);
    assert_eq!(master.wait("k", wait), Ok(Progress::Ended(end)));

    // 결과를 다 쓴 뒤 남은 확인이 오가도 다시 반영되지 않는다.
    master.done("k").expect("done");
    master.expect("l", "k").expect("expected again");
    Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    assert_eq!((left(&leaf), left(&hub)), (0, 0));
    master.handle_changes();
    assert_eq!(master.progress("k"), Ok(Progress::Open(None)));
}
