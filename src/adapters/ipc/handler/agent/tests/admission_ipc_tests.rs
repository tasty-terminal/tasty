//! 바로 받을 수 있을 때만 받는 제출(`metadata.workflow_admission: "try"`)은 정해진 뒤에만 답한다.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_task_runtime::pool::Owner;
use tasty_task_runtime::script_exec::ScriptStop;

use super::host::{Host, plain, two_jobs};
use crate::adapters::ipc::handler::pipeline::deferred::CallerWatch;
use crate::adapters::ipc::handler::pipeline::deferred::tests::make_request;
#[cfg(unix)]
use {
    super::host::WS,
    crate::app::services::workflows::submission::{Origin, Outcome, Submitter},
    std::sync::atomic::Ordering,
    std::sync::mpsc,
    std::thread::JoinHandle,
    tasty_ipc::server::IpcCommand,
    tasty_utils::local_path::LocalPathExt as _,
    tasty_workflow::Error,
};

pub(super) const KEY: &str = "asked-once";

fn trying(mut task: Value) -> Value {
    task["metadata"] = json!({"workflow_admission": "try"});
    task
}

fn one(task: Value, bindings: Value, inputs: Value) -> Value {
    json!({"contract_version": 2, "local": true, "inputs": inputs, "jobs": [{"id": "work", "graph": {"tasks": [
        {"id": "build", "task": task, "bindings": bindings}]}}]})
}

/// `slots` 의 요소를 받는 task.
fn with_tree() -> Value {
    let mut task = plain();
    task["input_schema"] = json!({"type": "object", "fields": {"tree": {"type": "pool_element"}}});
    trying(task)
}

#[cfg(unix)]
pub(super) fn taking() -> Value {
    one(with_tree(), json!({"tree": {"take": "slots"}}), json!({}))
}

pub(super) fn define(host: &Host, dir: &Path, pool: Value) {
    host.core.tasks.pools().set_dir(dir.to_path_buf());
    let at = tasty_agent::pool::def_path(dir, "slots");
    std::fs::write(at, pool.to_string()).expect("a pool definition");
}

fn slots() -> Value {
    json!({"name": "slots", "elements": [{"id": "e1", "value": "/e1"}]})
}

fn terminal_takes_e1(host: &Host) -> Owner {
    let stop = std::sync::Arc::new(ScriptStop::new());
    let me = Owner::Terminal(tasty_task_runtime::pool::TerminalOwner {
        surface_id: None,
        pid: Some(std::process::id()),
        started_at: None,
        ..Default::default()
    });
    let pools = host.core.tasks.pools();
    pools
        .acquire("slots", &me, None, None, None, &stop)
        .expect("a free element");
    pools
        .terminal_owner_of("slots", "e1")
        .expect("the terminal holds it")
}

/// 앞 자리가 실패하거나 취소돼도 열리는 자리를 뒤에 붙인다. 돌면 `ran` 을 만든다.
#[cfg(unix)]
pub(super) fn followed(mut workflow: Value, ran: &Path) -> Value {
    let script = format!("touch '{}'", ran.display());
    let next = json!({"id": "next", "depends_on": ["build"],
        "on_failure": {"kind": "continue_downstream"},
        "task": {"command": {"kind": "run", "command": ["sh", "-c", script]}}});
    let list = workflow.pointer_mut("/jobs/0/graph/tasks").expect("tasks");
    list.as_array_mut().expect("a list").push(next);
    workflow
}

/// 받지 못한 자리의 뒤에 자리가 더 있어도 아무것도 돌지 않고 실행이 남지 않는다.
#[cfg(unix)]
#[test]
fn nothing_after_a_task_that_was_not_admitted_runs() {
    let mut host = Host::new();
    let dir = tempfile::tempdir().expect("a pool folder");
    define(&host, dir.path(), slots());
    terminal_takes_e1(&host);
    start_runner(&host);
    let ran = dir.path().join_local("ran");
    let workflow = followed(taking(), &ran);
    let done = submitting(&host, workflow, Value::Null, CallerWatch::default());
    let why = busy(done);
    assert!(why.contains("'slots'"), "{why}");
    assert_eq!(total(&mut host), 0);
    // 대조: 요소가 돌아오면 같은 정의가 접수되고 뒤 자리까지 돈다.
    let pools = host.core.tasks.pools();
    pools.release_terminal("slots", "e1").expect("a return");
    assert!(!ran.exists());
    let workflow = followed(taking(), &ran);
    let done = submitting(&host, workflow, Value::Null, CallerWatch::default());
    let Ok(Ok(Outcome::Started(run))) = done.join() else {
        panic!("the submission was not accepted");
    };
    host.finished(&run.run_id);
    assert!(ran.exists());
}

