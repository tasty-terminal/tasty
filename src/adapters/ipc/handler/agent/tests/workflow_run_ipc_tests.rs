//! workflow 의 제출·조회·명령·삭제의 답과 거절을 IPC 로 본다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
use tasty_workflow::{CancelCause, SlotState};

use super::host::{Host, WS, ok, plain, two_jobs};

fn submit(host: &mut Host, workflow: Value) -> String {
    let answer = host.ok("agent.workflow_submit", json!({ "workflow": workflow }));
    answer["run_id"].as_str().expect("run id").to_string()
}

fn submit_keyed(host: &mut Host, key: &str) -> Value {
    let params = json!({ "workflow": two_jobs() });
    let local = CallerContext::local();
    ok(host.send(&local, "agent.workflow_submit", params, Some(key)))
}

pub(super) fn runner_warnings(answer: &Value) -> impl Iterator<Item = &str> {
    answer["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .map(|warning| warning.as_str().expect("warning text"))
        .filter(|text| text.contains("runner of this host is off"))
}

fn total(host: &mut Host) -> Value {
    host.ok("agent.workflow_list", json!({}))["total"].clone()
}

/// 러너가 `output` 으로 성공시킨 것처럼 만들고 엔진에 알린다.
fn succeed(host: &mut Host, task_run: &str) {
    host.start(task_run);
    let done = json!({"id": task_run, "state": "succeeded", "exit_code": 0});
    host.ok("agent.task_set_result", done);
}

fn overwrite(host: &Host, key: &str, value: &MemoryValue) -> MemoryValue {
    let mut memory = host.memory.lock().expect("memory");
    let scope = Scope::Global;
    let kept = memory.get(&scope, key).expect("get").expect("record").value;
    memory
        .put(HOST_OWNER, &scope, key, value, &PutOpts::default())
        .expect("put");
    kept
}

/// 그 실행의 기록이 저장된 키.
fn record_key(host: &Host, run_id: &str) -> String {
    let memory = host.memory.lock().expect("memory");
    let all = memory.list(&Scope::Global, &tasty_memory::ListOpts::default());
    let keys = all.expect("list").into_iter().map(|e| e.key);
    let mut own = keys.filter(|k| k.starts_with("tasty.workflow") && k.ends_with(run_id));
    own.next().expect("the record of the run")
}

#[test]
fn a_submitted_run_answers_with_its_slots_and_is_found_by_its_request_key() {
    let mut host = Host::new();
    let submitted = submit_keyed(&mut host, "batch-key");
    let warnings = submitted["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1);
    let warning = warnings[0].as_str().expect("warning text");
    assert!(warning.contains("runner of this host is off"));
    assert!(warning.contains("may be delayed"));
    assert!(warning.contains("tasty agent task-run --action start"));
    assert_eq!(submitted["name"], "batch");
    assert_eq!(submitted["request_key"], "batch-key");
    assert_eq!(
        submitted["jobs"],
        json!([{"id": "issue", "slots": ["review"]}, {"id": "merge", "slots": ["decide"]}])
    );
    let run_id = submitted["run_id"].as_str().expect("run id");
    let review = host.requested(run_id, "review");

    let got = host.ok("agent.workflow_get", json!({ "run_id": run_id }));
    let run = &got["workflow"];
    assert_eq!(run["name"], "batch");
    assert_eq!(run["request_key"], "batch-key");
    assert_eq!(run["jobs"][1]["id"], "merge");
    assert_eq!(run["jobs"][1]["state"], "pending");
    assert_eq!(run["jobs"][1]["start_when"], "all_succeeded");
    assert_eq!(run["jobs"][0]["slots"][0]["task_run"], json!(review));
    assert_eq!(got["task_runs"][&review]["state"]["kind"], "ready");
    assert_eq!(got["runner"]["running"], false);

    let mut found = |key: &str| host.ok("agent.workflow_list", json!({ "request_key": key }));
    let listed = found("batch-key");
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["workflows"][0]["run_id"], json!(run_id));
    assert_eq!(found("other")["total"], 0);
}

/// 맡긴 쪽이 묻는 모양. 위로 올리는 것처럼 자리마다의 상태를 싣고 큰 출력은 뺀다.
#[test]
fn a_run_can_be_read_in_the_shape_it_is_reported_in() {
    let mut host = Host::new();
    let submitted = submit_keyed(&mut host, "read-as-a-report");
    let run_id = submitted["run_id"].as_str().expect("run id");
    let asked = json!({ "run_id": run_id, "report": true });
    let answer = host.ok("agent.workflow_get", asked.clone());
    let report = &answer["report"];
    assert_eq!(
        (&report["key"], &report["ended"]),
        (&json!("read-as-a-report"), &json!(false))
    );
    assert_eq!(report["slots"]["review"]["state"], "requested");
    assert_eq!(report["slots"]["decide"]["state"], "pending");
    assert!(answer.get("workflow").is_none());

    let review = host.requested(run_id, "review");
    succeed(&mut host, &review);
    host.until(|h| (h.slot(run_id, "review").state == SlotState::Succeeded).then_some(()));
    let report = host.ok("agent.workflow_get", asked)["report"].clone();
    assert_eq!(report["slots"]["review"]["state"], "succeeded");

    let none = json!({ "run_id": "w-none", "report": true });
    assert_eq!(host.refused("agent.workflow_get", none).0, -32023);
    let wrong = json!({ "run_id": run_id, "report": "yes" });
    assert_eq!(host.refused("agent.workflow_get", wrong).0, -32602);
}

/// 같은 키로 다시 보낸 제출은 처음의 답을 받고 실행을 더 만들지 않는다.
#[test]
fn a_submission_sent_again_with_its_key_makes_one_run() {
    let mut host = Host::new();
    let first = submit_keyed(&mut host, "sent-twice");
    let again = submit_keyed(&mut host, "sent-twice");
    assert_eq!(again, first);
    assert_eq!(runner_warnings(&again).count(), 1);
    assert_eq!(total(&mut host), 1);
}

#[test]
fn validation_does_not_warn_about_the_stopped_runner() {
    let mut host = Host::new();
    let checked = host.ok("agent.workflow_validate", json!({"workflow": two_jobs()}));
    assert_eq!(runner_warnings(&checked).count(), 0);
}

#[test]
fn a_workflow_referencing_a_stored_task_warns_about_the_stopped_runner() {
    use tasty_workflow::TaskRuns as _;
    let mut host = Host::new();
    let task = host.core.workflows.tasks.save(&plain()).expect("a task");
    let mut workflow = two_jobs();
    workflow["jobs"][0]["graph"]["tasks"][0]["task"] = json!(task);
    let answer = host.ok("agent.workflow_submit", json!({"workflow": workflow}));
    assert_eq!(runner_warnings(&answer).count(), 1);
}

#[cfg(unix)]
#[test]
fn starting_the_runner_clears_the_warning_only_for_new_submissions() {
    let mut host = Host::new();
    tasty_task_runtime::test_child::supervise_in_this_binary();
    host.core.tasks.set_workflow_workspace(WS);
    let before = submit_keyed(&mut host, "before-start");
    let status = host.ok("agent.task_run", json!({"action": "start"}));
    assert_eq!(status["running"], true);
    let after = submit_keyed(&mut host, "after-start");
    assert_eq!(runner_warnings(&after).count(), 0);
    assert_eq!(submit_keyed(&mut host, "before-start"), before);
    assert_eq!(runner_warnings(&before).count(), 1);
    let got = host.ok("agent.workflow_get", json!({"run_id": before["run_id"]}));
    assert_eq!(got["runner"]["running"], true);
    assert_eq!(got["workflow"]["run_id"], before["run_id"]);
    for answer in [before, after] {
        let run = host.finished(answer["run_id"].as_str().expect("run id"));
        assert_eq!(run.jobs[1].slots[0].state, SlotState::Succeeded);
    }
}

#[test]
fn a_task_can_be_read_and_told_through_the_slot_it_runs_for() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    let review = host.requested(&run_id, "review");
    let got = host.ok("agent.task_get", json!({ "id": review }));
    assert_eq!(got["workflow"], json!({"run_id": run_id, "slot": "review"}));

    let cancelled = host.ok("agent.task_cancel", json!({ "id": review }));
    assert_eq!(cancelled["task"]["state"]["kind"], "cancelled");
    assert_eq!(cancelled["slot"], "review");
    assert_eq!(host.slot(&run_id, "review").state, SlotState::Cancelled);
    let (code, data) = host.refused("agent.task_cancel", json!({"id": "tr-none"}));
    assert_eq!(code, -32004, "{data}");
}

