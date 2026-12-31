//! 리프에서 연 대기를 마스터에서 읽고 닫는다.
use std::time::Duration;

use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

use crate::common;
use crate::network_nodes_common::placed::*;
use crate::network_nodes_common::restartable::Restartable;
use crate::network_nodes_common::{Node, cli_with_notes, configure, register};

fn questions(host: &Restartable) -> Value {
    host.call("agent.task_questions", json!({}))["questions"].clone()
}

fn answer(master: &Restartable, task: &str, wait: &Value, choice: &str) -> Value {
    common::exchange(
        master.ipc_port(),
        "agent.task_answer",
        &json!({"id": task, "wait_id": wait, "choice": choice}),
        Duration::from_secs(60),
    )
    .expect("answer")
}

fn ask_on(definition: &mut Value, host: &Restartable) {
    let port = host.data_home().join_local("tasty.port");
    definition["jobs"][0]["graph"]["tasks"][0]["task"]["command"]["command"] = json!([
        common::spawn_diag::instance_bin().to_str().expect("binary"),
        "--port-file",
        port,
        "agent",
        "task-await-input",
        "--prompt",
        "ship?",
        "--choice",
        "yes",
        "--wait"
    ]);
}

fn check_master_views(master: &Restartable, run: &str, task: &str, list: &Value) {
    let wait = &list[0]["awaiting_input"]["wait_id"];
    let one = master.call("agent.task_get", json!({"id":task}));
    let all = master.call("agent.workflow_get", json!({"run_id":run}));
    let card = &all["task_runs"][task];
    for args in [
        vec!["agent", "task-questions"],
        vec!["agent", "task-get", "--id", task],
    ] {
        let (shown, _) = cli_with_notes(master, &args);
        assert!(
            shown.contains("ship?")
                && shown.contains(&format!("task-answer --id {task} --wait-id 1:1.1")),
            "{shown}"
        );
    }
    assert_eq!(list[0]["run_id"], task);
    assert_eq!(card["activity"]["phase"], "awaiting_input");
    assert_eq!(
        card["answer_command"],
        format!("tasty agent task-answer --id {task} --wait-id 1:1.1 --choice <yes>")
    );
    assert_eq!(list[0]["awaiting_input"], one["task"]["awaiting_input"]);
    assert_eq!(&one["task"]["awaiting_input"]["wait_id"], wait);
    assert_eq!(&card["input_wait"]["wait_id"], wait);
}

#[test]
fn questions_on_a_leaf_are_answered_once_from_the_master() {
    let master = started_master();
    let leaf = Restartable::start_restoring("");
    leaf.call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    leaf.call("agent.budget_set", json!({"cpu": "2"}));
    register(&master, leaf.ipc_port(), &leaf.record(), "leaf-a");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let work = Work::new();
    let mut definition = work.definition(&[LEAF_ONLY]);
    ask_on(&mut definition, &leaf);
    let submitted = master.call("agent.workflow_submit", json!({"workflow": definition}));
    let run = submitted["run_id"].as_str().expect("run").to_owned();
    let task = common::task_run_of(|m, p| master.call(m, p), &run, "build");
    eventually("leaf asks", || questions(&leaf)[0].is_object());
    let q = questions(&leaf);
    assert_eq!(q[0]["awaiting_input"]["wait_id"], "1.1");
    eventually("master lists the question", || {
        questions(&master)[0]["run_id"] == task
    });
    let list = questions(&master);
    let wait = &list[0]["awaiting_input"]["wait_id"];
    assert_eq!(wait, "1:1.1");
    check_master_views(&master, &run, &task, &list);
    let invalid = answer(&master, &task, wait, "no");
    assert_eq!(invalid["error"]["data"]["reason"], "invalid_answer");
    assert_eq!(invalid["error"]["data"]["task_id"], task);
    assert_eq!(&invalid["error"]["data"]["wait_id"], wait);
    assert_eq!(questions(&master), list);
    let accepted = answer(&master, &task, wait, "yes");
    let again = answer(&master, &task, wait, "yes");
    assert_eq!(accepted["result"]["answer"]["choice"], "yes", "{accepted}");
    assert_eq!(&accepted["result"]["wait_id"], wait);
    assert_eq!(again["error"]["data"]["reason"], "already_answered");
    assert_eq!(&again["error"]["data"]["wait_id"], wait);
    assert_eq!(again["error"]["data"]["by"]["kind"], "user");
    assert_eq!(again["error"]["data"]["answer"], json!({"choice":"yes"}));
    let record = common::stored_task_run(|m, p| leaf.call(m, p), q[0]["run_id"].as_str().unwrap());
    let closed = record["attempt"]["input_waits_closed"].as_array().unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["by"], json!({"kind":"user"}));
    assert_eq!(closed[0]["answer"], json!({"choice":"yes"}));
    succeeded(&master, &Placed { run, task });
    assert_eq!(questions(&master), json!([]));
}

