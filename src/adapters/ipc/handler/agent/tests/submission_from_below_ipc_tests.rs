//! 아래에서 올라온 제출을 마스터가 실행으로 만드는 길. 실제 멱등 처리와 저장소를 거친다.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{MemoryStorage, MemoryStore};
use tasty_network_nodes::handed::{LOCAL_RUN_KIND, LocalRunRecord};
use tasty_network_nodes::submit::{SUBMISSION_KIND, Stand, Submission};
use tasty_network_runtime::{Below, Channel, HostError, NetworkNodes, Target};
use tasty_settings::{NetworkRole, NetworkSettings};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_workflow::TaskRuns as _;

use super::host::{Host, ok, refused};
use crate::adapters::test::submissions::FakeSubmissions;
use crate::app::services::workflows::records::{LocalRuns, finished};
use crate::app::services::workflows::submission::Submitter;

const SUBMIT: &str = "agent.workflow_submit";

fn host_with(faults: Arc<Faults>) -> (Host, Arc<FakeSubmissions>) {
    let mut host = Host::with(Arc::new(Mutex::new(FaultyStore::new(faults))));
    let submissions = Arc::new(FakeSubmissions::default());
    submissions.stands(Ok(Stand::Master));
    host.core.submissions = submissions.clone();
    (host, submissions)
}

fn host() -> (Host, Arc<FakeSubmissions>) {
    host_with(Arc::default())
}

fn echo(text: &str) -> Value {
    json!({"command": {"kind": "run", "command": ["echo", text]}})
}

fn submission(key: &str, task: Value) -> Submission {
    Submission {
        key: key.into(),
        workflow: json!({"contract_version": 2, "name": "one", "jobs": [
            {"id": "main", "graph": {"tasks": [{"id": "a", "task": task}]}}]}),
        inputs: Value::Null,
    }
}

fn runs(host: &mut Host) -> Vec<Value> {
    let listed = host.ok("agent.workflow_list", json!({}));
    listed["workflows"].as_array().expect("runs").clone()
}

struct Asked {
    method: String,
    params: Value,
    key: Option<String>,
    answer: Sender<JsonRpcResponse>,
}

/// 마스터의 네트워크 서비스가 자기 프로그램에 넣는 요청을 시험 스레드로 넘긴다.
struct Program {
    home: PathBuf,
    asked: Mutex<Sender<Asked>>,
}

impl tasty_network_runtime::Host for Program {
    fn device_id(&self) -> Result<String, String> {
        Ok("m".into())
    }

    fn data_home(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn version(&self) -> String {
        "0".into()
    }

    fn call(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
        wait: Duration,
    ) -> Result<Value, HostError> {
        let gone = || HostError::NoAnswer("the test ended".into());
        let (answer, answered) = channel();
        let asked = Asked {
            method: method.into(),
            params,
            key: key.map(str::to_string),
            answer,
        };
        let sent = self.asked.lock().unwrap().send(asked);
        sent.map_err(|_| gone())?;
        let response = answered.recv_timeout(wait).map_err(|_| gone())?;
        match response.error {
            Some(error) => Err(HostError::Answered(json!(error))),
            None => Ok(response.result.unwrap_or_default()),
        }
    }
}

struct NoMachines;

impl Below for NoMachines {
    fn targets(&self) -> Result<Vec<Target>, String> {
        Ok(Vec::new())
    }

    fn open(&self, _: &str) -> Result<Box<dyn Channel>, String> {
        Err("no machine".into())
    }