#[test]
fn a_run_goes_on_to_the_next_job_and_hands_out_its_output() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    for slot in ["review", "decide"] {
        let task_run = host.requested(&run_id, slot);
        succeed(&mut host, &task_run);
    }
    let run = host.finished(&run_id);
    let states: Vec<Value> = run.jobs.iter().map(|j| json!(j.state)).collect();
    assert_eq!(states, ["succeeded", "succeeded"]);
}

#[test]
fn a_slot_is_cancelled_and_retried_by_its_run_and_id() {
    let mut host = Host::new();
    // 자리가 하나 더 열려 있어 job 이 끝나지 않는다. 끝난 job 의 자리는 다시 시도하지 못한다.
    let mut workflow = two_jobs();
    let more = json!({"id": "check", "task": plain()});
    let slots = workflow.pointer_mut("/jobs/0/graph/tasks").unwrap();
    slots.as_array_mut().unwrap().push(more);
    let run_id = submit(&mut host, workflow);
    let review = host.requested(&run_id, "review");
    let at = |slot: &str| json!({"run_id": run_id, "slot": slot});

    assert_eq!(host.ok("agent.workflow_cancel", at("review")), at("review"));
    host.until(|h| (h.slot(&run_id, "review").state == SlotState::Cancelled).then_some(()));
    let cause = |host: &Host, slot: &str| host.slot(&run_id, slot).cancel_cause;
    assert_eq!(cause(&host, "review"), Some(CancelCause::Requested));
    host.ok("agent.workflow_retry", at("review"));
    assert_eq!(cause(&host, "review"), None);
    assert_eq!(host.requested(&run_id, "review"), review);
    assert_eq!(host.slot(&run_id, "review").state, SlotState::Requested);

    let (code, data) = host.refused("agent.workflow_cancel", at("nope"));
    assert_eq!(code, -32023);
    assert_eq!(data["reason"], "slot_not_found");
    assert_eq!(
        (&data["run_id"], &data["slot"]),
        (&json!(run_id), &json!("nope"))
    );
}

