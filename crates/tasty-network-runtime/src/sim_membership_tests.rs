//! 구성 적용과 소속, 한 칸 넘기기, 해제, 부분 갱신, 라벨 재조회를 여러 노드로 돌려 본다.

use tasty_network_nodes::{APPLY_METHOD, RELEASE_METHOD};

use super::*;

pub(super) fn membership(node: &NetworkNodes) -> Value {
    node.membership().expect("membership")["membership"].clone()
}

fn below(node: &NetworkNodes) -> Vec<String> {
    membership(node)["below"]
        .as_array()
        .map(|below| {
            below
                .iter()
                .filter_map(|child| child["device_id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 구성 결과에 적힌 노드마다의 해제나 적용 결과.
pub(super) fn results(ended: &Value, kind: &str) -> Vec<(String, String)> {
    ended["membership"][kind]
        .as_array()
        .unwrap_or_else(|| panic!("no {kind} in {ended}"))
        .iter()
        .map(|entry| {
            (
                entry["device_id"].as_str().unwrap_or("?").to_string(),
                entry["result"].as_str().unwrap_or("?").to_string(),
            )
        })
        .collect()
}

pub(super) fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(id, result)| ((*id).to_string(), (*result).to_string()))
        .collect()
}

fn master_with(exclude: &[&str]) -> NetworkSettings {
    NetworkSettings {
        role: NetworkRole::Master,
        exclude: exclude.iter().map(|id| (*id).to_string()).collect(),
        ..Default::default()
    }
}

/// 마스터 → 허브 → leaf.
fn chain() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    (net, master, hub, leaf)
}

fn relay(master: &str, route: &[&str], method: &str, params: Value) -> Value {
    json!({ "master": master, "route": route, "method": method, "params": params, "timeout_ms": 5_000 })
}

pub(super) fn no_host(_: &str, _: Value, _: Option<String>) -> Result<Value, Value> {
    panic!("no host method is expected")
}

#[test]
fn a_configure_stores_the_membership_on_every_connected_node() {
    let (net, master, hub, leaf) = chain();
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let config_id = ended["config_id"].clone();
    assert_eq!(
        results(&ended, "applied"),
        pairs(&[("h", "applied"), ("l", "applied")])
    );
    assert_eq!(results(&ended, "released"), pairs(&[]));

    let own = membership(&leaf);
    assert_eq!(
        (&own["master"], &own["parent"], &own["depth"]),
        (&json!("m"), &json!("h"), &json!(2))
    );
    assert_eq!(own["config_id"], config_id);
    let own = membership(&hub);
    assert_eq!(
        (&own["master"], &own["parent"], &own["depth"]),
        (&json!("m"), &json!("m"), &json!(1))
    );
    // 허브는 흐름상 하위와, 자기를 거쳐 그 하위에 적용된 config_id를 안다.
    assert_eq!(
        own["below"],
        json!([{ "device_id": "l", "config_id": config_id }])
    );
    assert_eq!(membership(&master), Value::Null);

    // 마스터와 허브는 흐름상 하위로만 채널을 둔다. leaf에 가는 구성 적용은 허브가 넘겼다.
    assert_eq!(master.held(), ["h"]);
    assert_eq!(hub.held(), ["l"]);
    assert_eq!(leaf.held(), Vec::<String>::new());
    assert_eq!(net.relayed("l"), 1);
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["applied_config_id"], config_id);
    assert_eq!(node(&graph, "m").get("applied_config_id"), None);
}

#[test]
fn the_membership_and_the_way_down_survive_a_restart() {
    let (net, master, _, _) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    let before = membership(&net.node("l"));
    let hub = net.restart("h");
    let leaf = net.restart("l");
    assert_eq!(membership(&leaf), before);
    assert_eq!(below(&hub), ["l"]);
    // 다시 시작한 허브는 채널을 쥐고 있지 않다. 넘길 요청이 오면 소속 정보의 하위로 채널을 연다.
    // 마스터가 쥐고 있던 허브로 가는 채널은 끊겼고, 다시 열어 보낸다.
    leaf.apply(&NetworkSettings {
        labels: vec!["after.restart".into()],
        ..Default::default()
    });
    master.start_labels_refresh(Some("l")).expect("started");
    let ended = ended(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["labels"], json!(["after.restart"]));
}

#[test]
fn a_node_of_another_network_is_marked_and_keeps_its_membership() {
    let net = Net::new();
    let other = net.add("o", NetworkRole::Master, &["l"]);
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["l"]);
    let leaf = net.add("l", NetworkRole::Hub, &["x"]);
    net.add("x", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&other)["state"], "completed");
    let first = membership(&leaf);
    assert_eq!(first["master"], "o");
    let asked_x = net.asked("x");

    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "h", "l")["result"], "other_network");
    assert_eq!(node(&graph, "l")["state"], "other_network");
    // 그 노드는 다시 보내지 않고 답했고, 소속은 그대로다.
    assert_eq!(net.asked("x"), asked_x);
    assert_eq!(ids(&graph), ["h", "l", "m"]);
    assert_eq!(membership(&leaf), first);
    assert_eq!(results(&ended, "applied"), pairs(&[("h", "applied")]));

    // 구성 적용도 거절한다.
    let refused = leaf
        .answer_apply(
            "h",
            json!({"master": "m", "config_id": "c", "parent": "h", "depth": 2}),
        )
        .expect_err("refused");
    assert_eq!(refused["data"]["reason"], "other_network");
    assert_eq!(membership(&leaf), first);

    // 앞 네트워크에서 해제된 뒤에 다시 구성하면 들어온다.
    other.apply(&master_with(&["l"]));
    let ended = configure(&other);
    assert_eq!(
        results(&ended, "released"),
        pairs(&[("x", "released"), ("l", "released")]),
        "{ended}"
    );
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(membership(&leaf)["master"], "m");
    assert_eq!(membership(&net.node("x"))["parent"], "l");
}