/// 별도 스레드에서 내는 제출.
#[cfg(unix)]
pub(super) fn submitting(
    host: &Host,
    workflow: Value,
    inputs: Value,
    caller: CallerWatch,
) -> JoinHandle<Result<Outcome, Error>> {
    let submitter = Submitter::new(&host.core);
    let origin = Origin {
        request_key: Some(KEY.into()),
        surface: None,
        caller,
        from_below: false,
        taken_here: false,
        answering: None,
    };
    std::thread::spawn(move || submitter.submit(&workflow, &inputs, origin))
}

#[cfg(unix)]
pub(super) fn busy(done: JoinHandle<Result<Outcome, Error>>) -> String {
    match done.join().expect("the submission") {
        Ok(Outcome::Busy(why)) => why,
        Ok(Outcome::Started(run)) => panic!("run {} was accepted", run.run_id),
        Ok(Outcome::HandedOver(handed)) => panic!("handed over: {handed:?}"),
        Ok(Outcome::Unknown(why)) => panic!("unknown: {why}"),
        Err(error) => panic!("{error}"),
    }
}

pub(super) fn total(host: &mut Host) -> Value {
    host.ok("agent.workflow_list", json!({}))["total"].clone()
}

#[cfg(unix)]
fn found(host: &mut Host) -> (Value, usize) {
    let listed = host.ok("agent.workflow_list", json!({ "request_key": KEY }));
    let unread = listed["unreadable"].as_array().expect("a list").len();
    (listed["total"].clone(), unread)
}

/// 풀을 읽는 스크립트. `gate` 가 생길 때까지 끝나지 않아 그동안 판정이 나지 않는다.
#[cfg(unix)]
fn define_slow(host: &Host, dir: &Path) -> std::path::PathBuf {
    let gate = dir.join_local("gate");
    let script = format!(
        "i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done; \
         echo '[{{\"id\":\"e1\",\"value\":\"/e1\"}}]'",
        gate.display()
    );
    let read = json!({"command": ["sh", "-c", script], "timeout_ms": 60_000});
    define(host, dir, json!({"name": "slots", "read": read}));
    gate
}

#[cfg(unix)]
pub(super) fn start_runner(host: &Host) {
    tasty_task_runtime::test_child::supervise_in_this_binary();
    let tasks = &host.core.tasks;
    tasks.set_workflow_workspace(WS);
    tasks.host_runner_start(&tasks.host_scope());
}

/// 이 바이너리의 시험이 시작한 `run` 의 감독으로 다시 띄우는 시험. 이름은
/// [`tasty_task_runtime::test_child::TEST_NAME`] 이다.
#[cfg(unix)]
#[test]
#[ignore = "started by other tests as the supervisor of one run"]
fn supervises_one_run_when_asked() {
    tasty_task_runtime::test_child::supervise_if_asked();
}

/// 러너가 꺼진 호스트에서는 정할 수 없다. 실행을 남기지 않고 까닭을 답하며, 넘긴 요소는 터미널에 남는다.
#[test]
fn a_host_whose_runner_is_off_answers_busy_and_keeps_nothing() {
    let mut host = Host::new();
    let dir = tempfile::tempdir().expect("a pool folder");
    define(&host, dir.path(), slots());
    let owner = terminal_takes_e1(&host);
    let given = one(
        with_tree(),
        json!({"tree": {"from_input": "tree"}}),
        json!({"tree": {"type": "pool_element"}}),
    );
    let inputs = json!({"tree": {"held": {"pool": "slots", "id": "e1"}}});
    let asked = json!({"workflow": given, "inputs": inputs});
    let answer = host.ok("agent.workflow_submit", asked);
    assert_eq!(answer["admission"], "busy", "{answer}");
    let why = answer["reason"].as_str().expect("a reason");
    assert!(why.contains("runner of this host is off"), "{why}");
    assert_eq!(total(&mut host), 0);
    let tasks = host.ok("agent.task_list", json!({}));
    assert_eq!(tasks["total"], 0, "{tasks}");
    let now = host.core.tasks.pools().terminal_owner_of("slots", "e1");
    assert_eq!(now, Some(owner));

    // 대조: 표지가 없는 같은 task 는 접수되고 러너를 기다린다.
    host.ok(
        "agent.workflow_submit",
        json!({"workflow": one(plain(), json!({}), json!({}))}),
    );
    assert_eq!(total(&mut host), 1);
}

