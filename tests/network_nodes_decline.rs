//! 임시 거부(`network.decline_new_set`)가 켜진 머신이 새 작업을 받지 않고 맡은 작업은 끝까지 돌리는지를 실제
//! 호스트 사이에서 확인한다. 도우미는 `network_nodes_common::placed`에 있다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::{Duration, Instant};

use network_nodes_common::placed::*;
use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node as _, cli, configure, device_id};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

const WHY: &str = "takes no new network work";

fn decline(host: &Restartable, on: bool) {
    let answer = host.call("network.decline_new_set", json!({ "decline_new": on }));
    assert_eq!(answer, json!({ "decline_new": on }));
}

fn declines(host: &Restartable) -> bool {
    let answer = host.call("network.decline_new_get", json!({}));
    answer["decline_new"].as_bool().expect("a state")
}

/// 라벨 `labels`를 요구하는 task 하나를 제출한다. 맡겨지기를 기다리지 않는다.
fn submit(master: &Restartable, work: &Work, labels: &[&str]) -> Placed {
    submit_definition(master, &work.definition(labels))
}

fn submit_definition(master: &Restartable, workflow: &Value) -> Placed {
    let submitted = master.call("agent.workflow_submit", json!({ "workflow": workflow }));
    let run = submitted["run_id"].as_str().expect("run id").to_string();
    let task = common::task_run_of(|m, p| master.call(m, p), &run, "build");
    Placed { run, task }
}

/// 받을 머신이 없어 기다리고, 그 까닭이 진행 상태에 보인다.
fn waits_for_the_decline(master: &Restartable, placed: &Placed) {
    let mut last = Value::Null;
    eventually("the task waits and says why", || {
        let stored = common::stored_task_run(|m, p| master.call(m, p), &placed.task);
        last = stored["accepted"]["response"].clone();
        last["state"] == "waiting" && last["reason"].as_str().is_some_and(|why| why.contains(WHY))
    });
    let run = master.call("agent.workflow_get", json!({ "run_id": placed.run }));
    assert_eq!(run["workflow"]["state"], "open", "{last}");
}

fn ran_on(master: &Restartable, placed: &Placed, device: &str) {
    let one = master.call("agent.task_get", json!({ "id": placed.task }));
    assert_eq!(one["task"]["placed_on"]["device_id"], device);
}

/// 맡은 작업은 끝까지 돌아 결과가 마스터에 닿는다. 새 작업은 받을 다른 머신이 없으면 기다리다가, 끄면 구성을
/// 다시 하지 않아도 맡겨진다.
#[test]
fn a_leaf_that_declines_ends_what_it_took_and_takes_the_rest_once_turned_off() {
    let net = Net::new();
    let (taken, waiting) = (Work::new(), Work::new());
    let first = net.place(&taken);
    decline(&net.leaf, true);
    let second = submit(&net.master, &waiting, &[LEAF_ONLY]);
    waits_for_the_decline(&net.master, &second);
    taken.stays_running();
    taken.release();
    net.ran_once(&first, &taken);

    assert_eq!((waiting.runs(), runs(&net.leaf).len()), (0, 1));
    waiting.release();
    decline(&net.leaf, false);
    net.ran_once(&second, &waiting);
    ran_on(&net.master, &second, &net.leaf_id);
}

