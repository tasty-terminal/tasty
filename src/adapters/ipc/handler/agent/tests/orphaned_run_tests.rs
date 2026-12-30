//! 마스터가 자기에게 맡긴 실행은, 맡긴 task 실행이 사라지면 닫힌다.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use tasty_agent::task::placed::RUN_METHOD;
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
use tasty_network_runtime::NetworkNodes;
use tasty_settings::{NetworkRole, NetworkSettings};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_workflow::{CancelCause, Error, Prepared, RunState, SlotState};
use tasty_workflow_runtime::{Submission, WorkflowService};

use super::host::{Host, plain};
use super::left_network_tests::{Alone, At, damage};
use crate::app::services::workflows::entrusted::Entrusted;
use crate::app::services::workflows::orphans::Orphans;
use crate::app::services::workflows::wait_engine;

/// 모든 실행이 충분히 오래된 때.
const LATER: u64 = u64::MAX;

/// `home` 에 네트워크 기록을 두는 호스트. `others` 는 다른 마스터에게서 맡은 키다.
fn host(home: &Path, role: NetworkRole, others: &[&str]) -> Host {
    let dir = home.join_local("network");
    std::fs::create_dir_all(&dir).expect("the network folder");
    let entrusted: serde_json::Map<_, _> = others
        .iter()
        .map(|key| ((*key).to_string(), json!("another-master")))
        .collect();
    let outbox = json!({ "entrusted": entrusted });
    std::fs::write(dir.join_local("outbox.json"), outbox.to_string()).expect("the outbox");
    let mut host = Host::new();
    host.core.network = NetworkNodes::new(At(home.to_path_buf()), Arc::new(Alone));
    host.core.network.apply(&NetworkSettings {
        role,
        ..Default::default()
    });
    // 네트워크 기록은 따로 띄운 스레드가 읽는다.
    host.until(|host| host.core.network.known_device_id());
    host.until(|host| host.core.network.entrusted_by_another("any").ok());
    host
}

/// 밖의 `merged` 를 기다리는 `release` 만 남은 실행. 같은 키로 여러 번 만들 수 있다.
fn piece(host: &Host, key: &str) -> String {
    let own = &host.core.workflows;
    let definition = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "merged", "given": {"output": {"type": "json"}}},
        {"id": "release", "task": plain(), "depends_on": ["merged"]}]}}]});
    let submission = Submission {
        run_id: WorkflowService::new_run_id(),
        prepared: Prepared::entrusted(&definition, &Value::Null, &own.tasks).expect("a piece"),
        request_key: Some(key.to_string()),
        request_digest: None,
        created_by_surface: None,
        answering: Default::default(),
        local: true,
    };
    let submitted = wait_engine(|done| own.engine.submit(submission, done));
    submitted.expect("a run").run_id
}

/// task 실행 `task_run` 이 키 `key` 의 결과를 기다린다고 적힌 handle.
fn awaits(host: &Host, task_run: &str, key: &str) {
    let handle = json!({"data": {"poll_method": RUN_METHOD}, "placed": {"state": "running",
        "machine": "m", "device_id": "this-machine", "request_key": key, "accepted": true}});
    let name = format!("tasty.agent.handle.{task_run}");
    let mut memory = host.memory.lock().expect("memory");
    let (value, opts) = (MemoryValue::Json(handle), PutOpts::default());
    memory
        .put(HOST_OWNER, &Scope::Global, &name, &value, &opts)
        .expect("the handle");
}

fn close(host: &Host, now_ms: u64) {
    let core = &host.core;
    let (own, tasks) = (core.workflows.clone(), core.tasks.clone());
    Orphans::new(own, tasks, core.network.clone()).close(now_ms);
}

fn state(host: &Host, run_id: &str) -> RunState {
    host.run(run_id).state
}

