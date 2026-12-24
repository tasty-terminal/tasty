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

/// 출력에만 나오는 글. 명령 글에는 이대로 나오지 않는다.
const PRINTED: &str = "printed-by-the-task";

/// 표준 출력과 표준 오류에 [`PRINTED`]를 쓰고 `code`로 끝나는 run task.
fn prints_and_exits(code: i32, more: Value) -> Value {
    let script = format!("printf 'printed-%s\\n' by-the-task | tee /dev/stderr; exit {code}");
    let mut task = json!({"command": {"kind": "run", "command": ["sh", "-c", script]}});
    let fields = task.as_object_mut().expect("a task");
    fields.extend(more.as_object().expect("fields").clone());
    task
}

/// 조회마다 보이는 것 가운데 이 머신에서 돌았는지에 따라 달라지면 안 되는 것.
#[derive(Debug, PartialEq)]
struct Shown {
    state: Value,
    command: String,
    exit_code: Value,
    output: Value,
    /// 사유의 첫 줄. 이 머신에서 돈 것은 그 뒤에 출력의 끝부분이 붙는다.
    why: Option<String>,
    slot: (Value, Value, Option<String>, Value, Value),
    report: (Value, Value, Value, Value),
    /// 실패한 명령의 출력의 끝부분. `task_get`의 글과 `workflow_report`의 값이다.
    printed: Option<(Value, Value, Value)>,
}

fn first_line(text: &Value) -> Option<String> {
    Some(text.as_str()?.lines().next()?.to_string())
}

/// 자리 하나짜리 workflow를 돌리고 `task_get`·`workflow_get`·`workflow_report`와 CLI가 보이는 것을 모은다.
fn shown(master: &TastyInstance, task: &Value, local: bool) -> Shown {
    let workflow = json!({"contract_version": 2, "local": local,
        "jobs": [{"id": "main", "graph": {"tasks": [{"id": "work", "task": task}]}}]});
    let submitted = master.call("agent.workflow_submit", json!({"workflow": workflow}));
    let run = submitted["run_id"].as_str().expect("run id");
    let slot = finished(master, run)["slots"][0].clone();
    let id = slot["task_run"].as_str().expect("task run");
    let got = master.call("agent.task_get", json!({"id": id}));
    let card = &got["task"];
    let report = master.call(
        "agent.workflow_report",
        json!({"run_id": run, "include_raw": true}),
    );
    let auto = &report["tasks"][0]["auto"];
    let text = cli(master, &["agent", "task-get", "--id", id]);
    let command = format!(
        "command: {}: {}",
        card["command_kind"].as_str().expect("kind"),
        card["command_text"].as_str().expect("text")
    );
    assert!(text.contains(&command), "{text}");
    if let Some(code) = card["exit_code"].as_i64() {
        assert!(text.contains(&format!("\nexit_code: {code}\n")), "{text}");
    }
    assert_eq!(card["placed_on"].is_object(), !local, "{card}");
    assert_eq!(text.contains("\nmachine: "), !local, "{text}");
    // 표준 출력과 표준 오류는 실패했을 때만 돈 머신 밖으로 나온다. 엔진의 기록과 사유에는 없다.
    let failed = card["state"]["kind"] == "failed";
    let printed = local || failed;
    assert_eq!(text.contains("\nstandard output"), printed, "{text}");
    if !local {
        if !failed {
            let none = json!({"stdout": null, "stderr": null});
            assert_eq!(auto["raw"], none, "{auto}");
        }
        let stored = common::stored_task_run(|m, p| master.call(m, p), id);
        for all in [&got, &report, &stored] {
            assert_eq!(all.to_string().contains(PRINTED), failed, "{all}");
        }
        let cut = text.contains("standard output (truncated, ");
        assert_eq!(cut, card["output_dropped"].is_u64(), "{text}");
        for reason in [&slot, &card["error_tail"], &card["state"]] {
            assert!(!reason.to_string().contains(PRINTED), "{reason}");
        }
    }
    Shown {
        state: card["state"]["kind"].clone(),
        command,
        exit_code: card["exit_code"].clone(),
        output: got["output"].clone(),
        why: first_line(&card["error_tail"]),
        slot: (
            slot["exit_code"].clone(),
            slot["error"]["exit_code"].clone(),
            first_line(&slot["error"]["message"]),
            slot["error"]["stage"].clone(),
            slot["error"]["code"].clone(),
        ),
        report: (
            auto["kind"].clone(),
            auto["exit_code"].clone(),
            auto["state"]["kind"].clone(),
            auto["failure"]["stage"].clone(),
        ),
        printed: failed.then(|| {
            let (tail, dropped) = (&card["output_tail"], &card["output_dropped"]);
            (tail.clone(), dropped.clone(), auto["raw"].clone())
        }),
    }
}

