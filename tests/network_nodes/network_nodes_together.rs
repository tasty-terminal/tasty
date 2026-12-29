//! 한 머신에 함께 맡긴 task들이 실제 호스트 사이에서 끝까지 도는지를 확인한다. 자리마다 한 번만 도는지, 마스터가
//! 자리마다의 상태를 받는지, 그 가운데 하나만 취소되는지, 호스트가 꺼지거나 네트워크에서 벗은 뒤에 어떻게 되는지를
//! 본다. 도우미는 `network_nodes_common::placed`에 있다.
#![cfg(unix)]

use crate::{common, network_nodes_common};

use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::time::Duration;

use network_nodes_common::placed::*;
use network_nodes_common::restartable::Restartable;
use network_nodes_common::{Node as _, configure, device_id, register, register_beside};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

/// 허브만 가진 라벨. 함께 맡긴 자리들의 밖에서 도는 자리를 여기로 보낸다.
const HUB_ONLY: &str = "only.hub";

/// 자리가 쓰는 폴더. `order`에 시작한 순서대로 `<자리> <돈 호스트의 데이터 폴더>`를, `in.<자리>`에 받은 입력을
/// 적는다. 자리는 `go.<자리>`가 생길 때까지 `beat.<자리>`에 계속 적는다. 같은 자리의 앞 프로세스가 살아 있는데 또
/// 시작하면 `overlap`에 적는다. 받을 출력이 없는 자리는 표준 입력을 읽지 않는다.
struct Steps(tempfile::TempDir);

const SCRIPT: &str = "for p in $(cat \"$0/pids.$1\" 2>/dev/null); do \
    kill -0 $p 2>/dev/null && echo $1 >> \"$0/overlap\"; done; echo $$ >> \"$0/pids.$1\"; \
    [ -n \"$2\" ] && cat > \"$0/in.$1\"; echo \"$1 $TASTY_HOME\" >> \"$0/order\"; for i in $(seq 1 2400); do \
    [ -e \"$0/go.$1\" ] && exit 0; echo beat >> \"$0/beat.$1\"; sleep 0.1; done; exit 1";

impl Steps {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("steps"))
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join_local(name)
    }

    /// 자리 하나. `reads`에 든 자리의 출력을 입력으로 받고, 출력은 `{"by": <자리>}`다.
    fn step(&self, id: &str, reads: &[&str], wiring: Value) -> Value {
        let dir = self.0.path().to_str().expect("utf-8");
        let mut task = json!({
            "metadata": {"resources": {"cpu": "1"}},
            "postprocess": {"timeout_ms": 10000,
                "command": ["sh", "-c", "printf '{\"by\":\"%s\"}' \"$0\"", id]},
            "command": {"kind": "run", "command": ["sh", "-c", SCRIPT, dir, id, reads.join(" ")]}});
        let mut slot = wiring;
        if !reads.is_empty() {
            let fields = reads
                .iter()
                .map(|id| ((*id).to_string(), json!({"type": "json"})));
            let fields: serde_json::Map<String, Value> = fields.collect();
            task["input_schema"] = json!({"type": "object", "fields": fields});
            task["input_mapping"] = json!({"stdin": true});
            let from = reads
                .iter()
                .map(|id| ((*id).to_string(), json!({"from_task": id})));
            slot["bindings"] = Value::Object(from.collect());
        }
        if let Some(labels) = slot.as_object_mut().expect("wiring").remove("labels") {
            task["labels"] = labels;
        }
        slot["id"] = json!(id);
        slot["task"] = task;
        slot
    }

    /// 풀 요소를 `tree`로 받는 자리. 받은 요소 문서를 `in.<자리>`에 적는다.
    fn with_tree(&self, id: &str, binding: Value, labels: Value) -> Value {
        let mut slot = self.step(id, &[], labels);
        slot["bindings"] = json!({"tree": binding});
        slot["task"]["input_schema"] =
            json!({"type": "object", "fields": {"tree": {"type": "pool_element"}}});
        slot["task"]["input_mapping"] = json!({"stdin": true});
        slot["task"]["command"]["command"][5] = json!("tree");
        slot
    }

    fn started(&self) -> Vec<(String, String)> {
        let text = std::fs::read_to_string(self.at("order")).unwrap_or_default();
        let pair = |line: &str| line.split_once(' ').map(|(a, b)| (a.into(), b.into()));
        text.lines().filter_map(pair).collect()
    }

    fn order(&self) -> String {
        let ids: Vec<String> = self.started().into_iter().map(|(id, _)| id).collect();
        ids.join(" ")
    }

    fn starts(&self, order: &str) {
        eventually(&format!("the tasks start in the order {order}"), || {
            self.order() == order
        });
        self.never_overlapped();
    }

    fn input(&self, id: &str) -> Value {
        let text = std::fs::read(self.at(&format!("in.{id}"))).expect("the input");
        serde_json::from_slice(&text).expect("JSON")
    }

    fn go(&self, id: &str) {
        std::fs::write(self.at(&format!("go.{id}")), "").expect("go");
    }

    fn beat(&self, id: &str) -> u64 {
        std::fs::metadata(self.at(&format!("beat.{id}"))).map_or(0, |meta| meta.len())
    }

    fn stays_running(&self, id: &str) {
        let before = self.beat(id);
        eventually("the task keeps running", || self.beat(id) > before);
    }

    fn stops(&self, id: &str) {
        assert!(self.beat(id) > 0, "{id} never ran");
        eventually("the task stops", || {
            let before = self.beat(id);
            tasty_utils::time::sleep(Duration::from_secs(1));
            self.beat(id) == before
        });
    }

    /// 그 자리의 명령을 지켜보는 감독만 갑자기 끝낸다. 감독은 명령의 부모다.
    fn supervisor_dies(&self, id: &str) {
        let pids = std::fs::read_to_string(self.at(&format!("pids.{id}"))).expect("pids");
        let command = pids.lines().last().expect("the command");
        let parent = std::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", command])
            .output()
            .expect("ps");
        let parent = String::from_utf8(parent.stdout).expect("a pid");
        let parent = parent.trim();
        assert!(parent.parse::<u32>().is_ok_and(|p| p > 1), "{parent}");
        let killed = std::process::Command::new("kill")
            .args(["-9", parent])
            .status();
        assert!(killed.expect("kill").success());
    }

    fn never_overlapped(&self) {
        assert!(!self.at("overlap").exists(), "a task ran twice at once");
    }
}

