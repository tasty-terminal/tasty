//! 하위 연결에 다른 기기가 나타났을 때를 여러 노드로 돌려 본다. 프로필을 고치면 그 프로필을 가진 노드가
//! 다음 구성을 기다리지 않고 그 연결을 다시 열고, 마스터가 그 연결 하나만 다시 구성한다.

use super::leave::{eventually, fast, network, state};
use super::membership::membership;
use super::*;

fn edge(master: &NetworkNodes, from: &str, to: &str) -> Value {
    let graph = master.show(false).expect("graph");
    graph["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|link| link["from"] == from && link["to"] == to)
        .map_or(Value::Null, |link| link["result"].clone())
}

fn known(master: &NetworkNodes, id: &str) -> bool {
    let graph = master.show(false).expect("graph");
    ids(&graph).iter().any(|known| known == id)
}

#[test]
fn a_profile_of_one_hub_pointed_at_another_device_adds_a_node_and_keeps_the_old_one() {
    // a와 c가 같은 기기 x를 지정했다. x의 흐름은 기기 ID가 작은 a다.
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
    let (master, x) = (&nodes[0], &nodes[3]);
    let z = net.add_with("z", NetworkRole::Leaf, &[], fast());
    assert_eq!(membership(x)["parent"], "a");

    // 구성 명령 없이: a의 프로필만 다른 기기를 가리키게 고친다.
    net.repoint("a", "x", "z");
    eventually(
        "the new device becomes a connected node below the hub",
        || known(master, "z") && state(master, "z") == "connected",
    );
    eventually("the new device has the hub above it", || {
        membership(&z)["parent"] == "a"
    });
    assert_eq!(edge(master, "a", "z"), "reached");
    // 옛 기기의 노드는 다른 허브 아래에 그대로 남는다. 해제는 가지 않는다.
    eventually("the old device moves below the other hub", || {
        membership(x)["parent"] == "c"
    });
    assert_eq!(state(master, "x"), "connected");
    assert_eq!(edge(master, "a", "x"), "unreachable");
    eventually("the item is written as handled", || {
        master.pending().expect("pending")["received"]["handled"][0]["kind"] == "below_new_device"
    });
    // 열려 있던 채널이 여럿이어도 같은 기기는 한 번만 올라온다.
    tasty_utils::time::sleep(Duration::from_millis(500));
    let handled = master.pending().expect("pending")["received"]["handled"].clone();
    assert_eq!(handled.as_array().map(Vec::len), Some(1), "{handled}");
    assert_eq!(
        handled[0]["body"],
        json!({"machine": "to-x", "device_id": "z"})
    );
}

#[test]
fn a_new_device_on_a_connection_of_the_master_is_configured_by_the_master_itself() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, x) = (&nodes[0], &nodes[1]);
    let z = net.add_with("z", NetworkRole::Leaf, &[], fast());
    net.repoint("m", "x", "z");
    eventually("the new device is connected", || {
        known(master, "z") && state(master, "z") == "connected"
    });
    eventually("the new device has the master above it", || {
        membership(&z)["parent"] == "m"
    });
    // 닿는 길이 없는 옛 기기는 "연결 불가"로 남고, 그 소속은 그대로다.
    assert_eq!(state(master, "x"), "unreachable");
    assert_eq!(membership(x)["parent"], "m");
}