/// 맡긴 task의 명령, 종료 코드, 실패한 까닭, 출력이 이 머신에서 돈 task와 같은 자리에 보인다. 마스터가 스스로 맡은
/// 것도 같다.
#[test]
fn a_placed_task_shows_how_it_ended_like_one_that_ran_here() {
    let leaf = TastyInstance::spawn();
    let master = master_with(&leaf);
    master.call("network.labels_set", json!({"labels": ["only.master"]}));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let says = json!({"postprocess": {"timeout_ms": 10000, "stdout": {"format": "text"},
        "command": ["sh", "-c", "printf declared"]}});
    // 출력 값의 모양이 표준 출력을 담는 모양과 같아도 출력 값일 뿐이다.
    let value = json!({"stdout": {"text": "declared", "dropped_bytes": 7}});
    let alike = json!({"postprocess": {"timeout_ms": 10000,
        "command": ["printf", "%s", value.to_string()]}});
    let breaks = json!({"postprocess": {"timeout_ms": 10000, "command": ["false"]}});
    let cases = [
        (0, json!({}), "succeeded", json!("0")),
        (3, json!({}), "failed", Value::Null),
        (
            3,
            json!({"allowed_exit_codes": [0, 3]}),
            "succeeded",
            json!("3"),
        ),
        (0, says, "succeeded", json!("declared")),
        (0, alike, "succeeded", value),
        (0, breaks, "failed", Value::Null),
    ];
    for (code, more, state, output) in cases {
        let task = prints_and_exits(code, more);
        let here = shown(&master, &task, true);
        assert_eq!((&here.state, &here.output), (&json!(state), &output));
        assert_eq!(here.exit_code, code);
        let stage = match (state, code) {
            ("failed", 0) => json!("postprocess"),
            ("failed", _) => json!("execution"),
            _ => Value::Null,
        };
        assert_eq!((&here.slot.3, &here.report.3), (&stage, &stage));
        assert_eq!(here.why.is_some(), state == "failed");
        for label in ["only.node", "only.master"] {
            let mut task = task.clone();
            task["labels"] = json!([label]);
            assert_eq!(shown(&master, &task, false), here, "{label}: {task}");
        }
    }
    assert_eq!(runs(&leaf), 6);

    // 상한을 넘긴 출력은 끝부분만 있고, 글자 중간에서 잘리지 않으며, 버린 양을 알 수 있다.
    let mut task = prints_and_exits(3, json!({}));
    let script = format!("printf 'printed-%s\\n' by-the-task >&2; {LONG}; exit 3");
    task["command"]["command"][2] = json!(script);
    let here = shown(&master, &task, true);
    let (_, cut, raw) = here.printed.as_ref().expect("the streams");
    let kept = raw["stdout"]["text"].as_str().expect("text");
    assert!(kept.ends_with("가나다\n") && !kept.contains('\u{fffd}'));
    let dropped = LONG_BYTES - kept.len();
    assert!(dropped > 0);
    assert_eq!(cut, dropped);
    assert_eq!(raw["stdout"]["truncated"], true);
    assert_eq!(raw["stdout"]["dropped_bytes"], dropped);
    assert_eq!(raw["stderr"]["truncated"], false);
    for label in ["only.node", "only.master"] {
        task["labels"] = json!([label]);
        assert_eq!(shown(&master, &task, false), here, "{label}");
    }
}

/// 출력 상한(64 KiB)을 넘기는 명령과 그 출력의 크기.
const LONG: &str = "yes 가나다 | head -n 10000";
const LONG_BYTES: usize = 100_000;

