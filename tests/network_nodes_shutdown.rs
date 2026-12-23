//! 종료 명령이 실제 호스트를 끄고, 맡은 네트워크 workflow를 표지에 따라 멈추거나 남기는지 확인한다.
//! 호스트를 여럿 띄우고 끄므로 별도 바이너리로 둔다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::path::Path;
use std::time::{Duration, Instant};

use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node, cli, configure, register};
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

/// `dir`의 `pid`에 자기 PID를 적고, `gate`가 생기거나 2분이 지날 때까지 도는 workflow.
/// `local`이면 제출한 머신에서 돌고, 아니면 네트워크의 머신에 맡긴다.
fn waiting_at(dir: &Path, local: bool, labels: &[&str]) -> Value {
    let script = "echo $$ > \"$0/pid.new\"; mv \"$0/pid.new\" \"$0/pid\"; i=0; \
                  until [ -e \"$0/gate\" ] || [ $i -ge 1200 ]; do sleep 0.1; i=$((i+1)); done";
    let mut task = json!({"command": {"kind": "run",
        "command": ["sh", "-c", script, dir.to_str().expect("utf-8")]}});
    if !local {
        task["labels"] = json!(labels);
    }
    json!({"contract_version": 2, "local": local, "jobs": [
        {"id": "main", "graph": {"tasks": [{"id": "wait", "task": task}]}}]})
}

fn pid(dir: &Path) -> Option<i32> {
    let text = std::fs::read_to_string(dir.join_local("pid")).ok()?;
    text.trim().parse().ok()
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// 시험이 어떻게 끝나도 남은 명령을 끝낸다.
struct Gate(tempfile::TempDir);

impl Gate {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("work"))
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        // 폴더가 사라져도 명령은 스스로 정한 시간 안에 끝난다.
        let _opened = std::fs::write(self.0.path().join_local("gate"), "");
        tasty_utils::time::sleep(Duration::from_millis(300));
    }
}

fn record(host: &Restartable) -> Value {
    let file = host.data_home().join_local("network/shutdown.json");
    serde_json::from_str(&std::fs::read_to_string(file).expect("the record")).expect("JSON")
}

/// leaf가 마스터의 workflow 하나와 자기에게 직접 낸 workflow 하나를 돌리고 있다. 두 명령의 PID를 돌려준다.
fn busy_leaf(given: &Gate, own: &Gate) -> (Restartable, Restartable, i32, i32) {
    let (master, leaf) = std::thread::scope(|scope| {
        let master = scope.spawn(|| Restartable::start_restoring(MASTER));
        let leaf = scope.spawn(|| Restartable::start_restoring(""));
        (master.join().expect("master"), leaf.join().expect("leaf"))
    });
    for host in [&master, &leaf] {
        eventually("the workflow workspace is ready", || {
            let rows = host.call("workspace.list", json!({}));
            rows.as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["workflow"] == true))
        });
        host.call("agent.task_run", json!({"action": "start"}));
    }
    leaf.call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    register(&master, leaf.ipc_port(), &leaf.record(), "leaf-a");
    assert_eq!(configure(&master, json!({}))["state"], "completed");
    let networked = waiting_at(given.0.path(), false, &[LEAF_ONLY]);
    master.call("agent.workflow_submit", json!({ "workflow": networked }));
    let local = waiting_at(own.0.path(), true, &[]);
    leaf.call("agent.workflow_submit", json!({ "workflow": local }));
    eventually("both commands run", || {
        pid(given.0.path()).is_some() && pid(own.0.path()).is_some()
    });
    let pids = [given, own].map(|gate| pid(gate.0.path()).expect("a PID"));
    (master, leaf, pids[0], pids[1])
}

fn shut_down(host: &mut Restartable, args: &[&str]) -> Value {
    let args = [&["tool", "network", "shutdown"], args].concat();
    let answer = serde_json::from_str(&cli(host, &args)).expect("JSON");
    assert!(host.exited().success());
    answer
}

/// 네트워크에 속하지 않은 머신도 끈다. 기록을 저장하지 못하면 까닭을 답하고 계속 돈다.
#[test]
fn a_host_outside_a_network_quits_only_after_the_record_is_saved() {
    let mut host = Restartable::start("");
    let folder = host.data_home().join_local("network");
    let in_the_way = folder.join_local("shutdown.json");
    std::fs::create_dir_all(&in_the_way).expect("a folder in the way");
    let refused = common::exchange(
        host.ipc_port(),
        "network.shutdown",
        &json!({}),
        Duration::from_secs(60),
    )
    .expect("an answer");
    assert_eq!(
        refused["error"]["data"]["reason"], "shutdown_unsaved",
        "{refused}"
    );
    host.call("system.info", json!({}));

    std::fs::remove_dir(&in_the_way).expect("cleared");
    assert_eq!(
        shut_down(&mut host, &[]),
        json!({"shutting_down": true, "resume": false, "stopping": 0})
    );
    assert_eq!(record(&host)["entrusted"], json!({}));
    host.boot();
    assert_eq!(
        shut_down(&mut host, &["--resume"]),
        json!({"shutting_down": true, "resume": true, "stopping": 0})
    );
}

#[test]
fn without_the_flag_the_network_command_ends_and_the_local_one_goes_on() {
    let (given, own) = (Gate::new(), Gate::new());
    let (_master, mut leaf, networked, local) = busy_leaf(&given, &own);
    let answer = shut_down(&mut leaf, &[]);
    assert_eq!(
        answer,
        json!({"shutting_down": true, "resume": false, "stopping": 1})
    );
    assert!(!alive(networked), "the network command is still running");
    assert!(alive(local), "the local command was stopped");
    let record = record(&leaf);
    assert_eq!(record["resume"], false);
    let keys = record["entrusted"].as_object().expect("the workflows");
    assert_eq!(keys.len(), 1);
    // 멈춘 것은 끝났다고 올리지 않으므로 맡은 것으로 남는다.
    let outbox = leaf.data_home().join_local("network/outbox.json");
    let outbox: Value =
        serde_json::from_str(&std::fs::read_to_string(outbox).expect("the outbox")).expect("JSON");
    assert_eq!(&outbox["entrusted"], &record["entrusted"]);
}

#[test]
fn with_the_flag_both_commands_go_on() {
    let (given, own) = (Gate::new(), Gate::new());
    let (_master, mut leaf, networked, local) = busy_leaf(&given, &own);
    let answer = shut_down(&mut leaf, &["--resume"]);
    assert_eq!(
        answer,
        json!({"shutting_down": true, "resume": true, "stopping": 0})
    );
    assert!(alive(networked) && alive(local));
    let record = record(&leaf);
    assert_eq!(record["resume"], true);
    assert_eq!(
        record["entrusted"]
            .as_object()
            .expect("the workflows")
            .len(),
        1
    );
}