#[test]
fn a_node_that_joined_another_network_before_the_apply_is_marked_and_the_hub_is_told_again() {
    let (net, master, hub, leaf) = chain();
    // leaf가 구성 요청에 답한 직후, 구성 적용이 오기 전에 다른 마스터의 네트워크에 들어간다.
    let joining = leaf.clone();
    *lock(&net.after_configure) = Some(Box::new(move |answered| {
        if answered == "l" {
            joining
                .answer_apply(
                    "o",
                    json!({"master": "o", "config_id": "z", "parent": "o", "depth": 1}),
                )
                .expect("joined");
        }
    }));
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(
        results(&ended, "applied"),
        pairs(&[("h", "applied"), ("l", "other_network"), ("h", "applied")])
    );
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["state"], "other_network");
    assert_eq!(node(&graph, "l").get("applied_config_id"), None);
    assert_eq!(membership(&leaf)["master"], "o");
    // 흐름상 하위 목록이 바뀐 허브는 새 config_id로 구성 적용을 다시 받았다.
    let own = membership(&hub);
    assert_eq!(own["below"], json!([]));
    assert_ne!(own["config_id"], ended["config_id"]);
    assert_eq!(node(&graph, "h")["applied_config_id"], own["config_id"]);
    assert_eq!(hub.held(), Vec::<String>::new());
}

#[test]
fn excluding_a_node_below_a_hub_releases_it_through_the_hub() {
    let (net, master, hub, leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    let relayed = net.relayed("l");
    master.apply(&master_with(&["l"]));
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(results(&ended, "released"), pairs(&[("l", "released")]));
    assert_eq!(results(&ended, "applied"), pairs(&[("h", "applied")]));
    assert_eq!(membership(&leaf), Value::Null);
    // 해제는 남은 길과 함께 허브를 거쳐 갔다(leaf는 자기 상위가 보낸 해제만 받는다). 한 칸 넘기기는 쓰지
    // 않는다. 허브는 그 뒤의 구성 적용으로 그 하위의 채널을 닫았다.
    assert_eq!(net.relayed("l"), relayed);
    assert_eq!(below(&hub), Vec::<String>::new());
    assert_eq!(hub.held(), Vec::<String>::new());
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["state"], "excluded");

    // 제외를 풀고 다시 구성하면 다시 들어온다.
    master.apply(&master_with(&[]));
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(membership(&leaf)["parent"], "h");
}