/// 판정이 오래 걸리는 동안에는 답하지 않는다. 요청 키로 찾는 쪽은 있다고도 없다고도 듣지 않는다.
#[cfg(unix)]
#[test]
fn a_submission_is_answered_only_after_it_is_decided() {
    let mut host = Host::new();
    let dir = tempfile::tempdir().expect("a pool folder");
    let gate = define_slow(&host, dir.path());
    start_runner(&host);
    let done = submitting(&host, taking(), Value::Null, CallerWatch::default());
    host.until(|host| {
        let ids = host.core.workflows.undecided.ids();
        let id = ids.first()?.clone();
        let run = host.stored(&id)?;
        run.jobs[0].slots[0].task_run.clone()
    });
    assert_eq!(found(&mut host), (json!(0), 1));
    assert!(!done.is_finished());
    std::fs::write(&gate, "").expect("the gate");
    let Ok(Ok(Outcome::Started(run))) = done.join() else {
        panic!("the submission was not accepted");
    };
    assert_eq!(found(&mut host), (json!(1), 0));
    host.finished(&run.run_id);
}

/// 요청한 쪽이 연결을 닫거나 호스트가 끝나면 기다리기를 멈추고 실행을 거둔다.
#[cfg(unix)]
#[test]
fn an_undecided_run_is_taken_back_when_nobody_waits_for_it() {
    for stopping in [false, true] {
        let mut host = Host::new();
        let dir = tempfile::tempdir().expect("a pool folder");
        define_slow(&host, dir.path());
        start_runner(&host);
        let (tx, _rx) = mpsc::sync_channel(1);
        let command = IpcCommand::new(
            make_request(1, "agent.workflow_submit", json!({}), None),
            tx,
        );
        let caller = CallerWatch::of(&command.request);
        caller.command(&command);
        let ran = dir.path().join_local("ran");
        let done = submitting(&host, followed(taking(), &ran), Value::Null, caller);
        host.until(|host| {
            let runs = host.core.workflows.undecided.ids();
            let run = host.stored(runs.first()?)?;
            run.jobs[0].slots[0].task_run.clone()
        });
        assert!(!done.is_finished());
        let expected = if stopping {
            host.core.workflows.stopping.store(true, Ordering::Release);
            "shutting down"
        } else {
            command.lifecycle().mark_caller_left();
            "the caller left"
        };
        let why = busy(done);
        assert!(why.contains(expected), "{why}");
        assert!(!ran.exists());
        assert_eq!(total(&mut host), 0);
        assert_eq!(found(&mut host), (json!(0), 0));
    }
}

/// 키가 없는 요청은 기한이 지나면 떠난 것이다. 키가 있으면 같은 키로 답을 다시 물을 수 있다.
#[test]
fn a_request_past_its_bound_has_left_only_without_a_key() {
    let past = |key: Option<&str>| {
        let mut request = make_request(1, "agent.workflow_submit", json!({}), key);
        request.response_timeout_ms = Some(1);
        let watch = CallerWatch::of(&request);
        tasty_utils::time::sleep(Duration::from_millis(5));
        watch.left()
    };
    assert!(past(None));
    assert!(!past(Some(KEY)));
}

#[test]
fn a_task_that_only_tries_is_refused_beside_another_slot() {
    let mut host = Host::new();
    let refused = |host: &mut Host, workflow: &Value, at: &str| {
        for method in ["agent.workflow_submit", "agent.workflow_validate"] {
            let (code, data) = host.refused(method, json!({ "workflow": workflow }));
            assert_eq!((code, &data["location"]), (-32602, &json!(at)), "{method}");
        }
    };
    let mut two = two_jobs();
    two["jobs"][1]["graph"]["tasks"][0]["task"] = trying(plain());
    refused(&mut host, &two, "/jobs/1/graph/tasks/0");
    let mut beside = one(plain(), json!({}), json!({}));
    let more = json!({"id": "more", "task": trying(plain())});
    let list = beside.pointer_mut("/jobs/0/graph/tasks").expect("tasks");
    list.as_array_mut().expect("a list").push(more);
    refused(&mut host, &beside, "/jobs/0/graph/tasks/1");
    assert_eq!(total(&mut host), 0);
    // 뒤에 열리는 자리가 있어도 혼자 시작하면 받고, 뒤에 열리는 자리에 적으면 받지 않는다.
    let then = |first: Value, next: Value| {
        let mut workflow = one(first, json!({}), json!({}));
        let next = json!({"id": "next", "task": next, "depends_on": ["build"],
            "on_failure": {"kind": "continue_downstream"}});
        let list = workflow.pointer_mut("/jobs/0/graph/tasks").expect("tasks");
        list.as_array_mut().expect("a list").push(next);
        workflow
    };
    refused(
        &mut host,
        &then(plain(), trying(plain())),
        "/jobs/0/graph/tasks/1",
    );
    let leading = json!({ "workflow": then(trying(plain()), plain()) });
    let checked = host.ok("agent.workflow_validate", leading);
    assert_eq!(checked["valid"], true);
    // 대조: 자리가 하나면 검증을 통과한다.
    let alone = one(trying(plain()), json!({}), json!({}));
    let checked = host.ok("agent.workflow_validate", json!({ "workflow": alone }));
    assert_eq!(checked["valid"], true);
}
