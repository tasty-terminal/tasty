//! 풀 IPC(`agent.pool_*`). 받은 요소는 요청이 적은 터미널의 것이고, 터미널만 그것을 돌려준다.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_task_runtime::pool::Owner;
use tasty_task_runtime::script_exec::ScriptStop;

use super::*;
use crate::adapters::ipc::handler::pipeline::deferred::tests::{
    make_request, run_request, writer_core_with,
};

const INVALID_PARAMS: i32 = -32602;

struct Fixture {
    core: AppServices,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let memory = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().expect("store"),
    ));
    let core = writer_core_with(memory, usize::MAX);
    let dir = tempfile::tempdir().expect("a pool folder");
    core.tasks.pools().set_dir(dir.path().to_path_buf());
    core.workflows.start(&core.tasks);
    Fixture { core, dir }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.core.workflows.engine.request_stop();
    }
}

/// 이 시험 프로세스를 요소의 주인으로 적는다.
fn me() -> Value {
    json!({"pid": std::process::id()})
}

impl Fixture {
    /// 요소 `count` 개짜리 풀.
    fn define(&self, name: &str, count: u32) {
        let elements: Vec<Value> = (1..=count)
            .map(|n| json!({"id": format!("e{n}"), "value": format!("/{name}/{n}")}))
            .collect();
        let path = tasty_agent::pool::def_path(self.dir.path(), name);
        let body = json!({"name": name, "elements": elements});
        std::fs::write(path, body.to_string()).expect("a pool definition");
    }

    fn call(&mut self, method: &str, params: Value) -> JsonRpcResponse {
        run_request(&mut self.core, &make_request(1, method, params, None)).0
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let response = self.call(method, params);
        assert!(response.error.is_none(), "{method}: {:?}", response.error);
        response.result.expect("a result")
    }

    fn error(&mut self, method: &str, params: Value) -> (i32, String) {
        let error = self
            .call(method, params)
            .error
            .unwrap_or_else(|| panic!("{method} succeeded"));
        (error.code, error.message)
    }

    fn acquire(&mut self, extra: Value) -> Value {
        let mut params = json!({"pool": "slots", "owner": me()});
        for (key, value) in extra.as_object().expect("an object") {
            params[key] = value.clone();
        }
        self.ok("agent.pool_acquire", params)
    }
}

#[test]
fn an_element_belongs_to_the_terminal_that_took_it_until_it_is_released() {
    let mut f = fixture();
    f.define("slots", 1);
    let got = f.acquire(json!({}));
    assert_eq!(got["acquired"], true);
    assert_eq!(got["element"], json!({"id": "e1", "value": "/slots/1"}));
    assert_eq!(got["owner"]["kind"], "terminal");
    assert_eq!(got["owner"]["pid"], std::process::id());
    assert!(
        got["owner"]["started_at"].is_u64(),
        "the host records the start time of the process: {got}"
    );

    // 받은 명령이 끝난 뒤에도 요소는 그 터미널의 것이다.
    let listed = f.ok("agent.pool_list", json!({"pool": "slots"}));
    let element = &listed["pools"][0]["elements"][0];
    assert_eq!(element["state"], "assigned");
    assert_eq!(element["owner"], got["owner"]);
    assert!(element["since_ms"].is_u64());

    let refused = f.acquire(json!({}));
    assert_eq!(refused["acquired"], false);
    assert_eq!(refused["reason"], "unavailable");

    let release = json!({"pool": "slots", "element": "e1"});
    assert_eq!(
        f.ok("agent.pool_release", release.clone())["released"],
        true
    );
    assert_eq!(f.error("agent.pool_release", release).0, NOT_HELD);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
}

#[test]
fn a_waiting_request_gives_up_at_its_time_limit() {
    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let waited = f.acquire(json!({"wait": true, "timeout_ms": 50}));
    assert_eq!(waited["acquired"], false);
    assert_eq!(waited["reason"], "timed_out");
    let listed = f.ok("agent.pool_list", json!({}));
    assert_eq!(listed["pools"][0]["waiting"], 0);
}

