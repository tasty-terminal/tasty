//! 마스터가 아닌 머신에 낸 제출이 마스터의 실행이 되는 길을 실제 호스트 사이에서 확인한다.
//! 시험마다 호스트를 여럿 띄우고 껐다 켜므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::io::{BufRead as _, BufReader, Write as _};
use std::time::{Duration, Instant};

use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node, chain, cli, cli_with_notes, configure, register};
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

/// 요청 하나를 보내고 답 전체를 받는다.
fn request(host: &Restartable, mut request: Value) -> Value {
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
    serde_json::from_str(&line).expect("JSON")
}

/// 요청 키를 정해 제출한다.
fn submit(host: &Restartable, key: &str, workflow: &Value) -> Value {
    let answer = request(
        host,
        json!({"jsonrpc": "2.0", "id": 1, "method": "agent.workflow_submit",
            "idempotency_key": key, "params": {"workflow": workflow}}),
    );
    assert!(answer["error"].is_null(), "{answer}");
    answer["result"].clone()
}

/// 거절된 까닭.
fn refused(host: &Restartable, method: &str, params: Value) -> String {
    let answer = request(
        host,
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
    );
    let reason = answer["error"]["data"]["reason"].as_str();
    reason
        .unwrap_or_else(|| panic!("{method} was not refused: {answer}"))
        .to_string()
}

/// `tool network` 명령의 JSON 출력.
fn network(host: &Restartable, args: &[&str]) -> Value {
    let out = cli(host, &[&["tool", "network"], args].concat());
    serde_json::from_str(&out).expect("JSON")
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

/// 제출한 머신에서 물으면 마스터의 상태와 결과가 주기 통신으로 돌아온다.
#[test]
fn a_leaf_asks_what_became_of_its_submission() {
    let (master, _hub, leaf) = net();
    let work = tempfile::tempdir().expect("work");
    let item = handed_over(&leaf, "asked", &counted(work.path(), &[LEAF_ONLY]), true);
    let seq = item["seq"].to_string();
    let home = ran_at(&master, "asked");
    let mut last = Value::Null;
    eventually("the answer arrives", || {
        last = network(&leaf, &["handed-over", &seq]);
        last["answer"]["state"] == "finished"
    });
    assert_eq!(last["state"], "taken", "{last}");
    assert_eq!(
        last["answer"]["run_id"],
        runs_of(&master, "asked")[0]["run_id"]
    );
    let main = &last["answer"]["jobs"]["main"];
    assert_eq!(main["outputs"]["out"]["home"], home.as_str(), "{last}");
    let all = network(&leaf, &["handed-over"]);
    assert_eq!(all["items"][0]["request_key"], "asked");
    let local = json!({"seq": item["seq"]});
    assert_eq!(
        refused(&leaf, "network.pending_run_local", local),
        "already_sent"
    );
}

/// 이 호스트의 실행 `run`이 끝나기를 기다린다.
fn finished_here(host: &Restartable, run: &Value) -> Value {
    let mut last = Value::Null;
    eventually("the run finishes on this machine", || {
        last = host.call("agent.workflow_get", json!({ "run_id": run }));
        last["workflow"]["state"] == "finished"
    });
    assert_eq!(last["workflow"]["jobs"][0]["state"], "succeeded", "{last}");
    last["workflow"].clone()
}

/// 네트워크 밖에 남은 제출을 손으로 돌리면 뒤에 네트워크에 들어가도 올라가지 않고, 넣은 기록만 마스터의 끝난
/// 실행이 된다.
#[test]
fn a_kept_submission_runs_here_by_command_and_only_its_record_goes_up() {
    let node = Restartable::start_restoring("");
    let work = tempfile::tempdir().expect("work");
    let workflow = counted(work.path(), &[]);
    let item = handed_over(&node, "mine", &workflow, false);
    let mut own = workflow.clone();
    own["local"] = json!(true);
    let own = submit(&node, "own", &own)["run_id"].clone();
    start_runner(&node);
    finished_here(&node, &own);
    assert_eq!(counts(work.path()), 1);

    let seq = item["seq"].to_string();
    let taken = network(&node, &["pending", "run-local", &seq]);
    assert_eq!(taken["state"], "local", "{taken}");
    let run = taken["local"]["run_id"].clone();
    // 넘겼다는 처음의 답이 같은 키로 보관돼 있어도 그 실행으로 답한다.
    assert_eq!(submit(&node, "mine", &workflow)["run_id"], run);
    finished_here(&node, &run);
    assert_eq!(submit(&node, "mine", &workflow)["run_id"], run);
    assert_eq!(counts(work.path()), 2);
    assert_eq!(waiting(&node), Vec::<String>::new());

    let master = started_master();
    register(&master, node.ipc_port(), &node.record(), "node-a");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let record = |run: &Value| json!({ "run_id": run });
    assert_eq!(
        refused(&node, "network.record_add", record(&own)),
        "not_a_local_run"
    );
    let run = run.as_str().expect("a run id");
    let added = network(&node, &["record-add", run]);
    assert_eq!(network(&node, &["record-add", run]), added);
    eventually("the master keeps the record", || {
        !runs_of(&master, "mine").is_empty()
    });
    let moved = runs_of(&master, "mine")[0]["run_id"].clone();
    let shown = finished_here(&master, &moved);
    let device = network_nodes_common::device_id(&node);
    assert_eq!(shown["ran_on"]["device_id"], device.as_str(), "{shown}");
    assert_eq!(shown["ran_on"]["recorded_at"], added["recorded_at_ms"]);
    let home = node.data_home().display().to_string();
    let outputs = &shown["jobs"][0]["result"]["outputs"];
    assert_eq!(outputs["out"]["home"], home.as_str(), "{shown}");
    let output = &shown["jobs"][0]["slots"][0]["output"]["value"];
    assert_eq!(output["home"], home.as_str(), "{shown}");
    let moved = moved.as_str().expect("a run id");
    let (text, _runner) = cli_with_notes(&master, &["agent", "workflow-get", "--id", moved]);
    assert!(text.contains(&format!("ran on: device {device}")), "{text}");
    // 돈 것은 손으로 돌린 그 한 번뿐이고 마스터의 실행도 하나다.
    assert_eq!((counts(work.path()), all_runs(&master)), (2, 1));
}

/// 제출을 쥔 채 `master`가 된 머신은 그것을 스스로 돌리지 않고 명령으로만 돌린다.
#[test]
fn a_machine_that_became_the_master_runs_a_kept_submission_only_by_command() {
    let node = Restartable::start_restoring("");
    let work = tempfile::tempdir().expect("work");
    let item = handed_over(&node, "kept", &counted(work.path(), &[]), false);
    network(&node, &["role", "master"]);
    start_runner(&node);
    // 새로 낸 workflow는 이 머신에서 도는데 쥐고 있던 제출은 그대로다.
    eventually("the master lists itself", || {
        cli(&node, &["tool", "machine", "list"]).contains("this-machine")
    });
    let later = tempfile::tempdir().expect("later");
    submit(&node, "later", &counted(later.path(), &[]));
    ran_at(&node, "later");
    assert_eq!((counts(work.path()), waiting(&node).len()), (0, 1));

    let taken = network(&node, &["pending", "run-local", &item["seq"].to_string()]);
    finished_here(&node, &taken["local"]["run_id"]);
    assert_eq!((counts(work.path()), waiting(&node).len()), (1, 0));
    let params = json!({"run_id": taken["local"]["run_id"]});
    assert_eq!(refused(&node, "network.record_add", params), "is_master");
}
