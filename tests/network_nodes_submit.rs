//! 마스터가 아닌 머신에 낸 제출이 마스터의 실행이 되는 길을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 여럿 띄우고 껐다 켜므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::io::{BufRead as _, BufReader, Write as _};
use std::time::{Duration, Instant};

use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node, chain, cli, configure, register};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

const MASTER: &str = "\n[network]\nrole = \"master\"\n";
const LEAF_ONLY: &str = "only.leaf";

fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(90),
            Duration::from_millis(100),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

fn boot(host: &mut Restartable) {
    host.boot();
    // workflow 요청은 호스트가 workflow workspace를 준비한 뒤에 받는다.
    eventually("the workflow workspace is ready", || {
        let rows = host.call("workspace.list", json!({}));
        rows.as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["workflow"] == true))
    });
}

fn start_runner(host: &Restartable) {
    host.call("agent.task_run", json!({"action": "start"}));
}

fn started_master() -> Restartable {
    let master = Restartable::start_restoring(MASTER);
    start_runner(&master);
    eventually("the master lists itself", || {
        cli(&master, &["tool", "machine", "list"]).contains("this-machine")
    });
    master
}

/// 마스터 → 허브 → leaf. leaf에만 라벨이 있고 구성을 마쳤다.
fn net() -> (Restartable, Restartable, Restartable) {
    let (master, hub, leaf) = std::thread::scope(|scope| {
        let master = scope.spawn(started_master);
        let hub = scope.spawn(|| Restartable::start_restoring(""));
        let leaf = scope.spawn(|| Restartable::start_restoring(""));
        (
            master.join().expect("master"),
            hub.join().expect("hub"),
            leaf.join().expect("leaf"),
        )
    });
    leaf.call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    chain(&master, &hub, &leaf);
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    (master, hub, leaf)
}

/// 돌 때마다 `dir`의 `runs`에 한 줄을 적고, 돈 호스트의 데이터 폴더를 출력하는 workflow.
fn counted(dir: &std::path::Path, labels: &[&str]) -> Value {
    let dir = dir.to_str().expect("utf-8");
    json!({"contract_version": 2, "name": "counted", "jobs": [{"id": "main",
        "graph": {"tasks": [{"id": "count", "task": {
            "labels": labels,
            "postprocess": {"timeout_ms": 10000,
                "command": ["sh", "-c", "printf '{\"home\":\"%s\"}' \"$TASTY_HOME\""]},
            "command": {"kind": "run",
                "command": ["sh", "-c", "echo run >> \"$0/runs\"", dir]}}}]},
        "result": {"out": {"from_task": "count"}}}]})
}

fn counts(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join_local("runs")).map_or(0, |text| text.lines().count())
}

/// 요청 키를 정해 제출한다.
fn submit(host: &Restartable, key: &str, workflow: &Value) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": 1, "method": "agent.workflow_submit",
        "idempotency_key": key, "params": {"workflow": workflow}});
    if let Some(token) = common::connection_token(host.ipc_port()) {
        request["connection_token"] = token.expose_hex().into();
    }
    let mut stream =
        std::net::TcpStream::connect(("127.0.0.1", host.ipc_port())).expect("the host");
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .expect("timeout");
    stream
        .write_all(format!("{request}\n").as_bytes())
        .expect("sent");
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).expect("answer");
    let answer: Value = serde_json::from_str(&line).expect("JSON");
    assert!(answer["error"].is_null(), "{answer}");
    answer["result"].clone()
}

/// 실행을 만들지 않고 넘긴 제출의 답.
fn handed_over(host: &Restartable, key: &str, workflow: &Value, in_network: bool) -> Value {
    let answer = submit(host, key, workflow);
    assert!(answer.get("run_id").is_none(), "{answer}");
    assert_eq!(answer["in_network"], in_network, "{answer}");
    assert_eq!(answer["request_key"], key, "{answer}");
    answer["handed_over"].clone()
}

/// 그 호스트에서 이 키로 만든 실행.
fn runs_of(host: &Restartable, key: &str) -> Vec<Value> {
    let listed = host.call("agent.workflow_list", json!({"request_key": key}));
    listed["workflows"].as_array().expect("workflows").clone()
}

fn all_runs(host: &Restartable) -> usize {
    let listed = host.call("agent.workflow_list", json!({}));
    listed["workflows"].as_array().expect("workflows").len()
}