/// 맡긴 쪽이 실행을 멈추느라 보낸 취소는 그 까닭을 자리에 남긴다.
#[test]
fn a_cancel_that_stops_the_run_says_so() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    host.requested(&run_id, "review");
    let with = |cause: Value| json!({"run_id": run_id, "slot": "review", "cause": cause});
    for wrong in [json!("requested"), json!("other"), json!(1), Value::Null] {
        let (code, data) = host.refused("agent.workflow_cancel", with(wrong));
        assert_eq!(code, -32602, "{data}");
    }
    assert_eq!(host.slot(&run_id, "review").state, SlotState::Requested);
    host.ok("agent.workflow_cancel", with(json!("stopped")));
    host.until(|h| (h.slot(&run_id, "review").state == SlotState::Cancelled).then_some(()));
    let shown = host.ok("agent.workflow_get", json!({"run_id": run_id}));
    let slot = &shown["workflow"]["jobs"][0]["slots"][0];
    assert_eq!(slot["cancel_cause"], "stopped", "{slot}");
}

/// 자리를 적지 않은 취소는 실행 전체를 끝낸다. 재시도는 자리를 적어야 한다.
#[test]
fn a_cancel_without_a_slot_ends_the_whole_run() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    host.requested(&run_id, "review");
    let whole = json!({ "run_id": run_id });
    let wrong = json!({"run_id": run_id, "slot": 1});
    assert_eq!(host.refused("agent.workflow_cancel", wrong).0, -32602);
    assert_eq!(
        host.refused("agent.workflow_retry", whole.clone()).0,
        -32602
    );
    assert_eq!(host.slot(&run_id, "review").state, SlotState::Requested);

    assert_eq!(host.ok("agent.workflow_cancel", whole.clone()), whole);
    let run = host.finished(&run_id);
    assert_eq!(run.jobs[0].slots[0].state, SlotState::Cancelled);
    let cause = run.jobs[0].slots[0].cancel_cause;
    assert_eq!(cause, Some(CancelCause::Requested));
    assert_ne!(run.jobs[1].slots[0].state, SlotState::Requested);
    let (code, data) = host.refused("agent.workflow_cancel", whole);
    assert_eq!((code, &data["reason"]), (-32023, &json!("slot_state")));
    assert_eq!(data["run_id"], json!(run_id));
    let null = json!({"run_id": "absent", "slot": null});
    let (code, data) = host.refused("agent.workflow_cancel", null);
    assert_eq!((code, &data["reason"]), (-32023, &json!("run_not_found")));
}

