//! 네트워크 노드의 신원(기기 ID·역할·라벨)과 구성(한 칸, 허브를 거친 두 칸)을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 둘 이상 띄우므로 별도 바이너리로 둔다.
#![cfg(unix)]
// 이유: 시험의 정리용 결과 무시는 제품 코드의 오류 처리 목록과 구분한다.
#![allow(clippy::let_underscore_must_use)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::Duration;

use common::TastyInstance;
use network_nodes_common::{chain, configure, device_id, node, refusal, register};
use serde_json::{Value, json};
use tasty_ipc::remote_link::RequestError;
use tasty_utils::local_path::LocalPathExt as _;

const CALL_WAIT: Duration = Duration::from_secs(30);
/// `network.*` 요청을 받지 않았을 때의 오류 코드.
const REFUSED: i64 = -32026;

/// 인스턴스마다 데이터 폴더의 기기 키를 쓴다. `system.info`의 기기 ID는 인스턴스마다 다르고 그 폴더의
/// 키에서 나온 값이다. 역할의 기본은 leaf 이고, 바꾼 역할과 라벨은 설정 파일에 남는다.
#[test]
fn each_instance_reports_its_own_device_id_role_and_labels() {
    let first = TastyInstance::spawn();
    let second = TastyInstance::spawn();
    let (first_id, second_id) = (device_id(&first), device_id(&second));
    assert_ne!(first_id, second_id);
    for (instance, id) in [(&first, &first_id), (&second, &second_id)] {
        assert_eq!(id.len(), 64, "{id}");
        let key = tasty_ipc::remote_link::device_key_in(&instance.tasty_home()).expect("key");
        assert_eq!(&key.id().to_string(), id);
    }

    let info = first.call("system.info", json!({}));
    assert_eq!(info["network_role"], "leaf");
    assert_eq!(info["network_labels"], json!([]));
    assert!(
        info["capabilities"]
            .as_array()
            .expect("capabilities")
            .iter()
            .any(|cap| cap["name"] == "network.nodes"),
        "{info}"
    );
    assert_eq!(
        first.call("network.role_get", json!({})),
        json!({"role": "leaf"})
    );

    assert_eq!(
        first.call("network.role_set", json!({"role": "hub"})),
        json!({"role": "hub"})
    );
    assert_eq!(
        first.call("network.labels_set", json!({"labels": ["os.linux", "gpu"]})),
        json!({"labels": ["os.linux", "gpu"]})
    );
    let info = first.call("system.info", json!({}));
    assert_eq!(info["network_role"], "hub");
    assert_eq!(info["network_labels"], json!(["os.linux", "gpu"]));
    assert_eq!(info["device_id"], first_id.as_str());
    let saved =
        std::fs::read_to_string(first.tasty_home().join_local("config.toml")).expect("config");
    assert!(saved.contains("role = \"hub\""), "{saved}");
    // 다른 인스턴스의 설정은 그대로다.
    assert_eq!(
        second.call("network.labels_get", json!({})),
        json!({"labels": []})
    );

    for (params, what) in [
        (json!({"role": "root"}), "network.role_set"),
        (json!({"labels": ["Upper"]}), "network.labels_set"),
    ] {
        let response = first.call_raw(what, params);
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
}

/// 마스터가 아닌 인스턴스는 구성과 그래프 조회를 거절한다.
#[test]
fn only_a_master_configures_and_shows_the_graph() {
    let leaf = TastyInstance::spawn();
    for (method, params) in [
        ("network.configure", json!({})),
        ("network.show", json!({})),
    ] {
        assert_eq!(
            refusal(&leaf, method, params),
            (REFUSED, "not_master".to_string()),
            "{method}"
        );
    }
    assert_eq!(
        refusal(&leaf, "network.configure_status", json!({})),
        (REFUSED, "unknown_config".to_string())
    );
    let response = leaf.call_raw("network.configure", json!({"timeout_ms": 10}));
    assert_eq!(response["error"]["code"], -32602, "{response}");

    // 구성을 한 번도 하지 않은 마스터의 그래프에는 마스터 자신만 있다.
    leaf.call("network.role_set", json!({"role": "master"}));
    let alone = leaf.call("network.show", json!({}));
    assert_eq!(alone["config"], Value::Null);
    assert_eq!(alone["links"], json!([]));
    let id = device_id(&leaf);
    let me = node(&alone, &id);
    assert_eq!(
        (&me["state"], &me["depth"], &me["role"]),
        (&json!("connected"), &json!(0), &json!("master"))
    );
    assert_eq!(
        leaf.call("network.show", json!({"failed": true})),
        Value::Null
    );
    // 머신 목록이 비어 있어도 구성은 끝난다.
    let done = configure(&leaf, json!({}));
    assert_eq!(
        (&done["state"], &done["nodes"]),
        (&json!("completed"), &json!(1)),
        "{done}"
    );
}

/// 마스터와 leaf 하나. 구성하면 노드 둘과 "닿음" 연결선 하나가 저장되고 leaf 의 depth 는 1 이다.
#[test]
fn a_master_configures_the_machine_on_its_list() {
    let leaf = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    leaf.call("network.labels_set", json!({"labels": ["os.test"]}));
    master.call("network.role_set", json!({"role": "master"}));
    let (leaf_id, master_id) = (device_id(&leaf), device_id(&master));
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-a",
    );

    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(done["nodes"], 2, "{done}");
    let graph = master.call("network.show", json!({}));
    assert_eq!(graph["config"]["config_id"], done["config_id"]);
    assert_eq!(graph["config"]["outcome"]["state"], "completed");
    assert_eq!(graph["config"]["max_depth"], 5);
    assert_eq!(graph["config"]["timeout_ms"], 10_000);
    assert_eq!(graph["nodes"].as_array().map(Vec::len), Some(2), "{graph}");
    assert_eq!(
        graph["links"],
        json!([{"from": master_id, "to": leaf_id, "machine": "leaf-a", "result": "reached"}])
    );
    let below = node(&graph, &leaf_id);
    assert_eq!(below["state"], "connected");
    assert_eq!(below["depth"], 1);
    assert_eq!(below["parent"], master_id.as_str());
    assert_eq!(below["role"], "leaf");
    assert_eq!(below["labels"], json!(["os.test"]));
    assert_eq!(below["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        below["names"],
        json!([{"hub": master_id, "machine": "leaf-a"}])
    );
    assert_eq!(node(&graph, &master_id)["depth"], 0);
    let peers = master
        .tasty_home()
        .join_local("network")
        .join_local("peers.json");
    let recorded: Value =
        serde_json::from_slice(&std::fs::read(&peers).expect("peers")).expect("json");
    assert_eq!(recorded, json!({"peers": {"leaf-a": leaf_id}}));
    assert_eq!(
        master.call("network.show", json!({"failed": true})),
        Value::Null
    );
}

/// 구성한 뒤에 그 머신이 다른 마스터가 됐다. 다시 구성하면 실패하고, 그때까지의 지도만 따로 남으며
/// 흐름에 쓰는 그래프는 그대로다.
#[test]
fn another_master_fails_the_configure_and_keeps_the_flow_graph() {
    let leaf = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let leaf_id = device_id(&leaf);
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-a",
    );
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &leaf_id)["state"], "connected");

    leaf.call("network.role_set", json!({"role": "master"}));
    let failed = configure(&master, json!({}));
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(failed["reason"].is_string(), "{failed}");
    let map = master.call("network.show", json!({"failed": true}));
    assert_eq!(map["config"]["outcome"]["state"], "failed");
    assert_eq!(node(&map, &leaf_id)["state"], "other_master");
    assert_eq!(map["links"][0]["result"], "other_master");
    // 주기 통신의 상태(`poll`)와 노드마다 닿는지(`reach`)는 그래프가 아니라 조회할 때 붙는 값이라 비교에서 뺀다. 두
    // 조회 사이에 주기 통신이 돌면 달라진다.
    let stored = |mut shown: Value| {
        shown.as_object_mut().expect("graph").remove("poll");
        for node in shown["nodes"].as_array_mut().expect("nodes") {
            node.as_object_mut().expect("node").remove("reach");
        }
        shown
    };
    let kept = stored(master.call("network.show", json!({})));
    let graph = stored(graph);
    assert_eq!(
        kept, graph,
        "the flow graph changed after a failed configure"
    );
}

