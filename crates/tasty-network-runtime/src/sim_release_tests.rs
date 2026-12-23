//! 전하지 못한 해제를 여러 노드로 돌려 본다. 닿지 못한 쪽이 적어 두고, 다시 닿으면 넘기고 기록을 지운다.

use super::leave::{chain, eventually, fast, network, rejecting, state};
use super::membership::{membership, results};
use super::*;

fn excluding(master: &NetworkNodes, ids: &[&str]) {
    master.apply(&NetworkSettings {
        exclude: ids.iter().map(|id| (*id).to_string()).collect(),
        ..master.settings()
    });
}

fn targets(node: &NetworkNodes) -> Vec<String> {
    node.undelivered()
        .into_iter()
        .map(|record| record.target)
        .collect()
}

fn result_of(ended: &Value, id: &str) -> String {
    results(ended, "released")
        .into_iter()
        .find(|(device_id, _)| device_id == id)
        .map(|(_, result)| result)
        .unwrap_or_else(|| panic!("no release of {id} in {ended}"))
}

#[test]
fn a_leaf_that_was_down_when_its_hub_rejected_is_released_after_it_comes_back() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    net.swap("l", Peer::Down);
    hub.apply(&rejecting("m", &hub.settings()));
    eventually("the hub leaves", || membership(&hub) == Value::Null);
    eventually("the hub keeps the release it could not pass", || {
        targets(&hub) == ["l"]
    });
    let kept = hub.undelivered().remove(0);
    assert_eq!(
        (kept.master.as_str(), kept.route),
        ("m", vec!["l".to_string()])
    );
    assert_eq!(kept.config_id, membership(&leaf)["config_id"]);
    // 해제가 닿지 않은 노드는 옛 소속으로 남아 있다.
    assert_eq!(membership(&leaf)["parent"], "h");
    // 허브가 전하지 못한 대상은 그 허브의 답에 실려 마스터에 닿는다.
    eventually("the master shows what the hub could not release", || {
        let graph = master.show(false).expect("graph");
        node(&graph, "h")["undelivered"] == json!(["l"])
    });
    assert_eq!(state(&master, "h"), "rejected");

    // 기록은 허브가 다시 시작해도 남는다.
    let hub = net.restart("h");
    assert_eq!(targets(&hub), ["l"]);
    net.swap("l", Peer::Node(leaf.clone()));
    eventually("the release reaches the leaf", || {
        membership(&leaf) == Value::Null
    });
    eventually("the record is dropped", || targets(&hub).is_empty());
}

#[test]
fn a_release_the_master_sends_through_a_hub_reaches_a_leaf_that_was_down_later() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    net.swap("l", Peer::Down);
    excluding(&master, &["l"]);
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    // 다음 노드에 닿지 못한 허브가 적어 두었다고 답한다.
    assert_eq!(result_of(&ended, "l"), "kept");
    assert_eq!(targets(&hub), ["l"]);
    assert!(targets(&master).is_empty());
    assert_eq!(state(&master, "l"), "excluded");
    assert_eq!(membership(&leaf)["parent"], "h");

    net.swap("l", Peer::Node(leaf.clone()));
    eventually("the release reaches the leaf", || {
        membership(&leaf) == Value::Null
    });
    eventually("the record is dropped", || targets(&hub).is_empty());
}

#[test]
fn a_node_that_did_not_answer_and_is_taken_out_later_is_released_through_the_hub() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    // leaf가 답하지 못한 구성 뒤에 허브의 흐름상 하위 목록에는 leaf가 없다.
    net.swap("l", Peer::Down);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(state(&master, "l"), "unreachable");
    assert_eq!(membership(&hub)["below"], json!([]));
    // 그 뒤에 허브의 목록에서 뺀다. 해제는 그 노드를 가리키던 허브를 거쳐 가고, 허브는 지금 그 노드가
    // 흐름상 하위가 아니어도 넘긴다.
    net.relist("h", &[]);
    net.swap("l", Peer::Node(leaf.clone()));
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(result_of(&ended, "l"), "released");
    assert_eq!(membership(&leaf), Value::Null);
    assert!(targets(&hub).is_empty() && targets(&master).is_empty());
}

#[test]
fn a_release_kept_at_the_first_hub_goes_on_through_the_second_hub_when_it_is_back() {
    // 마스터 → h1 → h2 → l. h2가 꺼진 채로 l을 제외한다.
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["h1"]),
            ("h1", NetworkRole::Hub, &["h2"]),
            ("h2", NetworkRole::Hub, &["l"]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, h1, h2, leaf) = (&nodes[0], &nodes[1], &nodes[2], &nodes[3]);
    net.swap("h2", Peer::Down);
    excluding(master, &["l"]);
    let ended = configure(master);
    assert_eq!(ended["state"], "completed", "{ended}");
    assert_eq!(result_of(&ended, "l"), "kept");
    // 닿지 못한 노드가 대상이 아니라 길 중간의 허브다. 기록에는 그 허브부터 대상까지의 길이 남는다.
    let kept = h1.undelivered();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].target, "l");
    assert_eq!(kept[0].route, ["h2", "l"]);
    assert_eq!(membership(leaf)["parent"], "h2");

    net.swap("h2", Peer::Node(h2.clone()));
    eventually(
        "the release reaches the leaf through the second hub",
        || membership(leaf) == Value::Null,
    );
    eventually("the record is dropped", || targets(h1).is_empty());
    assert!(targets(h2).is_empty());
    // 둘째 허브는 빠지지 않았다.
    assert_eq!(membership(h2)["parent"], "h1");
}