/// 성공한 실행을 재시도하면 자리가 새 실행을 요청하고, 실패한 실행을 재시도하면 같은 실행에 새 회차를 연다.
#[test]
fn a_task_retry_answers_with_the_task_run_the_slot_has_now() {
    let mut host = Host::new();
    // check 가 열려 있어 job 이 끝나지 않는다.
    let mut workflow = two_jobs();
    let more = ["broken", "check"].map(|id| json!({"id": id, "task": plain()}));
    let slots = workflow.pointer_mut("/jobs/0/graph/tasks").unwrap();
    slots.as_array_mut().unwrap().extend(more);
    let run_id = submit(&mut host, workflow);

    let done = host.requested(&run_id, "review");
    succeed(&mut host, &done);
    host.until(|h| (h.slot(&run_id, "review").state == SlotState::Succeeded).then_some(()));
    let retried = host.ok("agent.task_retry", json!({ "id": done }));
    let now = host.slot(&run_id, "review").task_run.expect("a new run");
    assert_ne!(now, done);
    assert_eq!(retried["task"]["run_id"], json!(now));
    assert_eq!(retried["task"]["state"]["kind"], "ready");
    assert_eq!(
        (&retried["run_id"], &retried["slot"]),
        (&json!(run_id), &json!("review"))
    );

    let failed = host.requested(&run_id, "broken");
    host.start(&failed);
    let report = json!({"id": failed, "state": "failed", "exit_code": 1, "error": "broken"});
    host.ok("agent.task_set_result", report);
    host.until(|h| (h.slot(&run_id, "broken").state == SlotState::Failed).then_some(()));
    let retried = host.ok("agent.task_retry", json!({ "id": failed }));
    assert_eq!(retried["task"]["run_id"], json!(failed));
    assert_eq!(retried["task"]["state"]["kind"], "ready");
    assert_eq!(host.slot(&run_id, "broken").task_run, Some(failed));
}

#[test]
fn a_retry_takes_the_output_of_an_earlier_task_by_hand() {
    let mut host = Host::new();
    let mut use_it = plain();
    use_it["input_schema"] = json!({"type": "object", "fields": {"seen": {"type": "json"}}});
    let mut workflow = two_jobs();
    let more = [
        json!({"id": "make", "task": plain()}),
        json!({"id": "use", "task": use_it, "bindings": {"seen": {"from_task": "make"}}}),
        json!({"id": "check", "task": plain()}),
    ];
    let slots = workflow.pointer_mut("/jobs/0/graph/tasks").unwrap();
    slots.as_array_mut().unwrap().extend(more);
    let run_id = submit(&mut host, workflow);
    let make = host.requested(&run_id, "make");
    succeed(&mut host, &make);
    let first = host.requested(&run_id, "use");
    succeed(&mut host, &first);
    host.until(|h| (h.slot(&run_id, "use").state == SlotState::Succeeded).then_some(()));

    let retry = |outputs: Value| json!({"run_id": run_id, "slot": "use", "outputs": outputs});
    for wrong in [json!([1]), Value::Null] {
        let (code, _) = host.refused("agent.workflow_retry", retry(wrong));
        assert_eq!(code, -32602);
        let kept = host.slot(&run_id, "use");
        assert_eq!(kept.state, SlotState::Succeeded);
        assert_eq!(kept.task_run.as_ref(), Some(&first));
    }
    let wrong = retry(json!({"nope": 1}));
    let (code, data) = host.refused("agent.workflow_retry", wrong);
    assert_eq!((code, &data["location"]), (-32602, &json!("/outputs/nope")));

    host.ok("agent.workflow_retry", retry(json!({"make": 7})));
    let next = host.requested(&run_id, "use");
    assert_ne!(next, first);
    assert_eq!(host.slot(&run_id, "make").task_run, Some(make));
}

#[test]
fn an_open_run_and_an_absent_run_are_not_deleted() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    for (id, reason) in [(run_id.as_str(), "run_open"), ("none", "run_not_found")] {
        let (code, data) = host.refused("agent.workflow_delete", json!({ "run_id": id }));
        assert_eq!((code, &data["reason"]), (-32023, &json!(reason)));
        assert_eq!(data["run_id"], json!(id));
    }
    let asked = json!({"run_id": run_id, "dry_run": "true"});
    let error = host
        .call("agent.workflow_delete", asked)
        .error
        .expect("refused");
    assert_eq!(error.code, -32602);
    assert!(error.message.contains("dry_run"), "{error:?}");
    assert_eq!(total(&mut host), 1);
}