#[test]
fn a_new_connection_to_a_connected_device_that_times_out_marks_only_that_link() {
    // a 아래 x, c 아래 y. a의 프로필이 이미 "연결됨"인 y를 가리키게 고쳐지는데, y가 시한 안에 답하지 않는다.
    let net = Net::new();
    let added: Vec<NetworkNodes> = [
        ("m", NetworkRole::Master, &["a", "c"][..]),
        ("a", NetworkRole::Hub, &["x"][..]),
        ("c", NetworkRole::Hub, &["y"][..]),
        ("x", NetworkRole::Leaf, &[][..]),
        ("y", NetworkRole::Leaf, &[][..]),
    ]
    .iter()
    .map(|(id, role, list)| net.add_with(id, *role, list, fast()))
    .collect();
    for node in &added {
        node.start_polling();
    }
    let (master, y) = (&added[0], &added[4]);
    // 이 구성의 시한이 새 연결의 구성 요청에도 쓰인다.
    let ended = configure_with(master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    net.swap("y", Peer::Slow(y.clone(), Duration::from_secs(3)));
    net.repoint("a", "x", "y");
    eventually("the new link is written with its own result", || {
        edge(master, "a", "y") == "no_response"
    });
    // 그 기기는 다른 연결선으로 "연결됨"인 채로 남는다.
    assert_eq!(state(master, "y"), "connected");
    assert_eq!(membership(y)["parent"], "c");
    assert_eq!(state(master, "x"), "unreachable");
}

#[test]
fn a_new_device_that_is_another_master_fails_the_update_and_only_the_link_is_written() {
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
    let before = master.show(false).expect("graph")["config"].clone();
    let _other = net.add_with("o", NetworkRole::Master, &["p"], fast());
    let _below_other = net.add_with("p", NetworkRole::Leaf, &[], fast());
    net.repoint("a", "x", "o");
    eventually("the link to the other master is written", || {
        edge(master, "a", "o") == "other_master"
    });
    // 실패한 갱신의 지도는 따로 저장된다.
    let failed = master.show(true).expect("failed map");
    assert_eq!(failed["config"]["outcome"]["state"], "failed");
    assert_eq!(node(&failed, "o")["state"], "other_master");
    // 흐름에 쓰는 그래프에는 그 연결선의 결과만 적힌다. 구성 기록은 앞의 것이다.
    let graph = master.show(false).expect("graph");
    assert_eq!(graph["config"], before);
    assert!(!ids(&graph).iter().any(|id| id == "p"));
    assert_eq!(state(master, "a"), "connected");
    assert_eq!(state(master, "x"), "unreachable");
}

#[test]
fn a_new_device_whose_answer_is_over_the_size_limit_fails_the_update() {
    let net = Net::new();
    let added: Vec<NetworkNodes> = [
        ("m", NetworkRole::Master, &["a"][..]),
        ("a", NetworkRole::Hub, &["x"][..]),
        ("x", NetworkRole::Leaf, &[][..]),
    ]
    .iter()
    .map(|(id, role, list)| net.add_with(id, *role, list, fast()))
    .collect();
    for node in &added {
        node.start_polling();
    }
    let master = &added[0];
    let ended = configure_with(master, 10_000, MIN_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    // 새 기기는 허브고, 그 아래 응답을 합치면 가장 작은 크기 제한을 넘는다.
    let big = NetworkSettings {
        role: NetworkRole::Hub,
        ..fast()
    };
    let _z = net.add_with("z", NetworkRole::Hub, &["w1", "w2", "w3"], big);
    for id in ["w1", "w2", "w3"] {
        let heavy = NetworkSettings {
            labels: (0..400).map(|i| format!("{id}.{i:0>56}")).collect(),
            ..fast()
        };
        let _leaf = net.add_with(id, NetworkRole::Leaf, &[], heavy);
    }
    net.repoint("a", "x", "z");
    eventually("the failed map is stored", || {
        master.show(true).expect("failed map") != Value::Null
    });
    eventually("the link to the new device is written", || {
        edge(master, "a", "z") != Value::Null
    });
    let failed = master.show(true).expect("failed map");
    assert_eq!(failed["config"]["outcome"]["state"], "failed");
    let graph = master.show(false).expect("graph");
    assert_eq!(graph["config"]["outcome"]["state"], "completed");
    assert_eq!(edge(master, "a", "z"), "too_large");
    for id in ["w1", "w2", "w3"] {
        assert!(!ids(&graph).iter().any(|known| known == id), "{id}");
    }
}