#[test]
fn questions_survive_an_unreachable_leaf_and_accept_a_retry() {
    let mut net = Net::new();
    let work = Work::new();
    let mut definition = work.definition(&[LEAF_ONLY]);
    let args = &mut definition["jobs"][0]["graph"]["tasks"][0]["task"]["command"]["command"];
    // 호스트를 다시 켜는 동안에는 CLI가 기다리는 대신 스크립트가 계속 돈다.
    args[2] = json!(format!(
        "\"$1\" --port-file \"$2\" agent task-await-input --prompt ship --choice yes || exit 2; {}",
        args[2].as_str().unwrap()
    ));
    args.as_array_mut().unwrap().extend([
        json!(common::spawn_diag::instance_bin().to_str().unwrap()),
        json!(net.leaf.data_home().join_local("tasty.port")),
    ]);
    let placed = place_definition(&net.master, &work, &definition);
    let q = questions(&net.leaf);
    assert_eq!(q[0]["awaiting_input"]["wait_id"], "1.1");
    eventually("master lists the question", || {
        questions(&net.master)[0]["run_id"] == placed.task
    });
    let list = questions(&net.master);
    let wait = &list[0]["awaiting_input"]["wait_id"];
    assert_eq!(wait, "1:1.1");
    net.leaf.crash();
    let failed = answer(&net.master, &placed.task, wait, "yes");
    assert!(failed["error"]["message"].is_string(), "{failed}");
    assert!(
        matches!(
            failed["error"]["data"]["reason"].as_str(),
            Some("not_sent" | "no_answer")
        ),
        "{failed}"
    );
    assert_eq!(
        &questions(&net.master)[0]["awaiting_input"]["wait_id"],
        wait
    );
    net.boot_leaf();
    let accepted = answer(&net.master, &placed.task, wait, "yes");
    assert_eq!(accepted["result"]["answer"]["choice"], "yes", "{accepted}");
    assert_eq!(questions(&net.leaf), json!([]));
    work.release();
    net.ran_once(&placed, &work);
}

#[test]
fn questions_closed_by_the_leaf_deadline_reject_late_answers() {
    let net = Net::new();
    let work = Work::new();
    let mut definition = work.definition(&[LEAF_ONLY]);
    definition["jobs"][0]["graph"]["tasks"][0]["task"]["command"]["command"] = json!([
        common::spawn_diag::instance_bin().to_str().unwrap(),
        "--port-file",
        net.leaf.data_home().join_local("tasty.port"),
        "agent",
        "task-await-input",
        "--prompt",
        "ship?",
        "--choice",
        "yes",
        "--timeout-ms",
        "10000",
        "--wait"
    ]);
    let submitted = net
        .master
        .call("agent.workflow_submit", json!({"workflow":definition}));
    let run = submitted["run_id"].as_str().unwrap();
    let task = common::task_run_of(|m, p| net.master.call(m, p), run, "build");
    eventually("master sees the question", || {
        questions(&net.master)[0].is_object()
    });
    let wait = questions(&net.master)[0]["awaiting_input"]["wait_id"].clone();
    eventually("leaf closes the wait", || questions(&net.leaf) == json!([]));
    let result = answer(&net.master, &task, &wait, "yes");
    assert_eq!(result["error"]["data"]["reason"], "wait_closed", "{result}");
    assert_eq!(result["error"]["data"]["closed"], "input_timeout");
}

#[test]
fn questions_placed_on_the_master_itself_appear_once() {
    let master = started_master();
    let work = Work::new();
    let mut definition = work.definition(&[]);
    ask_on(&mut definition, &master);
    let submitted = master.call("agent.workflow_submit", json!({"workflow":definition}));
    let run = submitted["run_id"].as_str().unwrap().to_owned();
    let task = common::task_run_of(|m, p| master.call(m, p), &run, "build");
    eventually("master sees its own placement", || {
        questions(&master)
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["run_id"] == task)
    });
    let list = questions(&master);
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let wait = &list[0]["awaiting_input"]["wait_id"];
    assert_eq!(wait, "1:1.1");
    let accepted = answer(&master, &task, wait, "yes");
    assert_eq!(accepted["result"]["answer"]["choice"], "yes", "{accepted}");
    succeeded(&master, &Placed { run, task });
    assert_eq!(questions(&master), json!([]));
}