#[test]
fn a_finished_run_is_deleted_with_its_task_runs_after_a_preview() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    let review = host.requested(&run_id, "review");
    host.ok("agent.task_cancel", json!({ "id": review }));
    host.finished(&run_id);
    for dry_run in [true, false] {
        let asked = json!({"run_id": run_id, "dry_run": dry_run});
        let expected = json!({"run_id": run_id, "deleted": [run_id], "dry_run": dry_run});
        assert_eq!(total(&mut host), 1);
        assert_eq!(host.ok("agent.workflow_delete", asked), expected);
    }
    assert_eq!(total(&mut host), 0);
    let (code, _) = host.refused("agent.task_get", json!({ "id": review }));
    assert_eq!(code, -32004);
}

#[test]
fn an_invalid_workflow_is_refused_with_its_place_and_stores_nothing() {
    let mut host = Host::new();
    let mut unknown_need = two_jobs();
    unknown_need["jobs"][1]["needs"] = json!(["nope"]);
    let mut unknown_key = two_jobs();
    let command = "/jobs/0/graph/tasks/0/task/command";
    unknown_key.pointer_mut(command).expect("a command")["bogus"] = json!(1);
    let bogus = format!("{command}/bogus");
    for method in ["agent.workflow_validate", "agent.workflow_submit"] {
        for (workflow, place) in [(&unknown_need, "/jobs/1/needs"), (&unknown_key, &bogus)] {
            let (code, data) = host.refused(method, json!({ "workflow": workflow }));
            assert_eq!(code, -32602, "{method}");
            let location = data["location"].as_str().expect("location");
            assert!(location.starts_with(place), "{method}: {location}");
        }
    }
    assert_eq!(total(&mut host), 0);
    submit(&mut host, two_jobs());
    assert_eq!(total(&mut host), 1);
}

/// 값이 없는 필수 입력은 제출에서 거절한다. 검증은 값을 나중에 줄 수 있으므로 알리기만 한다.
#[test]
fn a_submission_without_a_required_input_is_refused_and_a_check_only_names_it() {
    let mut host = Host::new();
    let mut workflow = two_jobs();
    workflow["inputs"] = json!({"commit": {"type": "string"}});
    let bare = json!({ "workflow": workflow });

    let checked = host.ok("agent.workflow_validate", bare.clone());
    assert_eq!(checked["valid"], true);
    assert!(
        checked["warnings"].to_string().contains("commit"),
        "{checked}"
    );
    let (code, data) = host.refused("agent.workflow_submit", bare);
    assert_eq!((code, &data["location"]), (-32602, &json!("/inputs")));
    assert_eq!(total(&mut host), 0);

    let given = json!({"workflow": workflow, "inputs": {"commit": "abc"}});
    host.ok("agent.workflow_submit", given);
    assert_eq!(total(&mut host), 1);
}

/// 실행이 가리키는 task 정의는 그 실행이 지워질 때까지 알려진다.
#[test]
fn a_task_definition_names_the_runs_that_use_it() {
    let mut host = Host::new();
    let created = host.ok("agent.task_create", json!({ "task": plain() }));
    assert_eq!(created["slot"], "task");
    let task = json!({ "task_id": created["task_id"] });
    let runs = host.ok("agent.task_references", task.clone());
    assert_eq!(runs["runs"], json!([created["run_id"]]));

    // 저장된 task 는 id 로도 실행한다.
    let again = host.ok("agent.task_create", json!({ "task": created["task_id"] }));
    assert_eq!(again["task_id"], created["task_id"]);
    let runs = host.ok("agent.task_references", task);
    assert_eq!(runs["runs"].as_array().map(Vec::len), Some(2));
    let unused = host.ok("agent.task_references", json!({"task_id": "none"}));
    assert_eq!(unused["runs"], json!([]));
}

