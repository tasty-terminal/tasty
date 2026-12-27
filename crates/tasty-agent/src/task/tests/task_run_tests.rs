use std::collections::HashSet;

use serde_json::json;
use tasty_memory::{HOST_OWNER, MemoryConfig, MemoryStore};

use super::*;
use crate::task::binding::resolve_run_input;
use crate::task::types::TypedValue;
use crate::task::{Completion, terminal};
use crate::{TaskResult, TaskStore};

const WS: u32 = 4;
const LIMIT: usize = 700_000;

fn origin(key: &str) -> RunOrigin {
    RunOrigin {
        key: key.into(),
        task_id: "build".into(),
        version: "0".repeat(32),
        input: Value::Null,
        elements: BTreeMap::new(),
        keep: Vec::new(),
        refused: None,
        retried: false,
        reopened: 0,
    }
}

fn run_of(content: Value, origin: RunOrigin) -> Task {
    new_run(WS, origin, RunDefinition::read(&content), 10, LIMIT)
}

fn echo() -> Value {
    json!({"name": "Build", "command": {"kind": "run", "command": ["echo", "hi"]}})
}

fn with_store<T>(mem: &mut MemoryStore, f: impl FnOnce(&mut TaskStore<'_>) -> T) -> T {
    f(&mut TaskStore::new(mem, HOST_OWNER))
}

#[test]
fn the_same_request_key_makes_one_run() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        assert_eq!(store.run_by_key("k1").unwrap(), None);
        let first = run_of(echo(), origin("k1"));
        assert_eq!(first.state, TaskState::Ready);
        assert_eq!(first.name, "Build");
        assert_eq!(store.create_run(&first).unwrap(), (first.id.clone(), true));
        let again = run_of(echo(), origin("k1"));
        assert_ne!(again.id, first.id);
        assert_eq!(store.create_run(&again).unwrap(), (first.id.clone(), false));
        assert_eq!(store.run_by_key("k1").unwrap(), Some(first.id.clone()));
        assert_eq!(store.list_runs().unwrap(), vec![first.clone()]);
        let other = run_of(echo(), origin("k2"));
        assert!(store.create_run(&other).unwrap().1);
        assert_eq!(store.list_runs().unwrap().len(), 2);
    });
}

/// 저장소가 첫 쓰기만 받을 수 있는 크기를 모두 지나며, 어느 크기에서도 한쪽만 남지 않는다.
#[test]
fn a_request_that_cannot_write_everything_writes_nothing() {
    let run = run_of(echo(), origin("k1"));
    let size = serde_json::to_vec(&encode(&run).unwrap()).unwrap().len() as u64;
    let (mut refused, mut stored) = (0, 0);
    for quota in size.saturating_sub(20)..size + 200 {
        let config = MemoryConfig {
            regular_quota_total_bytes: quota,
            ..MemoryConfig::default()
        };
        let mut mem = MemoryStore::open_in_memory_with_config(config).unwrap();
        let mut created = false;
        MemoryStorage::run_unit(&mut mem, &mut |m| {
            created = TaskStore::new(m, HOST_OWNER).create_run(&run).is_ok();
            Ok(())
        })
        .unwrap();
        with_store(&mut mem, |store| {
            let has_record = store.get(WS, &run.id).unwrap().is_some();
            let has_index = store.run_by_key("k1").unwrap().is_some();
            assert_eq!((has_record, has_index), (created, created), "quota {quota}");
        });
        if created {
            stored += 1;
        } else {
            refused += 1;
        }
    }
    assert!(
        refused > 20 && stored > 0,
        "{refused} refused, {stored} stored"
    );
}

/// 결과와 종결 알림도 한 묶음이다.
#[test]
fn a_run_that_cannot_store_its_notice_is_not_finished() {
    let mut run = run_of(echo(), origin("k1"));
    run.state = TaskState::Running;
    let size = serde_json::to_vec(&encode(&run).unwrap()).unwrap().len() as u64;
    let (mut refused, mut stored) = (0, 0);
    for quota in (size + 100..size + 2_000).step_by(20) {
        let config = MemoryConfig {
            regular_quota_total_bytes: quota,
            ..MemoryConfig::default()
        };
        let mut mem = MemoryStore::open_in_memory_with_config(config).unwrap();
        with_store(&mut mem, |store| store.create_run(&run).unwrap());
        let mut done = false;
        MemoryStorage::run_unit(&mut mem, &mut |m| {
            done = TaskStore::new(m, HOST_OWNER)
                .complete(WS, &run.id, exit_zero(), 20)
                .is_ok();
            Ok(())
        })
        .unwrap();
        let notices = terminal::pending(&mem, WS).unwrap().len();
        let state = with_store(&mut mem, |s| s.get(WS, &run.id).unwrap().unwrap().state);
        assert_eq!(
            (state == TaskState::Succeeded, notices == 1),
            (done, done),
            "quota {quota}"
        );
        if done {
            stored += 1;
        } else {
            refused += 1;
        }
    }
    assert!(
        refused > 0 && stored > 0,
        "{refused} refused, {stored} stored"
    );
}

