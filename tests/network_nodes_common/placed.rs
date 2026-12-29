//! 네트워크의 머신에 맡긴 task를 두고 호스트를 껐다 켜는 시험이 함께 쓰는 도우미.
//!
//! 맡은 머신에서 도는 스크립트는 시작할 때 `runs`에 한 줄을 적고, `go`가 생길 때까지 `beat`에 계속 적는다.
//! `runs`의 줄 수가 실제로 실행된 횟수이고, `beat`가 늘지 않으면 실행이 멈춘 것이다. 스크립트는 호스트가 갑자기
//! 꺼져도 따로 계속 돈다.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};
use tasty_utils::local_path::LocalPathExt as _;

use super::restartable::Restartable;
use super::{Node, chain, cli, cli_with_notes, configure, register};
use crate::common;

pub const MASTER: &str = "\n[network]\nrole = \"master\"\n";
/// leaf만 가진 라벨. 이 라벨을 요구하는 task는 leaf에만 맡긴다.
pub const LEAF_ONLY: &str = "only.leaf";

pub fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(90),
            Duration::from_millis(100),
            |_| holds()
        ),
        "not in time: {what}"
    );
}

/// 맡긴 스크립트가 쓰는 폴더.
pub struct Work(pub tempfile::TempDir);

impl Work {
    pub fn new() -> Self {
        Self(tempfile::tempdir().expect("work"))
    }

    pub fn runs(&self) -> usize {
        std::fs::read_to_string(self.0.path().join_local("runs"))
            .map_or(0, |text| text.lines().count())
    }

    pub fn beat(&self) -> u64 {
        std::fs::metadata(self.0.path().join_local("beat")).map_or(0, |meta| meta.len())
    }

    pub fn stays_running(&self) {
        let before = self.beat();
        eventually("the script keeps running", || self.beat() > before);
    }

    /// 스크립트를 스스로 끝나게 한다.
    pub fn release(&self) {
        std::fs::write(self.0.path().join_local("go"), "").expect("go");
    }

    /// 0.1초마다 적으므로 1초 동안 늘지 않으면 멈춘 것이다.
    pub fn stopped(&self) {
        assert!(self.beat() > 0, "the script never ran");
        eventually("the script stops", || {
            let before = self.beat();
            tasty_utils::time::sleep(Duration::from_secs(1));
            self.beat() == before
        });
    }

    pub fn definition(&self, labels: &[&str]) -> Value {
        let dir = self.0.path().to_str().expect("utf-8");
        // 시험이 중간에 끝나도 스크립트가 남지 않도록 반복에 상한(약 4분)을 둔다.
        let script = "echo run >> \"$0/runs\"; for i in $(seq 1 2400); do \
                      [ -e \"$0/go\" ] && exit 0; echo beat >> \"$0/beat\"; sleep 0.1; done; exit 1";
        json!({"contract_version": 2, "jobs": [{"id": "main",
            "graph": {"tasks": [{"id": "build", "task": {
                "labels": labels,
                "metadata": {"resources": {"cpu": "1"}},
                "command": {"kind": "run", "command": ["sh", "-c", script, dir]}}}]},
            "result": {"out": {"from_task": "build"}}}]})
    }
}

/// 맡긴 task 하나. 두 id는 모두 마스터의 것이다.
pub struct Placed {
    pub run: String,
    pub task: String,
}

pub fn boot(host: &mut Restartable) {
    host.boot();
    // task 제출과 조회는 호스트가 workflow workspace를 준비한 뒤에 받는다.
    eventually("the workflow workspace is ready", || {
        let rows = host.call("workspace.list", json!({}));
        rows.as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["workflow"] == true))
    });
}

pub fn start_runner(host: &Restartable) {
    host.call("agent.task_run", json!({"action": "start"}));
}

pub fn restart_master(master: &mut Restartable) {
    master.crash();
    boot(master);
    start_runner(master);
}

pub fn started_master() -> Restartable {
    started_master_with("")
}