/// 제외 목록의 기기에는 구성 요청을 보내지 않는다. 그 기기는 "제외됨" 노드와 연결선으로 남고, 다른
/// 마스터여도 구성은 실패하지 않는다.
#[test]
fn an_excluded_device_stays_on_the_graph_as_excluded() {
    let other = TastyInstance::spawn();
    other.call("network.role_set", json!({"role": "master"}));
    let other_id = device_id(&other);
    let master = TastyInstance::spawn_with_config(&format!(
        "[network]\nrole = \"master\"\nexclude = [\"{other_id}\"]\n"
    ));
    register(
        &master,
        other.port(),
        &other.connection_record_path(),
        "other",
    );
    // 첫 구성은 handshake로 기기 ID를 확인한 뒤 거르고, 다음 구성은 기록으로 접속 전에 거른다.
    for round in 0..2 {
        let done = configure(&master, json!({}));
        assert_eq!(done["state"], "completed", "round {round}: {done}");
        let graph = master.call("network.show", json!({}));
        assert_eq!(graph["config"]["exclude"], json!([other_id]));
        assert_eq!(
            graph["links"][0]["result"], "excluded",
            "round {round}: {graph}"
        );
        let out = node(&graph, &other_id);
        assert_eq!(out["state"], "excluded", "round {round}: {graph}");
        assert_eq!((&out["role"], &out["depth"]), (&Value::Null, &Value::Null));
    }
}