/// 함께 맡긴 실행 하나를 조회마다 읽은 것.
struct Together {
    slots: Value,
    got: Value,
    report: Value,
    text: String,
}

/// `tasks`를 job 하나로 돌리고 끝난 뒤에 읽는다. 자리마다 같은 task 실행을 가리켜야 한다.
fn together(master: &TastyInstance, tasks: &[Value]) -> Together {
    let workflow = json!({"contract_version": 2,
        "jobs": [{"id": "main", "graph": {"tasks": tasks}}]});
    let submitted = master.call("agent.workflow_submit", json!({"workflow": workflow}));
    let run = submitted["run_id"].as_str().expect("run id");
    let slots = finished(master, run)["slots"].clone();
    let id = slots[0]["task_run"].as_str().expect("task run");
    for slot in slots.as_array().expect("slots") {
        assert_eq!(slot["task_run"], id, "one run for all: {slot}");
    }
    Together {
        got: master.call("agent.task_get", json!({"id": id})),
        text: cli(master, &["agent", "task-get", "--id", id]),
        report: master.call(
            "agent.workflow_report",
            json!({"run_id": run, "include_raw": true}),
        ),
        slots,
    }
}

const WHY: &str = "Run exited with code 3";

impl Together {
    /// `at`번째 자리 `name`이 종료 코드 `code`로 끝난 것이 조회마다 보인다.
    fn shows(&self, at: usize, name: &str, code: i32, state: &str) {
        let slot = &self.slots[at];
        assert_eq!((&slot["id"], &slot["state"]), (&json!(name), &json!(state)));
        assert_eq!(slot["exit_code"], code, "{slot}");
        let one = &self.got["task"]["together"][name];
        assert_eq!(one["command_kind"], "run", "{one}");
        let command = one["command_text"].as_str().expect("a command");
        assert!(command.starts_with("sh -c "), "{command}");
        assert_eq!(one["exit_code"], code);
        let failed = (state == "failed").then_some(WHY);
        assert_eq!(slot["error"]["message"].as_str(), failed);
        assert_eq!(one["error_tail"].as_str(), failed);
        for line in [
            format!("\ncommand: {name}: run: sh -c"),
            format!("\nexit_code: {name}: {code}\n"),
        ] {
            assert!(self.text.contains(&line), "{}", self.text);
        }
        let auto = &self.report["tasks"][at]["auto"];
        let shown = (&auto["kind"], &auto["exit_code"], &auto["state"]["kind"]);
        assert_eq!(shown, (&json!("run"), &json!(code), &json!(state)));
    }

    /// `at`번째 자리의 명령이 남긴 출력.
    fn raw(&self, at: usize) -> &Value {
        &self.report["tasks"][at]["auto"]["raw"]
    }
}

/// 첫 자리 `task` 뒤에 같은 머신에서 도는 자리. 이 이름은 혼자 맡긴 task 가 맡은 머신에서 갖는 이름과 같다.
fn after_first(id: &str, on: &str, task: &Value) -> Value {
    json!({"id": id, "task": task, "depends_on": [on], "same_machine_as": "task"})
}

/// 한 머신에 함께 맡긴 task는 실행 하나로 돌지만, 명령과 끝난 모양은 task마다 보인다.
#[test]
fn tasks_placed_together_each_show_how_they_ended() {
    let leaf = TastyInstance::spawn();
    let master = master_with(&leaf);
    master.call("network.labels_set", json!({"labels": ["only.master"]}));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    for label in ["only.node", "only.master"] {
        let allowed = json!({"allowed_exit_codes": [0, 4]});
        let run = together(
            &master,
            &[
                json!({"id": "task", "task": prints_and_exits(0, json!({"labels": [label]}))}),
                after_first("odd", "task", &prints_and_exits(4, allowed)),
                after_first("bad", "odd", &prints_and_exits(3, json!({}))),
            ],
        );
        run.shows(0, "task", 0, "succeeded");
        run.shows(1, "odd", 4, "succeeded");
        run.shows(2, "bad", 3, "failed");
        // 출력은 실패한 task의 것만 있다.
        assert!(!run.slots.to_string().contains(PRINTED), "{}", run.slots);
        for at in [0, 1] {
            assert!(!run.raw(at).to_string().contains(PRINTED));
        }
        // 종료 코드는 자리마다의 것이고 실행 전체의 것은 없다.
        assert_eq!(run.got["task"]["exit_code"], Value::Null, "{}", run.got);
        let line = format!("{PRINTED}\n");
        let stream = json!({"text": line, "truncated": false, "dropped_bytes": 0});
        assert_eq!(run.raw(2), &json!({"stdout": stream, "stderr": stream}));
        let tails = format!(
            "standard output:\n  bad: {PRINTED}\n  bad: {PRINTED}\nstandard error:\n  bad: {WHY}"
        );
        assert!(run.text.contains(&tails), "{}", run.text);
        assert!(!run.text.contains("machines.run"), "{}", run.text);
    }
    assert_eq!(runs(&leaf), 1);
}

