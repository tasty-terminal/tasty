//! 거부와 스스로 소속 벗기를 여러 노드로 돌려 본다. 구성 명령 없이 일어난 변화가 주기 통신으로 마스터에
//! 닿아 그래프가 다시 계산되는지 본다.

use super::membership::membership;
use super::*;

/// 시험에서 쓰는 당기는 간격.
const INTERVAL_MS: u64 = 100;

pub(super) fn fast() -> NetworkSettings {
    NetworkSettings {
        poll_interval_ms: INTERVAL_MS,
        leave_notice_secs: 1,
        ..Default::default()
    }
}

pub(super) fn rejecting(master: &str, settings: &NetworkSettings) -> NetworkSettings {
    NetworkSettings {
        reject_masters: vec![master.to_string()],
        ..settings.clone()
    }
}

pub(super) fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !holds() {
        assert!(Instant::now() < until, "not in time: {what}");
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
}

/// 노드들을 더하고 주기 통신을 켠 뒤 구성까지 마친다. 첫 노드가 마스터다.
pub(super) fn network(net: &Arc<Net>, nodes: &[(&str, NetworkRole, &[&str])]) -> Vec<NetworkNodes> {
    let added: Vec<NetworkNodes> = nodes
        .iter()
        .map(|(id, role, list)| net.add_with(id, *role, list, fast()))
        .collect();
    for node in &added {
        node.start_polling();
    }
    let ended = configure(&added[0]);
    assert_eq!(ended["state"], "completed", "{ended}");
    added
}

/// 마스터 → 허브 → leaf.
pub(super) fn chain(net: &Arc<Net>) -> (NetworkNodes, NetworkNodes, NetworkNodes) {
    let nodes = network(
        net,
        &[
            ("m", NetworkRole::Master, &["h"]),
            ("h", NetworkRole::Hub, &["l"]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    (nodes[0].clone(), nodes[1].clone(), nodes[2].clone())
}

pub(super) fn state(master: &NetworkNodes, id: &str) -> String {
    let graph = master.show(false).expect("graph");
    node(&graph, id)["state"]
        .as_str()
        .expect("state")
        .to_string()
}

fn parent(master: &NetworkNodes, id: &str) -> Value {
    let graph = master.show(false).expect("graph");
    node(&graph, id)["parent"].clone()
}

#[test]
fn a_node_that_rejects_the_master_is_shown_so_and_joins_after_the_reject_is_removed() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let _hub = net.add("h", NetworkRole::Hub, &["l"]);
    let leaf = net.add_with(
        "l",
        NetworkRole::Leaf,
        &[],
        rejecting("m", &NetworkSettings::default()),
    );
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(node(&graph, "l")["state"], "rejected");
    assert_eq!(link(&graph, "h", "l")["result"], "rejected");
    assert_eq!(membership(&leaf), Value::Null);
    // 거부하는 마스터의 구성 적용도 거절한다.
    let apply = json!({"master": "m", "config_id": "c", "parent": "h", "depth": 2, "below": []});
    let refused = leaf.answer_apply("h", apply).expect_err("refused");
    assert_eq!(refused["data"]["reason"], "rejected");

    // 거부 목록에서 지운 것만으로 소속이 돌아오지는 않는다. 다음 구성에 평소대로 답해 들어간다.
    leaf.apply(&NetworkSettings::default());
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(state(&master, "l"), "connected");
    assert_eq!(membership(&leaf)["parent"], "h");
}

#[test]
fn another_master_fails_the_configure_even_when_it_rejects_this_master() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["o"]);
    let _other = net.add_with(
        "o",
        NetworkRole::Master,
        &[],
        rejecting("m", &NetworkSettings::default()),
    );
    let ended = configure(&master);
    assert_eq!(ended["state"], "failed", "{ended}");
    let map = master.show(true).expect("failed map");
    assert_eq!(node(&map, "o")["state"], "other_master");
}

