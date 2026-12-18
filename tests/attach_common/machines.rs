use super::*;
use common::TastyInstance;
use tasty_machines::{Link, Usage};
use tasty_utils::local_path::LocalPathExt as _;

/// 머신 통로는 실행 중인 인스턴스의 예산 한도와 지금 쓰는 양을 읽고, 그 값으로 요청을 더 받은 뒤
/// 남는 비율을 낸다.
#[test]
fn a_link_reads_the_limit_and_use_of_a_running_instance() {
    let server = TastyInstance::spawn();
    server.call("agent.budget_set", json!({"cpu":"4","memory":"2Gi"}));
    server.call(
        "agent.budget_reserve",
        json!({"cpu":"1","holder":"machines-test","ttl_ms":60000}),
    );
    let _home = tasty_test_support::IsolatedHome::new();
    let _published = tasty_ipc::connection_record::read_record(&server.connection_record_path())
        .unwrap()
        .publish(&tasty_ipc::connection_record::record_path_for(
            &tasty_ipc::port_file::port_file_path().unwrap(),
        ))
        .unwrap();
    let link = Link::loopback(server.port());
    let capacity = link.capacity().expect("capacity");
    assert_eq!(capacity.limit.cpu_millis, Some(4000));
    assert_eq!(capacity.limit.memory_mib, Some(2048));
    assert_eq!(
        capacity.used.cpu_millis + capacity.direct.cpu_millis,
        1000,
        "{capacity:?}"
    );
    // 4 코어 가운데 1 을 쓰고 있다. 1 을 더 받으면 절반이 남고, 4 를 더 받을 수는 없다.
    let one = Usage {
        cpu_millis: 1000,
        memory_mib: 0,
    };
    assert_eq!(capacity.headroom_after(one), Some(0.5));
    let four = Usage {
        cpu_millis: 4000,
        memory_mib: 0,
    };
    assert_eq!(capacity.headroom_after(four), None);
    // 통로는 그 인스턴스의 다른 메서드도 그대로 부른다.
    let list = link
        .call("workspace.list", json!({}))
        .expect("workspace.list");
    assert!(list.is_array(), "{list}");
}

/// `central` 의 데이터 홈에 `node` 를 가리키는 프로필과 머신 목록을 쓴다.
fn register(central: &TastyInstance, node: &TastyInstance, name: &str, labels: &[&str]) {
    let home = central.tasty_home();
    let _published = tasty_ipc::connection_record::read_record(&node.connection_record_path())
        .unwrap()
        .publish(&tasty_ipc::connection_record::record_path_for(
            &central.user_home().join_local(".tasty-debug/tasty.port"),
        ))
        .unwrap();
    std::fs::write(
        home.join_local("remote-profiles.toml"),
        format!(
            "version = 1\n\n[[profile]]\nname = \"{name}\"\nkind = \"tasty-attach\"\n\n\
             [profile.fields]\nhost = \"127.0.0.1:{}\"\nport_mode = \"auto\"\nremote_tasty = \"tasty\"\n",
            node.port()
        ),
    )
    .expect("profile");
    let mut list = tasty_machines::Machines::default();
    list.add(
        name,
        tasty_machines::Machine {
            profile: name.to_string(),
            this_machine: false,
            labels: labels.iter().map(|l| (*l).to_string()).collect(),
        },
    )
    .expect("machine");
    list.save_to(&home.join_local("machines.json"))
        .expect("list");
}

