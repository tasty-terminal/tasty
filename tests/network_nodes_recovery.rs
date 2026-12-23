//! 네트워크의 머신에 맡긴 task가 허브·마스터·맡은 노드의 재시작과 취소를 거쳐 한 번만 도는지를 실제 호스트
//! 사이에서 확인한다. 시험마다 호스트를 여럿 띄우고 껐다 켜므로 별도 바이너리로 둔다.
//!
//! 맡은 머신에서 도는 스크립트는 시작할 때 `runs`에 한 줄을 적고, `go`가 생길 때까지 `beat`에 계속 적는다.
//! `runs`의 줄 수가 실제로 실행된 횟수이고, `beat`가 늘지 않으면 실행이 멈춘 것이다. 스크립트는 호스트가 갑자기
//! 꺼져도 따로 계속 돈다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::{Duration, Instant};

use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node, chain, cli, cli_with_notes, configure, device_id, register};
use serde_json::{Value, json};
use tasty_memory::{HOST_OWNER, MemoryStore, MemoryValue, PutOpts, Scope};
use tasty_utils::local_path::LocalPathExt as _;

const MASTER: &str = "\n[network]\nrole = \"master\"\n";
/// leaf만 가진 라벨. 이 라벨을 요구하는 task는 leaf에만 맡긴다.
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

/// 맡긴 스크립트가 쓰는 폴더.
struct Work(tempfile::TempDir);

impl Work {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("work"))
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.0.path().join_local("runs"))
            .map_or(0, |text| text.lines().count())
    }

    fn beat(&self) -> u64 {
        std::fs::metadata(self.0.path().join_local("beat")).map_or(0, |meta| meta.len())
    }

    fn stays_running(&self) {
        let before = self.beat();
        eventually("the script keeps running", || self.beat() > before);
    }

    /// 스크립트를 스스로 끝나게 한다.
    fn release(&self) {
        std::fs::write(self.0.path().join_local("go"), "").expect("go");
    }

    /// 0.1초마다 적으므로 1초 동안 늘지 않으면 멈춘 것이다.
    fn stopped(&self) {
        assert!(self.beat() > 0, "the script never ran");
        eventually("the script stops", || {
            let before = self.beat();
            tasty_utils::time::sleep(Duration::from_secs(1));
            self.beat() == before
        });
    }

    fn definition(&self, labels: &[&str]) -> Value {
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
struct Placed {
    run: String,
    task: String,
}

fn boot(host: &mut Restartable) {
    host.boot();
    // task 제출과 조회는 호스트가 workflow workspace를 준비한 뒤에 받는다.
    eventually("the workflow workspace is ready", || {
        let rows = host.call("workspace.list", json!({}));
        rows.as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["workflow"] == true))
    });
}

fn start_runner(host: &Restartable) {
    host.call("agent.task_run", json!({"action": "start"}));
}

fn restart_master(master: &mut Restartable) {
    master.crash();
    boot(master);
    start_runner(master);
}

fn started_master() -> Restartable {
    let master = Restartable::start_restoring(MASTER);
    master.call("agent.budget_set", json!({"cpu": "2"}));
    start_runner(&master);
    eventually("the master lists itself", || {
        cli(&master, &["tool", "machine", "list"]).contains("this-machine")
    });
    master
}

fn place(master: &Restartable, work: &Work, labels: &[&str]) -> Placed {
    place_definition(master, work, &work.definition(labels))
}