    fn this_machine(&self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn list_this_machine(&self) -> Result<(), String> {
        Ok(())
    }
}

fn inbox(home: &Path) -> Value {
    let text = std::fs::read_to_string(home.join_local("network").join_local("inbox.json"));
    serde_json::from_str(&text.expect("the inbox")).expect("an inbox")
}

fn taken_by_a_master(host: &mut Host, one: &Submission) -> (Value, Vec<JsonRpcResponse>) {
    handled_by_a_master(host, SUBMISSION_KIND, &json!(one))
}

/// 종류가 `kind` 인 항목을 받아 저장해 둔 마스터를 켜고, 처리를 마칠 때까지 그 요청에 답한다. 처리한 내용과 제출에
/// 한 답이다.
fn handled_by_a_master(host: &mut Host, kind: &str, body: &Value) -> (Value, Vec<JsonRpcResponse>) {
    let home = tempfile::tempdir().expect("a folder");
    let folder = home.path().join_local("network");
    std::fs::create_dir(&folder).expect("a folder");
    let item = json!({"origin": "l", "seq": 1, "slot": 1, "kind": kind, "body": body});
    std::fs::write(
        folder.join_local("inbox.json"),
        json!({ "waiting": [item] }).to_string(),
    )
    .expect("written");

    let (asked, requests): (_, Receiver<Asked>) = channel();
    let program = Program {
        home: home.path().to_path_buf(),
        asked: Mutex::new(asked),
    };
    let master = NetworkNodes::new(program, Arc::new(NoMachines));
    master.set_run_records(Arc::new(LocalRuns {
        own: host.core.workflows.clone(),
        submitter: Submitter::new(&host.core),
    }));
    master.apply(&NetworkSettings {
        role: NetworkRole::Master,
        poll_interval_ms: 100,
        ..Default::default()
    });
    master.start_polling();

    let mut answers = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(one) = requests.recv_timeout(Duration::from_millis(50)) {
            let caller = CallerContext::local();
            let answer = host.send(&caller, &one.method, one.params, one.key.as_deref());
            if one.method == SUBMIT {
                answers.push(answer.clone());
            }
            // 기다리는 쪽이 먼저 떠났으면 다음 주기에 다시 묻는다.
            let _left = one.answer.send(answer).is_err();
        }
        let handled = &inbox(home.path())["handled"][0]["body"];
        if !handled.is_null() {
            return (handled.clone(), answers);
        }
    }
    panic!("the submission is still waiting after {answers:?}");
}

/// 실행을 만들며 저장소를 읽는 첫 요청이 실패한다. 그 답을 보관했다가 되풀이하면 저장소가 나아도 실행되지 않는다.
#[test]
fn a_submission_that_met_a_failing_store_becomes_a_run_in_the_next_turn() {
    let faults = Arc::new(Faults::default().reading("tasty.workflow.run."));
    let (mut host, _) = host_with(faults.clone());
    Faults::arm(&faults.key_reads, 1);
    let (taken, answers) = taken_by_a_master(&mut host, &submission("store-failed", echo("a")));

    let failed = answers[0].error.as_ref().expect("the store failed");
    assert_eq!(failed.code, -32603);
    assert_eq!(answers.len(), 2);
    let made = runs(&mut host);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["request_key"], "store-failed");
    assert_eq!(
        answers[1].result,
        Some(json!({"run_id": made[0]["run_id"]}))
    );
    assert_eq!(taken["run_id"], made[0]["run_id"]);
}

#[test]
fn a_submission_from_below_is_not_handed_on_when_the_role_changed() {
    let (mut host, submissions) = host();
    let asked = submission("role-changed", echo("a")).as_request();
    for stand in [Stand::Member, Stand::Alone] {
        submissions.stands(Ok(stand));
        let (code, _) = refused(host.call(SUBMIT, asked.clone()));
        assert_eq!(code, -32603, "{stand:?}");
    }
    assert!(submissions.items().is_empty());
    assert!(runs(&mut host).is_empty());

    submissions.stands(Ok(Stand::Master));
    let made = ok(host.call(SUBMIT, asked.clone()));
    // 이미 된 실행은 역할과 관계없이 찾는다.
    submissions.stands(Ok(Stand::Member));
    assert_eq!(ok(host.call(SUBMIT, asked)), made);
    assert_eq!(runs(&mut host).len(), 1);
}