fn finished(server: &TastyInstance, ws: u64, submitted: &Value) -> Value {
    let id = submitted["id"].as_str().expect("workflow id").to_string();
    let mut last = Value::Null;
    let done = tasty_utils::test_wait::holds_by_every(
        std::time::Instant::now() + Duration::from_secs(60),
        Duration::from_millis(100),
        |_| {
            last = server.call(
                "agent.workflow_get",
                json!({"workspace_id":ws,"id":id,"format":"json"}),
            );
            last["run"]["state"] == "finished"
        },
    );
    if !done {
        // 끝나지 않은 task 의 기록(맡긴 곳과 대기 사유)을 함께 보인다.
        let tasks: Vec<Value> = last["run"]["jobs"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|job| job["task_ids"].as_array().cloned().unwrap_or_default())
            .map(|id| server.call("agent.task_get", json!({"workspace_id":ws,"id":id})))
            .collect();
        panic!("the run did not finish: {} / tasks: {tasks:?}", last["run"]);
    }
    last["run"].clone()
}

fn placed_definition(ws: u64, labels: &[&str]) -> Value {
    json!({
        "contract_version":2,
        "inputs":{"commit":{"type":"string"}},
        "jobs":[{"id":"main",
            "graph":{"tasks":[{
                "id":"build","placement":"network","labels":labels,
                "bindings":{"sha":{"from_input":"commit"}},
                "input_schema":{"type":"object","fields":{"sha":{"type":"string"}}},
                "input_mapping":{"stdin":true},
                "metadata":{"resources":{"cpu":"1"}},
                "postprocess":{"command":["sh","-c","printf '{\"built\":\"on-the-node\"}'"],
                               "timeout_ms":10000},
                "command":{"workspace_id":ws,"kind":"run",
                           "command":["sh","-c","grep -q abc123"]}}]},
            "result":{"out":{"from_task":"build"}}}]})
}

/// 배치를 맡긴 task 는 등록된 머신에서 돌고, 이 머신은 그 출력만 돌려받는다. 입력은 그 머신의
/// 스크립트까지 가고, 자원 요청은 그 머신의 예산에서 잡힌다.
#[test]
fn a_task_placed_on_the_network_runs_on_the_registered_machine() {
    let node = TastyInstance::spawn();
    node.call("agent.budget_set", json!({"cpu":"2"}));
    let central = TastyInstance::spawn();
    register(&central, &node, "node-a", &["linux"]);
    let ws = central.create_workspace("workflow").id;
    central.call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );

    let submitted = central.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":placed_definition(ws, &["linux"]),
               "inputs":{"commit":"abc123"}}),
    );
    let run = finished(&central, ws, &submitted);
    let job = &run["jobs"][0];
    assert_eq!(job["state"], "succeeded", "{run}");
    assert_eq!(
        job["result"]["outputs"]["out"],
        json!({"built":"on-the-node"}),
        "{run}"
    );

    // 이 머신의 task 는 맡긴 곳을 기록하고, 그 머신에는 실행이 하나 남는다.
    let stored = format!("{}.build", submitted["run_id"].as_str().expect("run id"));
    let task = central.call("agent.task_get", json!({"workspace_id":ws,"id":stored}));
    assert!(task.to_string().contains("node-a"), "{task}");
    let remote_ws = node
        .call("workspace.list", json!({}))
        .as_array()
        .expect("list")
        .iter()
        .find(|row| row["name"] == "remote-tasks")
        .map(|row| row["id"].as_u64().expect("id"))
        .expect("the node has the remote-tasks workspace");
    let runs = node.call("agent.workflow_list", json!({"workspace_id":remote_ws}));
    assert_eq!(runs["total"], 1, "{runs}");
    // 이 머신의 예산에는 그 요청이 잡히지 않았다.
    let budget = central.call("agent.budget_list", json!({}));
    assert_eq!(budget["used"]["cpu_millis"], 0, "{budget}");
}

/// 라벨이 맞는 머신이 하나도 등록돼 있지 않으면 기다리지 않고 실패한다.
#[test]
fn a_placed_task_fails_when_no_registered_machine_has_its_labels() {
    let node = TastyInstance::spawn();
    let central = TastyInstance::spawn();
    register(&central, &node, "node-a", &["linux"]);
    let ws = central.create_workspace("workflow").id;
    central.call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );
    let submitted = central.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":placed_definition(ws, &["mac"]),
               "inputs":{"commit":"abc123"}}),
    );
    let run = finished(&central, ws, &submitted);
    assert_eq!(run["jobs"][0]["state"], "failed", "{run}");
    // 실패 사유는 그 task 의 기록에 남는다.
    let stored = format!("{}.build", submitted["run_id"].as_str().expect("run id"));
    let task = central.call("agent.task_get", json!({"workspace_id":ws,"id":stored}));
    assert!(
        task.to_string()
            .contains("no registered machine has the labels"),
        "{task}"
    );
}

