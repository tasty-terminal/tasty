//! 네트워크로 넘긴 제출을 손으로 로컬 실행으로 바꾼 뒤. 실제 네트워크 목록과 엔진, 저장소를 거친다.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tasty_agent::TaskState;
use tasty_agent::task::contract::FailureCode;
use tasty_ipc::caller::CallerContext;
use tasty_memory::MemoryStore;
use tasty_network_nodes::results::WorkflowReports;
use tasty_network_runtime::{NetworkNodes, Refusal};
use tasty_workflow::{Error, Prepared};
use tasty_workflow_runtime::{Submission, WorkflowService};

use super::host::{Host, WS};
use super::left_network_tests::{Alone, At};
use crate::app::services::workflows::records::{LocalRuns, finished};
use crate::app::services::workflows::submission::{Origin, Outcome, Submitter};
use crate::app::services::workflows::wait_engine;

/// 네트워크 밖의 머신. 러너는 꺼져 있다.
struct Leaf {
    host: Host,
    network: NetworkNodes,
    submitter: Submitter,
    _home: tempfile::TempDir,
}

/// 엔진과 저장소를 기다리는 일은 따로 띄운 스레드가 한다.
fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(work).join().expect("the thread")
}

fn leaf() -> Leaf {
    let home = tempfile::tempdir().expect("a data home");
    let network = NetworkNodes::new(At(home.path().to_path_buf()), Arc::new(Alone));
    let store = MemoryStore::open_in_memory().expect("store");
    let host = Host::handing_to(Arc::new(Mutex::new(store)), Arc::new(network.clone()));
    host.until(|_| network.known_device_id());
    let own = host.core.workflows.clone();
    let memory = host.core.memory_access().clone();
    let submitter = Submitter::with(own.clone(), memory, Arc::new(network.clone()));
    network.set_run_records(Arc::new(LocalRuns {
        own,
        submitter: submitter.clone(),
    }));
    Leaf {
        host,
        network,
        submitter,
        _home: home,
    }
}

fn workflow(mut task: Value, text: &str) -> Value {
    task["command"] = json!({"kind": "run", "command": ["echo", text]});
    json!({"contract_version": 2, "name": "one", "jobs": [
        {"id": "main", "graph": {"tasks": [{"id": "a", "task": task}]}}]})
}

impl Leaf {
    fn submit(&self, key: &str, workflow: &Value) -> Result<Outcome, Error> {
        let (submitter, workflow) = (self.submitter.clone(), workflow.clone());
        let origin = Origin {
            request_key: Some(key.into()),
            ..Origin::default()
        };
        aside(move || submitter.submit(&workflow, &Value::Null, origin))
    }

    fn handed_over(&self, key: &str, workflow: &Value) -> u64 {
        match self.submit(key, workflow) {
            Ok(Outcome::HandedOver(handed)) => handed.handed_over.seq,
            Err(error) => panic!("{error}"),
            _ => panic!("not handed over"),
        }
    }

    fn started(&self, key: &str, workflow: &Value) -> String {
        match self.submit(key, workflow) {
            Ok(Outcome::Started(started)) => started.run_id,
            Err(error) => panic!("{error}"),
            _ => panic!("no run"),
        }
    }

    /// 다시 해도 같은 거절의 까닭.
    fn refused(&self, key: &str, workflow: &Value) -> String {
        match self.submit(key, workflow) {
            Err(error @ Error::Definition(_)) => error.to_string(),
            Err(error) => panic!("{error}"),
            Ok(_) => panic!("accepted"),
        }
    }

    fn run_here(&self, seq: u64) -> Result<Value, Refusal> {
        let network = self.network.clone();
        aside(move || network.run_here(None, seq))
    }

    fn runs(&mut self) -> Value {
        self.host.ok("agent.workflow_list", json!({}))["total"].clone()
    }
}

#[test]
fn a_submission_run_here_and_submitted_again_is_answered_with_its_run() {
    let mut leaf = leaf();
    let (one, other) = (workflow(json!({}), "a"), workflow(json!({}), "b"));
    let seq = leaf.handed_over("k", &one);
    let taken = leaf.run_here(seq).expect("a local run");
    let run = taken["local"]["run_id"]
        .as_str()
        .expect("a run")
        .to_string();

    assert_eq!(leaf.started("k", &one), run);
    let why = leaf.refused("k", &other);
    assert!(why.contains("a different submission"), "{why}");
    assert_eq!(leaf.runs(), 1);
    let pending = leaf.network.pending().expect("the list");
    assert_eq!(pending["items"], json!([]));

    // `local` workflow는 같은 키를 써도 낼 때마다 실행이 생긴다.
    let mut own = one.clone();
    own["local"] = json!(true);
    let first = leaf.started("k", &own);
    assert!(first != run && leaf.started("k", &own) != first);
    assert_eq!(leaf.runs(), 3);

    // 기록을 넣어 정의를 지운 뒤에도 같다.
    leaf.host.requested(&run, "a");
    let slot = json!({"run_id": run, "slot": "a"});
    leaf.host.ok("agent.workflow_cancel", slot);
    leaf.host.finished(&run);
    let (own, id) = (leaf.host.core.workflows.clone(), run.clone());
    let record = aside(move || finished(&own, &id)).expect("the record");
    leaf.network.record_local_run(&run, record).expect("listed");
    assert_eq!(leaf.started("k", &one), run);
    leaf.refused("k", &other);
    assert_eq!(leaf.runs(), 3);
}