fn graph(slots: &[Value]) -> Value {
    json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": slots}}]})
}

/// `a`와 `b`는 한 머신에서 돌고, 그 사이의 `x`는 허브에서 돈다. `b`는 `x`의 출력을 읽는다.
fn sandwich(steps: &Steps) -> Value {
    graph(&[
        steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
        steps.step("x", &["a"], json!({"labels": [HUB_ONLY]})),
        steps.step("b", &["x"], json!({"same_machine_as": "a"})),
    ])
}

fn net() -> Net {
    let net = Net::new();
    let labels = json!({"labels": [HUB_ONLY]});
    net.hub.call("network.labels_set", labels);
    // 라벨은 구성할 때 읽는다.
    assert_eq!(configure(&net.master, json!({}))["state"], "completed");
    net
}

fn submit(net: &Net, workflow: &Value) -> String {
    let submitted = net
        .master
        .call("agent.workflow_submit", json!({"workflow": workflow}));
    submitted["run_id"].as_str().expect("run id").to_string()
}

fn slots(host: &Restartable, run: &str) -> Vec<Value> {
    let shown = host.call("agent.workflow_get", json!({"run_id": run}));
    let slots = shown["workflow"]["jobs"][0]["slots"].as_array();
    slots.expect("slots").clone()
}

fn states(host: &Restartable, run: &str) -> String {
    let named = |slot: &Value| {
        let text = |key: &str| slot[key].as_str().expect("text").to_string();
        format!("{}={}", text("id"), text("state"))
    };
    let all: Vec<String> = slots(host, run).iter().map(named).collect();
    all.join(" ")
}

fn reaches(host: &Restartable, run: &str, expected: &str) {
    let mut last = String::new();
    let there = tasty_utils::test_wait::holds_by_every(
        std::time::Instant::now() + Duration::from_secs(90),
        Duration::from_millis(100),
        |_| {
            last = states(host, run);
            last == expected
        },
    );
    let errors: Vec<Value> = slots(host, run)
        .into_iter()
        .map(|slot| slot["error"].clone())
        .collect();
    assert!(there, "not {expected}: {last}: {errors:?}");
}

/// 함께 맡긴 실행 하나. 안의 자리 `a`가 가리키는 마스터의 task 실행이다.
fn placed(net: &Net, run: &str) -> Placed {
    let task = common::task_run_of(|m, p| net.master.call(m, p), run, "a");
    Placed {
        run: run.into(),
        task,
    }
}

const DONE: &str = "a=succeeded x=succeeded b=succeeded";