/// 꺼진 대상은 구성 결과에서 빠지지 않는다.
#[test]
fn a_machine_that_is_down_stays_on_the_graph() {
    let leaf = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (leaf_id, master_id) = (device_id(&leaf), device_id(&master));
    register(
        &master,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-a",
    );
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    drop(leaf);
    let done = configure(&master, json!({"timeout_ms": 20_000}));
    assert_eq!(done["state"], "completed", "{done}");
    let graph = master.call("network.show", json!({}));
    let down = node(&graph, &leaf_id);
    assert_eq!(down["state"], "unreachable", "{graph}");
    assert_eq!(
        (&down["depth"], &down["parent"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(graph["links"][0]["result"], "unreachable");
    assert_eq!(graph["links"][0]["to"], leaf_id.as_str());
    assert!(graph["links"][0]["detail"].is_string(), "{graph}");

    // 기기 ID 기록이 없으면 머신 이름으로만 남는다.
    std::fs::remove_file(
        master
            .tasty_home()
            .join_local("network")
            .join_local("peers.json"),
    )
    .expect("peers");
    assert_eq!(
        configure(&master, json!({"timeout_ms": 20_000}))["state"],
        "completed"
    );
    let graph = master.call("network.show", json!({}));
    assert_eq!(graph["nodes"].as_array().map(Vec::len), Some(2), "{graph}");
    let unknown = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["device_id"].is_null())
        .unwrap_or_else(|| panic!("no unidentified node in {graph}"));
    assert_eq!(unknown["state"], "unreachable_unidentified");
    assert_eq!(
        unknown["names"],
        json!([{"hub": master_id, "machine": "leaf-a"}])
    );
    assert_eq!(graph["links"][0]["to"], Value::Null);
}

/// 요청 채널의 구성 요청. `path`는 handshake가 확인한 보낸 쪽에서 끝나야 하고, 받은 노드는 자기 정보만
/// 답한다. 자기가 `path`에 있으면 "이미 지나온 노드", 다른 마스터면 "다른 마스터"로 멈춘다.
#[test]
fn a_node_answers_a_configure_request_with_its_own_info() {
    let node = TastyInstance::spawn();
    node.call("network.role_set", json!({"role": "hub"}));
    node.call("network.labels_set", json!({"labels": ["a"]}));
    let node_id = device_id(&node);
    let sender = attach_common::client_key().id().to_string();
    let client = attach_common::open_request_channel(node.port());
    assert_eq!(client.peer().device_id().to_string(), node_id);
    let request = |path: Value| {
        json!({"config_id": "c1", "master": sender, "path": path, "depth": 4,
               "exclude": [], "remaining_ms": 5000, "max_response_bytes": 1_048_576})
    };

    let answer = client
        .call("network.configure", request(json!([sender])), CALL_WAIT)
        .expect("a configure answer");
    assert_eq!(
        answer,
        json!({"node": {"device_id": node_id, "role": "hub",
                        "version": env!("CARGO_PKG_VERSION"), "labels": ["a"]}})
    );

    // 보낸 쪽에서 끝나지 않는 path 와 모양이 틀린 요청은 거절한다.
    for bad in [
        request(json!([sender, node_id])),
        request(json!([])),
        json!({"config_id": "c1"}),
    ] {
        match client.call("network.configure", bad.clone(), CALL_WAIT) {
            Err(RequestError::Remote(error)) => assert_eq!(error["code"], -32602, "{error}"),
            other => panic!("{bad} was not refused: {other:?}"),
        }
    }

    // 자기가 이미 path 에 있다.
    let mut looped = request(json!([sender, node_id, sender]));
    looped["master"] = json!(sender);
    let answer = client
        .call("network.configure", looped, CALL_WAIT)
        .expect("answer");
    assert_eq!(
        answer,
        json!({"node": {"device_id": node_id, "role": "hub", "stop": "already_visited"}})
    );

    // 다른 마스터다.
    node.call("network.role_set", json!({"role": "master"}));
    let answer = client
        .call("network.configure", request(json!([sender])), CALL_WAIT)
        .expect("answer");
    assert_eq!(
        answer,
        json!({"node": {"device_id": node_id, "role": "master", "stop": "other_master"}})
    );
    // 요청 채널은 그 밖의 network 메서드를 받지 않는다.
    match client.call("network.role_set", json!({"role": "leaf"}), CALL_WAIT) {
        Err(RequestError::Remote(error)) => assert_eq!(error["code"], -32601, "{error}"),
        other => panic!("network.role_set over the request channel: {other:?}"),
    }
    assert_eq!(
        node.call("network.role_get", json!({})),
        json!({"role": "master"})
    );
}

/// 허브는 받은 구성 요청을 자기 머신 목록의 머신에 다시 보내고 그 답을 그대로 올린다. 마스터의 그래프에
/// 노드 셋과 연결선 둘이 남고, leaf 는 허브 아래 depth 2 에 놓인다.
#[test]
fn a_hub_sends_the_configure_on_to_the_leaf_below_it() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    leaf.call("network.labels_set", json!({"labels": ["answered.label"]}));
    let master_id = device_id(&master);
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);

    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(done["nodes"], 3, "{done}");
    let graph = master.call("network.show", json!({}));
    let mut links = graph["links"].as_array().expect("links").clone();
    links.sort_by_key(|link| link["machine"].as_str().map(str::to_string));
    assert_eq!(
        links,
        [
            json!({"from": master_id, "to": hub_id, "machine": "hub-a", "result": "reached"}),
            json!({"from": hub_id, "to": leaf_id, "machine": "leaf-a", "result": "reached"}),
        ],
        "{graph}"
    );
    let below = node(&graph, &leaf_id);
    assert_eq!(
        (
            &below["state"],
            &below["depth"],
            &below["parent"],
            &below["role"]
        ),
        (
            &json!("connected"),
            &json!(2),
            &json!(hub_id),
            &json!("leaf")
        )
    );
    assert_eq!(below["labels"], json!(["answered.label"]));
    assert_eq!(
        below["names"],
        json!([{"hub": hub_id, "machine": "leaf-a"}])
    );
    let middle = node(&graph, &hub_id);
    assert_eq!(
        (&middle["depth"], &middle["parent"], &middle["role"]),
        (&json!(1), &json!(master_id), &json!("hub"))
    );
    // 허브는 자기가 확인한 기기 ID 를 자기 데이터 폴더에 적는다. 그래프는 마스터만 갖는다.
    let recorded: Value = serde_json::from_slice(
        &std::fs::read(
            hub.tasty_home()
                .join_local("network")
                .join_local("peers.json"),
        )
        .expect("the hub's peers"),
    )
    .expect("json");
    assert_eq!(recorded, json!({"peers": {"leaf-a": leaf_id}}));
    assert!(
        !hub.tasty_home()
            .join_local("network")
            .join_local("graph.json")
            .exists()
    );

    // 허브 아래의 기기를 제외 목록에 넣으면 허브가 그 머신에 구성 요청을 보내지 않는다.
    assert_eq!(
        master.call("network.exclude_list", json!({})),
        json!({"exclude": []})
    );
    assert_eq!(
        master.call("network.exclude_add", json!({"device_id": leaf_id})),
        json!({"exclude": [leaf_id]})
    );
    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    let graph = master.call("network.show", json!({}));
    assert_eq!(graph["config"]["exclude"], json!([leaf_id]));
    assert_eq!(node(&graph, &leaf_id)["state"], "excluded");
    assert_eq!(node(&graph, &hub_id)["state"], "connected");
    assert_eq!(
        master.call("network.exclude_remove", json!({"device_id": leaf_id})),
        json!({"exclude": []})
    );
    assert_eq!(configure(&master, json!({}))["nodes"], 3);
    assert_eq!(
        node(&master.call("network.show", json!({})), &leaf_id)["state"],
        "connected"
    );
}