/// `definition`의 자리 `build`가 `work`의 스크립트를 돌린다.
fn place_definition(master: &Restartable, work: &Work, definition: &Value) -> Placed {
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
fn names_its_machine(master: &Restartable, run: &str, task: &str) {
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
fn placed_state(master: &Restartable, task: &str) -> Value {
    let stored = common::stored_task_run(|m, p| master.call(m, p), task);
    stored["accepted"]["response"]["state"].clone()
}

fn succeeded(master: &Restartable, placed: &Placed) {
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
fn unconfirmed(master: &Restartable, placed: &Placed) -> Vec<Value> {
    let found = master.call("agent.task_get", json!({"id": placed.task}));
    found["task"]["unconfirmed"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// 마스터가 끝난 회차를 정리했다. 맡은 머신의 실행이 끝난 것을 확인할 때까지 맡긴 곳의 기록이 남는다.
fn settled(master: &Restartable, placed: &Placed) -> bool {
    let key = format!("tasty.agent.handle.{}", placed.task);
    master
        .call("memory.get", json!({"scope": "global", "key": key}))
        .is_null()
}

fn cancel(master: &Restartable, placed: &Placed) {
    master.call("agent.task_cancel", json!({"id": placed.task}));
}

fn free_again(host: &Restartable) {
    eventually("the budget is free again", || {
        host.call("agent.budget_list", json!({}))["used"]["cpu_millis"] == 0
    });
}

/// 그 호스트가 접수한 workflow의 `(id, 상태)`.
fn runs(host: &Restartable) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().expect("text").to_string();
    host.call("agent.workflow_list", json!({}))["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|run| (text(&run["run_id"]), text(&run["state"])))
        .collect()
}

/// "위로 올릴 목록"에 남은 항목의 수.
fn left(host: &Restartable) -> usize {
    host.call("network.pending", json!({}))["items"]
        .as_array()
        .expect("items")
        .len()
}

/// 호스트의 저장소를 이 시험이 직접 연다.
fn storage(host: &Restartable) -> MemoryStore {
    MemoryStore::open(&host.data_home().join_local("memory.db")).expect("the store of the host")
}

fn read(store: &MemoryStore, key: &str) -> Value {
    match store.get(&Scope::Global, key).expect("read") {
        Some(entry) => match entry.value {
            MemoryValue::Json(value) => value,
            other => panic!("{key} is not JSON: {other:?}"),
        },
        None => panic!("no {key}"),
    }
}

fn write(store: &mut MemoryStore, key: &str, value: Value) {
    let value = MemoryValue::Json(value);
    store
        .put(HOST_OWNER, &Scope::Global, key, &value, &PutOpts::default())
        .expect("written");
}

/// 마스터 → 허브 → leaf. 구성을 마쳤다.
struct Net {
    master: Restartable,
    hub: Restartable,
    leaf: Restartable,
    leaf_id: String,
}

impl Net {
    fn new() -> Self {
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

    fn place(&self, work: &Work) -> Placed {
        place(&self.master, work, &[LEAF_ONLY])
    }

    /// 꺼 둔 허브를 켠다. 포트가 바뀌므로 마스터의 프로필을 다시 잇는다.
    fn boot_hub(&mut self) {
        boot(&mut self.hub);
        register(
            &self.master,
            self.hub.ipc_port(),
            &self.hub.record(),
            "hub-a",
        );
    }

    /// 꺼 둔 leaf를 켠다. 포트가 바뀌므로 허브의 프로필을 다시 잇는다.
    fn boot_leaf(&mut self) {
        boot(&mut self.leaf);
        register(
            &self.hub,
            self.leaf.ipc_port(),
            &self.leaf.record(),
            "leaf-a",
        );
    }

    /// leaf에서 실행이 끝나고 그 결과가 허브의 목록으로 옮겨 갈 때까지 기다린다. 마스터가 꺼져 있어야 한다.
    fn result_reaches_the_hub(&self) {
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
    fn ran_once(&self, placed: &Placed, work: &Work) {
        succeeded(&self.master, placed);
        assert_eq!(unconfirmed(&self.master, placed), Vec::<Value>::new());
        assert_eq!(work.runs(), 1);
    }
}

#[test]
fn a_run_goes_on_while_the_hub_restarts_and_its_result_arrives() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.hub.crash();
    work.stays_running();
    net.boot_hub();
    work.release();
    net.ran_once(&placed, &work);
    assert_eq!(runs(&net.leaf).len(), 1);
    eventually("the attempt is settled", || settled(&net.master, &placed));
}

#[test]
fn a_restarted_master_takes_over_the_run_it_placed() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    restart_master(&mut net.master);
    work.stays_running();
    work.release();
    net.ran_once(&placed, &work);
    assert_eq!(runs(&net.leaf).len(), 1);
}

#[test]
fn a_run_that_ends_while_the_master_is_off_is_known_after_the_start() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.master.crash();
    work.release();
    net.result_reaches_the_hub();
    boot(&mut net.master);
    start_runner(&net.master);
    net.ran_once(&placed, &work);
    assert_eq!(runs(&net.leaf).len(), 1);
}

/// 맡은 노드에 실행 기록이 없어도 결과가 허브에 있으면 잃은 실행이 아니다.
#[test]
fn a_result_in_the_hub_counts_after_the_record_of_the_run_is_deleted() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.master.crash();
    work.release();
    net.result_reaches_the_hub();
    let id = runs(&net.leaf)[0].0.clone();
    net.leaf
        .call("agent.workflow_delete", json!({"run_id": id}));
    assert_eq!(runs(&net.leaf), []);
    boot(&mut net.master);
    start_runner(&net.master);
    net.ran_once(&placed, &work);
    assert_eq!(runs(&net.leaf), []);
}

#[test]
fn a_run_whose_record_is_lost_is_kept_as_unconfirmed_and_placed_again() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.leaf.crash();
    for name in ["memory.db", "memory.db-wal", "memory.db-shm"] {
        let file = net.leaf.data_home().join_local(name);
        if file.exists() {
            std::fs::remove_file(&file).expect("the store of the leaf");
        }
    }
    net.boot_leaf();
    // 없는 실행은 읽지 못한 실행과 다른 코드로 답한다.
    let absent = common::exchange(
        net.leaf.ipc_port(),
        "agent.workflow_get",
        &json!({"run_id": "w-1-000999"}),
        Duration::from_secs(10),
    )
    .expect("an answer");
    assert_eq!(absent["error"]["code"], -32023, "{absent}");
    assert_eq!(absent["error"]["data"]["reason"], "run_not_found");
    // 앞 실행의 스크립트는 아직 돌고 있다. 새 회차가 따로 시작한다.
    eventually("the task runs again", || work.runs() == 2);
    work.release();
    succeeded(&net.master, &placed);
    let failed = unconfirmed(&net.master, &placed);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["reason"], "run_unconfirmed");
    assert_eq!(failed[0]["cause"], "no_record");
    assert_eq!(failed[0]["device_id"], net.leaf_id.as_str());
    assert_eq!(work.runs(), 2);
}

/// 저장소를 열지 못한 채 켜진 노드는 앞의 실행을 모를 뿐이다. 잃은 것으로 보지 않고, 그 노드에 새로 맡기지도
/// 않는다. 저장소를 다시 열면 이어받는다.
#[test]
fn a_machine_that_cannot_open_its_store_neither_loses_nor_takes_runs() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.leaf.crash();
    let names = ["memory.db", "memory.db-wal", "memory.db-shm"];
    let home = net.leaf.data_home();
    let moved = |name: &str| home.join_local(format!("kept-{name}"));
    for name in names {
        if home.join_local(name).exists() {
            std::fs::rename(home.join_local(name), moved(name)).expect("moved away");
        }
    }
    // 폴더는 저장소로 열 수 없다.
    std::fs::create_dir(home.join_local("memory.db")).expect("in the way");
    net.boot_leaf();
    let put = json!({"scope": "global", "key": "probe", "value": "x"});
    assert_eq!(net.leaf.call("memory.put", put)["durable"], false);
    eventually("the master cannot tell", || {
        placed_state(&net.master, &placed.task) == "unreachable"
    });
    let other = Work::new();
    let definition = other.definition(&[LEAF_ONLY]);
    let submitted = net
        .master
        .call("agent.workflow_submit", json!({"workflow": definition}));
    let other_run = submitted["run_id"].as_str().expect("run id").to_string();
    // 상태를 묻는 간격(3초)이 몇 번 지난다.
    tasty_utils::time::sleep(Duration::from_secs(10));
    work.stays_running();
    assert_eq!((work.runs(), other.runs()), (1, 0));
    assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
    assert_eq!(runs(&net.leaf), []);

    net.leaf.crash();
    std::fs::remove_dir(home.join_local("memory.db")).expect("out of the way");
    for name in names {
        if moved(name).exists() {
            std::fs::rename(moved(name), home.join_local(name)).expect("moved back");
        }
    }
    net.boot_leaf();
    eventually("the run is found again", || {
        placed_state(&net.master, &placed.task) == "running"
    });
    eventually("the other task runs there now", || other.runs() == 1);
    assert_eq!(work.runs(), 1);
    other.release();
    eventually("the other run ends", || {
        let shown = net
            .master
            .call("agent.workflow_get", json!({"run_id": other_run}));
        shown["workflow"]["state"] == "finished"
    });
    cancel(&net.master, &placed);
    work.stopped();
}