/// 자리마다 한 번씩, 정한 머신에서 돌았고 회차는 하나다.
fn each_ran_once(net: &Net, steps: &Steps, run: &str) {
    reaches(&net.master, run, DONE);
    assert_eq!(
        unconfirmed(&net.master, &placed(net, run)),
        Vec::<Value>::new()
    );
    let home = |host: &Restartable| host.data_home().display().to_string();
    let expected = [("a", &net.leaf), ("x", &net.hub), ("b", &net.leaf)];
    let expected = expected.map(|(id, host)| (id.to_string(), home(host)));
    assert_eq!(steps.started(), expected);
    assert_eq!(steps.input("b"), json!({"x": {"by": "x"}}));
}

/// 안의 자리가 끝나면 밖의 자리가 그 값으로 돌고, 그 결과가 맡은 머신에 전해져 안의 다음 자리가 돈다.
#[test]
fn tasks_on_one_machine_wait_for_a_task_elsewhere() {
    let net = net();
    let steps = Steps::new();
    let run = submit(&net, &sandwich(&steps));
    steps.starts("a");
    reaches(&net.master, &run, "a=requested x=pending b=pending");
    steps.go("a");
    steps.starts("a x");
    assert_eq!(steps.input("x"), json!({"a": {"by": "a"}}));
    reaches(&net.master, &run, "a=succeeded x=requested b=pending");
    steps.go("x");
    steps.starts("a x b");
    reaches(&net.master, &run, "a=succeeded x=succeeded b=requested");
    steps.go("b");
    each_ran_once(&net, &steps, &run);
    // leaf에는 함께 맡은 실행 하나뿐이고, 정리까지 끝난다.
    assert_eq!(runs(&net.leaf).len(), 1);
    eventually("the attempt is settled", || {
        settled(&net.master, &placed(&net, &run))
    });
}

/// 요소 하나짜리 풀 `trees`를 정의한다.
fn define_trees(host: &Restartable, value: &str) {
    let pools = host.data_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let trees = json!({"name": "trees", "elements": [{"id": "t1", "value": value}]});
    std::fs::write(pools.join_local("trees.json"), trees.to_string()).expect("definition");
}

fn tree_is_free_again(host: &Restartable) {
    eventually("the element is free again", || {
        let listed = host.call("agent.pool_list", json!({"pool": "trees"}));
        listed["pools"][0]["elements"][0]["state"] == "free"
    });
}

fn handed_from(id: &str) -> Value {
    json!({"from_task": id, "read": "element", "pointer": "/tree"})
}

/// 요소를 넘겨받는 자리는 따로 적지 않아도 요소를 받은 머신에서 돌고, 같은 요소를 쓴다.
#[test]
fn a_task_that_is_handed_an_element_runs_where_it_was_taken() {
    let net = net();
    define_trees(&net.leaf, "of-the-leaf");
    define_trees(&net.hub, "of-the-hub");
    let steps = Steps::new();
    let run = submit(
        &net,
        &graph(&[
            steps.with_tree(
                "a",
                json!({"take": "trees"}),
                json!({"labels": [LEAF_ONLY]}),
            ),
            steps.with_tree("b", handed_from("a"), json!({})),
        ]),
    );
    steps.go("a");
    steps.starts("a b");
    steps.go("b");
    reaches(&net.master, &run, "a=succeeded b=succeeded");
    let leaf = net.leaf.data_home().display().to_string();
    let homes = steps.started().into_iter().map(|(_, home)| home);
    assert_eq!(homes.collect::<Vec<_>>(), [leaf.clone(), leaf]);
    let tree = json!({"tree": {"pool": "trees", "id": "t1", "value": "of-the-leaf"}});
    assert_eq!((steps.input("a"), steps.input("b")), (tree.clone(), tree));
    assert_eq!(runs(&net.leaf).len(), 1);
    tree_is_free_again(&net.leaf);
}

/// 제출한 쪽이 쥔 요소를 받은 자리와 그것을 넘겨받은 자리는 마스터에서만 돈다. 다른 머신에만 있는 라벨을 요구하면
/// 그 머신으로 가지 않고 실패한다.
#[test]
fn a_task_that_is_given_a_held_element_runs_only_on_the_master() {
    let net = net();
    define_trees(&net.master, "of-the-master");
    let steps = Steps::new();
    let submitted = |labels: Value| {
        let acquire = json!({"pool": "trees", "owner": {"pid": std::process::id()}});
        let acquired = net.master.call("agent.pool_acquire", acquire);
        assert_eq!(acquired["acquired"], true, "{acquired}");
        let mut workflow = graph(&[
            steps.with_tree("a", json!({"from_input": "mine"}), labels),
            steps.with_tree("b", handed_from("a"), json!({})),
        ]);
        workflow["inputs"] = json!({"mine": {"type": "pool_element"}});
        let inputs = json!({"mine": {"held": {"pool": "trees", "id": "t1"}}});
        let asked = json!({"workflow": workflow, "inputs": inputs});
        let submitted = net.master.call("agent.workflow_submit", asked);
        submitted["run_id"].as_str().expect("run id").to_string()
    };
    steps.go("a");
    steps.go("b");
    let elsewhere = submitted(json!({"labels": [LEAF_ONLY]}));
    reaches(&net.master, &elsewhere, "a=failed b=skipped");
    let error = slots(&net.master, &elsewhere)[0]["error"].to_string();
    assert!(error.contains("stays on this machine"), "{error}");
    assert_eq!(steps.started(), []);
    tree_is_free_again(&net.master);

    let run = submitted(json!({}));
    reaches(&net.master, &run, "a=succeeded b=succeeded");
    let master = net.master.data_home().display().to_string();
    let homes = steps.started().into_iter().map(|(_, home)| home);
    assert_eq!(homes.collect::<Vec<_>>(), [master.clone(), master]);
    let tree = json!({"tree": {"pool": "trees", "id": "t1", "value": "of-the-master"}});
    assert_eq!((steps.input("a"), steps.input("b")), (tree.clone(), tree));
    tree_is_free_again(&net.master);
}