#[test]
fn an_element_taken_for_a_limited_time_comes_back_and_the_waiting_request_gets_it() {
    let mut f = fixture();
    f.define("slots", 1);
    let first = f.acquire(json!({"for_ms": 200}));
    assert_eq!(first["acquired"], true);
    assert!(first["owner"]["expires_at_ms"].is_u64());
    // 사용 시간이 다하면 호스트가 돌려주고, 기다리던 요청이 받는다.
    let second = f.acquire(json!({"wait": true, "timeout_ms": 20_000}));
    assert_eq!(second["acquired"], true, "{second}");
    assert_eq!(second["element"]["id"], "e1");
    assert!(second["owner"].get("expires_at_ms").is_none());
}

#[test]
fn a_request_names_a_live_terminal_and_a_defined_pool() {
    let mut f = fixture();
    f.define("slots", 1);
    for (params, part) in [
        (json!({"pool": "slots"}), "owner.surface_id"),
        (
            json!({"pool": "slots", "owner": {"surface_id": 4_000_000}}),
            "is not open",
        ),
        (
            json!({"pool": "slots", "owner": {"pid": std::process::id(), "started_at": 1}}),
            "does not match",
        ),
        (
            json!({"pool": "Slots", "owner": me()}),
            "not a valid pool name",
        ),
        (
            json!({"pool": "slots", "owner": me(), "wait": "yes"}),
            "'wait' must be a boolean",
        ),
    ] {
        let (code, message) = f.error("agent.pool_acquire", params);
        assert_eq!(code, INVALID_PARAMS, "{message}");
        assert!(message.contains(part), "{message}");
    }
    let (code, message) = f.error(
        "agent.pool_acquire",
        json!({"pool": "absent", "owner": me()}),
    );
    assert_eq!(code, NOT_FOUND, "{message}");
    // 거절된 요청은 아무것도 받지 않았다.
    let listed = f.ok("agent.pool_list", json!({"pool": "slots"}));
    assert_eq!(listed["pools"][0]["elements"][0]["state"], "free");
}

#[test]
fn an_element_connected_to_a_task_is_not_released_through_the_terminal_command() {
    let mut f = fixture();
    f.define("slots", 2);
    let pools = f.core.tasks.pools().clone();
    let by_task = pools
        .acquire(
            "slots",
            &Owner::task(1, "t-1", "tree"),
            None,
            None,
            None,
            &Arc::new(ScriptStop::new()),
        )
        .expect("an element for the task");
    let (code, message) = f.error(
        "agent.pool_release",
        json!({"pool": "slots", "element": by_task.id}),
    );
    assert_eq!(code, NOT_HELD, "{message}");
    let listed = f.ok("agent.pool_list", json!({"pool": "slots"}));
    let owner = &listed["pools"][0]["elements"][0]["owner"];
    assert_eq!(
        owner,
        &json!({"kind": "task", "workspace_id": 1, "task_id": "t-1", "slot": "tree"})
    );
    assert_eq!(
        f.ok("agent.pool_clear_fault", json!({"pool": "slots"}))["cleared"],
        0
    );
}

/// `slots` 의 요소를 `tree` 입력으로 받는 task 하나짜리 workflow. `from` 은 요소의 출처다.
fn workflow_with(inputs: Value, from: Value, metadata: Value) -> Value {
    let schema = json!({"type": "object", "fields": {"tree": {"type": "pool_element"}}});
    json!({"contract_version": 2, "local": true, "name": "one",
        "inputs": inputs,
        "jobs": [{"id": "work", "graph": {"tasks": [{"id": "build",
            "task": {"command": {"kind": "run", "command": ["true"]},
                "input_schema": schema, "metadata": metadata},
            "bindings": {"tree": from}}]}}]})
}

/// 터미널이 받아 둔 요소를 넘기는 제출.
fn handing(metadata: Value) -> Value {
    let inputs = json!({"tree": {"type": "pool_element"}});
    json!({"workflow": workflow_with(inputs, json!({"from_input": "tree"}), metadata),
        "inputs": {"tree": {"held": {"pool": "slots", "id": "e1"}}}})
}

fn runs(f: &mut Fixture) -> Value {
    f.ok("agent.workflow_list", json!({}))["total"].clone()
}

fn owner(f: &mut Fixture) -> Value {
    f.ok("agent.pool_list", json!({"pool": "slots"}))["pools"][0]["elements"][0]["owner"].clone()
}

