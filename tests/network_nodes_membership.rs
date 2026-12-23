//! 네트워크 노드의 구성 적용과 소속, 허브를 거쳐 넘기는 요청, 해제, 부분 갱신을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 둘 이상 띄우므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::Duration;

use common::TastyInstance;
use network_nodes_common::{chain, configure, device_id, follow, node, refusal, register};
use serde_json::{Value, json};
use tasty_ipc::remote_link::RequestError;
use tasty_utils::local_path::LocalPathExt as _;

const CALL_WAIT: Duration = Duration::from_secs(30);
/// `network.*` 요청을 받지 않았을 때의 오류 코드.
const REFUSED: i64 = -32026;

fn membership(instance: &TastyInstance) -> Value {
    instance.call("network.membership", json!({}))["membership"].clone()
}

/// 구성 결과에 적힌 노드마다의 해제나 적용 결과.
fn results(ended: &Value, kind: &str) -> Vec<(String, String)> {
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

/// 마스터 → 허브 → leaf 를 구성하면 leaf 의 소속 정보에 마스터와 허브의 기기 ID, depth 2 가 저장된다.
/// leaf 로 가는 구성 적용과 라벨 재조회, 해제는 허브가 한 칸 넘긴다. 구성 뒤에 바꾼 라벨은 다시 묻기
/// 전에는 그래프에 앞 값으로 남는다.
#[test]
fn a_configure_stores_the_membership_and_requests_reach_the_leaf_through_the_hub() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    leaf.call("network.labels_set", json!({"labels": ["before"]}));
    let master_id = device_id(&master);
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(membership(&leaf), Value::Null);

    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(
        results(&done, "applied"),
        [
            (hub_id.clone(), "applied".to_string()),
            (leaf_id.clone(), "applied".to_string())
        ],
        "{done}"
    );
    assert_eq!(
        membership(&leaf),
        json!({"master": master_id, "parent": hub_id, "depth": 2,
               "config_id": done["config_id"], "below": []})
    );
    assert_eq!(
        membership(&hub),
        json!({"master": master_id, "parent": master_id, "depth": 1,
               "config_id": done["config_id"],
               "below": [{"device_id": leaf_id, "config_id": done["config_id"]}]})
    );
    assert_eq!(membership(&master), Value::Null);
    // 소속은 데이터 폴더에 남는다. 다시 시작한 호스트는 이 파일을 읽는다.
    let stored: Value = serde_json::from_slice(
        &std::fs::read(
            leaf.tasty_home()
                .join_local("network")
                .join_local("membership.json"),
        )
        .expect("the leaf's membership file"),
    )
    .expect("json");
    assert_eq!(stored, membership(&leaf));

    // 구성 뒤에 바꾼 라벨은 다시 묻기 전까지 그래프에 앞 값으로 남는다.
    leaf.call("network.labels_set", json!({"labels": ["after"]}));
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &leaf_id)["labels"], json!(["before"]));
    let asked = follow(
        &master,
        &master.call("network.labels_refresh", json!({"device_id": leaf_id})),
    );
    assert_eq!(asked["state"], "completed", "{asked}");
    assert_eq!(
        asked["nodes"],
        json!([{"device_id": leaf_id, "labels": ["after"]}])
    );
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &leaf_id)["labels"], json!(["after"]));
    // 마스터가 아닌 호스트는 라벨을 다시 묻지 않는다.
    assert_eq!(
        refusal(&hub, "network.labels_refresh", json!({})),
        (REFUSED, "not_master".to_string())
    );

    // 허브 아래의 노드를 제외하고 다시 구성하면 그 노드는 허브를 거쳐 해제를 받는다.
    master.call("network.exclude_add", json!({"device_id": leaf_id}));
    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(
        results(&done, "released"),
        [(leaf_id.clone(), "released".to_string())],
        "{done}"
    );
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(membership(&hub)["below"], json!([]));
    assert!(
        !leaf
            .tasty_home()
            .join_local("network")
            .join_local("membership.json")
            .exists()
    );
}

