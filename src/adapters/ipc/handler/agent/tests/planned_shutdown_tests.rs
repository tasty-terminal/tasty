//! 계획한 종료는 기록을 남긴 뒤에 끄고, 표지가 없으면 네트워크로 맡은 workflow만 먼저 멈춘다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_memory::{HOST_OWNER, ListOpts, MemoryValue, PutOpts, Scope};
use tasty_network_runtime::{Below, Channel, HostError, NetworkNodes, Refusal, Target};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_workflow::{JobState, RunState};

use super::host::{Host, ok, plain};
use crate::app::services::planned_shutdown::Recorded;
use crate::app::services::workflows::restart;

const MASTER: &str = "the-master";
const LIMIT: Duration = Duration::from_secs(5);

/// 네트워크 기록을 시험의 폴더에 두는 호스트. 기록은 따로 띄운 스레드가 쓰는데, `IsolatedHome`은 그 스레드에
/// 닿지 않아 실제 데이터 폴더에 쓰게 된다.
pub(super) struct At(pub(super) PathBuf);

impl tasty_network_runtime::Host for At {
    fn device_id(&self) -> Result<String, String> {
        Ok("this-machine".into())
    }

    fn data_home(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }

    fn version(&self) -> String {
        "0.0.0".into()
    }

    fn call(&self, _: &str, _: Value, _: Option<&str>, _: Duration) -> Result<Value, HostError> {
        Err(HostError::NoAnswer("no requests here".into()))
    }
}

pub(super) struct Alone;

impl Below for Alone {
    fn targets(&self) -> Result<Vec<Target>, String> {
        Ok(Vec::new())
    }

    fn open(&self, _: &str) -> Result<Box<dyn Channel>, String> {
        Err("no machines here".into())
    }