/// 함께 맡긴 task의 출력을 모두 실으면 항목 하나의 상한을 넘을 때는 출력부터 비우고, 끝난 모양은 모두 보인다.
#[test]
fn the_output_of_many_failed_tasks_gives_way_to_how_they_ended() {
    const FAILED: usize = 9;
    let leaf = TastyInstance::spawn();
    let master = master_with(&leaf);
    master.call("network.labels_set", json!({"labels": ["only.master"]}));
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let script = "yes abcdefg | head -n 10000 | tee /dev/stderr; exit 3";
    let loud = json!({"command": {"kind": "run", "command": ["sh", "-c", script]}});
    let names: Vec<String> = (0..FAILED).map(|at| format!("t{at}")).collect();
    for label in ["only.node", "only.master"] {
        let good = prints_and_exits(0, json!({"labels": [label]}));
        let mut tasks = vec![json!({"id": "task", "task": good})];
        tasks.extend(names.iter().map(|name| after_first(name, "task", &loud)));
        let run = together(&master, &tasks);
        run.shows(0, "task", 0, "succeeded");
        let (mut kept, mut emptied) = (0, 0);
        for (at, name) in names.iter().enumerate() {
            run.shows(at + 1, name, 3, "failed");
            for stream in ["stdout", "stderr"] {
                let stream = &run.raw(at + 1)[stream];
                let text = stream["text"].as_str().expect("text");
                assert_eq!(stream["truncated"], true);
                assert_eq!(stream["dropped_bytes"], 80_000 - text.len());
                *(if text.is_empty() {
                    &mut emptied
                } else {
                    &mut kept
                }) += 1;
            }
        }
        assert!(kept > 0 && emptied > 0, "{label}: {kept} {emptied}");
        for name in &names {
            let mark = format!("\n  {name}: (truncated, ");
            assert!(run.text.contains(&mark), "{label}: {name}");
        }
    }
}

/// 허브를 거쳐 올라온 결과와 맡은 머신에 직접 물은 결과의 끝난 모양과 출력이 같고, 둘 다 마스터에 보이는 것과 같다.
#[test]
fn a_failure_reads_the_same_through_a_hub_and_on_its_machine() {
    let (leaf, hub) = (TastyInstance::spawn(), TastyInstance::spawn());
    leaf.call("network.labels_set", json!({"labels": ["only.leaf"]}));
    let master = master();
    chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let task = prints_and_exits(3, json!({}));
    let here = shown(&master, &task, true);
    let mut placed = task;
    placed["labels"] = json!(["only.leaf"]);
    assert_eq!(shown(&master, &placed, false), here);
    assert_eq!((runs(&hub), runs(&leaf)), (0, 1));

    let listed = leaf.call("agent.workflow_list", json!({}));
    let run = listed["workflows"][0]["run_id"].as_str().expect("run id");
    let asked = leaf.call("agent.workflow_get", json!({"run_id": run, "report": true}));
    let slot = &asked["report"]["slots"]["task"];
    let (_, _, raw) = here.printed.expect("the streams");
    assert_eq!(slot["streams"], raw, "{asked}");
    assert_eq!(slot["exit_code"], 3);
    assert_eq!(slot["error"]["message"], WHY);
}