/// `network`는 `[network]` 절에 더 넣을 줄이다.
pub fn started_master_with(network: &str) -> Restartable {
    let master = Restartable::start_restoring(&format!("{MASTER}{network}"));
    master.call("agent.budget_set", json!({"cpu": "2"}));
    start_runner(&master);
    eventually("the master lists itself", || {
        cli(&master, &["tool", "machine", "list"]).contains("this-machine")
    });
    master
}

pub fn place(master: &Restartable, work: &Work, labels: &[&str]) -> Placed {
    place_definition(master, work, &work.definition(labels))
}

/// `definition`의 자리 `build`가 `work`의 스크립트를 돌린다.
pub fn place_definition(master: &Restartable, work: &Work, definition: &Value) -> Placed {
    let submitted = master.call("agent.workflow_submit", json!({"workflow": definition}));
    let run = submitted["run_id"].as_str().expect("run id").to_string();
    let task = common::task_run_of(|m, p| master.call(m, p), &run, "build");
    eventually("the script runs", || work.runs() > 0 && work.beat() > 0);
    eventually("the placement is recorded", || {
        placed_state(master, &task) == "running"
    });
    names_its_machine(master, &run, &task);
    Placed { run, task }
}

/// 조회 명령이 맡긴 머신을 기록과 같은 이름과 기기 ID로 보인다.
pub fn names_its_machine(master: &Restartable, run: &str, task: &str) {
    let stored = common::stored_task_run(|m, p| master.call(m, p), task);
    let status = [
        &stored["accepted"],
        &stored["typed_result"]["raw"]["accepted"],
    ]
    .into_iter()
    .find_map(|accepted| accepted.get("response"))
    .expect("the record of the placement");
    let expected = json!({"machine": status["machine"], "device_id": status["device_id"]});
    assert!(expected["device_id"].is_string(), "{status}");
    let one = master.call("agent.task_get", json!({"id": task}));
    assert_eq!(one["task"]["placed_on"], expected);
    let all = master.call("agent.workflow_get", json!({"run_id": run}));
    assert_eq!(all["task_runs"][task]["placed_on"], expected);
    let line = format!(
        "machine: {} (device {})",
        expected["machine"].as_str().expect("machine"),
        expected["device_id"].as_str().expect("device")
    );
    for args in [
        ["agent", "task-get", "--id", task],
        ["agent", "workflow-get", "--id", run],
    ] {
        // workflow-get은 러너의 상태를 표준 오류에 쓴다.
        let (shown, _) = cli_with_notes(master, &args);
        assert!(shown.contains(&line), "{line} is not in: {shown}");
    }
}

/// 마스터가 마지막으로 적은, 맡긴 실행의 상태.
pub fn placed_state(master: &Restartable, task: &str) -> Value {
    let stored = common::stored_task_run(|m, p| master.call(m, p), task);
    stored["accepted"]["response"]["state"].clone()
}

pub fn succeeded(master: &Restartable, placed: &Placed) {
    let mut last = Value::Null;
    let finished = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(90),
        Duration::from_millis(100),
        |_| {
            last = master.call("agent.workflow_get", json!({"run_id": placed.run}));
            last["workflow"]["state"] == "finished"
        },
    );
    let task = || common::stored_task_run(|m, p| master.call(m, p), &placed.task);
    assert!(finished, "the run did not finish: {last} / {}", task());
    let job = &last["workflow"]["jobs"][0];
    assert_eq!(job["state"], "succeeded", "{job} / {}", task());
    names_its_machine(master, &placed.run, &placed.task);
}