/// 허브에 새로 올린 머신은 그 허브 아래만 다시 구성하면 들어온다. 대상은 저장된 그래프의 "연결됨" 노드다.
#[test]
fn a_partial_configure_brings_in_the_machine_newly_listed_on_a_hub() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    hub.call("network.role_set", json!({"role": "hub"}));
    register(&master, hub.port(), &hub.connection_record_path(), "hub-a");
    let (hub_id, leaf_id) = (device_id(&hub), device_id(&leaf));

    let done = configure(&master, json!({}));
    assert_eq!(
        (&done["state"], &done["nodes"]),
        (&json!("completed"), &json!(2)),
        "{done}"
    );
    assert_eq!(
        refusal(&master, "network.configure", json!({"under": leaf_id})),
        (REFUSED, "bad_under".to_string())
    );

    register(&hub, leaf.port(), &leaf.connection_record_path(), "leaf-a");
    let done = configure(&master, json!({"under": hub_id}));
    assert_eq!(
        (&done["state"], &done["nodes"]),
        (&json!("completed"), &json!(3)),
        "{done}"
    );
    let graph = master.call("network.show", json!({}));
    let below = node(&graph, &leaf_id);
    assert_eq!(
        (&below["state"], &below["depth"], &below["parent"]),
        (&json!("connected"), &json!(2), &json!(hub_id))
    );
    assert_eq!(graph["config"]["config_id"], done["config_id"]);
    assert_eq!(membership(&leaf)["parent"], hub_id.as_str());
    assert_eq!(membership(&hub)["below"][0]["device_id"], leaf_id.as_str());
}

/// 이미 다른 마스터의 네트워크에 속한 노드는 구성 요청에 "다른 네트워크 소속"으로 답하고 구성 적용을
/// 거절한다. 소속이 없는 허브는 넘기는 요청을 받지 않는다.
#[test]
fn a_node_of_another_network_is_marked_and_a_hub_with_no_membership_passes_nothing_on() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    let other = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    other.call("network.role_set", json!({"role": "master"}));
    let other_id = device_id(&other);
    let (hub_id, leaf_id) = chain(&master, &hub, &leaf);
    let sender = attach_common::client_key().id().to_string();

    // 소속이 없는 허브는 넘기지 않는다. 넘기는 노드가 낸 실패에는 data.relay 가 있다.
    let to_hub = attach_common::open_request_channel(hub.port());
    let relay = json!({"master": sender, "route": [leaf_id], "method": "system.info",
                       "params": {}, "timeout_ms": 5000});
    match to_hub.call("network.relay", relay, CALL_WAIT) {
        Err(RequestError::Remote(error)) => {
            assert_eq!(error["code"], REFUSED, "{error}");
            assert_eq!(error["data"]["reason"], "not_member", "{error}");
            assert_eq!(
                error["data"]["relay"],
                json!({"at": hub_id, "next": leaf_id, "sent": false})
            );
        }
        other => panic!("a hub with no membership passed a request on: {other:?}"),
    }

    // leaf 가 먼저 다른 마스터의 네트워크에 들어간다.
    register(
        &other,
        leaf.port(),
        &leaf.connection_record_path(),
        "leaf-o",
    );
    assert_eq!(configure(&other, json!({}))["state"], "completed");
    let first = membership(&leaf);
    assert_eq!(first["master"], other_id.as_str());

    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &leaf_id)["state"], "other_network", "{graph}");
    assert_eq!(node(&graph, &hub_id)["state"], "connected");
    assert_eq!(membership(&leaf), first);

    // 구성 적용도 거절한다.
    let to_leaf = attach_common::open_request_channel(leaf.port());
    let apply = json!({"master": sender, "config_id": "c1", "parent": sender, "depth": 1});
    match to_leaf.call("network.apply", apply, CALL_WAIT) {
        Err(RequestError::Remote(error)) => {
            assert_eq!(error["code"], REFUSED, "{error}");
            assert_eq!(error["data"], json!({"reason": "other_network"}));
        }
        other => panic!("a member of another network took an apply: {other:?}"),
    }
    assert_eq!(membership(&leaf), first);
}

/// 그 프로세스에 이름이 `name`인 스레드가 있는가.
#[cfg(target_os = "linux")]
fn has_thread(pid: u32, name: &str) -> bool {
    let tasks = std::path::PathBuf::from(format!("/proc/{pid}/task"));
    std::fs::read_dir(&tasks).expect("tasks").any(|task| {
        let comm = task.expect("task").path().join_local("comm");
        std::fs::read_to_string(comm).is_ok_and(|comm| comm.trim() == name)
    })
}

#[cfg(target_os = "linux")]
fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            std::time::Instant::now() + std::time::Duration::from_secs(30),
            std::time::Duration::from_millis(50),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