#[test]
fn a_hub_taken_off_the_list_and_the_node_below_it_are_both_released() {
    let (net, master, hub, leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    net.relist("m", &[]);
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    // 깊은 노드부터 보낸다. 허브가 앞 구성의 하위 채널을 쥐고 있을 때다.
    assert_eq!(
        results(&ended, "released"),
        pairs(&[("l", "released"), ("h", "released")])
    );
    assert_eq!(membership(&hub), Value::Null);
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(ids(&master.show(false).expect("graph")), ["m"]);
    assert_eq!(master.held(), Vec::<String>::new());
}

#[test]
fn excluding_a_hub_keeps_it_on_the_map_and_drops_the_leaf_for_good() {
    let (_net, master, hub, leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    master.apply(&master_with(&["h"]));
    let ended = configure(&master);
    assert_eq!(
        results(&ended, "released"),
        pairs(&[("l", "released"), ("h", "released")]),
        "{ended}"
    );
    let graph = master.show(false).expect("graph");
    assert_eq!(ids(&graph), ["h", "m"]);
    assert_eq!(node(&graph, "h")["state"], "excluded");
    assert_eq!(
        (membership(&hub), membership(&leaf)),
        (Value::Null, Value::Null)
    );
    // 다시 구성해도 leaf가 "흐름 없음"으로 돌아오지 않고, 해제를 또 보내지도 않는다.
    let ended = configure(&master);
    assert_eq!(results(&ended, "released"), pairs(&[]));
    assert_eq!(ids(&master.show(false).expect("graph")), ["h", "m"]);
}

#[test]
fn a_leaf_below_a_hub_that_misses_the_timeout_keeps_its_membership() {
    let (net, master, hub, leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    let before = membership(&leaf);
    net.set("h", Peer::Slow(hub.clone(), Duration::from_secs(3)));
    let ended = configure_with(&master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "h")["state"], "no_response");
    assert_eq!(node(&graph, "l")["state"], "no_flow");
    // 뺀 것이 아니다. 해제도 구성 적용도 가지 않는다.
    assert_eq!(results(&ended, "released"), pairs(&[]));
    assert_eq!(results(&ended, "applied"), pairs(&[]));
    assert_eq!(membership(&leaf), before);
    assert_eq!(node(&graph, "l")["applied_config_id"], before["config_id"]);
}

#[test]
fn a_partial_configure_changes_only_what_is_below_that_node() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["a", "b"]);
    net.add("a", NetworkRole::Hub, &["x"]);
    net.add("b", NetworkRole::Hub, &["y"]);
    for leaf in ["x", "y", "n"] {
        net.add(leaf, NetworkRole::Leaf, &[]);
    }
    assert_eq!(configure(&master)["state"], "completed");
    let before = master.show(false).expect("graph");
    let (asked_b, asked_y) = (net.asked("b"), net.asked("y"));

    // a의 목록에 n을 올리고 x를 뺀 뒤 a 아래만 다시 구성한다.
    net.relist("a", &["n"]);
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, Some("a"))
        .expect("started");
    let ended = ended(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(ids(&graph), ["a", "b", "m", "n", "y"]);
    assert_eq!(node(&graph, "n")["parent"], "a");
    assert_eq!(node(&graph, "n")["depth"], 2);
    // b 쪽에는 구성 요청이 가지 않았고 그래프의 그 부분은 그대로다.
    assert_eq!((net.asked("b"), net.asked("y")), (asked_b, asked_y));
    assert_eq!(
        node(&graph, "y")["labels_read_at_ms"],
        node(&before, "y")["labels_read_at_ms"]
    );
    assert_eq!(link(&graph, "b", "y"), link(&before, "b", "y"));
    assert_eq!(results(&ended, "released"), pairs(&[("x", "released")]));
    assert_eq!(membership(&net.node("x")), Value::Null);
    assert_eq!(membership(&net.node("n"))["parent"], "a");
    assert_eq!(below(&net.node("a")), ["n"]);

    // 마스터 자신이나 그래프에 없는 노드, "연결됨"이 아닌 노드는 대상이 아니다.
    for bad in ["m", "x", "zz"] {
        let refused = master
            .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, Some(bad))
            .expect_err("refused");
        assert_eq!(refused.reason, "bad_under", "{bad}");
    }
}