/// 해석하지 못한 실행은 없는 실행과 코드가 다르고, 목록이 따로 알린다. 다른 키로 접수한 것이 분명하면
/// 키로 찾을 때 알리지 않는다.
#[test]
fn an_unreadable_run_is_named_and_is_not_an_absent_one() {
    let mut host = Host::new();
    let submitted = submit_keyed(&mut host, "mine");
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    host.requested(&run_id, "review");
    let key = record_key(&host, &run_id);
    let broken = |request_key: Value| {
        MemoryValue::Json(json!({"record_format": "other", "request_key": request_key}))
    };
    for (value, named) in [
        (MemoryValue::Json(json!({"record_format": "other"})), true),
        (broken(json!("mine")), true),
        (broken(json!("theirs")), false),
        (broken(Value::Null), false),
    ] {
        let kept = overwrite(&host, &key, &value);
        let listed = host.ok("agent.workflow_list", json!({"request_key": "mine"}));
        assert_eq!(listed["total"], 0, "{listed}");
        let unreadable = listed["unreadable"].as_array().expect("unreadable");
        assert_eq!(unreadable.len(), usize::from(named), "{value:?}: {listed}");
        for method in ["agent.workflow_get", "agent.workflow_delete"] {
            let (code, _) = host.refused(method, json!({ "run_id": run_id }));
            assert_eq!(code, -32603, "{method}");
        }
        overwrite(&host, &key, &kept);
    }
    let listed = host.ok("agent.workflow_list", json!({"request_key": "mine"}));
    assert_eq!(
        (&listed["total"], &listed["unreadable"]),
        (&json!(1), &json!([]))
    );
}

/// `request_key` 가 문자열이 아니면 거르지 않은 목록 대신 -32602 다. null 은 키를 주지 않은 것이다.
#[test]
fn a_non_string_request_key_is_refused() {
    let mut host = Host::new();
    submit(&mut host, two_jobs());
    let error = host.call("agent.workflow_list", json!({"request_key": 123}));
    let error = error.error.expect("refused");
    assert_eq!(error.code, -32602);
    assert!(error.message.contains("request_key"), "{error:?}");
    let listed = host.ok("agent.workflow_list", json!({"request_key": null}));
    assert_eq!(listed["total"], 1);
}

/// 디스크가 차서 실행을 저장하지 못한 제출의 답. 다른 머신에 실행을 맡기는 쪽이 이 모양으로 판정하며, 맡기기의
/// 통합 시험이 같은 파일의 답을 쓴다.
#[test]
fn a_submission_that_meets_a_full_disk_stores_nothing_and_says_so() {
    use crate::ipc::handler::pipeline::deferred::tests::{
        make_request, run_request, writer_core_with,
    };
    use tasty_utils::local_path::LocalPathExt as _;
    let answered: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/attach_common/unstored_submission.json"
    ))
    .expect("json");
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join_local("memory.db");
    let store = tasty_memory::MemoryStore::open(&path).expect("store");
    tasty_memory::testing::stop_growing(&store);
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = writer_core_with(memory, usize::MAX);
    core.workflows.start(&core.tasks);
    let mut large = two_jobs();
    large["inputs"] = json!({"text": {"type": "string"}});
    let params = json!({"workflow": large, "inputs": {"text": "x".repeat(64 * 1024)}});
    let key = Some("meets-a-full-disk");
    // 둘째 답은 키와 함께 보관한 것이다.
    for id in [1, 2] {
        let request = make_request(id, "agent.workflow_submit", params.clone(), key);
        let (response, _) = run_request(&mut core, &request);
        let error = serde_json::to_value(response.error.expect("an error")).expect("json");
        assert_eq!(error, answered);
    }
    let lookup = json!({"request_key": "meets-a-full-disk"});
    let request = make_request(3, "agent.workflow_list", lookup, None);
    let (response, _) = run_request(&mut core, &request);
    assert_eq!(ok(response)["total"], 0);
    core.workflows.engine.request_stop();
}

#[test]
fn the_report_of_a_run_names_the_job_and_the_slot_of_each_task() {
    let mut host = Host::new();
    let run_id = submit(&mut host, two_jobs());
    let review = host.requested(&run_id, "review");
    let report = host.ok("agent.workflow_report", json!({ "run_id": run_id }));
    let tasks = report["tasks"].as_array().expect("tasks");
    // 아직 열리지 않은 자리에는 task 실행이 없다.
    assert_eq!(tasks.len(), 1, "{report}");
    assert_eq!(
        (&tasks[0]["job"], &tasks[0]["slot"]),
        (&json!("issue"), &json!("review"))
    );
    assert_eq!(tasks[0]["task_id"], json!(review));
    let task = host.store(|s| s.get(WS, &review)).expect("read");
    assert!(task.is_some());
}