/// 도는 자리 하나를 취소하면 그 프로세스만 멈추고 함께 맡긴 나머지는 계속 돈다.
#[test]
fn one_of_the_tasks_placed_together_is_cancelled_alone() {
    let net = net();
    let steps = Steps::new();
    let beside = json!({"same_machine_as": "a", "depends_on": ["a"]});
    let run = submit(
        &net,
        &graph(&[
            steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
            steps.step("b", &[], beside.clone()),
            steps.step("c", &[], beside),
        ]),
    );
    steps.go("a");
    eventually("both tasks run", || {
        steps.beat("b") > 0 && steps.beat("c") > 0
    });
    reaches(&net.master, &run, "a=succeeded b=requested c=requested");
    net.master
        .call("agent.workflow_cancel", json!({"run_id": run, "slot": "b"}));
    steps.stops("b");
    reaches(&net.master, &run, "a=succeeded b=cancelled c=requested");
    steps.stays_running("c");
    steps.go("c");
    reaches(&net.master, &run, "a=succeeded b=cancelled c=succeeded");
    assert_eq!(steps.started().len(), 3);
    assert_eq!(
        unconfirmed(&net.master, &placed(&net, &run)),
        Vec::<Value>::new()
    );
}

/// 안의 자리가 실패하면, 밖의 자리가 아직 돌아도 맡은 머신의 실행은 끝난다. 실행 전체를 취소하면 다른 머신에서 돌던
/// 밖의 자리도 멈춘다.
#[test]
fn a_failed_group_ends_before_the_task_outside_and_the_whole_run_is_cancelled() {
    let net = net();
    let steps = Steps::new();
    let mut fails = steps.step("a", &[], json!({"labels": [LEAF_ONLY]}));
    fails["task"]["command"]["command"] = json!(["false"]);
    let run = submit(
        &net,
        &graph(&[
            fails,
            steps.step("x", &[], json!({"labels": [HUB_ONLY]})),
            steps.step("b", &["a", "x"], json!({"same_machine_as": "a"})),
        ]),
    );
    reaches(&net.master, &run, "a=failed x=requested b=skipped");
    let state = |host: &Restartable, run: &str| {
        let shown = host.call("agent.workflow_get", json!({"run_id": run}));
        shown["workflow"]["state"].clone()
    };
    let there = runs(&net.leaf)[0].0.clone();
    assert_eq!(state(&net.leaf, &there), "finished");
    eventually("the task outside runs", || steps.beat("x") > 0);
    steps.stays_running("x");
    assert_eq!(state(&net.master, &run), "open");

    let whole = json!({ "run_id": run });
    let cancelled = net.master.call("agent.workflow_cancel", whole.clone());
    assert_eq!(cancelled, whole);
    steps.stops("x");
    reaches(&net.master, &run, "a=failed x=cancelled b=skipped");
    assert_eq!(state(&net.master, &run), "finished");
    assert_eq!(steps.order(), "x");
}