#[test]
fn a_partial_configure_gives_the_node_the_depth_left_below_it() {
    let net = Net::new();
    let master = net.add_with(
        "m",
        NetworkRole::Master,
        &["a"],
        NetworkSettings {
            max_depth: 2,
            ..Default::default()
        },
    );
    net.add("a", NetworkRole::Hub, &["b"]);
    net.add("b", NetworkRole::Hub, &["x"]);
    net.add("x", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, Some("a"))
        .expect("started");
    assert_eq!(ended(&master)["state"], "completed");
    // 전체 구성과 같은 기준이다. depth 2의 b는 더 내려가지 않는다.
    assert_eq!(ids(&master.show(false).expect("graph")), ["a", "b", "m"]);
    assert_eq!(net.asked("x"), 0);
}

#[test]
fn the_graph_keeps_the_old_labels_until_the_master_asks_again() {
    let (net, master, _, leaf) = chain();
    leaf.apply(&NetworkSettings {
        labels: vec!["os.old".into()],
        ..Default::default()
    });
    assert_eq!(configure(&master)["state"], "completed");
    leaf.apply(&NetworkSettings {
        labels: vec!["os.new".into()],
        ..Default::default()
    });
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["labels"], json!(["os.old"]));
    let read_at = node(&graph, "l")["labels_read_at_ms"].clone();

    let relayed = (net.relayed("h"), net.relayed("l"));
    tasty_utils::time::sleep(Duration::from_millis(3));
    let started = master.start_labels_refresh(None).expect("started");
    assert_eq!(started["state"], "running");
    let ended = ended(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(ended["config_id"], started["config_id"]);
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["labels"], json!(["os.new"]));
    assert_ne!(node(&graph, "l")["labels_read_at_ms"], read_at);
    // 둘 다에 물었고, leaf로 가는 요청은 허브를 거쳤다.
    assert_eq!(
        (net.relayed("h"), net.relayed("l")),
        (relayed.0 + 2, relayed.1 + 1)
    );

    let refused = master
        .start_labels_refresh(Some("zz"))
        .expect_err("refused");
    assert_eq!(refused.reason, "bad_node");
    let refused = net
        .node("h")
        .start_labels_refresh(None)
        .expect_err("refused");
    assert_eq!(refused.reason, "not_master");
}