/// 맡은 노드가 실행을 찾지 못한 까닭이 읽지 못해서면 잃은 것으로 보지 않는다.
#[test]
fn an_error_from_the_machine_does_not_open_another_attempt() {
    let net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    let key = format!("tasty.workflow.run.{}", runs(&net.leaf)[0].0);
    let mut store = storage(&net.leaf);
    let kept = read(&store, &key);
    write(&mut store, &key, json!({"record_format": "unreadable"}));
    eventually("the master is answered with an error", || {
        placed_state(&net.master, &placed.task) == "unreachable"
    });
    write(&mut store, &key, kept);
    drop(store);
    eventually("the run is found again", || {
        placed_state(&net.master, &placed.task) == "running"
    });
    work.release();
    net.ran_once(&placed, &work);
    assert_eq!(runs(&net.leaf).len(), 1);
}

/// 접수를 정하는 중에 꺼진 노드는 다시 켜진 뒤 자원을 받지 못해 그 실행을 끝낼 수 있다. 명령이 돈 적이 없으므로
/// 실패한 결과로 올리지 않고, 마스터는 자리가 나면 다시 맡긴다.
#[test]
fn a_run_the_machine_had_not_admitted_when_it_went_down_is_no_failure() {
    let mut net = Net::new();
    let (work, pool) = (Work::new(), Work::new());
    let gate = pool.0.path().join_local("go");
    let made = pool.0.path().join_local("made");
    let made = made.display();
    // 요소를 만드는 스크립트가 끝나지 않는 동안 접수가 정해지지 않는다. 상한은 약 2분이다.
    let create = format!(
        "i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.1; i=$((i+1)); done; \
         echo '{{\"id\":\"t1\",\"value\":\"/t1\"}}' | tee '{made}'",
        gate.display()
    );
    let read = format!("if [ -e '{made}' ]; then echo \"[$(cat '{made}')]\"; else echo '[]'; fi");
    let pools = net.leaf.data_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let trees = json!({"name": "trees",
        "read": {"command": ["sh", "-c", read], "timeout_ms": 10_000},
        "create": {"command": ["sh", "-c", create], "timeout_ms": 150_000}});
    std::fs::write(pools.join_local("trees.json"), trees.to_string()).expect("definition");

    let mut definition = work.definition(&[LEAF_ONLY]);
    let slot = &mut definition["jobs"][0]["graph"]["tasks"][0];
    slot["bindings"] = json!({"tree": {"take": "trees"}});
    slot["task"]["input_schema"] = json!({"type": "object", "fields": {"tree":
        {"type": "pool_element", "pool": "trees", "value": {"type": "string"}}}});
    let submitted = net
        .master
        .call("agent.workflow_submit", json!({"workflow": definition}));
    let run = submitted["run_id"].as_str().expect("run id").to_string();
    let task = common::task_run_of(|m, p| net.master.call(m, p), &run, "build");
    let placed = Placed { run, task };
    let mut last = Value::Null;
    let undecided = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(60),
        Duration::from_millis(100),
        |_| {
            let tasks = net.leaf.call("agent.task_list", json!({}));
            last = json!({
                "on the master": common::stored_task_run(|m, p| net.master.call(m, p), &placed.task),
                "pools of the leaf": net.leaf.call("agent.pool_list", json!({})),
                "tasks of the leaf": tasks,
            });
            runs(&net.leaf).len() == 1 && tasks["total"] == 1
        },
    );
    assert!(
        undecided,
        "the leaf holds no run it has not decided on: {last}"
    );
    net.leaf.crash();

    boot(&mut net.leaf);
    // 마스터가 닿기 전에 예산을 모두 차지한다.
    let taken = net.leaf.call(
        "agent.budget_reserve",
        json!({"cpu": "2", "holder": "someone", "ttl_ms": 600_000}),
    );
    register(&net.hub, net.leaf.ipc_port(), &net.leaf.record(), "leaf-a");
    eventually("the leaf ends the run without starting it", || {
        runs(&net.leaf).iter().all(|(_, state)| state == "finished")
    });
    eventually("the master waits for room", || {
        placed_state(&net.master, &placed.task) == "waiting"
    });
    let outbox = net.leaf.data_home().join_local("network/outbox.json");
    eventually("the leaf forgets the key", || {
        let text = std::fs::read_to_string(&outbox).expect("the outbox");
        let outbox: Value = serde_json::from_str(&text).expect("JSON");
        outbox["entrusted"]
            .as_object()
            .is_none_or(|keys| keys.is_empty())
    });
    assert_eq!(work.runs(), 0);

    pool.release();
    work.release();
    net.leaf
        .call("agent.budget_release", json!({"id": taken["id"]}));
    net.ran_once(&placed, &work);
}