fn exit_zero() -> Completion {
    Completion::succeeded(
        None,
        TaskResult {
            exit_code: Some(0),
            output: None,
            error: None,
        },
    )
}

/// workspace 를 주면 거기서 도는 실행만 준다. 지우면 요청 키도 함께 사라진다.
#[test]
fn a_run_is_listed_in_its_workspace_and_deleted_with_its_key() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        let run = run_of(echo(), origin("k1"));
        store.create_run(&run).unwrap();
        assert_eq!(store.list_in(WS).unwrap(), vec![run.clone()]);
        assert!(store.list_in(WS + 1).unwrap().is_empty());
        assert_eq!(store.get(WS, &run.id).unwrap(), Some(run.clone()));

        store.delete(WS, &run.id).unwrap();
        assert_eq!(store.get(WS, &run.id).unwrap(), None);
        assert_eq!(store.run_by_key("k1").unwrap(), None);
    });
}

#[test]
fn an_ended_run_is_retried_from_ready_with_its_first_input() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        let content = json!({"command": {"kind": "run", "command": ["echo"]},
            "input_schema": {"type": "object", "fields": {"n": {"type": "int64"}}}});
        let mut asked = origin("k1");
        asked.input = json!({"n": 3});
        let run = run_of(content, asked.clone());
        store.create_run(&run).unwrap();
        let cancelled = store.cancel(WS, &run.id, 20).unwrap();
        assert_eq!(cancelled.state, TaskState::Cancelled);
        let again = store.retry(WS, &run.id, 30).unwrap();
        assert_eq!(again.state, TaskState::Ready);
        assert_eq!(again.finished_at, None);
        asked.retried = true;
        asked.reopened = 1;
        assert_eq!(*again.run, asked);
        // 돌고 있거나 성공한 실행은 다시 열지 않는다.
        assert!(store.retry(WS, &run.id, 40).is_err());
        store
            .set_state(WS, &run.id, TaskState::Running, 50)
            .unwrap();
        store.complete(WS, &run.id, exit_zero(), 60).unwrap();
        assert!(store.retry(WS, &run.id, 70).is_err());
    });
}

/// 시작한 적 없는 실행은 다시 열어도 다음 회차의 id 가 같다. 다시 연 횟수로 가린다.
#[test]
fn each_retry_of_a_run_that_never_started_is_counted() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        let run = run_of(echo(), origin("k1"));
        store.create_run(&run).unwrap();
        assert_eq!(run.run.reopened, 0);
        for count in 1..=2 {
            store.cancel(WS, &run.id, 20).unwrap();
            store.retry(WS, &run.id, 30).unwrap();
            let again = store.get(WS, &run.id).unwrap().unwrap();
            assert_eq!(again.run.reopened, count);
            assert_eq!(again.attempt, None);
        }
    });
}

