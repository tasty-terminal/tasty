//! 마스터가 `local`이 아닌 workflow의 task를 네트워크의 머신에 맡기는 길을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 여럿 띄우므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::{Duration, Instant};

use common::TastyInstance;
use network_nodes_common::{Node, chain, cli, configure, register};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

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
    let slot = json!({"id": "where", "task": {
        "labels": labels,
        "metadata": {"resources": {"cpu": cpu}},
        "postprocess": says_home(),
        "command": {"kind": "run", "command": ["true"]}}});
    submit_slot(master, &json!({}), &slot, &json!({}))
}

/// 돈 호스트의 데이터 폴더를 출력하는 후처리.
fn says_home() -> Value {
    json!({"timeout_ms": 10000,
        "command": ["sh", "-c", "printf '{\"home\":\"%s\"}' \"$TASTY_HOME\""]})
}

/// 자리 하나짜리 workflow를 제출하고 그 실행의 id를 돌려준다. 자리의 출력이 job의 출력 `out`이다.
fn submit_slot(master: &TastyInstance, inputs: &Value, slot: &Value, values: &Value) -> String {
    let workflow = json!({"contract_version": 2, "inputs": inputs,
        "jobs": [{"id": "main", "graph": {"tasks": [slot]},
            "result": {"out": {"from_task": slot["id"]}}}]});
    let submitted = master.call(
        "agent.workflow_submit",
        json!({"workflow": workflow, "inputs": values}),
    );
    submitted["run_id"].as_str().expect("run id").to_string()
}

/// 끝난 job의 하나뿐인 task 실행 기록.
fn record_of(master: &TastyInstance, job: &Value) -> Value {
    let task = job["slots"][0]["task_run"].as_str().expect("task run");
    common::stored_task_run(|m, p| master.call(m, p), task)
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
    let record = record_of(&master, &job);
    assert!(record.to_string().contains(&leaf_id), "{record}");

    // 그 라벨을 가진 유일한 머신의 한도를 넘는 요청은 기다려도 풀리지 않는다.
    let id = submit(&master, &["only.leaf"], "3");
    assert_eq!(finished(&master, &id)["state"], "failed");
    assert_eq!(runs(&leaf), 1);

    // 그 라벨을 가진 머신이 없는 요청은 제출할 때 거절하고 실행을 만들지 않는다.
    let before = runs(&master);
    let nowhere = json!({"id": "where", "task": {"labels": ["no.machine"],
        "command": {"kind": "run", "command": ["true"]}}});
    let workflow = json!({"contract_version": 2,
        "jobs": [{"id": "main", "graph": {"tasks": [nowhere]}}]});
    let answer = master.call_raw("agent.workflow_submit", json!({"workflow": workflow}));
    let error = &answer["error"];
    assert_eq!(error["code"], -32602, "{answer}");
    assert_eq!(error["data"]["location"], "/jobs/0/graph/tasks/0");
    let why = error["message"].as_str().expect("a message");
    assert!(why.contains("no connected machine has the labels"), "{why}");
    assert_eq!(runs(&master), before);
}

/// 라벨 `only.node`를 가진 머신 하나를 구성한 마스터.
fn master_with(node: &TastyInstance) -> TastyInstance {
    node.call("network.labels_set", json!({"labels": ["only.node"]}));
    let master = master();
    register(&master, node.ipc_port(), &node.record(), "node-a");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    master
}

/// 입력은 맡은 머신의 스크립트까지 가고, 자원 요청은 그 머신의 예산에서만 잡힌다. 마스터의 예산에서도 잡으면
/// 마스터의 한도보다 큰 이 요청은 돌지 못한다.
#[test]
fn a_task_gets_its_input_there_and_uses_the_budget_of_that_machine() {
    let node = TastyInstance::spawn();
    node.call("agent.budget_set", json!({"cpu": "2"}));
    let master = master_with(&node);
    master.call("agent.budget_set", json!({"cpu": "1"}));
    let slot = json!({"id": "build",
        "bindings": {"sha": {"from_input": "commit"}},
        "task": {
            "labels": ["only.node"],
            "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
            "input_mapping": {"stdin": true},
            "metadata": {"resources": {"cpu": "2"}},
            "postprocess": says_home(),
            "command": {"kind": "run", "command": ["sh", "-c", "grep -q abc123"]}}});
    let id = submit_slot(
        &master,
        &json!({"commit": {"type": "string"}}),
        &slot,
        &json!({"commit": "abc123"}),
    );
    let job = finished(&master, &id);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(output_home(&job), node.data_home().display().to_string());
}

/// agent task도 맡긴다. 이 시험의 호스트에는 그 provider가 없으므로 실행은 실패로 끝나는데, 그 까닭이 맡은
/// 머신에서 온 것이어야 한다(정의가 그 머신까지 갔다는 뜻이다).
#[test]
fn an_agent_task_reaches_the_machine_with_a_session_that_closes_when_done() {
    let node = TastyInstance::spawn();
    let master = master_with(&node);
    let slot = json!({"id": "build",
        "bindings": {"brief": {"from_input": "brief"}},
        "task": {
            "labels": ["only.node"],
            "input_schema": {"type": "object", "fields": {"brief": {"type": "string"}}},
            "input_mapping": {"input_block": true},
            "command": {"kind": "agent", "provider": "no-such-provider",
                "session": {"kind": "new"}, "instruction": "do it"}}});
    let id = submit_slot(
        &master,
        &json!({"brief": {"type": "string"}}),
        &slot,
        &json!({"brief": "ship it"}),
    );
    let job = finished(&master, &id);
    assert_eq!(job["state"], "failed", "{job}");
    let record = record_of(&master, &job);
    let text = record.to_string();
    assert!(
        text.contains("machine node-a refused the task") && text.contains("no-such-provider"),
        "{record}"
    );
    let sent = &record["command"]["params"]["definition"]["jobs"][0]["graph"]["tasks"][0]["task"];
    assert_eq!(
        sent["command"]["session"],
        json!({"kind": "new", "close_when_done": true}),
        "{record}"
    );
}