#[test]
fn cancelling_stops_the_process_and_frees_the_machine() {
    let net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    cancel(&net.master, &placed);
    work.stopped();
    free_again(&net.leaf);
    eventually("the attempt is settled", || settled(&net.master, &placed));
    assert_eq!(work.runs(), 1);
}

#[test]
fn a_cancel_while_the_hub_is_off_arrives_once_it_is_back() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    net.hub.crash();
    cancel(&net.master, &placed);
    tasty_utils::time::sleep(Duration::from_secs(4));
    work.stays_running();
    assert!(!settled(&net.master, &placed));
    net.boot_hub();
    work.stopped();
    free_again(&net.leaf);
    eventually("the attempt is settled", || settled(&net.master, &placed));
    assert_eq!(work.runs(), 1);
}

/// 다시 시작한 마스터는 러너가 없어도 맡긴 실행을 멈춘다. 러너가 그 실행을 이어받은 뒤에도 같다.
#[test]
fn a_cancel_after_the_master_restarts_stops_the_process() {
    for with_runner in [false, true] {
        let mut net = Net::new();
        let work = Work::new();
        let placed = net.place(&work);
        if with_runner {
            restart_master(&mut net.master);
            // 상태를 묻는 간격(3초)이 지나 이어받은 실행을 한 번은 본 뒤다.
            tasty_utils::time::sleep(Duration::from_secs(4));
        } else {
            net.master.crash();
            boot(&mut net.master);
        }
        work.stays_running();
        cancel(&net.master, &placed);
        work.stopped();
        free_again(&net.leaf);
        assert_eq!(work.runs(), 1);
    }
}