/// 확인하지 못한 회차는 실패로 남고 같은 실행의 다음 번호가 이어진다. 요청한 요소의 출처는 그대로 쓸 수 있다.
#[test]
fn an_unconfirmed_attempt_is_kept_and_the_next_one_follows() {
    use crate::task::{UnconfirmedCause, UnconfirmedRun};
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        let run = run_of(echo(), origin("k1"));
        store.create_run(&run).unwrap();
        let unconfirmed = |cause| UnconfirmedRun {
            device_id: "d1".into(),
            machine: "mini".into(),
            cause,
        };
        let first = format!("{}#1", run.id);
        // 시작하지 않은 실행은 놓을 회차가 없다.
        let no_record = unconfirmed(UnconfirmedCause::NoRecord);
        assert!(
            store
                .reopen_unconfirmed(WS, &run.id, &first, &no_record, 15)
                .is_err()
        );
        store
            .set_state(WS, &run.id, TaskState::Running, 20)
            .unwrap();
        // 다른 회차의 판정은 적용하지 않는다.
        let second = format!("{}#2", run.id);
        assert!(
            store
                .reopen_unconfirmed(WS, &run.id, &second, &no_record, 25)
                .is_err()
        );
        assert_eq!(
            store.get(WS, &run.id).unwrap().unwrap().state,
            TaskState::Running
        );

        let ready = store
            .reopen_unconfirmed(WS, &run.id, &first, &no_record, 30)
            .unwrap();
        assert_eq!(ready.state, TaskState::Ready);
        assert_eq!((ready.started_at, ready.finished_at), (None, None));
        assert!(!ready.run.retried);
        store
            .set_state(WS, &run.id, TaskState::Running, 40)
            .unwrap();
        let lost = unconfirmed(UnconfirmedCause::ResultLost);
        store
            .reopen_unconfirmed(WS, &run.id, &second, &lost, 50)
            .unwrap();
        store
            .set_state(WS, &run.id, TaskState::Running, 60)
            .unwrap();
        let third = format!("{}#3", run.id);
        let stopped = unconfirmed(UnconfirmedCause::Stopped);
        store
            .reopen_unconfirmed(WS, &run.id, &third, &stopped, 65)
            .unwrap();
        store
            .set_state(WS, &run.id, TaskState::Running, 67)
            .unwrap();
        let fourth = format!("{}#4", run.id);
        let out_of_reach = unconfirmed(UnconfirmedCause::StopUnconfirmed);
        store
            .reopen_unconfirmed(WS, &run.id, &fourth, &out_of_reach, 68)
            .unwrap();
        store
            .set_state(WS, &run.id, TaskState::Running, 69)
            .unwrap();
        store.complete(WS, &run.id, exit_zero(), 70).unwrap();

        let ended = store.get(WS, &run.id).unwrap().unwrap();
        assert_eq!(ended.state, TaskState::Succeeded);
        assert_eq!(ended.attempt.unwrap().number, 5);
        assert_eq!(
            serde_json::to_value(&ended.unconfirmed).unwrap(),
            json!([
                {"attempt_id": first, "number": 1, "started_at": 20, "finished_at": 30,
                 "reason": "run_unconfirmed", "cause": "no_record", "device_id": "d1", "machine": "mini"},
                {"attempt_id": second, "number": 2, "started_at": 40, "finished_at": 50,
                 "reason": "run_unconfirmed", "cause": "result_lost", "device_id": "d1", "machine": "mini"},
                {"attempt_id": third, "number": 3, "started_at": 60, "finished_at": 65,
                 "reason": "run_stopped", "cause": "stopped", "device_id": "d1", "machine": "mini"},
                {"attempt_id": fourth, "number": 4, "started_at": 67, "finished_at": 68,
                 "reason": "run_unconfirmed", "cause": "stop_unconfirmed", "device_id": "d1", "machine": "mini"},
            ])
        );
        // 끝난 실행은 되돌리지 않는다.
        let fifth = format!("{}#5", run.id);
        assert!(
            store
                .reopen_unconfirmed(WS, &run.id, &fifth, &lost, 80)
                .is_err()
        );
    });
}