#[test]
fn a_hub_that_rejects_after_the_configure_drops_what_only_it_reached_and_the_rest_moves() {
    // a 아래에 허브 a2와 x, a2 아래에 l. x는 c 아래에도 있고 흐름은 기기 ID가 작은 a다.
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["a", "c"]),
            ("a", NetworkRole::Hub, &["a2", "x"]),
            ("a2", NetworkRole::Hub, &["l"]),
            ("c", NetworkRole::Hub, &["x"]),
            ("x", NetworkRole::Leaf, &[]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, a, a2, x, l) = (&nodes[0], &nodes[1], &nodes[2], &nodes[4], &nodes[5]);
    assert_eq!(membership(x)["parent"], "a");
    assert_eq!(membership(l)["parent"], "a2");

    // 구성 명령 없이: a가 자기 마스터를 거부 목록에 넣는다. 바로 소속을 벗고 아래로 해제를 전파한다.
    a.apply(&rejecting("m", &a.settings()));
    eventually("the hub and the nodes below it lose the membership", || {
        membership(a) == Value::Null
            && membership(a2) == Value::Null
            && membership(l) == Value::Null
    });
    eventually("the master shows the hub as rejecting", || {
        state(master, "a") == "rejected"
    });
    // 거부한 허브로만 닿던 노드는 흐름이 없고, 다른 길이 있는 노드는 그 길로 다시 적용받는다.
    eventually("the other way becomes the flow", || {
        membership(x)["parent"] == "c"
    });
    assert_eq!(state(master, "a2"), "no_flow");
    assert_eq!(state(master, "l"), "no_flow");
    assert_eq!(state(master, "x"), "connected");
    assert_eq!(parent(master, "x"), "c");
    assert_eq!(membership(x)["depth"], 2);
    assert_eq!(membership(l), Value::Null);
    // 소속이 없는 허브는 하위를 당기지 않는다.
    eventually("the hub stops pulling", || !a.polling());

    // 거부를 푼 뒤 다시 구성하면 모두 들어온다.
    a.apply(&NetworkSettings {
        role: NetworkRole::Hub,
        ..fast()
    });
    let ended = configure(master);
    assert_eq!(ended["state"], "completed", "{ended}");
    for id in ["a", "a2", "x", "l", "c"] {
        assert_eq!(state(master, id), "connected", "{id}");
    }
    assert_eq!(membership(l)["parent"], "a2");
    assert_eq!(membership(x)["parent"], "a");
}

#[test]
fn a_leaf_below_a_hub_that_rejects_is_told_to_the_master_through_the_hub() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    leaf.apply(&rejecting("m", &leaf.settings()));
    eventually("the leaf leaves at once", || {
        membership(&leaf) == Value::Null
    });
    eventually("the master shows the leaf as rejecting", || {
        state(&master, "l") == "rejected"
    });
    // 허브는 흐름상 하위 목록이 바뀐 구성 적용을 다시 받는다.
    eventually("the hub no longer has the leaf below it", || {
        membership(&hub)["below"] == json!([])
    });
    eventually("the item went up and was taken", || {
        hub.pending().expect("pending")["items"] == json!([])
    });
    eventually("the master wrote the item as handled", || {
        master.pending().expect("pending")["received"]["handled"][0]["kind"] == "below_rejected"
    });
    let handled = master.pending().expect("pending")["received"]["handled"].clone();
    assert_eq!(handled[0]["body"]["device_id"], "l");
    assert_eq!(state(&master, "h"), "connected");
}