/// 맡은 머신의 프로세스 묶음에 아직 끝나지 않은 구성원이 있으면 마스터는 그 회차를 정리하지 않는다.
///
/// 구성원은 종료 신호를 받아도, 묶음 밖의 부모가 거둘 때까지 묶음에 남는다. 그 부모는 `reap`이 생길 때까지
/// 거두지 않는다.
#[test]
fn the_attempt_stays_unsettled_until_the_machine_confirms_its_processes_ended() {
    const LINGER: &str = r#"
import os, sys, time
d = sys.argv[1]
group = os.getpgrp()
if os.fork() == 0:
    os.setpgid(0, 0)
    null = os.open(os.devnull, os.O_RDWR)
    for fd in (0, 1, 2):
        os.dup2(null, fd)
    member = os.fork()
    if member == 0:
        os.setpgid(0, group)
        open(d + "/runs", "a").write("run\n")
        time.sleep(240)
        os._exit(0)
    for _ in range(2400):
        if os.path.exists(d + "/reap"):
            break
        time.sleep(0.1)
    os.waitpid(member, 0)
    os._exit(0)
for _ in range(2400):
    open(d + "/beat", "a").write("beat\n")
    time.sleep(0.1)
"#;
    let net = Net::new();
    let work = Work::new();
    let mut definition = work.definition(&[LEAF_ONLY]);
    let dir = work.0.path().to_str().expect("utf-8");
    definition["jobs"][0]["graph"]["tasks"][0]["task"]["command"]["command"] =
        json!(["python3", "-c", LINGER, dir]);
    let placed = place_definition(&net.master, &work, &definition);
    cancel(&net.master, &placed);
    work.stopped();
    eventually("the leaf reports the run finished", || {
        runs(&net.leaf).iter().all(|(_, state)| state == "finished")
    });
    // 마스터가 끝난 실행을 몇 번 더 확인하는 동안에도 정리하지 않는다.
    tasty_utils::time::sleep(Duration::from_secs(8));
    assert!(!settled(&net.master, &placed));
    std::fs::write(work.0.path().join_local("reap"), "").expect("reap");
    eventually("the attempt is settled", || settled(&net.master, &placed));
}