#[test]
fn a_node_passes_on_only_what_the_node_above_it_in_its_own_network_sends() {
    let (_net, master, hub, leaf) = chain();
    let info = relay("m", &["l"], "system.info", json!({}));
    // 소속이 없는 허브는 넘기지 않는다. 넘기는 노드가 낸 실패는 data.relay로 구분된다.
    let refused = hub
        .answer("m", RELAY_METHOD, info.clone(), &no_host)
        .expect_err("refused");
    assert_eq!(refused["data"]["reason"], "not_member");
    assert_eq!(
        refused["data"]["relay"],
        json!({"at": "h", "next": "l", "sent": false})
    );
    // 소속이 없는 노드는 마지막 노드로서도 그 요청을 받지 않는다. 마지막 노드의 실패에는 data.relay가 없다.
    let refused = leaf
        .answer(
            "h",
            RELAY_METHOD,
            relay("m", &[], "system.info", json!({})),
            &no_host,
        )
        .expect_err("refused");
    assert_eq!(refused["data"], json!({"reason": "not_member"}));

    assert_eq!(configure(&master)["state"], "completed");
    let passed = hub
        .answer("m", RELAY_METHOD, info.clone(), &no_host)
        .expect("passed");
    assert_eq!(passed["network_labels"], json!([]));
    // 상위가 아닌 머신이 보낸 것, 다른 마스터의 것, 흐름상 하위가 아닌 곳으로 가는 것은 넘기지 않는다.
    for (sender, request, reason) in [
        ("x", info.clone(), "not_member"),
        (
            "m",
            relay("o", &["l"], "system.info", json!({})),
            "not_member",
        ),
        (
            "m",
            relay("m", &["x"], "system.info", json!({})),
            "not_below",
        ),
    ] {
        let refused = hub
            .answer(sender, RELAY_METHOD, request, &no_host)
            .expect_err("refused");
        assert_eq!(refused["data"]["reason"], reason);
        assert_eq!(refused["data"]["relay"]["sent"], false);
    }
    // 마지막 노드가 받는 메서드는 허용 목록뿐이다.
    let refused = hub
        .answer(
            "m",
            RELAY_METHOD,
            relay("m", &["l"], "workspace.create", json!({})),
            &no_host,
        )
        .expect_err("refused");
    assert_eq!(refused["code"], -32601);
    assert_eq!(refused.get("data"), None);
    // 주기 통신은 한 칸씩만 간다. 넘겨받은 요청으로는 받지 않는다.
    let refused = leaf
        .answer(
            "h",
            RELAY_METHOD,
            relay("m", &[], "network.pull", json!({})),
            &no_host,
        )
        .expect_err("refused");
    assert_eq!(refused["code"], -32601);
}

#[test]
fn the_idempotency_key_reaches_the_last_node_as_it_was_sent() {
    let (_net, master, hub, leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    let mut request = relay("m", &[], "system.info", json!({"a": 1}));
    request["key"] = json!("k-7");
    let seen = Mutex::new(None);
    leaf.answer("h", RELAY_METHOD, request, &|method, params, key| {
        *lock(&seen) = Some((method.to_string(), params, key));
        Ok(json!({}))
    })
    .expect("answered");
    assert_eq!(
        lock(&seen).clone(),
        Some((
            "system.info".to_string(),
            json!({"a": 1}),
            Some("k-7".to_string())
        ))
    );
    drop(hub);
}

#[test]
fn a_release_is_taken_only_from_the_parent_and_only_for_the_membership_it_names() {
    let (_net, master, _hub, leaf) = chain();
    let ended = configure(&master);
    let own = membership(&leaf);
    let ask = |config_id: &Value| json!({"master": "m", "config_id": config_id});
    let refused = leaf
        .answer("x", RELEASE_METHOD, ask(&ended["config_id"]), &no_host)
        .expect_err("refused");
    assert_eq!(refused["data"]["reason"], "not_parent");
    // 다시 편입되기 전의 config_id를 실은 옛 해제는 지금 소속을 지우지 못한다.
    let ignored = leaf
        .answer("h", RELEASE_METHOD, ask(&json!("older")), &no_host)
        .expect("answered");
    assert_eq!(
        ignored,
        json!({"released": false, "reason": "other_config"})
    );
    assert_eq!(membership(&leaf), own);
    let released = leaf
        .answer("h", RELEASE_METHOD, ask(&ended["config_id"]), &no_host)
        .expect("answered");
    assert_eq!(released["released"], true);
    assert_eq!(membership(&leaf), Value::Null);
    let again = leaf
        .answer("h", RELEASE_METHOD, ask(&ended["config_id"]), &no_host)
        .expect("answered");
    assert_eq!(again, json!({"released": false, "reason": "no_membership"}));
    // 구성 적용은 요청에 적힌 상위가 보낸 것만 받는다.
    let refused = leaf
        .answer(
            "x",
            APPLY_METHOD,
            json!({"master": "m", "config_id": "c", "parent": "h", "depth": 2}),
            &no_host,
        )
        .expect_err("refused");
    assert_eq!(refused["code"], -32602);
}

#[test]
fn a_released_hub_passes_the_release_to_the_nodes_below_it() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["a"]);
    let first = net.add("a", NetworkRole::Hub, &["b"]);
    let second = net.add("b", NetworkRole::Hub, &["x", "off"]);
    let leaf = net.add("x", NetworkRole::Leaf, &[]);
    let off = net.add("off", NetworkRole::Leaf, &[]);
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(membership(&leaf)["depth"], 3);

    // 꺼진 하위 하나는 다른 하위의 해제를 막지 않는다.
    net.set("off", Peer::Down);
    drop(net.restart("b"));
    let second = {
        drop(second);
        net.node("b")
    };
    let released = first
        .answer(
            "m",
            RELEASE_METHOD,
            json!({"master": "m", "config_id": ended["config_id"]}),
            &no_host,
        )
        .expect("released");
    assert_eq!(released["released"], true);
    assert_eq!(released["below"][0]["delivered"], true, "{released}");
    for node in [&first, &second, &leaf] {
        assert_eq!(membership(node), Value::Null);
    }
    // 닿지 않은 하위는 소속을 그대로 갖고 있다.
    assert_eq!(membership(&off)["parent"], "b");
    let below = &released["below"][0]["answer"]["below"];
    let delivered = |id: &str| {
        below
            .as_array()
            .and_then(|below| below.iter().find(|child| child["device_id"] == id))
            .map(|child| child["delivered"].clone())
    };
    assert_eq!(delivered("x"), Some(json!(true)), "{released}");
    assert_eq!(delivered("off"), Some(json!(false)), "{released}");
    assert_eq!(first.held(), Vec::<String>::new());
}