/// 머신 목록을 읽지 못한 허브는 목록을 모른다고 답하고, 마스터는 그 아래를 해제하지 않는다. 네트워크에
/// 들어오기 전의 호스트에는 주기 통신 스레드가 없다.
#[test]
fn a_hub_that_cannot_read_its_machine_list_keeps_the_leaf_below_it() {
    let leaf = TastyInstance::spawn_with_config("\n[network]\nleave_notice_secs = 2\n");
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (_hub_id, leaf_id) = chain(&master, &hub, &leaf);
    #[cfg(target_os = "linux")]
    {
        assert!(!has_thread(leaf.pid(), "network-poll"));
        assert!(!has_thread(hub.pid(), "network-poll"));
        eventually("the master polls", || {
            has_thread(master.pid(), "network-poll")
        });
    }

    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    let stored = membership(&leaf);
    assert_eq!(stored["config_id"], done["config_id"]);
    #[cfg(target_os = "linux")]
    assert!(has_thread(leaf.pid(), "network-poll"));

    // 허브의 머신 목록 파일이 깨졌다.
    let list = hub.tasty_home().join_local("machines.json");
    let kept = std::fs::read(&list).expect("the hub's machine list");
    std::fs::write(&list, "{").expect("broken list");
    let done = configure(&master, json!({}));
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(results(&done, "released"), [], "{done}");
    assert_eq!(membership(&leaf)["parent"], stored["parent"]);
    let graph = master.call("network.show", json!({}));
    assert_eq!(node(&graph, &leaf_id)["state"], "connected");

    // 목록을 되돌리고 leaf를 제외하면 해제가 가고, 소속이 없어진 leaf는 이탈 통지 기간이 끝나면 주기 통신을 멈춘다.
    std::fs::write(&list, kept).expect("restored list");
    master.call("network.exclude_add", json!({"device_id": leaf_id}));
    let done = configure(&master, json!({}));
    assert_eq!(
        results(&done, "released"),
        [(leaf_id.clone(), "released".to_string())],
        "{done}"
    );
    assert_eq!(membership(&leaf), Value::Null);
    #[cfg(target_os = "linux")]
    eventually("the released leaf stops polling", || {
        !has_thread(leaf.pid(), "network-poll")
    });
}

/// 멈춰 둔 프로세스를 끝에서 다시 돌린다.
struct Resumed(u32);

impl Drop for Resumed {
    fn drop(&mut self) {
        // SAFETY: 이 시험이 띄운 자식 PID에 SIGCONT를 보낸다. 실패해도 메모리 안전성과 관계없다.
        unsafe {
            libc::kill(self.0 as i32, libc::SIGCONT);
        }
    }
}

/// 하위가 답하지 않아 네트워크 쪽이 기다리는 동안에도, 그 호스트의 주 스레드는 네트워크 조회와 그 밖의
/// 요청에 바로 답한다. 주 스레드는 네트워크 상태 파일과 네트워크 쪽이 쥔 잠금에 닿지 않는다.
#[test]
fn a_hub_answers_at_once_while_the_network_side_waits_on_a_node_below() {
    let leaf = TastyInstance::spawn();
    let hub = TastyInstance::spawn();
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    let (hub_id, _leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    // leaf가 답하지 않는다. 연결은 살아 있어 보낸 요청이 시한까지 기다린다.
    // SAFETY: 이 시험이 띄운 자식 PID에 SIGSTOP을 보낸다.
    unsafe {
        libc::kill(leaf.pid() as i32, libc::SIGSTOP);
    }
    let _resumed = Resumed(leaf.pid());
    master.call("network.exclude_add", json!({"device_id": hub_id}));
    let started = master.call("network.configure", json!({}));

    let at_once = std::time::Duration::from_secs(2);
    let mut slowest = std::time::Duration::ZERO;
    let mut timed = |instance: &TastyInstance, method: &str| {
        let asked = std::time::Instant::now();
        let answer = instance.call(method, json!({}));
        slowest = slowest.max(asked.elapsed());
        answer
    };
    // 마스터의 해제가 허브를 거쳐 leaf를 기다리고, 그 뒤 허브가 자기 해제를 leaf에 전파하며 기다린다.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let mut released = false;
    while std::time::Instant::now() < until {
        let own = timed(&hub, "network.membership")["membership"].clone();
        timed(&hub, "network.pending");
        timed(&hub, "workspace.list");
        timed(&master, "network.show");
        timed(&master, "workspace.list");
        if own == Value::Null {
            released = true;
            break;
        }
        tasty_utils::time::sleep(std::time::Duration::from_millis(200));
    }
    assert!(released, "the hub was not released");
    // 허브는 소속을 먼저 지우고 전파한다. 전파가 leaf를 기다리는 동안에도 바로 답한다.
    for _ in 0..5 {
        assert_eq!(timed(&hub, "network.membership")["membership"], Value::Null);
        timed(&hub, "workspace.list");
    }
    assert!(slowest < at_once, "an answer took {slowest:?}");
    assert_eq!(
        master.call("network.configure_status", json!({}))["state"],
        "running"
    );
    drop(_resumed);
    let done = follow(&master, &started);
    assert_eq!(done["state"], "completed", "{done}");
}