/// 한 번에 올릴 수 없는 출력들 가운데 밖에서 읽는 것이 남는다.
#[test]
fn the_output_read_elsewhere_arrives_before_the_ones_nobody_reads() {
    let net = net();
    // 출력 하나가 가질 수 있는 크기에 가깝고, 모두 합치면 결과 하나의 상한을 넘는다.
    const BYTES: usize = 250 * 1024;
    let limit = usize::try_from(tasty_network_nodes::upward::REPORT_BYTES).expect("a size");
    let large = |id: &str, wiring: Value| {
        let print = format!("printf '\"'; head -c {BYTES} /dev/zero | tr '\\0' x; printf '\"'");
        let mut slot = wiring;
        slot["id"] = json!(id);
        slot["task"] = json!({"labels": [LEAF_ONLY],
            "postprocess": {"timeout_ms": 10000, "command": ["sh", "-c", print]},
            "command": {"kind": "run", "command": ["true"]}});
        slot
    };
    let mut slots = vec![large("a", json!({}))];
    let mut expected = "a=succeeded".to_string();
    // 크기가 모두 같으므로 읽는 출력이 작아서 남는 것이 아니다.
    for n in 0..=limit / BYTES {
        let id = format!("unread{n}");
        let wiring = json!({"same_machine_as": "a", "depends_on": ["a"]});
        slots.push(large(&id, wiring));
        expected += &format!(" {id}=succeeded");
    }
    slots.push(
        json!({"id": "x", "bindings": {"a": {"from_task": "a"}}, "task": {
        "labels": [HUB_ONLY],
        "input_schema": {"type": "object", "fields": {"a": {"type": "json"}}},
        "input_mapping": {"stdin": true},
        "command": {"kind": "run",
            "command": ["sh", "-c", "[ $(wc -c) -gt \"$0\" ]", BYTES.to_string()]}}}),
    );
    let run = submit(&net, &graph(&slots));
    reaches(&net.master, &run, &(expected + " x=succeeded"));
}

/// 맡을 수 있는 머신이 없으면 마스터는 제출을 거절한다. 아래에서 올라온 제출은 실행을 만들고 실패로 끝낸다.
#[test]
fn a_group_no_machine_can_take_is_refused_or_fails() {
    let net = net();
    let steps = Steps::new();
    let workflow = graph(&[
        steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
        steps.step(
            "b",
            &["a"],
            json!({"labels": [HUB_ONLY], "same_machine_as": "a"}),
        ),
    ]);
    let ask = |host: &Restartable, key: &str| {
        let mut request = json!({"jsonrpc": "2.0", "id": 1, "method": "agent.workflow_submit",
            "idempotency_key": key, "params": {"workflow": workflow}});
        if let Some(token) = common::connection_token(host.ipc_port()) {
            request["connection_token"] = token.expose_hex().into();
        }
        let address = ("127.0.0.1", host.ipc_port());
        let mut stream = std::net::TcpStream::connect(address).expect("the host");
        let wait = Some(Duration::from_secs(60));
        stream.set_read_timeout(wait).expect("timeout");
        let sent = stream.write_all(format!("{request}\n").as_bytes());
        sent.expect("sent");
        let mut line = String::new();
        let read = BufReader::new(stream).read_line(&mut line);
        read.expect("answer");
        serde_json::from_str::<Value>(&line).expect("JSON")
    };
    let refused = ask(&net.master, "at-the-master");
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(refused.to_string().contains("labels"), "{refused}");
    assert_eq!(runs(&net.master).len(), 0);

    let handed = ask(&net.leaf, "at-the-leaf");
    assert!(handed["result"]["handed_over"].is_object(), "{handed}");
    eventually("the master ends the run", || {
        runs(&net.master)
            .iter()
            .any(|(_, state)| state == "finished")
    });
    let run = runs(&net.master)[0].0.clone();
    assert_eq!(states(&net.master, &run), "a=failed b=skipped");
    let error = slots(&net.master, &run)[0]["error"].to_string();
    assert!(
        error.contains("no connected machine has the labels"),
        "{error}"
    );
    assert_eq!(steps.started(), []);
}

/// 마스터가 도는 중이나 자리 하나가 끝난 직후에 꺼졌다 켜져도 자리마다 한 번만 돈다.
#[test]
fn a_restarted_master_goes_on_with_the_tasks_placed_together() {
    let mut net = net();
    let steps = Steps::new();
    let run = submit(&net, &sandwich(&steps));
    steps.starts("a");
    restart_master(&mut net.master);
    steps.stays_running("a");
    // 꺼진 동안 끝난 자리의 상태는 켜진 뒤에 받는다.
    net.master.crash();
    steps.go("a");
    steps.stops("a");
    boot(&mut net.master);
    start_runner(&net.master);
    steps.starts("a x");
    steps.go("x");
    steps.starts("a x b");
    restart_master(&mut net.master);
    steps.stays_running("b");
    net.master.crash();
    steps.go("b");
    steps.stops("b");
    boot(&mut net.master);
    start_runner(&net.master);
    each_ran_once(&net, &steps, &run);
}