#[test]
fn what_the_second_hub_could_not_release_reaches_the_master_in_the_answer_of_the_first() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["h1"]),
            ("h1", NetworkRole::Hub, &["h2"]),
            ("h2", NetworkRole::Hub, &["l"]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, h1, h2) = (&nodes[0], &nodes[1], &nodes[2]);
    // 첫 허브는 소속을 지운 때부터 통지 기간을 세고, 둘째 허브의 답은 그 뒤에 온다. 답을 기다리는 시한보다
    // 긴 기본 기간을 써서, 답이 늦어도 기간 안에 마스터가 당기게 한다.
    for node in [master, h1] {
        node.apply(&NetworkSettings {
            leave_notice_secs: NetworkSettings::default().leave_notice_secs,
            ..node.settings()
        });
    }
    net.swap("l", Peer::Down);
    let shown = |undelivered: &str| {
        let graph = master.show(false).expect("graph");
        let h1 = node(&graph, "h1");
        h1["state"] == "left" && h1["undelivered"] == json!([undelivered])
    };
    // 둘째 허브에 해제를 보내기 전에 마스터가 첫 허브의 이탈을 먼저 본다. 그때는 둘째 허브로 보낼 해제가
    // 아직 전하지 못한 것이다.
    let gate = crate::seam::hold(h1, "membership_dropped");
    let leaving = {
        let h1 = h1.clone();
        std::thread::spawn(move || h1.leave())
    };
    gate.wait_reached();
    eventually("the master shows the release not sent yet", || shown("h2"));

    gate.release();
    let answer = leaving.join().expect("joined").expect("left");
    assert_eq!(answer["below"][0]["device_id"], "h2");
    assert_eq!(answer["below"][0]["delivered"], true, "{answer}");
    let deeper = &answer["below"][0]["answer"]["below"][0];
    assert_eq!(
        (&deeper["device_id"], &deeper["kept"]),
        (&json!("l"), &json!(true))
    );
    assert_eq!(targets(h2), ["l"]);
    assert_eq!(membership(h2), Value::Null);
    eventually(
        "the master shows the first hub as left with the node it could not release",
        || shown("l"),
    );
}

#[test]
fn a_node_applied_again_drops_the_release_kept_for_it() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    net.swap("l", Peer::Down);
    excluding(&master, &["l"]);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(targets(&hub), ["l"]);
    // 같은 마스터가 그 노드를 다시 편입한다.
    excluding(&master, &[]);
    net.swap("l", Peer::Node(leaf.clone()));
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    eventually("the record is dropped", || targets(&hub).is_empty());
    // 옛 해제가 먼저 닿았든 아니든 새 소속은 남는다.
    tasty_utils::time::sleep(Duration::from_millis(500));
    assert_eq!(membership(&leaf)["config_id"], ended["config_id"]);
}

#[test]
fn a_master_that_went_down_before_sending_its_releases_sends_them_after_it_is_back() {
    let net = Net::new();
    let (master, _hub, leaf) = chain(&net);
    // 해제가 나가는 동안 저장된 그래프에는 내려보낼 해제가 함께 적혀 있다.
    net.swap("l", Peer::Slow(leaf.clone(), Duration::from_millis(600)));
    excluding(&master, &["l"]);
    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
        .expect("started");
    let path = master
        .dir()
        .expect("dir")
        .join_local(crate::store::GRAPH_FILE);
    let stored = || -> Value {
        serde_json::from_slice(&std::fs::read(&path).expect("graph file")).expect("graph")
    };
    eventually("the stored graph carries the release on its way", || {
        stored()["releasing"][0]["target"] == "l"
    });
    assert_eq!(stored()["releasing"][0]["route"], json!(["h", "l"]));
    let ended = ended(&master);
    assert_eq!(result_of(&ended, "l"), "released");
    assert_eq!(stored().get("releasing"), None);

    // 그래프를 저장한 직후 해제를 내려보내기 전에 꺼진 마스터: 저장된 그래프에 해제가 남아 있다.
    net.swap("l", Peer::Node(leaf.clone()));
    excluding(&master, &[]);
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let config_id = membership(&leaf)["config_id"].clone();
    master.stop_polling();
    let mut graph = stored();
    graph["releasing"] =
        json!([{"target": "l", "master": "m", "config_id": config_id, "route": ["h", "l"]}]);
    std::fs::write(&path, serde_json::to_vec(&graph).expect("graph")).expect("written");
    let master = net.restart("m");
    eventually("the master sends the release it had not sent", || {
        membership(&leaf) == Value::Null
    });
    eventually("the release is neither on the graph nor kept", || {
        stored().get("releasing").is_none() && targets(&master).is_empty()
    });
    assert!(fast().leave_notice_secs > 0);
}