/// "위로 올릴 목록"에 남은 제출의 요청 키.
fn waiting(host: &Restartable) -> Vec<String> {
    host.call("network.pending", json!({}))["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|item| item["kind"] == "submission")
        .map(|item| item["body"]["key"].as_str().expect("key").to_string())
        .collect()
}

/// 마스터에서 이 키의 하나뿐인 실행이 끝나기를 기다려 그 task가 돈 호스트의 데이터 폴더를 돌려준다.
fn ran_at(master: &Restartable, key: &str) -> String {
    let mut last = Value::Null;
    let finished = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(90),
        Duration::from_millis(100),
        |_| {
            let runs = runs_of(master, key);
            assert!(runs.len() < 2, "{runs:?}");
            let Some(run) = runs.first() else {
                last = master.call("network.pending", json!({}));
                return false;
            };
            last = master.call("agent.workflow_get", json!({"run_id": run["run_id"]}));
            last["workflow"]["state"] == "finished"
        },
    );
    assert!(finished, "{key} did not finish on the master: {last}");
    let job = &last["workflow"]["jobs"][0];
    assert_eq!(job["state"], "succeeded", "{last}");
    let home = job["result"]["outputs"]["out"]["home"].as_str();
    home.expect("the home of the machine").to_string()
}

/// leaf에 낸 제출은 허브를 거쳐 마스터의 실행 하나가 된다. 마스터가 그 task를 다시 leaf에 맡기면 leaf는 넘기지
/// 않고 돌린다.
#[test]
fn a_submission_on_a_leaf_becomes_one_run_of_the_master_and_runs_where_it_is_placed() {
    let (master, hub, leaf) = net();
    let work = tempfile::tempdir().expect("work");
    let workflow = counted(work.path(), &[LEAF_ONLY]);
    let first = handed_over(&leaf, "one", &workflow, true);
    assert_eq!(handed_over(&leaf, "one", &workflow, true), first);
    assert_eq!(all_runs(&leaf), 0);

    assert_eq!(
        ran_at(&master, "one"),
        leaf.data_home().display().to_string()
    );
    assert_eq!(counts(work.path()), 1);
    assert_eq!(
        (all_runs(&master), all_runs(&hub), all_runs(&leaf)),
        (1, 0, 1)
    );
    eventually("nothing waits below the master", || {
        waiting(&leaf).is_empty() && waiting(&hub).is_empty()
    });
}

/// 마스터가 꺼진 동안의 제출은 허브에 남았다가 마스터가 켜지면 돈다. 실행을 만든 마스터가 바로 꺼져도 다시
/// 켜진 뒤 같은 제출로 실행을 또 만들지 않는다.
#[test]
fn a_submission_made_while_the_master_is_off_becomes_one_run_across_its_restarts() {
    let (mut master, hub, leaf) = net();
    let work = tempfile::tempdir().expect("work");
    master.crash();
    handed_over(&leaf, "late", &counted(work.path(), &[LEAF_ONLY]), true);
    eventually("the hub holds the submission", || {
        waiting(&leaf).is_empty() && waiting(&hub) == ["late"]
    });
    assert_eq!(counts(work.path()), 0);

    boot(&mut master);
    eventually("the master makes the run", || {
        !runs_of(&master, "late").is_empty()
    });
    master.crash();
    boot(&mut master);
    start_runner(&master);
    ran_at(&master, "late");
    eventually("the hub is told", || waiting(&hub).is_empty());
    assert_eq!(counts(work.path()), 1);
    assert_eq!(all_runs(&master), 1);
}

/// 네트워크 밖의 제출은 남아 있기만 하다가 구성되면 마스터로 간다. 다른 마스터에 실어 보낸 적이 있는 제출은
/// 그 마스터가 받았을 수 있어 가지 않는다.
#[test]
fn a_submission_outside_a_network_goes_up_after_the_configure_unless_it_was_sent_elsewhere() {
    let mut node = Restartable::start_restoring("");
    let work = tempfile::tempdir().expect("work");
    let sent = tempfile::tempdir().expect("sent");
    handed_over(&node, "sent", &counted(sent.path(), &[]), false);
    handed_over(&node, "kept", &counted(work.path(), &[]), false);
    assert_eq!(waiting(&node), ["sent", "kept"]);

    // 앞의 네트워크의 마스터가 첫 제출을 받아 갔고 그 답이 돌아오지 않은 것과 같은 기록.
    node.crash();
    let file = node.data_home().join_local("network/outbox.json");
    let mut outbox: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("the outbox")).expect("JSON");
    assert_eq!(outbox["items"][0]["body"]["key"], "sent");
    outbox["items"][0]["sent"] =
        json!({"to": "another-master", "count": 1, "first_ms": 1, "last_ms": 1});
    outbox["items"][0]["master"] = json!("another-master");
    std::fs::write(&file, outbox.to_string()).expect("the outbox");
    boot(&mut node);
    assert_eq!((all_runs(&node), waiting(&node).len()), (0, 2));

    let master = started_master();
    register(&master, node.ipc_port(), &node.record(), "node-a");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    ran_at(&master, "kept");
    assert_eq!(counts(work.path()), 1);
    // 뒤에 낸 제출이 이미 지나갔는데도 남아 있다.
    eventually("the node is told", || waiting(&node) == ["sent"]);
    assert_eq!(runs_of(&master, "sent"), Vec::<Value>::new());
    assert_eq!(counts(sent.path()), 0);
}