/// 확인하지 못해 실패로 적은 회차. 조회 명령이 보이는 것이다.
pub fn unconfirmed(master: &Restartable, placed: &Placed) -> Vec<Value> {
    let found = master.call("agent.task_get", json!({"id": placed.task}));
    found["task"]["unconfirmed"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// 마스터가 끝난 회차를 정리했다. 맡은 머신의 실행이 끝난 것을 확인할 때까지 맡긴 곳의 기록이 남는다.
pub fn settled(master: &Restartable, placed: &Placed) -> bool {
    let key = format!("tasty.agent.handle.{}", placed.task);
    master
        .call("memory.get", json!({"scope": "global", "key": key}))
        .is_null()
}

pub fn cancel(master: &Restartable, placed: &Placed) {
    master.call("agent.task_cancel", json!({"id": placed.task}));
}

pub fn free_again(host: &Restartable) {
    eventually("the budget is free again", || {
        host.call("agent.budget_list", json!({}))["used"]["cpu_millis"] == 0
    });
}

/// 그 호스트가 접수한 workflow의 `(id, 상태)`.
pub fn runs(host: &Restartable) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().expect("text").to_string();
    host.call("agent.workflow_list", json!({}))["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|run| (text(&run["run_id"]), text(&run["state"])))
        .collect()
}

/// "위로 올릴 목록"에 남은 항목의 수.
pub fn left(host: &Restartable) -> usize {
    host.call("network.pending", json!({}))["items"]
        .as_array()
        .expect("items")
        .len()
}

/// 호스트의 저장소를 이 시험이 직접 연다.
pub fn storage(host: &Restartable) -> MemoryStore {
    MemoryStore::open(&host.data_home().join_local("memory.db")).expect("the store of the host")
}

pub fn read(store: &MemoryStore, key: &str) -> Value {
    match store.get(&Scope::Global, key).expect("read") {
        Some(entry) => match entry.value {
            MemoryValue::Json(value) => value,
            other => panic!("{key} is not JSON: {other:?}"),
        },
        None => panic!("no {key}"),
    }
}

pub fn write(store: &mut MemoryStore, key: &str, value: Value) {
    let value = MemoryValue::Json(value);
    store
        .put(HOST_OWNER, &Scope::Global, key, &value, &PutOpts::default())
        .expect("written");
}

/// 마스터 → 허브 → leaf. 구성을 마쳤다.
pub struct Net {
    pub master: Restartable,
    pub hub: Restartable,
    pub leaf: Restartable,
    pub leaf_id: String,
}

impl Net {
    pub fn new() -> Self {
        // 서로 기다리지 않는 세 호스트를 동시에 띄운다.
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
        leaf.call("agent.budget_set", json!({"cpu": "2"}));
        let (_, leaf_id) = chain(&master, &hub, &leaf);
        assert_eq!(configure(&master, json!({}))["state"], "completed");
        Self {
            master,
            hub,
            leaf,
            leaf_id,
        }
    }

    pub fn place(&self, work: &Work) -> Placed {
        place(&self.master, work, &[LEAF_ONLY])
    }

    /// 꺼 둔 허브를 켠다. 포트가 바뀌므로 마스터의 프로필을 다시 잇는다.
    pub fn boot_hub(&mut self) {
        boot(&mut self.hub);
        register(
            &self.master,
            self.hub.ipc_port(),
            &self.hub.record(),
            "hub-a",
        );
    }

    /// 꺼 둔 leaf를 켠다. 포트가 바뀌므로 허브의 프로필을 다시 잇는다.
    pub fn boot_leaf(&mut self) {
        boot(&mut self.leaf);
        register(
            &self.hub,
            self.leaf.ipc_port(),
            &self.leaf.record(),
            "leaf-a",
        );
    }

    /// leaf에서 실행이 끝나고 그 결과가 허브의 목록으로 옮겨 갈 때까지 기다린다. 마스터가 꺼져 있어야 한다.
    pub fn result_reaches_the_hub(&self) {
        eventually("the run ends on the leaf", || {
            runs(&self.leaf)
                .iter()
                .all(|(_, state)| state == "finished")
        });
        eventually("only the hub holds the result", || {
            left(&self.leaf) == 0 && left(&self.hub) > 0
        });
    }

    /// 회차 하나로 성공했고 leaf에서 한 번만 돌았다.
    pub fn ran_once(&self, placed: &Placed, work: &Work) {
        succeeded(&self.master, placed);
        assert_eq!(unconfirmed(&self.master, placed), Vec::<Value>::new());
        assert_eq!(work.runs(), 1);
    }
}

/// 시작할 때 앞서 시작한 것이 아직 살아 있으면 `overlap`에 적는다. 나머지는 [`Work::definition`]의 것과 같다.
const WATCHED: &str = "for p in $(cat \"$0/pids\" 2>/dev/null); do \
    kill -0 $p 2>/dev/null && echo $p >> \"$0/overlap\"; done; echo $$ >> \"$0/pids\"; \
    echo run >> \"$0/runs\"; for i in $(seq 1 2400); do \
    [ -e \"$0/go\" ] && exit 0; echo beat >> \"$0/beat\"; sleep 0.1; done; exit 1";

pub fn place_watched(net: &Net, work: &Work) -> Placed {
    let mut definition = work.definition(&[LEAF_ONLY]);
    definition["jobs"][0]["graph"]["tasks"][0]["task"]["command"]["command"][2] = json!(WATCHED);
    place_definition(&net.master, work, &definition)
}

pub fn network_file(host: &Restartable, name: &str) -> std::path::PathBuf {
    host.data_home().join_local("network").join_local(name)
}

/// `go`가 생기면 두 출력과 표지 줄을 하나씩 남기고 7로 끝난다. 나머지는 [`Work::definition`]의 것과 같다.
const REPORTING: &str = "echo run >> \"$0/runs\"; for i in $(seq 1 2400); do \
    [ -e \"$0/go\" ] && { echo to-stdout; echo to-stderr >&2; echo '::tasty-report::noted' >&2; exit 7; }; \
    echo beat >> \"$0/beat\"; sleep 0.1; done; exit 1";

/// 네트워크로 가지 않고 그 호스트에서만 도는 [`REPORTING`] workflow를 넣고, 돌기 시작할 때까지 기다린다. 두 id는 그
/// 호스트의 것이다.
pub fn submit_local(host: &Restartable, work: &Work) -> Placed {
    let mut definition = work.definition(&[]);
    let task = definition["jobs"][0]["graph"]["tasks"][0]["task"]
        .as_object_mut()
        .expect("task");
    task.remove("labels");
    task["command"]["command"][2] = json!(REPORTING);
    definition["local"] = json!(true);
    let submitted = host.call("agent.workflow_submit", json!({"workflow": definition}));
    let run = submitted["run_id"].as_str().expect("run id").to_string();
    let task = common::task_run_of(|m, p| host.call(m, p), &run, "build");
    eventually("the workflow of this host runs", || work.beat() > 0);
    Placed { run, task }
}

/// 그 호스트가 [`REPORTING`]의 결과를 처음 회차의 것으로 받았다. 종료 코드, 두 출력, 하나뿐인 표지 줄이다.
pub fn reported(host: &Restartable, own: &Placed) {
    let task = || common::stored_task_run(|m, p| host.call(m, p), &own.task);
    eventually("the result arrives", || task()["state"]["kind"] == "failed");
    let task = task();
    let raw = &task["typed_result"]["raw"];
    assert_eq!(raw["exit_code"], 7, "{task}");
    let text = |stream: &str| raw["execution"][stream]["text"].clone();
    assert_eq!(text("stdout"), "to-stdout\n", "{task}");
    assert_eq!(
        text("stderr"),
        "to-stderr\n::tasty-report::noted\n",
        "{task}"
    );
    let report = host.call("agent.workflow_report", json!({"run_id": own.run}));
    let entries = &report["tasks"][0]["attempts"][0]["custom"]["entries"];
    let entries = entries.as_array().expect("entries").iter();
    let notes: Vec<&Value> = entries.map(|entry| &entry["text"]).collect();
    assert_eq!(notes, ["noted"], "{report}");
}

/// 앞서 시작한 것이 살아 있는 동안 또 시작한 적이 없다.
pub fn never_overlapped(work: &Work) {
    let overlap = work.0.path().join_local("overlap");
    assert!(!overlap.exists(), "the run before was still alive");
}