#[test]
fn a_request_is_not_passed_on_once_its_timeout_has_gone_by_while_the_channel_opened() {
    let (net, master, hub, _leaf) = chain();
    assert_eq!(configure(&master)["state"], "completed");
    let passed_before = net.relayed("l");
    // 허브가 쥔 채널이 끊기고, 다시 여는 데 요청의 시한보다 오래 걸린다.
    let leaf = net.restart("l");
    let stored = membership(&leaf);
    net.set(
        "l",
        Peer::SlowToOpen(leaf.clone(), Duration::from_millis(400)),
    );
    let apply = json!({
        "master": "m",
        "route": ["l"],
        "method": APPLY_METHOD,
        "params": {"master": "m", "config_id": "late", "parent": "h", "depth": 2, "below": []},
        "timeout_ms": 100,
    });
    let refused = hub
        .answer("m", RELAY_METHOD, apply, &no_host)
        .expect_err("not sent");
    assert_eq!(refused["data"]["reason"], "relay_not_sent", "{refused}");
    assert_eq!(refused["data"]["relay"]["sent"], false);
    assert_eq!(net.relayed("l"), passed_before);
    assert_eq!(membership(&leaf), stored);
    assert_ne!(stored["config_id"], "late");
}

#[test]
fn a_hub_being_released_answers_for_its_membership_while_a_node_below_is_slow() {
    let (net, master, hub, _leaf) = chain();
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    // 허브가 쥔 채널이 끊기고, 다시 여는 데 오래 걸린다.
    let leaf = net.restart("l");
    net.set(
        "l",
        Peer::SlowToOpen(leaf.clone(), Duration::from_millis(1_500)),
    );
    let releasing = {
        let (hub, config_id) = (hub.clone(), ended["config_id"].clone());
        std::thread::spawn(move || {
            hub.answer(
                "m",
                RELEASE_METHOD,
                json!({"master": "m", "config_id": config_id}),
                &no_host,
            )
        })
    };
    // 전파가 하위를 기다리는 동안 소속은 이미 끝났고, 소속을 묻는 요청은 기다리지 않는다.
    tasty_utils::time::sleep(Duration::from_millis(300));
    assert!(!releasing.is_finished());
    let asked = Instant::now();
    assert_eq!(membership(&hub), Value::Null);
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "the membership answer waited {:?}",
        asked.elapsed()
    );
    assert!(!releasing.is_finished());
    let released = releasing.join().expect("joined").expect("released");
    assert_eq!(released["below"][0]["delivered"], true, "{released}");
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(hub.held(), Vec::<String>::new());
}