#[test]
fn an_element_a_terminal_holds_leaves_it_when_a_run_is_given_it() {
    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let answer = f.ok("agent.workflow_submit", handing(json!({})));
    let run_id = answer["run_id"].as_str().expect("a run id").to_string();
    // 러너가 꺼져 있어 task 는 아직 받아 가지 않았다. 터미널은 더는 그 요소의 주인이 아니다.
    assert_eq!(owner(&mut f), json!({"kind": "held", "holder": run_id}));
    let release = json!({"pool": "slots", "element": "e1"});
    assert_eq!(f.error("agent.pool_release", release).0, NOT_HELD);

    // 같은 요소를 다시 넘기지는 못한다. 접수하지 않고 요소는 앞 실행의 것으로 남는다.
    let (code, reason) = f.error("agent.workflow_submit", handing(json!({})));
    assert_eq!(code, INVALID_PARAMS, "{reason}");
    assert!(reason.contains("is not held by a terminal"), "{reason}");
    assert_eq!(runs(&mut f), 1);
    assert_eq!(owner(&mut f)["holder"], json!(run_id));
}

/// 요소를 확보한 것을 배정 표에 쓰지 못하면 실행을 만들지 않고, 요소는 터미널의 것으로 남는다. 받을 수 있을
/// 때만 받는 실행이면 지금은 받지 못한다는 답이다.
#[test]
fn a_submission_whose_elements_cannot_be_held_is_refused_and_leaves_no_run() {
    use tasty_utils::local_path::LocalPathExt as _;

    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let record = f.dir.path().join_local(".assignments.json");
    let kept = std::fs::read(&record).expect("the record");
    std::fs::remove_file(&record).expect("the file removed");
    std::fs::create_dir(&record).expect("a folder in its place");

    let (_, reason) = f.error("agent.workflow_submit", handing(json!({})));
    assert!(reason.contains("was not written"), "{reason}");
    let trying = handing(json!({"workflow_admission": "try"}));
    let answer = f.ok("agent.workflow_submit", trying);
    assert_eq!(answer["admission"], "busy", "{answer}");
    let reason = answer["reason"].as_str().expect("a reason");
    assert!(reason.contains("was not written"), "{reason}");
    assert_eq!(runs(&mut f), 0);
    assert_eq!(owner(&mut f)["kind"], "terminal");

    // 요소를 실행할 차례에 받는 제출은 접수할 때 확보할 것이 없어 그동안에도 접수된다.
    let taking = workflow_with(json!({}), json!({"take": "slots"}), json!({}));
    f.ok("agent.workflow_submit", json!({"workflow": taking}));
    assert_eq!(runs(&mut f), 1);

    // 대조: 쓸 수 있게 되면 같은 제출이 접수된다.
    std::fs::remove_dir(&record).expect("the folder removed");
    std::fs::write(&record, kept).expect("the record put back");
    f.ok("agent.workflow_submit", handing(json!({})));
    assert_eq!(runs(&mut f), 2);
    assert_eq!(owner(&mut f)["kind"], "held");
}

/// 배정 표에서 지우지 못한 반납은 되었다고 답하지 않는다. 그 터미널이 그대로 쥐고, 다시 반납하면 된다.
#[test]
fn a_release_that_cannot_be_written_is_answered_as_a_failure() {
    use tasty_utils::local_path::LocalPathExt as _;

    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let record = f.dir.path().join_local(".assignments.json");
    let saved = std::fs::read(&record).expect("the record");
    std::fs::remove_file(&record).expect("the file removed");
    std::fs::create_dir(&record).expect("a folder in its place");

    let release = json!({"pool": "slots", "element": "e1"});
    let (code, message) = f.error("agent.pool_release", release.clone());
    assert_eq!(code, POOL_FAILED, "{message}");
    assert!(message.contains("was not released"), "{message}");
    let listed = f.ok("agent.pool_list", json!({"pool": "slots"}));
    assert_eq!(listed["pools"][0]["elements"][0]["state"], "assigned");

    std::fs::remove_dir(&record).expect("the folder removed");
    std::fs::write(&record, saved).expect("the record put back");
    assert_eq!(f.ok("agent.pool_release", release)["released"], true);
}