/// `max_depth = 1` 이면 그래프에는 마스터에 직접 붙은 노드만 있다. 끝에 있는 노드가 허브라는 것은 보인다.
/// leaf 가 다른 마스터가 되면 `max_depth` 를 늘린 구성은 그 마스터를 만나 실패하고 거기까지의 길이 남는다.
#[test]
fn max_depth_one_stops_at_the_hub_and_a_master_below_a_hub_fails_the_configure() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let shallow = TastyInstance::spawn_with_config("[network]\nrole = \"master\"\nmax_depth = 1\n");
    let (hub_id, leaf_id) = chain(&shallow, &hub, &leaf);
    let done = configure(&shallow, json!({}));
    assert_eq!(
        (&done["state"], &done["nodes"]),
        (&json!("completed"), &json!(2)),
        "{done}"
    );
    let graph = shallow.call("network.show", json!({}));
    assert_eq!(graph["config"]["max_depth"], 1);
    assert_eq!(graph["links"].as_array().map(Vec::len), Some(1), "{graph}");
    assert_eq!(node(&graph, &hub_id)["role"], "hub");
    assert!(
        graph["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .all(|node| node["device_id"] != leaf_id.as_str()),
        "{graph}"
    );

    // 제외 목록은 마스터의 것이다. 마스터가 아닌 머신은 목록을 바꾸지 않는다.
    for method in ["network.exclude_add", "network.exclude_remove"] {
        let response = hub.call_raw(method, json!({"device_id": leaf_id}));
        assert_eq!(response["error"]["code"], -32026, "{method}: {response}");
        assert_eq!(response["error"]["data"]["reason"], "not_master");
    }
    assert_eq!(
        hub.call("network.exclude_list", json!({})),
        json!({"exclude": []})
    );

    // 허브는 앞 마스터의 네트워크에 속해 있다. 거기서 해제된 뒤에야 다른 마스터의 구성에 평소대로 답한다.
    shallow.call("network.exclude_add", json!({"device_id": hub_id}));
    assert_eq!(configure(&shallow, json!({}))["state"], "completed");
    assert_eq!(
        hub.call("network.membership", json!({})),
        json!({"membership": null})
    );

    // 같은 허브를 가리키는 다른 마스터(max_depth 기본값). leaf 가 마스터가 되면 실패한다.
    let deep = TastyInstance::spawn();
    deep.call("network.role_set", json!({"role": "master"}));
    register(&deep, hub.port(), &hub.connection_record_path(), "hub-a");
    leaf.call("network.role_set", json!({"role": "master"}));
    let failed = configure(&deep, json!({}));
    assert_eq!(failed["state"], "failed", "{failed}");
    assert_eq!(deep.call("network.show", json!({}))["config"], Value::Null);
    let map = deep.call("network.show", json!({"failed": true}));
    let result = |machine: &str| {
        map["links"]
            .as_array()
            .expect("links")
            .iter()
            .find(|link| link["machine"] == machine)
            .map(|link| link["result"].clone())
    };
    assert_eq!(result("hub-a"), Some(json!("reached")), "{map}");
    assert_eq!(result("leaf-a"), Some(json!("other_master")), "{map}");
    assert_eq!(node(&map, &leaf_id)["state"], "other_master");
}