#[test]
fn the_same_key_finds_the_run_only_of_the_same_submission() {
    let (mut host, _) = host();
    // 마스터에 직접 낸 정의는 저장된 task 를 id 로 가리켜도 된다.
    let stored = host.core.workflows.tasks.save(&echo("a")).expect("a task");
    let direct = submission("shared-key", json!(stored));
    let params = json!({ "workflow": direct.workflow });
    let caller = CallerContext::local();
    let made = ok(host.send(&caller, SUBMIT, params, Some("shared-key")));

    let same = submission("shared-key", echo("a"));
    let (taken, _) = taken_by_a_master(&mut host, &same);
    assert_eq!(taken["run_id"], made["run_id"]);

    let mut inputs = same.clone();
    inputs.inputs = json!({"n": 1});
    for other in [submission("shared-key", echo("b")), inputs] {
        let (taken, _) = taken_by_a_master(&mut host, &other);
        let why = taken["refused"].as_str().expect("a reason");
        assert!(why.contains("'shared-key' was already used"), "{why}");
        assert!(
            why.contains(made["run_id"].as_str().expect("a run")),
            "{why}"
        );
    }
    assert_eq!(runs(&mut host).len(), 1);
}

/// 기록을 실행으로 저장한 뒤 항목을 처리한 것으로 적기 전에 꺼지면, 켠 뒤 같은 항목을 다시 처리한다.
#[test]
fn the_record_of_a_local_run_handled_again_after_a_restart_is_one_run() {
    let one = submission("moved-record", echo("a"));
    let run = {
        let (mut leaf, submissions) = host();
        submissions.entrust(&one.key);
        let params = json!({ "workflow": one.workflow });
        let made = ok(leaf.send(&CallerContext::local(), SUBMIT, params, Some(&one.key)));
        let run_id = made["run_id"].as_str().expect("a run").to_string();
        leaf.requested(&run_id, "a");
        leaf.ok(
            "agent.workflow_cancel",
            json!({"run_id": run_id, "slot": "a"}),
        );
        leaf.finished(&run_id);
        let own = leaf.core.workflows.clone();
        let read = std::thread::spawn(move || finished(&own, &run_id));
        read.join().expect("the thread").expect("the record")
    };
    let record = json!(LocalRunRecord {
        submission: one,
        recorded_at_ms: 7,
        run,
    });

    let store = MemoryStore::open_in_memory().expect("store");
    let memory: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(store));
    let handled = || {
        let mut master = Host::with(memory.clone());
        let (taken, _) = handled_by_a_master(&mut master, LOCAL_RUN_KIND, &record);
        (taken["run_id"].clone(), runs(&mut master))
    };
    let (first, kept) = handled();
    assert_eq!((&first, kept.len()), (&kept[0]["run_id"], 1));
    let (again, kept) = handled();
    assert_eq!((again, kept.len()), (first, 1));
}

/// 실행이 저장되기 전에는 키로 찾아도 나오지 않는다.
#[test]
fn a_submission_waits_while_the_same_key_is_being_decided() {
    let (mut host, _) = host();
    let asked = submission("deciding", echo("a")).as_request();
    let submitting = host.core.workflows.submitting.clone();
    assert!(submitting.begin("deciding"));
    let (code, _) = refused(host.call(SUBMIT, asked.clone()));
    assert_eq!(code, -32603);
    assert!(runs(&mut host).is_empty());
    submitting.end("deciding");
    ok(host.call(SUBMIT, asked));
    assert_eq!(runs(&mut host).len(), 1);
}

#[test]
fn the_key_of_a_submission_from_below_is_a_name() {
    let (mut host, _) = host();
    for key in [json!(""), json!(true), Value::Null] {
        let mut asked = submission("k", echo("a")).as_request();
        asked["from_below"] = key;
        assert_eq!(refused(host.call(SUBMIT, asked)).0, -32602);
    }
    assert!(runs(&mut host).is_empty());
}