/// 반납은 배정 표 파일을 쓰므로 메인 루프에서 끝내지 않고 응답을 뒤에 보낸다. 메인 루프로 표시한 스레드에서
/// 파일을 쓰면 단언이 실패한다.
#[test]
fn a_release_is_written_away_from_the_main_loop_and_answered_after_it() {
    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let release = json!({"pool": "slots", "element": "e1"});
    let core = &mut f.core;
    let (answer, later) = std::thread::scope(|scope| {
        let asked = scope.spawn(move || {
            tasty_utils::loop_thread::mark();
            run_request(core, &make_request(1, "agent.pool_release", release, None))
        });
        asked.join().expect("no wait on the main loop")
    });
    assert!(later, "the answer waits for the write");
    assert_eq!(answer.result.expect("a result")["released"], true);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
}

/// 먼저 온 반납이 아직 파일을 쓰고 있어도, 뒤에 온 받기는 그 반납이 끝난 뒤에 고른다.
#[test]
fn a_request_that_arrives_after_a_release_gets_the_element_it_gives_back() {
    let mut f = fixture();
    f.define("slots", 1);
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    let begun = f.core.tasks.pools().begin_release("slots", "e1");
    let begun = begun.unwrap_or_else(|_| panic!("the terminal holds the element"));
    let writing = std::thread::spawn(move || {
        tasty_utils::time::sleep(Duration::from_millis(200));
        begun.finish()
    });
    // 기다리지 않는 요청이다. 순서를 지키지 않으면 빈 요소가 없다고 바로 답한다.
    assert_eq!(f.acquire(json!({}))["acquired"], true);
    assert_eq!(writing.join().expect("the release ended"), Ok(()));
}

#[test]
fn a_queued_request_that_never_starts_leaves_the_line() {
    let mut f = fixture();
    f.define("slots", 1);
    let pools = f.core.tasks.pools().clone();
    // 줄에 선 뒤 작업 스레드를 띄우지 못하면 요청의 본문이 실행되지 않고 버려진다.
    let spot = Spot {
        pools: pools.clone(),
        pool: "slots".to_string(),
        ticket: pools.enqueue("slots"),
    };
    let listed = f.ok("agent.pool_list", json!({}));
    assert_eq!(listed["pools"][0]["waiting"], 1);
    drop(spot);
    let listed = f.ok("agent.pool_list", json!({}));
    assert_eq!(listed["pools"][0]["waiting"], 0);
    // 줄이 비었으므로 기다리지 않는 터미널 요청이 받는다.
    assert_eq!(f.acquire(json!({}))["acquired"], true);
}

#[test]
fn a_replayed_acquire_answer_is_given_only_while_the_terminal_still_holds_the_element() {
    let mut f = fixture();
    f.define("slots", 1);
    let params = json!({"pool": "slots", "owner": me()});
    let first = f.call("agent.pool_acquire", params);
    assert_eq!(first.result.as_ref().expect("a result")["acquired"], true);
    let replay = first.replayed_for(json!(2));

    // 처음 답 자체는 다시 보지 않는다. 다른 메서드의 재생도 그대로다.
    let untouched = checked_replay(&f.core, "agent.pool_acquire", first.clone());
    assert_eq!(untouched.result, first.result);
    let other = checked_replay(&f.core, "agent.budget_set", replay.clone());
    assert_eq!(other.result, replay.result);

    let again = checked_replay(&f.core, "agent.pool_acquire", replay.clone());
    assert_eq!(again.result, replay.result, "still held: the stored answer");

    f.ok(
        "agent.pool_release",
        json!({"pool": "slots", "element": "e1"}),
    );
    let stale = checked_replay(&f.core, "agent.pool_acquire", replay.clone());
    let error = stale.error.expect("no longer held");
    assert_eq!(error.code, NOT_HELD);
    assert!(error.message.contains("'e1'"), "{}", error.message);
    assert_eq!(stale.id, json!(2));

    // 다른 터미널이 같은 요소를 받은 뒤에도 앞 요청의 답을 되살리지 않는다.
    let pools = f.core.tasks.pools().clone();
    let other = Owner::Terminal(tasty_task_runtime::pool::TerminalOwner {
        surface_id: Some(9),
        ..Default::default()
    });
    pools
        .acquire(
            "slots",
            &other,
            None,
            None,
            None,
            &Arc::new(ScriptStop::new()),
        )
        .expect("the free element");
    let stale = checked_replay(&f.core, "agent.pool_acquire", replay);
    assert_eq!(
        stale.error.expect("held by another terminal").code,
        NOT_HELD
    );
}

