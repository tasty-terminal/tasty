//! 마스터가 `placement: network` task를 네트워크의 머신에 맡기는 길을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 여럿 띄우므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::{Duration, Instant};

use common::TastyInstance;
use network_nodes_common::{Node, chain, cli, configure};
use serde_json::{Value, json};

fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(60),
            Duration::from_millis(100),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

/// task 하나를 네트워크에 맡기는 workflow. task는 돈 호스트의 데이터 폴더를 출력한다.
fn submit(master: &TastyInstance, labels: &[&str], cpu: &str) -> String {
    let workflow = json!({
        "contract_version": 2,
        "jobs": [{"id": "main",
            "graph": {"tasks": [{
                "id": "where", "task": {
                    "placement": "network", "labels": labels,
                    "metadata": {"resources": {"cpu": cpu}},
                    "postprocess": {"timeout_ms": 10000,
                        "command": ["sh", "-c", "printf '{\"home\":\"%s\"}' \"$TASTY_HOME\""]},
                    "command": {"kind": "run", "command": ["true"]}}}]},
            "result": {"out": {"from_task": "where"}}}]});
    let submitted = master.call("agent.workflow_submit", json!({"workflow": workflow}));
    submitted["run_id"].as_str().expect("run id").to_string()
}

fn view(master: &TastyInstance, id: &str) -> Value {
    master.call("agent.workflow_get", json!({"run_id": id}))["workflow"].clone()
}

fn finished(master: &TastyInstance, id: &str) -> Value {
    let mut last = Value::Null;
    let done = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(60),
        Duration::from_millis(100),
        |_| {
            last = view(master, id);
            last["state"] == "finished"
        },
    );
    assert!(done, "the run did not finish: {last}");
    last["jobs"][0].clone()
}

fn output_home(job: &Value) -> &str {
    job["result"]["outputs"]["out"]["home"]
        .as_str()
        .unwrap_or_else(|| panic!("no output in {job}"))
}

fn runs(instance: &TastyInstance) -> usize {
    instance.call("agent.workflow_list", json!({}))["workflows"]
        .as_array()
        .expect("workflows")
        .len()
}

fn master() -> TastyInstance {
    let master = TastyInstance::spawn();
    master.call("network.role_set", json!({"role": "master"}));
    started(master)
}

/// 러너를 켜고, 마스터가 자기 자신을 머신 목록에 올리기를 기다린다.
fn started(master: TastyInstance) -> TastyInstance {
    master.call("agent.task_run", json!({"action": "start"}));
    eventually("the master lists itself", || {
        cli(&master, &["tool", "machine", "list"]).contains("this-machine")
    });
    master
}

/// leaf는 마스터의 머신 목록에 없다. 허브만 그 머신을 알고, 요청은 허브를 거쳐 간다.
#[test]
fn a_task_runs_on_a_leaf_that_only_the_hub_can_reach() {
    let (leaf, hub) = (TastyInstance::spawn(), TastyInstance::spawn());
    leaf.call("network.labels_set", json!({"labels": ["only.leaf"]}));
    leaf.call("agent.budget_set", json!({"cpu": "2"}));
    let master = master();
    let (_, leaf_id) = chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    let id = submit(&master, &["only.leaf"], "1");
    let job = finished(&master, &id);
    assert_eq!(output_home(&job), leaf.data_home().display().to_string());
    assert_eq!((runs(&leaf), runs(&hub), runs(&master)), (1, 0, 1));
    let task = job["slots"][0]["task_run"].as_str().expect("task run");
    let record = common::stored_task_run(|m, p| master.call(m, p), task);
    assert!(record.to_string().contains(&leaf_id), "{record}");

    // 그 라벨을 가진 유일한 머신의 한도를 넘는 요청은 기다려도 풀리지 않는다.
    let id = submit(&master, &["only.leaf"], "3");
    assert_eq!(finished(&master, &id)["state"], "failed");
    assert_eq!(runs(&leaf), 1);
}

/// 아직 아무 머신도 구성하지 않은 마스터는 자기 자신에게 맡긴다. 목록에서 빼면 후보가 없다.
#[test]
fn a_master_without_nodes_takes_the_work_itself_until_it_is_unlisted() {
    let master = master();
    let id = submit(&master, &[], "1");
    let job = finished(&master, &id);
    assert_eq!(output_home(&job), master.data_home().display().to_string());

    cli(&master, &["tool", "machine", "remove", "this-machine"]);
    let id = submit(&master, &[], "1");
    assert_eq!(finished(&master, &id)["state"], "failed");
    // 역할을 다시 정해도 사용자가 뺀 항목은 돌아오지 않는다.
    master.call("network.role_set", json!({"role": "master"}));
    let listed = cli(&master, &["tool", "machine", "list"]);
    assert!(!listed.contains("this-machine"), "{listed}");
}

/// 받을 수 있는 머신 가운데 가중치 식의 값이 큰 머신에 맡긴다.
#[test]
fn the_weight_expression_decides_between_machines_that_can_take_it() {
    let (leaf, hub) = (TastyInstance::spawn(), TastyInstance::spawn());
    leaf.call("agent.budget_set", json!({"cpu": "4"}));
    hub.call("agent.budget_set", json!({"cpu": "8"}));
    let master = started(TastyInstance::spawn_with_config(
        "[network]\nrole = \"master\"\nplacement_weight = \"{cpu.limit}\"\n",
    ));
    cli(&master, &["tool", "machine", "remove", "this-machine"]);
    chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");

    let ids: Vec<String> = (0..5).map(|_| submit(&master, &[], "1")).collect();
    for id in &ids {
        finished(&master, id);
    }
    assert_eq!((runs(&hub), runs(&leaf)), (5, 0));
}