#[test]
fn a_run_whose_task_is_gone_is_closed_and_one_still_awaited_goes_on() {
    let home = tempfile::tempdir().expect("a data home");
    let foreign = "placed:tr-other#1:ab";
    let host = host(home.path(), NetworkRole::Master, &[foreign]);
    // 같은 키의 실행이 둘이면 둘 다 닫는다.
    let gone = ["placed:tr-gone#1:ab", "placed:tr-gone#1:ab"].map(|key| piece(&host, key));
    // 새 회차가 다른 키로 맡겼다.
    awaits(&host, "tr-again", "placed:tr-again#2:cd");
    let earlier = piece(&host, "placed:tr-again#1:ab");
    let kept = [
        "placed:tr-again#2:cd",
        foreign,
        "placed:not-a-key",
        "something-else",
    ]
    .map(|key| piece(&host, key));

    // 방금 만든 실행은 아직 보지 않는다.
    close(&host, host.run(&gone[0]).created_at);
    assert_eq!(state(&host, &gone[0]), RunState::Open);

    close(&host, LATER);
    for run_id in gone.iter().chain([&earlier]) {
        assert_eq!(state(&host, run_id), RunState::Finished, "{run_id}");
        let release = host.slot(run_id, "release");
        assert_eq!(release.state, SlotState::Cancelled);
        assert_eq!(release.cancel_cause, Some(CancelCause::Stopped));
    }
    for run_id in &kept {
        assert_eq!(state(&host, run_id), RunState::Open, "{run_id}");
    }
}

#[test]
fn a_machine_that_is_not_the_master_closes_nothing() {
    let home = tempfile::tempdir().expect("a data home");
    let host = host(home.path(), NetworkRole::Leaf, &[]);
    let run_id = piece(&host, "placed:tr-gone#1:ab");
    close(&host, LATER);
    assert_eq!(state(&host, &run_id), RunState::Open);
}

/// 요청 키로 멈추면 그 키의 실행이 모두 멈추고, 하나라도 남았으면 멈춘 것이 아니다.
#[test]
fn every_run_of_a_key_is_stopped_by_the_key() {
    use crate::app::services::workflows::entrusted::End;

    let host = Host::new();
    let runs = ["shared", "shared"].map(|key| piece(&host, key));
    let entrusted = Entrusted::new(host.core.workflows.clone());
    let stop = |run_id: &str| {
        let engine = &host.core.workflows.engine;
        let id = run_id.to_string();
        wait_engine(|done| engine.cancel_run(id, CancelCause::Stopped, done)).expect("cancelled");
    };
    stop(&runs[1]);
    assert_eq!(entrusted.end_of("shared"), Ok(End::Open));
    assert_eq!(entrusted.cancel("shared"), Ok(()));
    assert_eq!(entrusted.end_of("shared"), Ok(End::Settled));
    assert_eq!(state(&host, &runs[0]), RunState::Finished);
    assert_eq!(entrusted.cancel("shared"), Ok(()));
}

/// 같은 키의 기록 하나를 읽지 못하면, 읽은 실행은 멈추되 그 키가 모두 멈췄다고 하지 않는다.
#[test]
fn a_run_beside_an_unreadable_one_is_stopped_and_the_key_stays_unknown() {
    use crate::app::services::workflows::entrusted::End;

    let host = Host::new();
    let key = "beside-unreadable";
    let [broken, sound] = [key, key].map(|key| piece(&host, key));
    damage(&host, &broken, key);
    let entrusted = Entrusted::new(host.core.workflows.clone());
    // 읽은 실행이 열려 있으면 멈추지 않은 것이 분명하다.
    assert_eq!(entrusted.end_of(key), Ok(End::Open));
    let cancelled = entrusted.cancel(key);
    assert!(
        matches!(cancelled, Err(Error::Unreadable(_))),
        "{cancelled:?}"
    );
    assert_eq!(state(&host, &sound), RunState::Finished);
    let end = entrusted.end_of(key);
    assert!(matches!(end, Err(Error::Unreadable(_))), "{end:?}");
}