    fn this_machine(&self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn list_this_machine(&self) -> Result<(), String> {
        Ok(())
    }
}

/// `home`에 네트워크 기록을 두고 네트워크로 `key`를 맡은 호스트. 러너가 꺼져 있어 요청한 task 실행은 시작하지
/// 않는다.
fn entrusted_with(home: &Path, key: &str) -> Host {
    let dir = home.join_local("network");
    std::fs::create_dir_all(&dir).expect("the network folder");
    let outbox = json!({ "entrusted": { key: MASTER } });
    std::fs::write(dir.join_local("outbox.json"), outbox.to_string()).expect("the outbox");
    let mut host = Host::new();
    host.core.network = NetworkNodes::new(At(home.to_path_buf()), Arc::new(Alone));
    host
}

/// 요청 키가 `key`인 열린 실행 하나. 멱등 기록은 프로세스가 함께 쓰므로 키는 시험마다 다르다. 자리의 task 실행이 요청된 뒤에 돌아온다.
fn open_run(host: &mut Host, key: &str) -> String {
    let workflow = json!({"contract_version": 2, "local": true, "jobs": [
        {"id": "work", "graph": {"tasks": [{"id": "build", "task": plain()}]}}]});
    let made = host.send(
        &CallerContext::local(),
        "agent.workflow_submit",
        json!({ "workflow": workflow }),
        Some(key),
    );
    let run_id = ok(made)["run_id"].as_str().expect("a run").to_string();
    host.requested(&run_id, "build");
    run_id
}

fn recorded(answer: &Receiver<Result<Recorded, Refusal>>) -> Result<Recorded, Refusal> {
    answer
        .recv_timeout(Duration::from_secs(30))
        .expect("the outcome of the record")
}

fn told(resume: bool, stopping: usize) -> Result<Recorded, Refusal> {
    Ok(Recorded { resume, stopping })
}

fn until_due(host: &Host) {
    host.until(|host| host.core.planned_shutdown.due().then_some(()));
}

fn record(home: &Path) -> Value {
    let text = std::fs::read_to_string(home.join_local("network/shutdown.json"));
    serde_json::from_str(&text.expect("the record")).expect("JSON")
}

#[test]
fn without_the_flag_only_the_entrusted_workflow_is_stopped() {
    let home = tempfile::tempdir().expect("a data home");
    let mut host = entrusted_with(home.path(), "stopped-given");
    let (given, local) = (
        open_run(&mut host, "stopped-given"),
        open_run(&mut host, "stopped-own"),
    );

    let answer = host.core.plan_shutdown(false).expect("started");
    assert_eq!(recorded(&answer), told(false, 1));
    until_due(&host);

    let stopped = host.run(&given);
    assert_eq!(stopped.state, RunState::Finished);
    assert_eq!(stopped.jobs[0].state, JobState::Cancelled);
    assert_eq!(host.run(&local).state, RunState::Open);
    let record = record(home.path());
    assert_eq!(record["resume"], false);
    assert_eq!(record["entrusted"], json!({ "stopped-given": MASTER }));
    assert!(host.core.planned_shutdown.left_of(LIMIT) < LIMIT);

    // 끄는 것이 정해진 뒤에는 다시 받지 않는다.
    let again = host.core.plan_shutdown(true).expect_err("already leaving");
    assert_eq!(again.reason, "shutting_down");
}

#[test]
fn with_the_flag_the_entrusted_workflow_is_left_open() {
    let home = tempfile::tempdir().expect("a data home");
    let mut host = entrusted_with(home.path(), "left-given");
    let given = open_run(&mut host, "left-given");

    let answer = host.core.plan_shutdown(true).expect("started");
    assert_eq!(recorded(&answer), told(true, 0));
    until_due(&host);

    assert_eq!(host.run(&given).state, RunState::Open);
    let record = record(home.path());
    assert_eq!(record["resume"], true);
    assert_eq!(record["entrusted"], json!({ "left-given": MASTER }));
}

/// 기록하지 못하면 끄지도 멈추지도 않는다. 고친 뒤에는 다시 명령할 수 있다.
#[test]
fn a_record_that_cannot_be_saved_leaves_everything_running() {
    let home = tempfile::tempdir().expect("a data home");
    let mut host = entrusted_with(home.path(), "unsaved-given");
    let given = open_run(&mut host, "unsaved-given");
    let in_the_way = home.path().join_local("network/shutdown.json");
    std::fs::create_dir(&in_the_way).expect("a folder in the way");

    let answer = host.core.plan_shutdown(false).expect("started");
    let refused = recorded(&answer).expect_err("not saved");
    assert_eq!(refused.reason, "shutdown_unsaved");
    assert!(!host.core.planned_shutdown.due());
    assert_eq!(host.run(&given).state, RunState::Open);

    std::fs::remove_dir(&in_the_way).expect("cleared");
    let answer = host.core.plan_shutdown(false).expect("started again");
    assert_eq!(recorded(&answer), told(false, 1));
    until_due(&host);
}

#[test]
fn the_flag_must_be_a_boolean() {
    let mut host = Host::new();
    let (code, _) = host.refused("network.shutdown", json!({ "resume": "yes" }));
    assert_eq!(code, -32602);
}

/// 앞 종료의 표지 없는 기록이 아직 남아 있으면 이어서 할 수 없고, 답도 저장된 대로다.
#[test]
fn the_answer_says_what_was_recorded() {
    let home = tempfile::tempdir().expect("a data home");
    let host = entrusted_with(home.path(), "twice-given");
    leave_a_record(home.path(), &["twice-given"]);
    let answer = host.core.plan_shutdown(true).expect("started");
    assert_eq!(recorded(&answer), told(false, 1));
    until_due(&host);
    assert_eq!(record(home.path())["resume"], false);
}

/// 앞 프로세스가 표지 없이 끄며 남긴 기록.
fn leave_a_record(home: &Path, keys: &[&str]) {
    let entrusted: serde_json::Map<_, _> = keys
        .iter()
        .map(|key| ((*key).to_string(), json!(MASTER)))
        .collect();
    let left = json!({"resume": false, "at_ms": 1, "entrusted": entrusted, "expected": {}});
    let file = home.join_local("network/shutdown.json");
    std::fs::write(file, left.to_string()).expect("the record");
}

/// 그 실행의 기록을 해석할 수 없게 만든다. 요청 키는 읽힌다.
fn damage(host: &Host, run_id: &str, key: &str) {
    let mut memory = host.memory.lock().expect("memory");
    let all = memory.list(&Scope::Global, &ListOpts::default());
    let mut names = all.expect("list").into_iter().map(|entry| entry.key);
    let name = names
        .find(|name| name.starts_with("tasty.workflow") && name.ends_with(run_id))
        .expect("the record of the run");
    let value = MemoryValue::Json(json!({"record_format": "other", "request_key": key}));
    memory
        .put(
            HOST_OWNER,
            &Scope::Global,
            &name,
            &value,
            &PutOpts::default(),
        )
        .expect("put");
}

/// 해석하지 못하는 실행 기록 하나가 다른 실행의 판정과 멈춤을 막지 않는다. 다시 켜졌을 때와 네트워크에서 벗었을 때
/// 모두 그렇다.
#[test]
fn an_unreadable_run_does_not_keep_the_others_from_being_stopped() {
    for member in [true, false] {
        let home = tempfile::tempdir().expect("a data home");
        let broken = format!("a-broken-{member}");
        let sound = format!("b-sound-{member}");
        let mut host = entrusted_with(home.path(), &broken);
        let outbox = json!({ "entrusted": { &broken: MASTER, &sound: MASTER } });
        let dir = home.path().join_local("network");
        std::fs::write(dir.join_local("outbox.json"), outbox.to_string()).expect("the outbox");
        if member {
            let own = json!({"master": MASTER, "parent": MASTER, "depth": 1, "config_id": "c",
                "below": []});
            std::fs::write(dir.join_local("membership.json"), own.to_string()).expect("written");
            leave_a_record(home.path(), &[&broken, &sound]);
        }
        host.core.network = NetworkNodes::new(At(home.path().to_path_buf()), Arc::new(Alone));
        let damaged = open_run(&mut host, &broken);
        let run = open_run(&mut host, &sound);
        damage(&host, &damaged, &broken);

        restart::start(&host.core);
        let verdicts = || {
            let text = std::fs::read_to_string(dir.join_local("outbox.json")).ok()?;
            let outbox: Value = serde_json::from_str(&text).ok()?;
            Some(outbox["verdicts"].clone())
        };
        host.until(|_| {
            let verdicts = verdicts()?;
            (verdicts[&sound]["seq"].is_u64() && verdicts[&broken].is_null()).then_some(())
        });
        assert_eq!(host.run(&run).jobs[0].state, JobState::Cancelled);
    }
}