#[test]
fn old_runs_are_deleted_with_their_key_unless_kept() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    with_store(&mut mem, |store| {
        let runs: Vec<Task> = ["old", "kept", "new", "open"]
            .iter()
            .map(|key| run_of(echo(), origin(key)))
            .collect();
        for (run, ended) in runs.iter().zip([Some(20), Some(20), Some(900), None]) {
            store.create_run(run).unwrap();
            if let Some(at) = ended {
                store.cancel(WS, &run.id, at).unwrap();
            }
        }
        let keep = HashSet::from([runs[1].id.clone()]);
        let gone = store.delete_old_runs(WS, 500, 1_000, &keep).unwrap();
        assert_eq!(gone, vec![runs[0].id.clone()]);
        assert_eq!(store.run_by_key("old").unwrap(), None);
        for key in ["kept", "new", "open"] {
            assert!(store.run_by_key(key).unwrap().is_some(), "{key}");
        }
        assert!(
            store
                .delete_old_runs(WS + 1, 0, 1_000, &keep)
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn a_definition_that_cannot_run_leaves_the_reason_in_the_run() {
    let refused = |content: Value| {
        let run = run_of(content, origin("k"));
        assert_eq!(run.state, TaskState::Ready);
        let origin = &run.run;
        let snapshot = resolve_run_input(&run, 1, &|_| None);
        assert_eq!(snapshot.failure, origin.refused);
        run.run.refused.expect("a refusal")
    };
    // 정의가 아니다.
    let why = refused(json!({"command": {"kind": "run", "command": ["a"]}, "depends_on": []}));
    assert_eq!(why.location.as_deref(), Some("/depends_on"));
    // 입력에 없는 자리를 가리키는 mapping.
    let why = refused(json!({"command": {"kind": "run", "command": ["a"]},
        "input_schema": {"type": "object", "fields": {"n": {"type": "int64"}}},
        "input_mapping": {"args": ["/missing"]}}));
    assert_eq!(why.stage, FailureStage::Input);
    assert!(why.location.unwrap().starts_with("/input_mapping"));
    // 레코드에 담기지 않는 입력. 요청한 값은 버리고 까닭만 남는다.
    let mut big = origin("k");
    big.input = json!("x".repeat(LIMIT));
    let run = run_of(echo(), big);
    let origin = run.run;
    assert_eq!(origin.input, Value::Null);
    assert!(origin.refused.unwrap().message.contains("too large"));
}

#[test]
fn a_run_reads_the_requested_input_and_its_pool_elements() {
    let content = json!({"command": {"kind": "run", "command": ["echo"]},
        "input_schema": {"type": "object", "fields": {
            "n": {"type": "int64"},
            "place": {"type": "pool_element"}}},
        "input_mapping": {"args": ["/n", "/place/id"]}});
    let mut asked = origin("k");
    asked.input = json!({"n": 9_007_199_254_740_993_i64});
    asked.elements.insert(
        "place".into(),
        ElementOrigin::Take(TakeRequest {
            take: "dirs".into(),
            input: None,
        }),
    );
    let run = run_of(content, asked);
    let origin = &run.run;
    assert_eq!(origin.refused, None);
    let document = json!({"pool": "dirs", "id": "a", "value": 1});
    let snapshot = resolve_run_input(&run, 1, &|field| {
        (field == "place").then(|| document.clone())
    });
    assert_eq!(snapshot.failure, None);
    assert_eq!(snapshot.execution.args, vec!["9007199254740993", "a"]);
    // 이어진 요소가 없으면 실행하지 않는다.
    let snapshot = resolve_run_input(&run, 1, &|_| None);
    let failure = snapshot.failure.expect("a failure");
    assert_eq!(failure.location.as_deref(), Some("/input/place"));
    assert_eq!(snapshot.value, TypedValue::Null);
}

#[test]
fn a_reduce_definition_takes_the_records_as_input() {
    let content = json!({"command": {"kind": "reduce", "strategy": {"kind": "first_success"}}});
    let mut asked = origin("k");
    asked.input = json!({"records": [
        {"task_id": "a", "state": "failed", "has_output": false},
        {"task_id": "b", "state": "succeeded", "has_output": true, "output": {"x": 1}}]});
    let run = run_of(content, asked);
    let origin = &run.run;
    assert_eq!(origin.refused, None);
    let snapshot = resolve_run_input(&run, 1, &|_| None);
    assert_eq!(snapshot.failure, None);
    let internal = snapshot.value.to_internal();
    let records = crate::TypedReducerInput::from_records(&internal[REDUCE_RECORDS]).unwrap();
    let TaskCommand::Reduce { strategy, .. } = &run.command else {
        panic!("a reduce command");
    };
    let conflict = run.contract.merge_conflict();
    let value = crate::reduce_typed(strategy, &records, conflict, |_, _| unreachable!()).unwrap();
    assert_eq!(value, json!({"x": 1}));
}

#[test]
fn the_sessions_of_a_run_are_grouped_by_the_run() {
    let agent = |close: bool| {
        json!({"command": {"kind": "agent", "provider": "claude", "instruction": "go",
            "session": {"kind": "new", "close_when_done": close}}})
    };
    let run = run_of(agent(false), origin("k"));
    assert_eq!(
        crate::task::agent::task_parent(&run),
        format!("run:{}", run.id)
    );
    let session = |content| RunDefinition::read(&content).unwrap().session();
    assert_eq!(
        session(agent(false)),
        Some(crate::task::agent::session_schema())
    );
    assert_eq!(session(agent(true)), None);
    assert_eq!(session(echo()), None);
}