/// 거부는 통지 기간이 지나도 "거부함"으로 남는다. 거부 목록에 있는 동안 계속 그렇게 답하기 때문이다.
#[test]
fn a_node_that_rejects_stays_shown_as_rejecting_after_its_notice_ended() {
    let net = Net::new();
    let (master, hub, _leaf) = chain(&net);
    // 마스터는 벗은 하위를 그 하위의 통지 기간보다 오래 당긴다.
    master.apply(&NetworkSettings {
        leave_notice_secs: 10,
        ..master.settings()
    });
    hub.apply(&rejecting("m", &hub.settings()));
    eventually("the master shows the hub as rejecting", || {
        state(&master, "h") == "rejected"
    });
    // 허브의 통지 기간(1초)이 지난 뒤에도 마스터는 허브를 당긴다.
    tasty_utils::time::sleep(Duration::from_millis(2500));
    assert_eq!(state(&master, "h"), "rejected");
}

#[test]
fn a_hub_that_leaves_by_command_is_shown_as_left_and_later_as_having_no_membership() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    // 마스터는 벗은 하위를 자기 통지 기간보다 조금 더 당긴다. 두 노드의 기간이 같아도 그 하위가 기억을
    // 지운 뒤의 답을 본다.
    let answer = hub.leave().expect("left");
    assert_eq!(answer["left"], true, "{answer}");
    assert_eq!(answer["master"], "m");
    // 허브에서 벗으면 아래 노드에 해제가 전파된다.
    assert_eq!(answer["below"][0]["device_id"], "l");
    assert_eq!(answer["below"][0]["delivered"], true);
    assert_eq!(membership(&hub), Value::Null);
    assert_eq!(membership(&leaf), Value::Null);
    eventually("the master shows the hub as left", || {
        state(&master, "h") == "left"
    });
    assert_eq!(state(&master, "l"), "no_flow");
    // 통지 기간이 지나면 벗은 노드는 네트워크에 속하지 않은 Tasty와 똑같이 답한다.
    eventually("the master shows the hub as having no membership", || {
        state(&master, "h") == "no_membership"
    });
    // 소속이 없는 노드가 다시 벗으면 할 일이 없다.
    assert_eq!(hub.leave().expect("asked")["left"], false);

    // 다음 구성에 평소대로 답해 다시 들어간다.
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(state(&master, "h"), "connected");
    assert_eq!(membership(&leaf)["parent"], "h");
}

#[test]
fn a_node_pulled_only_after_its_notice_ended_is_shown_as_having_no_membership() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    // 마스터가 당기지 못하는 동안 벗고, 통지 기간이 지난다.
    assert_eq!(leaf.leave().expect("left")["left"], true);
    tasty_utils::time::sleep(Duration::from_millis(1_200));
    assert_eq!(state(&master, "l"), "connected");
    master.start_polling();
    eventually("the master shows the leaf as having no membership", || {
        state(&master, "l") == "no_membership"
    });
}

#[test]
fn a_leaf_that_was_never_applied_through_the_puller_is_not_reported() {
    // 구성 적용이 닿지 않은 노드는 소속이 없는 것이 맞다. 그 노드를 벗은 것으로 알리지 않는다.
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    // 마스터가 적은 값과 다른 소속을 끝낸다는 소식은 듣지 않는다.
    master.note_fact(crate::changes::Fact::Departed {
        device_id: "l".into(),
        config_id: "older".into(),
        gone: tasty_network_nodes::Gone::Left,
        undelivered: Vec::new(),
    });
    master.start_polling();
    tasty_utils::time::sleep(Duration::from_millis(300));
    assert_eq!(state(&master, "l"), "connected");
    assert_eq!(membership(&leaf)["parent"], "m");
}

#[test]
fn the_main_thread_rejects_its_master_without_touching_the_membership_file() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    let asked = {
        let hub = hub.clone();
        std::thread::spawn(move || {
            crate::view::mark_main_thread();
            // 설정 적용은 주 스레드에서 온다. 소속 파일을 지우는 일은 따로 띄운 스레드가 한다.
            hub.apply(&rejecting("m", &hub.settings()));
        })
    };
    asked.join().expect("the main thread did not reach a file");
    eventually("the hub and the leaf lose the membership", || {
        membership(&hub) == Value::Null && membership(&leaf) == Value::Null
    });
}