/// 맡은 머신이 갑자기 꺼졌다 켜져도 끝난 자리를 다시 돌리지 않고, 밖의 결과를 받아 다음 자리를 돌린다.
#[test]
fn a_machine_that_crashed_goes_on_with_the_tasks_it_took() {
    let mut net = net();
    let steps = Steps::new();
    let run = submit(&net, &sandwich(&steps));
    steps.go("a");
    steps.starts("a x");
    reaches(&net.master, &run, "a=succeeded x=requested b=pending");
    net.leaf.crash();
    steps.go("x");
    steps.stops("x");
    // 닿지 않는 동안의 채우기는 다시 닿을 때까지 되풀이된다.
    tasty_utils::time::sleep(Duration::from_secs(5));
    assert_eq!(steps.order(), "a x");
    net.boot_leaf();
    steps.starts("a x b");
    steps.go("b");
    each_ran_once(&net, &steps, &run);
}

/// 맡은 머신이 네트워크에서 벗으면 멈춘 것을 확인한 뒤 다른 머신에서 모두 다시 돈다.
#[test]
fn the_tasks_of_a_machine_that_left_run_again_on_another() {
    let net = net();
    let steps = Steps::new();
    let run = submit(&net, &sandwich(&steps));
    steps.go("a");
    steps.go("x");
    steps.starts("a x b");
    net.master
        .call("network.labels_set", json!({"labels": [LEAF_ONLY]}));
    net.leaf.call("network.membership_leave", json!({}));
    steps.starts("a x b a b");
    steps.go("b");
    reaches(&net.master, &run, DONE);
    let homes: Vec<String> = steps.started().into_iter().map(|(_, home)| home).collect();
    let master = net.master.data_home().display().to_string();
    assert_eq!(homes[3..], [master.clone(), master]);
    assert_eq!(unconfirmed(&net.master, &placed(&net, &run)).len(), 1);
}

/// 허브가 벗고 꺼진다. 켜져 있으면 쥔 결과를 옛 상위에 올린다. 꺼진 마스터를 켜고, 허브를 빼고 leaf에 직접 연결한다.
fn loses_the_hub(net: &mut Net) {
    let hub_id = device_id(&net.hub);
    net.hub.call("network.membership_leave", json!({}));
    net.hub.quit();
    boot(&mut net.master);
    net.master
        .call("network.exclude_add", json!({"device_id": hub_id}));
    register(
        &net.master,
        net.leaf.ipc_port(),
        &net.leaf.record(),
        "leaf-direct",
    );
    start_runner(&net.master);
    assert_eq!(configure(&net.master, json!({}))["state"], "completed");
}

/// 끝난 결과를 쥔 허브가 벗고 꺼져 결과가 오지 않으면, 맡은 머신에 물어 자리마다의 상태까지 받는다.
#[test]
fn a_result_lost_on_the_way_is_read_with_the_state_of_each_task() {
    let mut net = net();
    let steps = Steps::new();
    let run = submit(
        &net,
        &graph(&[
            steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
            steps.step("b", &["a"], json!({"same_machine_as": "a"})),
            steps.step("c", &["b"], json!({"labels": [LEAF_ONLY]})),
        ]),
    );
    steps.starts("a");
    net.master.crash();
    steps.go("a");
    steps.go("b");
    steps.go("c");
    net.result_reaches_the_hub();
    loses_the_hub(&mut net);
    reaches(&net.master, &run, "a=succeeded b=succeeded c=succeeded");
    // `b`의 출력은 밖의 `c`가 읽는다.
    assert_eq!(steps.input("c"), json!({"b": {"by": "b"}}));
    assert_eq!(steps.order(), "a b c");
    assert_eq!(
        unconfirmed(&net.master, &placed(&net, &run)),
        Vec::<Value>::new()
    );
    boot(&mut net.hub);
    assert!(left(&net.hub) > 0, "the hub still holds the result");
}

/// 사용자가 하나를 취소한 실행의 결과를 쥔 허브가 마스터가 꺼진 동안 벗고 꺼지면, 마스터는 결과를 맡은 머신에서 읽는다.
/// 멈춘 실행으로 보지 않으므로 아무것도 다시 돌지 않는다.
#[test]
fn a_cancelled_task_does_not_run_again_after_the_result_got_lost() {
    let mut net = net();
    let steps = Steps::new();
    let beside = json!({"same_machine_as": "a", "depends_on": ["a"]});
    let run = submit(
        &net,
        &graph(&[
            steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
            steps.step("b", &[], beside.clone()),
            steps.step("c", &[], beside),
        ]),
    );
    steps.go("a");
    eventually("both tasks run", || {
        steps.beat("b") > 0 && steps.beat("c") > 0
    });
    reaches(&net.master, &run, "a=succeeded b=requested c=requested");
    net.master
        .call("agent.workflow_cancel", json!({"run_id": run, "slot": "b"}));
    steps.stops("b");
    net.master.crash();
    steps.go("c");
    net.result_reaches_the_hub();
    loses_the_hub(&mut net);
    reaches(&net.master, &run, "a=succeeded b=cancelled c=succeeded");
    assert_eq!(slots(&net.master, &run)[1]["cancel_cause"], "requested");
    let mut ran = steps.started();
    ran.sort();
    let ids: Vec<&str> = ran.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
    assert_eq!(
        unconfirmed(&net.master, &placed(&net, &run)),
        Vec::<Value>::new()
    );
    boot(&mut net.hub);
    assert!(left(&net.hub) > 0, "the hub still holds the result");
}