/// 풀 스크립트가 도는 동안 켜면 스크립트를 기다리지 않고 답하고, 그 작업은 시작되지 않으며 요소와 예산이 돌아온다.
/// 끄면 다시 맡겨져 끝까지 돈다.
#[test]
fn work_that_waits_for_a_pool_script_is_taken_back_and_placed_again() {
    let net = Net::new();
    let (work, pool) = (Work::new(), Work::new());
    // 요소를 준비하는 스크립트가 끝나지 않는 동안 접수가 정해지지 않는다. 상한은 약 2분이다.
    let update = format!(
        "i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.1; i=$((i+1)); done",
        pool.0.path().join_local("go").display()
    );
    let pools = net.leaf.data_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let trees = json!({"name": "trees",
        "read": {"command": ["echo", "[{\"id\":\"t1\",\"value\":\"/t1\"}]"], "timeout_ms": 10_000},
        "update": {"command": ["sh", "-c", update], "timeout_ms": 150_000}});
    std::fs::write(pools.join_local("trees.json"), trees.to_string()).expect("definition");
    let element = || {
        let listed = net.leaf.call("agent.pool_list", json!({"pool": "trees"}));
        listed["pools"][0]["elements"][0]["state"].clone()
    };

    let mut definition = work.definition(&[LEAF_ONLY]);
    let slot = &mut definition["jobs"][0]["graph"]["tasks"][0];
    slot["bindings"] = json!({"tree": {"take": "trees"}});
    slot["task"]["input_schema"] = json!({"type": "object", "fields": {"tree":
        {"type": "pool_element", "pool": "trees", "value": {"type": "string"}}}});
    let placed = submit_definition(&net.master, &definition);
    eventually("the leaf prepares the element", || {
        runs(&net.leaf).len() == 1 && !["free", ""].contains(&element().as_str().unwrap_or(""))
    });

    let asked = Instant::now();
    decline(&net.leaf, true);
    // 스크립트의 끝(약 2분)을 기다리지 않았다.
    assert!(asked.elapsed() < Duration::from_secs(60));
    assert!(!pool.0.path().join_local("go").exists());
    assert_eq!(runs(&net.leaf), Vec::new());
    assert_eq!(element(), "free");
    free_again(&net.leaf);
    waits_for_the_decline(&net.master, &placed);
    assert_eq!((work.runs(), runs(&net.leaf).len()), (0, 0));

    pool.release();
    work.release();
    decline(&net.leaf, false);
    net.ran_once(&placed, &work);
    ran_on(&net.master, &placed, &net.leaf_id);
    assert_eq!(runs(&net.leaf).len(), 1);
}

/// 허브와 마스터가 새 작업을 받지 않아도 아래의 leaf에는 그대로 맡겨진다. 이 머신에서만 도는 workflow도 돈다.
#[test]
fn a_declining_hub_and_master_pass_work_on_to_the_leaf() {
    let net = Net::new();
    decline(&net.hub, true);
    decline(&net.master, true);
    let work = Work::new();
    work.release();
    let placed = submit(&net.master, &work, &[]);
    net.ran_once(&placed, &work);
    ran_on(&net.master, &placed, &net.leaf_id);

    let own = Work::new();
    submit_local(&net.master, &own);
    own.release();
}

/// leaf가 받지 않는 동안에는 같은 조건을 갖춘 다른 노드가 맡는다.
#[test]
fn another_node_takes_the_work_a_declining_leaf_does_not() {
    let net = Net::new();
    net.master
        .call("network.labels_set", json!({ "labels": [LEAF_ONLY] }));
    decline(&net.leaf, true);
    let work = Work::new();
    work.release();
    let placed = submit(&net.master, &work, &[LEAF_ONLY]);
    net.ran_once(&placed, &work);
    ran_on(&net.master, &placed, &device_id(&net.master));
    assert_eq!(runs(&net.leaf).len(), 0);
}

/// 소속을 벗었다가 다시 구성돼도 켜진 채이고, 다시 시작하면 꺼져 있다.
#[test]
fn it_outlives_the_membership_but_not_the_process() {
    let mut net = Net::new();
    decline(&net.leaf, true);
    net.leaf.call("network.membership_leave", json!({}));
    eventually("the leaf is a member again", || {
        configure(&net.master, json!({}))["state"] == "completed"
            && net.leaf.call("network.membership", json!({}))["membership"].is_object()
    });
    assert!(declines(&net.leaf));
    let work = Work::new();
    let placed = submit(&net.master, &work, &[LEAF_ONLY]);
    waits_for_the_decline(&net.master, &placed);
    assert_eq!(runs(&net.leaf).len(), 0);

    work.release();
    net.leaf.crash();
    net.boot_leaf();
    assert!(!declines(&net.leaf));
    net.ran_once(&placed, &work);
}

#[test]
fn the_command_shows_and_turns_the_state() {
    let host = Restartable::start("");
    let shown = |args: &[&str]| -> Value {
        let args = [&["tool", "network", "decline-new"], args].concat();
        serde_json::from_str(&cli(&host, &args)).expect("JSON")
    };
    for (args, on) in [
        (&[][..], false),
        (&["on"], true),
        (&[], true),
        (&["off"], false),
        (&[], false),
    ] {
        assert_eq!(shown(args), json!({ "decline_new": on }), "{args:?}");
    }
}
