//! 네트워크에서 벗은 뒤 다시 켜진 호스트는 거기서 맡은 workflow를 멈춘다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_memory::{HOST_OWNER, ListOpts, MemoryValue, PutOpts, Scope};
use tasty_network_runtime::{Below, Channel, HostError, NetworkNodes, Target};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_workflow::JobState;

use super::host::{Host, ok, plain};
use crate::app::services::workflows::restart;

const MASTER: &str = "the-master";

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

/// `home`에 네트워크 기록을 두고 네트워크로 `keys`를 맡은 호스트. 러너가 꺼져 있어 요청한 task 실행은 시작하지
/// 않는다.
fn entrusted_with(home: &Path, keys: &[&str]) -> Host {
    let dir = home.join_local("network");
    std::fs::create_dir_all(&dir).expect("the network folder");
    let entrusted: serde_json::Map<_, _> = keys
        .iter()
        .map(|key| ((*key).to_string(), json!(MASTER)))
        .collect();
    let outbox = json!({ "entrusted": entrusted });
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

/// 그 실행의 기록을 해석할 수 없게 만든다. 요청 키는 읽힌다.
pub(super) fn damage(host: &Host, run_id: &str, key: &str) {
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

/// 해석하지 못하는 실행 기록 하나가 다른 실행의 멈춤을 막지 않는다.
#[test]
fn an_unreadable_run_does_not_keep_the_others_from_being_stopped() {
    let home = tempfile::tempdir().expect("a data home");
    let (broken, sound) = ("a-broken", "b-sound");
    // 소속 정보가 없으므로 앞 프로세스가 벗은 네트워크의 것이다.
    let mut host = entrusted_with(home.path(), &[broken, sound]);
    let damaged = open_run(&mut host, broken);
    let run = open_run(&mut host, sound);
    damage(&host, &damaged, broken);

    restart::start(&host.core);
    let verdicts = || {
        let file = home.path().join_local("network/outbox.json");
        let outbox: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        Some(outbox["verdicts"].clone())
    };
    host.until(|_| {
        let verdicts = verdicts()?;
        (verdicts[sound]["seq"].is_u64() && verdicts[broken].is_null()).then_some(())
    });
    assert_eq!(host.run(&run).jobs[0].state, JobState::Cancelled);
}