/// 도는 중의 상태를 받아 둔 허브가 마스터에 넘기지 못하고 사라졌다. 마스터는 새 길로 맡은 머신에 물어, 끝난 자리를
/// 기다리던 밖의 자리를 시작한다.
#[test]
fn a_state_lost_on_the_way_while_the_tasks_run_is_read_on_their_machine() {
    let mut net = net();
    // 허브가 사라진 뒤에는 밖의 자리를 마스터가 돌린다.
    net.master
        .call("network.labels_set", json!({"labels": [HUB_ONLY]}));
    let steps = Steps::new();
    let run = submit(&net, &sandwich(&steps));
    steps.starts("a");
    reaches(&net.master, &run, "a=requested x=pending b=pending");
    eventually("nothing is on the way", || {
        left(&net.leaf) == 0 && left(&net.hub) == 0
    });
    net.master.crash();
    steps.go("a");
    eventually("only the hub holds the state", || {
        let there = runs(&net.leaf)[0].0.clone();
        states(&net.leaf, &there).starts_with("a=succeeded")
            && left(&net.leaf) == 0
            && left(&net.hub) > 0
    });
    net.hub.crash();
    boot(&mut net.master);
    // 허브는 닿지 않는 채로 목록에 남는다. 목록에서 빼면 그 아래의 실행도 멈춘다.
    register_beside(
        &net.master,
        net.leaf.ipc_port(),
        &net.leaf.record(),
        "leaf-direct",
    );
    start_runner(&net.master);
    assert_eq!(configure(&net.master, json!({}))["state"], "completed");
    reaches(&net.master, &run, "a=succeeded x=requested b=pending");
    steps.starts("a x");
    steps.go("x");
    steps.starts("a x b");
    steps.go("b");
    reaches(&net.master, &run, DONE);
    assert_eq!(
        unconfirmed(&net.master, &placed(&net, &run)),
        Vec::<Value>::new()
    );
}

/// 요청 하나에 다 들지 않는 출력들도 빠짐없이 전한다. 맡은 머신에 닿지 않는 동안 여러 개가 끝났을 때와, 새 회차에
/// 한꺼번에 다시 보낼 때를 본다.
#[test]
fn outputs_too_large_for_one_request_all_arrive() {
    const BYTES: usize = 250 * 1024;
    let limit = usize::try_from(tasty_network_nodes::upward::REPORT_BYTES).expect("a size");
    let count = limit / BYTES + 1;
    let mut net = net();
    let steps = Steps::new();
    let dir = steps.0.path().to_str().expect("utf-8").to_string();
    let beside = json!({"same_machine_as": "a", "depends_on": ["a"]});
    let mut slots = vec![
        steps.step("a", &[], json!({"labels": [LEAF_ONLY]})),
        // 새 회차를 열게 하려고 끝나지 않고 남는다.
        steps.step("c", &[], beside),
    ];
    let waits = "until [ -e \"$0/go.outside\" ]; do sleep 0.1; done";
    let print = format!("printf '\"'; head -c {BYTES} /dev/zero | tr '\\0' x; printf '\"'");
    let reads = "[ $(wc -c) -gt \"$1\" ] && echo read >> \"$0/reads\"";
    let mut expected = "a=succeeded c=requested".to_string();
    for n in 0..count {
        let (outside, inside) = (format!("x{n}"), format!("b{n}"));
        slots.push(json!({"id": outside, "task": {
            "labels": [HUB_ONLY],
            "postprocess": {"timeout_ms": 10000, "command": ["sh", "-c", print]},
            "command": {"kind": "run", "command": ["sh", "-c", waits, dir]}}}));
        // 입력 하나의 상한이 있어 자리마다 출력 하나씩 읽는다.
        slots.push(
            json!({"id": inside, "same_machine_as": "a", "depends_on": ["a"],
            "bindings": {"big": {"from_task": outside}}, "task": {
                "input_schema": {"type": "object", "fields": {"big": {"type": "json"}}},
                "input_mapping": {"stdin": true},
                "command": {"kind": "run",
                    "command": ["sh", "-c", reads, dir, BYTES.to_string()]}}}),
        );
        expected += &format!(" {outside}=succeeded {inside}=succeeded");
    }
    let run = submit(&net, &graph(&slots));
    let read = || {
        let text = std::fs::read_to_string(steps.at("reads")).unwrap_or_default();
        text.lines().count()
    };
    steps.go("a");
    steps.starts("a c");
    net.leaf.crash();
    steps.go("outside");
    eventually("the tasks elsewhere end", || {
        let now = states(&net.master, &run);
        (0..count).all(|n| now.contains(&format!("x{n}=succeeded")))
    });
    assert_eq!(read(), 0);
    net.boot_leaf();
    reaches(&net.master, &run, &expected);
    assert_eq!(read(), count);

    // 맡은 머신이 벗으면 허브가 새 회차를 맡는다.
    let labels = json!({"labels": [HUB_ONLY, LEAF_ONLY]});
    net.hub.call("network.labels_set", labels);
    assert_eq!(configure(&net.master, json!({}))["state"], "completed");
    net.leaf.call("network.membership_leave", json!({}));
    steps.starts("a c a c");
    // 마스터가 보이는 상태는 새 회차의 첫 보고가 오기 전까지 앞 회차의 것이다.
    eventually("the new attempt reads all of them", || read() == 2 * count);
    reaches(&net.master, &run, &expected);
    steps.go("c");
    let ended = expected.replace("c=requested", "c=succeeded");
    reaches(&net.master, &run, &ended);
    assert_eq!(unconfirmed(&net.master, &placed(&net, &run)).len(), 1);
}