/// 반납이 도착했지만 파일을 아직 쓰지 않았다. 그 요소는 곧 풀로 돌아가므로 받은 것으로 답하지 않는다.
#[test]
fn a_replayed_answer_is_not_given_while_the_element_is_being_returned() {
    let mut f = fixture();
    f.define("slots", 1);
    let first = f.call(
        "agent.pool_acquire",
        json!({"pool": "slots", "owner": me()}),
    );
    let replay = first.replayed_for(json!(2));
    let listed = f.ok("agent.pool_list", json!({}));
    let begun = f.core.tasks.pools().begin_release("slots", "e1");
    let begun = begun.unwrap_or_else(|reason| panic!("not begun: {reason:?}"));
    let stale = checked_replay(&f.core, "agent.pool_acquire", replay.clone());
    assert_eq!(stale.error.expect("being returned").code, NOT_HELD);
    // 목록에는 끝날 때까지 그 터미널의 것으로 보인다.
    assert_eq!(f.ok("agent.pool_list", json!({})), listed);
    // 반납을 끝내지 못했으면 그 배정은 그대로 살아 있다.
    drop(begun);
    let kept = checked_replay(&f.core, "agent.pool_acquire", replay.clone());
    assert_eq!(kept.result, replay.result);
}

#[test]
fn the_use_time_in_the_answer_counts_from_the_assignment() {
    let mut f = fixture();
    f.define("slots", 1);
    let before = super::super::now_ms();
    let got = f.acquire(json!({"for_ms": 60_000}));
    let expires = got["owner"]["expires_at_ms"].as_u64().expect("an end time");
    assert!(expires >= before + 60_000, "{got}");
    assert!(got["owner"].get("for_ms").is_none(), "{got}");
}

#[test]
fn a_replayed_answer_is_not_given_for_a_later_assignment_of_the_same_element() {
    let mut f = fixture();
    f.define("slots", 1);
    let params = json!({"pool": "slots", "owner": me()});
    let first = f.call("agent.pool_acquire", params.clone());
    let result = first.result.clone().expect("a result");
    assert!(result["since_ms"].is_u64(), "{result}");
    let replay = first.replayed_for(json!(2));
    // 같은 터미널이 그 요소를 돌려준 뒤 다시 받았다. 주인은 같지만 다른 배정이다.
    f.ok(
        "agent.pool_release",
        json!({"pool": "slots", "element": "e1"}),
    );
    let second = f.call("agent.pool_acquire", params);
    let again = second.result.clone().expect("a result");
    assert_eq!(again["owner"], result["owner"]);
    assert_ne!(again["since_ms"], result["since_ms"]);
    let stale = checked_replay(&f.core, "agent.pool_acquire", replay);
    assert_eq!(stale.error.expect("an earlier assignment").code, NOT_HELD);
    // 대조: 지금 배정의 답은 그대로 돌려준다.
    let current = second.replayed_for(json!(3));
    let kept = checked_replay(&f.core, "agent.pool_acquire", current.clone());
    assert_eq!(kept.result, current.result);
}

#[test]
fn an_answer_is_not_replayed_once_the_use_time_ended_even_before_the_element_is_collected() {
    let owner = Owner::Terminal(tasty_task_runtime::pool::TerminalOwner {
        surface_id: Some(4),
        expires_at_ms: Some(1_000),
        ..Default::default()
    });
    let result = json!({"acquired": true, "owner": owner.view(), "since_ms": 7});
    let grant = (owner, 7);
    assert!(same_grant(&grant, &result, 999));
    assert!(!same_grant(&grant, &result, 1_000));
    let mut other = result.clone();
    other["since_ms"] = json!(8);
    assert!(!same_grant(&grant, &other, 999));
}