/// 구성 응답의 크기 제한은 64 KiB 이상 1 MiB 이하만 받는다. 받은 값은 구성 기록에 남는다. 제외 목록에는
/// 기기 ID 모양의 값만 들어간다.
#[test]
fn the_size_limit_and_the_exclude_list_take_only_values_in_range() {
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    for bytes in [json!(65_535), json!(1_048_577), json!(0), json!("big")] {
        let response = master.call_raw("network.configure", json!({"max_response_bytes": bytes}));
        assert_eq!(response["error"]["code"], -32602, "{bytes}: {response}");
    }
    let done = configure(&master, json!({"max_response_bytes": 65_536}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(
        master.call("network.show", json!({}))["config"]["max_response_bytes"],
        65_536
    );

    for device_id in [json!("short"), json!("G".repeat(64)), json!(7), Value::Null] {
        for method in ["network.exclude_add", "network.exclude_remove"] {
            let response = master.call_raw(method, json!({"device_id": device_id}));
            assert_eq!(
                response["error"]["code"], -32602,
                "{method} {device_id}: {response}"
            );
        }
    }
    let (first, second) = ("b".repeat(64), "a".repeat(64));
    master.call("network.exclude_add", json!({"device_id": first}));
    master.call("network.exclude_add", json!({"device_id": second}));
    // 같은 값을 다시 넣어도 하나다. 목록은 정렬돼 있고 설정 파일에 남는다.
    assert_eq!(
        master.call("network.exclude_add", json!({"device_id": first})),
        json!({"exclude": [second, first]})
    );
    let config = std::fs::read_to_string(master.tasty_home().join_local("config.toml"))
        .expect("config.toml");
    assert!(
        config.contains(&first) && config.contains(&second),
        "{config}"
    );
}