/// `b`의 감독만 끝내 종료 코드를 잃게 하고, 아직 도는 `c`가 멈춘 뒤에만 새 회차가 열리는지 본다. 앞 회차의 `b`와
/// `c`가 돌고 있고 그 머신을 껐다 켠 뒤에 부른다.
fn starts_over_after_an_outcome_got_lost(master: &Restartable, steps: &Steps, run: &str) {
    steps.stays_running("b");
    steps.stays_running("c");
    steps.supervisor_dies("b");
    // 결과를 남길 감독이 없어도 명령이 도는 동안은 끝난 것으로 보지 않는다.
    tasty_utils::time::sleep(Duration::from_secs(5));
    steps.stays_running("b");
    assert_eq!(steps.started().len(), 3);
    steps.go("b");
    eventually("all the tasks start again", || steps.started().len() == 6);
    steps.never_overlapped();
    steps.go("c");
    reaches(master, run, "a=succeeded b=succeeded c=succeeded");
    let task = common::task_run_of(|m, p| master.call(m, p), run, "a");
    let run = run.to_string();
    let ended = unconfirmed(master, &Placed { run, task });
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["cause"], "result_lost", "{ended:?}");
    assert_eq!(steps.started().len(), 6);
}

fn two_beside(steps: &Steps, labels: Value) -> Value {
    let beside = json!({"same_machine_as": "a", "depends_on": ["a"]});
    graph(&[
        steps.step("a", &[], labels),
        steps.step("b", &[], beside.clone()),
        steps.step("c", &[], beside),
    ])
}

/// 자리 하나의 결과를 모르게 되면, 이어서 돌던 다른 자리를 멈춘 뒤에 모두 다시 돈다. 두 번 겹쳐 돌지 않는다.
#[test]
fn a_task_whose_outcome_is_lost_does_not_leave_the_others_running_twice() {
    let mut net = net();
    let steps = Steps::new();
    let run = submit(&net, &two_beside(&steps, json!({"labels": [LEAF_ONLY]})));
    steps.go("a");
    reaches(&net.master, &run, "a=succeeded b=requested c=requested");
    eventually("both tasks run", || {
        steps.beat("b") > 0 && steps.beat("c") > 0
    });
    net.leaf.crash();
    net.boot_leaf();
    starts_over_after_an_outcome_got_lost(&net.master, &steps, &run);
}

/// 마스터가 스스로 맡은 것도 같다.
#[test]
fn a_lost_outcome_on_the_master_itself_stops_the_others_too() {
    let mut master = started_master();
    let steps = Steps::new();
    let submitted = master.call(
        "agent.workflow_submit",
        json!({"workflow": two_beside(&steps, json!({}))}),
    );
    let run = submitted["run_id"].as_str().expect("run id").to_string();
    steps.go("a");
    reaches(&master, &run, "a=succeeded b=requested c=requested");
    eventually("both tasks run", || {
        steps.beat("b") > 0 && steps.beat("c") > 0
    });
    restart_master(&mut master);
    starts_over_after_an_outcome_got_lost(&master, &steps, &run);
}