/// 이 머신 자신을 목록에 올려 두면 배치를 맡긴 task 가 이 머신에서도 돈다. 올려 두지 않으면 후보가
/// 아니다.
#[test]
fn this_machine_takes_a_placed_task_only_when_it_is_on_the_list() {
    let central = TastyInstance::spawn();
    central.call("agent.budget_set", json!({"cpu":"2"}));
    let mut list = tasty_machines::Machines::default();
    list.add(
        "me",
        tasty_machines::Machine {
            profile: String::new(),
            this_machine: true,
            labels: vec!["linux".to_string()],
        },
    )
    .expect("machine");
    list.save_to(&central.tasty_home().join_local("machines.json"))
        .expect("list");
    let ws = central.create_workspace("workflow").id;
    central.call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );
    let submitted = central.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":placed_definition(ws, &["linux"]),
               "inputs":{"commit":"abc123"}}),
    );
    let run = finished(&central, ws, &submitted);
    let job = &run["jobs"][0];
    assert_eq!(job["state"], "succeeded", "{run}");
    assert_eq!(
        job["result"]["outputs"]["out"],
        json!({"built":"on-the-node"}),
        "{run}"
    );
    let stored = format!("{}.build", submitted["run_id"].as_str().expect("run id"));
    let task = central.call("agent.task_get", json!({"workspace_id":ws,"id":stored}));
    assert!(task.to_string().contains("\"machine\":\"me\""), "{task}");
}

/// agent task 도 배치를 맡길 수 있다. 이 시험의 인스턴스에는 agent provider 가 없으므로 실행은
/// 실패로 끝나는데, 그 사유가 맡은 머신에서 온 것이어야 한다(정의가 그 머신까지 갔다는 뜻이다).
#[test]
fn an_agent_task_placed_on_the_network_reaches_the_registered_machine() {
    let node = TastyInstance::spawn();
    let central = TastyInstance::spawn();
    register(&central, &node, "node-a", &[]);
    let ws = central.create_workspace("workflow").id;
    central.call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );
    let definition = json!({
        "contract_version":2,
        "inputs":{"brief":{"type":"string"}},
        "jobs":[{"id":"main",
            "graph":{"tasks":[{
                "id":"build","placement":"network",
                "bindings":{"brief":{"from_input":"brief"}},
                "input_schema":{"type":"object","fields":{"brief":{"type":"string"}}},
                "input_mapping":{"input_block":true},
                "command":{"workspace_id":ws,"kind":"agent","provider":"no-such-provider",
                           "session":{"kind":"new"},"instruction":"do it"}}]},
            "result":{"out":{"from_task":"build"}}}]});
    let submitted = central.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":definition,"inputs":{"brief":"ship it"}}),
    );
    let run = finished(&central, ws, &submitted);
    assert_eq!(run["jobs"][0]["state"], "failed", "{run}");
    let stored = format!("{}.build", submitted["run_id"].as_str().expect("run id"));
    let task = central.call("agent.task_get", json!({"workspace_id":ws,"id":stored}));
    let text = task.to_string();
    assert!(
        text.contains("machine node-a refused the task") && text.contains("no-such-provider"),
        "{task}"
    );
    // 넘긴 정의의 세션은 끝나면 닫도록 바뀌어 있다.
    assert_eq!(
        task["command"]["params"]["definition"]["tasks"]["task"]["command"]["session"],
        json!({"kind":"new","close_when_done":true}),
        "{task}"
    );
}