/// 맡은 노드가 시작 표시만 남기고 꺼진 것과 같은 기록을 만든다. 그 노드는 다시 돌리지 않고 마스터가 새 회차를
/// 연다.
#[test]
fn a_run_that_may_have_started_is_not_run_again_by_the_machine_itself() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = net.place(&work);
    let first = runs(&net.leaf)[0].0.clone();
    let shown = net
        .leaf
        .call("agent.workflow_get", json!({"run_id": first}));
    let task = shown["workflow"]["jobs"][0]["slots"][0]["task_run"]
        .as_str()
        .expect("the task on the leaf")
        .to_string();
    net.leaf.crash();
    let mut store = storage(&net.leaf);
    let record = format!("tasty.task_run.{task}");
    let mut kept = read(&store, &record);
    let run = kept["task"].as_object_mut().expect("task");
    run.insert("state".into(), json!({"kind": "ready"}));
    for made_by_the_start in ["attempt", "started_at", "input_snapshot"] {
        run.remove(made_by_the_start);
    }
    write(&mut store, &record, kept);
    let handle = format!("tasty.agent.handle.{task}");
    let started = read(&store, &handle);
    assert_eq!(started["attempt_id"], format!("{task}#1"));
    assert!(started["workspace_id"].is_u64(), "{started}");
    let mark = json!({"kind": "starting", "attempt_id": started["attempt_id"],
        "workspace_id": started["workspace_id"]});
    write(&mut store, &handle, mark);
    drop(store);

    net.boot_leaf();
    let mut last = Value::Null;
    let again = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(90),
        Duration::from_millis(500),
        |_| {
            last = json!({
                "on the leaf": common::stored_task_run(|m, p| net.leaf.call(m, p), &task),
                "on the master": common::stored_task_run(|m, p| net.master.call(m, p), &placed.task),
            });
            work.runs() == 2
        },
    );
    assert!(again, "the master did not place it again: {last}");
    work.release();
    succeeded(&net.master, &placed);
    let failed = unconfirmed(&net.master, &placed);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["cause"], "start_unknown");
    // 앞 실행은 leaf에 결과 불명으로 남고, 둘째 실행은 마스터가 새로 맡긴 것이다.
    assert_eq!(runs(&net.leaf).len(), 2);
    let left = common::stored_task_run(|m, p| net.leaf.call(m, p), &task);
    assert_eq!(left["state"]["kind"], "unknown", "{left}");
    assert_eq!(work.runs(), 2);
}

/// 마스터가 자기 자신에게 맡긴 실행은 마스터와 함께 꺼진 노드의 실행이기도 하다. 살아남은 스크립트를 이어서
/// 지켜보고 그동안 또 돌리지 않는다. 끝난 뒤에는 종료 코드를 알 수 없어 새 회차를 연다.
#[test]
fn a_restarted_master_takes_over_what_it_placed_on_itself() {
    let mut master = started_master();
    let me = device_id(&master);
    let work = Work::new();
    let placed = place(&master, &work, &[]);
    restart_master(&mut master);
    tasty_utils::time::sleep(Duration::from_secs(4));
    work.stays_running();
    assert_eq!(work.runs(), 1);
    assert_eq!(unconfirmed(&master, &placed), Vec::<Value>::new());

    work.release();
    succeeded(&master, &placed);
    let failed = unconfirmed(&master, &placed);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["cause"], "result_lost");
    assert_eq!(failed[0]["device_id"], me.as_str());
    assert_eq!(work.runs(), 2);
}

#[test]
fn cancelling_what_the_master_placed_on_itself_frees_the_master() {
    let master = started_master();
    let work = Work::new();
    let placed = place(&master, &work, &[]);
    cancel(&master, &placed);
    work.stopped();
    free_again(&master);
    eventually("the attempt is settled", || settled(&master, &placed));
    assert_eq!(work.runs(), 1);
}