/// 멱등 키로 보관한 답은 로컬 실행으로 바꾸기 전의 것이다.
#[test]
fn an_answer_kept_for_the_key_does_not_hide_the_run_made_here() {
    let mut leaf = leaf();
    let key = "kept-answer-of-a-run-made-here";
    let params = json!({"workflow": workflow(json!({}), "a"), "durability": "best_effort"});
    let submit = |leaf: &mut Leaf| {
        let caller = CallerContext::local();
        let method = "agent.workflow_submit";
        let answer = leaf.host.send(&caller, method, params.clone(), Some(key));
        let replayed = answer.idempotent_replay;
        (answer.result.expect("accepted"), replayed)
    };
    let (handed, _) = submit(&mut leaf);
    let seq = handed["handed_over"]["seq"].as_u64().expect("handed over");
    assert_eq!(submit(&mut leaf), (handed, true));

    let taken = leaf.run_here(seq).expect("a local run");
    let (made, replayed) = submit(&mut leaf);
    assert_eq!(made["run_id"], taken["local"]["run_id"]);
    assert!(made["run_id"].is_string() && !replayed);
    // 실행으로 답한 것은 다시 보관해 돌려준다.
    assert_eq!(submit(&mut leaf), (made, true));
    assert_eq!(leaf.runs(), 1);
}

/// 접수를 정하다 꺼지면 자원을 받지 못하고 끝난 실행이 남는다. 뒤에 다른 자리가 있어도 같다.
#[test]
fn a_run_left_by_an_interrupted_admission_does_not_block_the_next_try() {
    let trying = json!({"metadata": {"workflow_admission": "try"}});
    let one = workflow(trying, "a");
    let mut two = one.clone();
    let tasks = two.pointer_mut("/jobs/0/graph/tasks").expect("tasks");
    let next = json!({"id": "next", "depends_on": ["a"], "task": {"command": {"kind": "run", "command": ["true"]}}});
    tasks.as_array_mut().expect("a list").push(next);
    for one in [one, two] {
        the_next_try_is_decided_anew(&one);
    }
}

fn the_next_try_is_decided_anew(one: &Value) {
    let mut leaf = leaf();
    let seq = leaf.handed_over("k", one);

    let own = leaf.host.core.workflows.clone();
    let prepared = Prepared::read(one, &Value::Null, &own.tasks).expect("a definition");
    let left = WorkflowService::new_run_id();
    let interrupted = Submission {
        run_id: left.clone(),
        prepared,
        request_key: Some("k".into()),
        request_digest: None,
        created_by_surface: None,
        answering: Default::default(),
        local: true,
    };
    aside(move || wait_engine(|done| own.engine.submit(interrupted, done))).expect("stored");
    let task_run = leaf.host.requested(&left, "a");
    let taken = leaf.run_here(seq).expect("a local run");
    assert_eq!(taken["local"]["run_id"], left.as_str());
    let running = |leaf: &Leaf| WorkflowReports::entrusted(&leaf.network).expect("the list");
    assert_eq!(running(&leaf), ["k"]);

    leaf.host.start(&task_run);
    let error = FailureCode::AdmissionBusy.message("no free element");
    let failed = TaskState::Failed { error };
    leaf.host
        .store(|store| store.set_state(WS, &task_run, failed, 2))
        .expect("failed");
    leaf.host.finished(&left);
    leaf.network.not_taken("k", &left).expect("written");
    assert!(running(&leaf).is_empty());
    // 다시 낸 제출은 명령을 대신하지 않는다.
    let why = leaf.refused("k", one);
    assert!(why.contains("run-local"), "{why}");
    assert_eq!(leaf.runs(), 1);

    // 다시 해 본다. 러너가 꺼져 있어 새 실행도 받지 못하고 거둔다.
    let refused = leaf.run_here(seq).expect_err("not admitted again");
    assert_eq!(refused.reason, "local_run_refused");
    assert!(
        refused.message.contains("runner of this host is off"),
        "{refused:?}"
    );
    assert_eq!(leaf.runs(), 0);
}