/// 자원을 적지 않은 agent task도 새 세션을 열면 맡을 머신의 세션 몫이 필요하다. 몫이 들어갈 자리가 없는 머신에는
/// 맡기지 않는다. 이 시험의 provider는 없으므로, 맡겼다면 그 머신이 정의를 거절한 까닭이 남는다.
#[test]
fn an_agent_task_waits_until_the_machine_has_room_for_its_session() {
    let provider = "no-such-provider";
    let node = TastyInstance::spawn();
    let share = |cpu: &str| {
        node.call("agent.budget_set", json!({"session": provider, "cpu": cpu}));
    };
    node.call("agent.budget_set", json!({"cpu": "2"}));
    let master = master_with(&node);
    let ask = || {
        let slot = json!({"id": "build", "task": {
            "labels": ["only.node"],
            "command": {"kind": "agent", "provider": provider,
                "session": {"kind": "new"}, "instruction": "do it"}}});
        submit_slot(&master, &json!({}), &slot, &json!({}))
    };

    // 세션 몫이 예산 전체보다 크면 기다려도 받을 수 없다.
    share("3");
    let job = finished(&master, &ask());
    assert_eq!(job["state"], "failed", "{job}");
    let record = record_of(&master, &job).to_string();
    assert!(
        record.contains("limit 'cpu' is smaller than what a task asks for"),
        "{record}"
    );

    // 남은 몫이 세션 몫보다 적은 동안에는 기다린다.
    share("1500m");
    let taken = node.call(
        "agent.budget_reserve",
        json!({"cpu": "1", "holder": "someone", "ttl_ms": 600_000}),
    );
    let id = ask();
    let mut last = Value::Null;
    let waits = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(60),
        Duration::from_millis(100),
        |_| {
            let run = view(&master, &id);
            last = run["jobs"][0]["slots"][0]["task_run"]
                .as_str()
                .map_or(run.clone(), |task| {
                    common::stored_task_run(|m, p| master.call(m, p), task)
                });
            last.to_string().contains("limit 'cpu' is in use") || run["state"] == "finished"
        },
    );
    assert!(waits, "{last}");
    assert!(last.to_string().contains("limit 'cpu' is in use"), "{last}");
    assert_eq!(runs(&node), 0);

    node.call("agent.budget_release", json!({"id": taken["id"]}));
    let job = finished(&master, &id);
    let record = record_of(&master, &job).to_string();
    assert!(
        record.contains("machine node-a refused the task") && record.contains(provider),
        "{record}"
    );
}

/// 요소를 받는 task는 그 풀을 정의한 머신으로만 간다. 정의한 머신이 없으면 기다리지 않고 실패한다.
#[test]
fn a_task_that_takes_an_element_runs_on_the_machine_that_defines_the_pool() {
    let (leaf, hub) = (TastyInstance::spawn(), TastyInstance::spawn());
    let master = master();
    chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let slot = json!({"id": "build",
        "bindings": {"tree": {"take": "trees"}},
        "task": {
            "postprocess": {"timeout_ms": 10000, "command": ["cat"],
                "stdin": {"said": {"from": "raw", "pointer": "/execution/stdout/text"}},
                "stdout": {"format": "json", "pointer": "/said"}},
            "command": {"kind": "run", "command": ["printf", "%s"]},
            "input_schema": {"type": "object", "fields": {"tree":
                {"type": "pool_element", "pool": "trees", "value": {"type": "string"}}}},
            "input_mapping": {"args": ["/tree/value"]}}});
    let take = || {
        finished(
            &master,
            &submit_slot(&master, &json!({}), &slot, &json!({})),
        )
    };
    assert_eq!(take()["state"], "failed");
    assert_eq!((runs(&leaf), runs(&hub)), (0, 0));

    let pools = leaf.data_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let trees = json!({"name": "trees", "elements": [{"id": "t1", "value": "the-tree"}]});
    std::fs::write(pools.join_local("trees.json"), trees.to_string()).expect("definition");
    let job = take();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["result"]["outputs"]["out"], "the-tree", "{job}");
    assert_eq!((runs(&leaf), runs(&hub)), (1, 0));
    // 끝난 뒤 요소는 맡은 머신의 풀로 돌아간다.
    eventually("the element is free again", || {
        let listed = leaf.call("agent.pool_list", json!({"pool": "trees"}));
        listed["pools"][0]["elements"][0]["state"] == "free"
    });
}

/// 이름 붙인 한도를 쓰는 task는 그 한도를 정의한 머신으로 간다.
#[test]
fn a_task_that_uses_a_named_limit_runs_on_the_machine_that_defines_it() {
    let (leaf, hub) = (TastyInstance::spawn(), TastyInstance::spawn());
    leaf.call("agent.budget_set", json!({"limits": {"xxx_run": 1}}));
    let master = master();
    chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let slot = json!({"id": "build", "task": {
        "metadata": {"resources": {"limits": {"xxx_run": 1}}},
        "postprocess": says_home(),
        "command": {"kind": "run", "command": ["true"]}}});
    let id = submit_slot(&master, &json!({}), &slot, &json!({}));
    let job = finished(&master, &id);
    assert_eq!(output_home(&job), leaf.data_home().display().to_string());
    assert_eq!((runs(&leaf), runs(&hub)), (1, 0));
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
