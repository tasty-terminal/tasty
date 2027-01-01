//! 구성 명령 없이 일어나는 변화(거부, 스스로 소속을 벗음, 하위 연결에 다른 기기가 나타남)와 전하지 못한
//! 해제를 실제 호스트 사이에서 확인한다. 시험마다 호스트를 둘 이상 띄우고 일부는 껐다 켠다.
#![cfg(unix)]

use crate::{common, network_nodes_common};

use std::time::{Duration, Instant};

use common::TastyInstance;
use network_nodes_common::restartable::Restartable;
use network_nodes_common::{
    Node, chain, cli, configure, device_id, node, publish, refusal, register,
};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

/// `network.*` 요청을 받지 않았을 때의 오류 코드.
const REFUSED: i64 = -32026;

fn eventually_within(wait: Duration, what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + wait,
            Duration::from_millis(100),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

fn eventually(what: &str, holds: impl FnMut() -> bool) {
    eventually_within(Duration::from_secs(60), what, holds);
}

fn membership(instance: &impl Node) -> Value {
    instance.call("network.membership", json!({}))["membership"].clone()
}

/// 마스터의 그래프에 적힌 그 노드의 상태. 그래프에 없으면 빈 문자열이다.
fn state(master: &impl Node, id: &str) -> String {
    let graph = master.call("network.show", json!({}));
    graph["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["device_id"] == id))
        .and_then(|node| node["state"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// 구성 결과에 적힌 그 노드의 해제 결과.
fn released(ended: &Value, id: &str) -> String {
    ended["membership"]["released"]
        .as_array()
        .unwrap_or_else(|| panic!("no releases in {ended}"))
        .iter()
        .find(|entry| entry["device_id"] == id)
        .and_then(|entry| entry["result"].as_str())
        .unwrap_or_else(|| panic!("no release of {id} in {ended}"))
        .to_string()
}

/// 그 노드가 적어 둔 "전하지 못한 해제"의 대상.
fn undelivered(instance: &impl Node) -> Vec<String> {
    let file = instance
        .data_home()
        .join_local("network/undelivered-release.json");
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let list: Value = serde_json::from_str(&text).expect("undelivered releases");
    list["records"]
        .as_array()
        .expect("records")
        .iter()
        .map(|record| record["target"].as_str().expect("target").to_string())
        .collect()
}

/// 마스터를 거부 목록에 넣은 노드는 그 자리에서 소속을 벗고, 마스터의 그래프에는 구성 명령 없이 "거부함"으로
/// 나온다. 거부하는 동안의 구성은 그 노드를 편입하지 않고, 거부를 푼 뒤의 구성은 다시 편입한다.
#[test]
fn a_node_that_rejects_its_master_leaves_at_once_and_joins_again_after_the_reject_is_removed() {
    let leaf = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "node-a",
    );
    let (master_id, leaf_id) = (device_id(&master), device_id(&leaf));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    assert_eq!(membership(&leaf)["master"], master_id.as_str());

    assert_eq!(
        leaf.call("network.reject_list", json!({})),
        json!({"reject_masters": []})
    );
    let response = leaf.call_raw("network.reject_add", json!({"device_id": "node-a"}));
    assert_eq!(response["error"]["code"], -32602, "{response}");
    assert_eq!(
        leaf.call("network.reject_add", json!({"device_id": master_id})),
        json!({"reject_masters": [master_id]})
    );
    eventually("the node drops its membership", || {
        membership(&leaf) == Value::Null
    });
    eventually("the master shows the node as rejecting", || {
        state(&master, &leaf_id) == "rejected"
    });

    // 거부하는 동안의 구성은 그 노드를 편입하지 않는다.
    let ended = configure(&master, json!({}));
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(state(&master, &leaf_id), "rejected");
    assert_eq!(membership(&leaf), Value::Null);

    assert_eq!(
        leaf.call("network.reject_remove", json!({"device_id": master_id})),
        json!({"reject_masters": []})
    );
    let ended = configure(&master, json!({}));
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(state(&master, &leaf_id), "connected");
    assert_eq!(membership(&leaf)["master"], master_id.as_str());
}

/// 허브가 명령으로 소속을 벗으면 그 아래 leaf 가 해제를 받고, 마스터의 그래프에는 구성 명령 없이 "연결을
/// 끊음"으로 나온다. 허브의 통지 기간이 지나면 "소속 없음"으로 바뀐다. 소속이 없는 노드의 명령은 벗을 것이
/// 없다고 답한다.
#[test]
fn a_hub_that_leaves_by_command_releases_the_leaf_and_is_shown_as_left_then_without_membership() {
    let hub =
        TastyInstance::spawn_with_config("\n[network]\nrole = \"hub\"\nleave_notice_secs = 4\n");
    let leaf = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let master_id = device_id(&master);
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    assert_eq!(membership(&leaf)["parent"], hub_id.as_str());

    let left = hub.call("network.membership_leave", json!({}));
    assert_eq!(left["left"], true, "{left}");
    assert_eq!(left["master"], master_id.as_str());
    assert_eq!(left["below"][0]["device_id"], leaf_id.as_str(), "{left}");
    assert_eq!(left["below"][0]["delivered"], true, "{left}");
    assert_eq!(membership(&hub), Value::Null);
    assert_eq!(membership(&leaf), Value::Null);

    eventually("the master shows the hub as left", || {
        state(&master, &hub_id) == "left"
    });
    assert_ne!(state(&master, &leaf_id), "connected");
    eventually("the master shows the hub as having no membership", || {
        state(&master, &hub_id) == "no_membership"
    });

    let again = hub.call("network.membership_leave", json!({}));
    assert_eq!(
        (&again["left"], &again["reason"]),
        (&json!(false), &json!("no_membership"))
    );
    // 마스터는 벗을 소속이 없다.
    let again = master.call("network.membership_leave", json!({}));
    assert_eq!(again["left"], false, "{again}");
}

/// 꺼진 leaf 를 제외한 구성의 해제는 허브에 "전하지 못한 해제"로 적힌다. 허브를 껐다 켜도 기록은 남고,
/// leaf 가 켜진 뒤에 해제가 닿으면 기록이 지워진다.
#[test]
fn a_release_kept_at_the_hub_survives_its_restart_and_reaches_the_leaf_once_it_is_back() {
    let mut hub = Restartable::start("\n[network]\nrole = \"hub\"\n");
    let mut leaf = Restartable::start("");
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    assert_eq!(membership(&leaf)["parent"], hub_id.as_str());

    leaf.crash();
    master.call("network.exclude_add", json!({"device_id": leaf_id}));
    let ended = configure(&master, json!({}));
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(released(&ended, &leaf_id), "kept", "{ended}");
    assert_eq!(undelivered(&hub), [leaf_id.as_str()]);
    assert_eq!(undelivered(&master), Vec::<String>::new());

    hub.crash();
    hub.boot();
    assert_eq!(undelivered(&hub), [leaf_id.as_str()]);

    // leaf 는 옛 소속을 가진 채 켜진다. 포트가 바뀌었으므로 허브의 프로필을 다시 잇는다.
    leaf.boot();
    assert_eq!(membership(&leaf)["parent"], hub_id.as_str());
    register(&hub, leaf.ipc_port(), &leaf.record(), "leaf-a");
    eventually_within(
        Duration::from_secs(120),
        "the release reaches the leaf",
        || membership(&leaf) == Value::Null,
    );
    eventually("the hub drops the record", || undelivered(&hub).is_empty());
}

/// 마스터의 프로필이 다른 기기를 가리키게 바뀌면 구성 명령 없이 그 연결만 다시 구성된다. 새 기기는
/// "연결됨"이 되고 소속을 받는다. 닿는 길이 없어진 옛 기기는 "연결 불가"로 남는다.
#[test]
fn a_profile_pointed_at_another_device_brings_that_device_in_without_a_configure() {
    let first = TastyInstance::spawn();
    let second = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    register(
        &master,
        first.port(),
        &first.connection_record_path(),
        "node-a",
    );
    let (master_id, first_id, second_id) =
        (device_id(&master), device_id(&first), device_id(&second));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    assert_eq!(state(&master, &first_id), "connected");

    register(
        &master,
        second.port(),
        &second.connection_record_path(),
        "node-a",
    );
    eventually("the new device is connected", || {
        state(&master, &second_id) == "connected"
    });
    eventually("the new device has the master above it", || {
        membership(&second)["parent"] == master_id.as_str()
    });
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &first_id)["state"], "unreachable", "{graph}");
    // 옛 기기에는 해제가 가지 않는다.
    assert_eq!(membership(&first)["master"], master_id.as_str());
}

/// CLI 가 흐름에 쓰이지 않는 프로필을 고쳐도 실행 중인 마스터가 그 연결에 나타난 다른 기기를 안다. 파일만
/// 고친 것은 모른다.
#[test]
fn a_profile_edited_with_the_cli_is_checked_by_the_running_master() {
    let first = TastyInstance::spawn();
    let second = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    register(
        &master,
        first.port(),
        &first.connection_record_path(),
        "node-a",
    );
    let host = |port: u16| format!("127.0.0.1:{port}");
    let add = ["tool", "remote-profile", "add-attach", "--name", "node-b"];
    cli(
        &master,
        &[&add[..], &["--host", &host(first.port())]].concat(),
    );
    let add = ["tool", "machine", "add", "node-b", "--profile", "node-b"];
    cli(&master, &add);
    let (first_id, second_id) = (device_id(&first), device_id(&second));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    assert_eq!(state(&master, &first_id), "connected");

    // 같은 기기로 가는 프로필이 둘이면 이름이 앞선 것으로 채널을 연다. node-b 에는 채널이 없다.
    publish(&master, &second.connection_record_path());
    let file = master.tasty_home().join_local("remote-profiles.toml");
    let text = std::fs::read_to_string(&file).expect("profiles");
    let (before, node_b) = text.split_once("name = \"node-b\"").expect("node-b");
    let moved = node_b.replacen(&host(first.port()), &host(second.port()), 1);
    assert_ne!(moved, node_b);
    std::fs::write(&file, format!("{before}name = \"node-b\"{moved}")).expect("profiles");
    tasty_utils::time::sleep(Duration::from_secs(3));
    assert_eq!(state(&master, &second_id), "");

    let edit = ["tool", "remote-profile", "edit", "--name", "node-b"];
    cli(&master, &[&edit[..], &["--label", "moved"]].concat());
    eventually("the new device is connected", || {
        state(&master, &second_id) == "connected"
    });
}

/// 거부 목록은 기기 ID 만 받고, 소속 벗기는 인자를 받지 않는다.
#[test]
fn the_reject_list_takes_only_device_ids() {
    let node = TastyInstance::spawn();
    for bad in [
        json!({}),
        json!({"device_id": 3}),
        json!({"device_id": "AB".repeat(32)}),
    ] {
        let response = node.call_raw("network.reject_add", bad.clone());
        assert_eq!(response["error"]["code"], -32602, "{bad}: {response}");
    }
    let id = "ab".repeat(32);
    node.call("network.reject_add", json!({"device_id": id}));
    assert_eq!(
        node.call("network.reject_add", json!({"device_id": id})),
        json!({"reject_masters": [id]})
    );
    // 거부한 마스터가 지금의 마스터가 아니면 벗을 소속이 없다.
    assert_eq!(membership(&node), Value::Null);
    let (code, reason) = refusal(&node, "network.configure", json!({}));
    assert_eq!((code, reason.as_str()), (REFUSED, "not_master"));
}

/// leaf가 꺼진 사이 상위가 벗어난다. leaf가 다시 답하면 다른 허브를 거쳐 새 흐름을 받는다.
#[test]
fn a_leaf_back_online_gets_the_apply_it_missed_through_the_remaining_hub() {
    let master = TastyInstance::spawn_with_config("\n[network]\nrole = \"master\"\n");
    let a = TastyInstance::spawn();
    let b = TastyInstance::spawn_with_config("\n[network]\nrole = \"hub\"\n");
    let mut leaf = Restartable::start("");
    let (a_id, leaf_id) = chain(&master, &a, &leaf);
    register(&b, leaf.ipc_port(), &leaf.record(), "leaf-a");
    network_nodes_common::register_beside(&master, b.port(), &b.record(), "hub-b");
    // 두 허브의 포트를 모두 찾도록 격리 홈의 두 번째 레코드에 a를 게시한다.
    // 마스터 자신의 포트 파일은 별도의 TEST_PORT_FILE이다.
    let _published = tasty_ipc::connection_record::read_record(&a.record())
        .expect("hub record")
        .publish(&tasty_ipc::connection_record::record_path_for(
            &master.tasty_home().join_local("tasty.port"),
        ))
        .expect("publish hub record");
    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    let before = membership(&leaf);
    let (leaving, remaining) = if before["parent"] == a_id {
        (&a, &b)
    } else {
        assert_eq!(before["parent"], device_id(&b), "{done}");
        (&b, &a)
    };
    let parent = device_id(remaining);
    leaf.quit();
    let left = cli(leaving, &["tool", "network", "membership", "leave"]);
    assert_eq!(
        serde_json::from_str::<Value>(&left).expect("leave")["left"],
        true
    );
    let mut target = Value::Null;
    eventually("the missed apply is saved", || {
        let graph = master.call("network.show", json!({}));
        target = graph["unreached"]
            .as_array()
            .and_then(|list| list.iter().find(|item| item["device_id"] == leaf_id))
            .map_or(Value::Null, |item| item["config_id"].clone());
        target.is_string()
    });
    assert_ne!(target, before["config_id"]);

    leaf.boot();
    // 다시 띄운 인스턴스의 포트와 연결 레코드만 교체한다. 네트워크 구성은 다시 돌리지 않는다.
    register(remaining, leaf.ipc_port(), &leaf.record(), "leaf-a");
    eventually("the leaf receives the new flow", || {
        let own = membership(&leaf);
        own["config_id"] == target && own["parent"] == parent
    });
    let shown = cli(&leaf, &["tool", "network", "membership"]);
    let own = &serde_json::from_str::<Value>(&shown).expect("membership")["membership"];
    assert_eq!(own["parent"], parent);
    assert_eq!(own["config_id"], target);
    eventually("the master records the apply", || {
        let graph = master.call("network.show", json!({}));
        graph["unreached"].is_null() && node(&graph, &leaf_id)["applied_config_id"] == target
    });
}
