//! `agent.workflow_submit`·`agent.workflow_get`(`w:<실행 id>`)·`agent.workflow_list --request-key`·
//! `agent.workflow_delete` 와 실행 task 보호의 오류 코드를 IPC 로 본다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::super::cli_entry_tests::test_core_builder;

fn core() -> crate::app::services::AppServices {
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    test_core_builder()
        .with_memory(memory)
        .build()
        .expect("core")
}

fn call_keyed(
    core: &mut crate::app::services::AppServices,
    method: &str,
    params: Value,
    key: Option<&str>,
) -> JsonRpcResponse {
    let (mut state, mut engine_session) = crate::state::tests::test_state();
    let mut engine = engine_session.borrow_mut();
    let req = tasty_ipc::protocol::JsonRpcRequest {
        caller_agent_id: None,
        response_timeout_ms: None,
        idempotency_key: key.map(str::to_string),
        session_token: None,
        jsonrpc: "2.0".into(),
        id: Some(json!(1)),
        method: method.into(),
        params,
    };
    super::super::handle_with_caller(core, &mut state, &mut engine, &req, &CallerContext::local())
}

fn call(
    core: &mut crate::app::services::AppServices,
    method: &str,
    params: Value,
) -> JsonRpcResponse {
    call_keyed(core, method, params, None)
}

fn ok(resp: JsonRpcResponse) -> Value {
    resp.result
        .unwrap_or_else(|| panic!("expected success: {:?}", resp.error))
}

/// 오류 코드와 `data.reason`.
fn refusal(resp: JsonRpcResponse) -> (i64, Value) {
    let e = resp.error.expect("expected an error");
    (
        e.code.into(),
        e.data.unwrap_or(Value::Null)["reason"].clone(),
    )
}

fn workflow() -> Value {
    let task =
        |id: &str| json!({"id": id, "command": {"kind": "custom", "ipc_method": "system.ping"}});
    json!({"contract_version": 2, "name": "batch", "jobs": [
        {"id": "issue", "graph": {"tasks": [task("review")]}},
        {"id": "merge", "needs": ["issue"], "graph": {"tasks": [task("decide")]}}
    ]})
}

#[test]
fn a_submitted_run_answers_with_its_job_layer_and_is_found_by_its_request_key() {
    let mut core = core();
    let submitted = ok(call_keyed(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
        Some("batch-key"),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    assert_eq!(submitted["id"], json!(format!("w:{run_id}")));
    assert_eq!(submitted["request_key"], json!("batch-key"));
    assert_eq!(
        submitted["jobs"][1]["task_ids"],
        json!([format!("{run_id}.decide")])
    );

    let got = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"id": format!("w:{run_id}"), "workspace_id": 1}),
    ));
    assert_eq!(got["workflow"]["kind"], json!("run"));
    assert_eq!(got["workflow"]["name"], json!("batch"));
    let jobs = got["run"]["jobs"].as_array().expect("job layer");
    assert_eq!(jobs[1]["id"], json!("merge"));
    assert_eq!(jobs[1]["state"], json!("pending"));
    assert_eq!(jobs[1]["start_when"], json!("all_succeeded"));
    assert_eq!(jobs[1]["judgment_pending"], json!(false));
    assert_eq!(got["run"]["request_key"], json!("batch-key"));

    let listed = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": "batch-key", "workspace_id": 1}),
    ));
    assert_eq!(listed["total"], json!(1));
    assert_eq!(listed["workflows"][0]["id"], json!(format!("w:{run_id}")));
    let none = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": "other", "workspace_id": 1}),
    ));
    assert_eq!(none["total"], json!(0));
}

#[test]
fn run_tasks_and_unfinished_runs_are_refused_with_the_workflow_code() {
    let mut core = core();
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();

    let deleted = call(
        &mut core,
        "agent.task_delete",
        json!({"workspace_id": 1, "id": format!("{run_id}.decide"), "force": true}),
    );
    assert_eq!(refusal(deleted), (-32023, json!("workflow_owned")));
    let cancelled = call(
        &mut core,
        "agent.task_cancel",
        json!({"workspace_id": 1, "id": format!("{run_id}.decide")}),
    );
    assert_eq!(refusal(cancelled), (-32023, json!("job_not_open")));
    let run = call(
        &mut core,
        "agent.workflow_delete",
        json!({"workspace_id": 1, "run_id": run_id}),
    );
    assert_eq!(refusal(run), (-32023, json!("workflow_not_finished")));
    let missing = call(
        &mut core,
        "agent.workflow_delete",
        json!({"workspace_id": 1, "run_id": "w-1-000999"}),
    );
    assert_eq!(refusal(missing), (-32023, json!("run_not_found")));
}

#[test]
fn an_invalid_run_stores_nothing() {
    let mut core = core();
    let mut bad = workflow();
    bad["jobs"][1]["needs"] = json!(["nope"]);
    let resp = call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": bad}),
    );
    assert!(resp.error.is_some());
    let tasks = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    assert_eq!(tasks["tasks"], json!([]), "{tasks}");
}

#[test]
fn a_non_boolean_dry_run_is_refused_before_anything_is_deleted() {
    let mut core = core();
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    let resp = call(
        &mut core,
        "agent.workflow_delete",
        json!({"workspace_id": 1, "run_id": run_id, "dry_run": "true"}),
    );
    let e = resp.error.expect("refused");
    assert_eq!(i64::from(e.code), -32602, "{}", e.message);
    assert!(e.message.contains("dry_run"), "{}", e.message);
    let got = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"id": format!("w:{run_id}"), "workspace_id": 1}),
    ));
    assert_eq!(got["run"]["run_id"], json!(run_id));
}

#[test]
fn a_request_key_lookup_keeps_the_surface_filter() {
    let mut core = core();
    ok(call_keyed(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
        Some("k-1"),
    ));
    let other_surface = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": "k-1", "workspace_id": 1, "created_by_surface": 999}),
    ));
    assert_eq!(other_surface["total"], json!(0), "{other_surface}");
    let any_surface = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": "k-1", "workspace_id": 1}),
    ));
    assert_eq!(any_surface["total"], json!(1));
}

#[test]
fn an_unknown_key_inside_a_job_task_command_is_refused_with_its_location() {
    let mut core = core();
    let mut bad = workflow();
    bad["jobs"][0]["graph"]["tasks"][0]["command"]["bogus"] = json!(1);
    let resp = call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": bad}),
    );
    let e = resp.error.expect("refused");
    assert!(
        e.message.contains("/jobs/0/graph/tasks/0/command/bogus"),
        "{}",
        e.message
    );
    let tasks = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    assert_eq!(tasks["tasks"], json!([]), "{tasks}");
}

#[test]
fn task_reads_carry_the_run_and_job_state_and_the_run_counts_jobs() {
    let mut core = core();
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();

    let got = ok(call(
        &mut core,
        "agent.task_get",
        json!({"workspace_id": 1, "id": format!("{run_id}.decide")}),
    ));
    assert_eq!(
        got["workflow_run"],
        json!({"run_id": run_id, "job_id": "merge", "job_state": "pending"})
    );
    let listed = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    let rows = listed["tasks"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["workflow_run"]["run_id"], json!(run_id), "{row}");
    }

    // 실행 밖 task 에는 키가 없다.
    ok(call(
        &mut core,
        "agent.task_create",
        json!({"workspace_id": 1, "name": "plain",
               "command": {"kind": "custom", "ipc_method": "system.ping"}}),
    ));
    let listed = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    let plain = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == json!("plain"))
        .expect("plain task");
    assert!(plain.get("workflow_run").is_none(), "{plain}");

    let view = ok(call(
        &mut core,
        "agent.workflow_get",
        json!({"id": format!("w:{run_id}"), "workspace_id": 1}),
    ));
    let counts = &view["run"]["job_state_counts"];
    let total: u64 = counts
        .as_object()
        .expect("counts")
        .values()
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(total, 2, "{counts}");
    assert_eq!(counts.as_object().unwrap().len(), 6, "{counts}");
    assert!(counts["pending"].as_u64().unwrap() >= 1, "{counts}");
}

/// job 기록·실행 머리를 읽지 못해도 `task_list` 는 그 task 만 job 상태 없이 싣고, purge 는 그 실행을
/// 남긴 채 나머지를 지운다.
#[test]
fn an_unreadable_job_record_or_run_head_leaves_task_list_and_purge_working() {
    use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = test_core_builder()
        .with_memory(memory.clone())
        .build()
        .expect("core");
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    let plain = ok(call(
        &mut core,
        "agent.task_create",
        json!({"workspace_id": 1, "name": "plain",
               "command": {"kind": "custom", "ipc_method": "system.ping"}}),
    ));
    let plain = plain["id"].as_str().expect("plain id").to_string();
    ok(call(
        &mut core,
        "agent.task_cancel",
        json!({"workspace_id": 1, "id": plain}),
    ));
    let broken = MemoryValue::Json(json!({"record_format": "something/else"}));
    for key in [
        format!("tasty.agent.workflow_job.{run_id}.issue"),
        format!("tasty.agent.workflow_run.{run_id}"),
    ] {
        memory
            .lock()
            .unwrap()
            .put(
                HOST_OWNER,
                &Scope::Workspace(1),
                &key,
                &broken,
                &PutOpts::default(),
            )
            .unwrap();
    }

    let listed = ok(call(
        &mut core,
        "agent.task_list",
        json!({"workspace_id": 1}),
    ));
    let rows = listed["tasks"].as_array().expect("rows");
    assert_eq!(rows.len(), 3, "{listed}");
    let row = |id: &str| -> Value {
        rows.iter()
            .find(|r| r["id"] == json!(id))
            .cloned()
            .unwrap_or_else(|| panic!("{id} missing from {listed}"))
    };
    assert_eq!(
        row(&format!("{run_id}.review"))["workflow_run"],
        json!({"run_id": run_id, "job_id": "issue", "job_state": null})
    );
    assert_eq!(
        row(&format!("{run_id}.decide"))["workflow_run"]["job_state"],
        json!("pending")
    );
    assert!(row(&plain).get("workflow_run").is_none());

    let purged = ok(call(
        &mut core,
        "agent.task_purge",
        json!({"workspace_id": 1,
               "states": ["waiting", "ready", "succeeded", "failed", "cancelled", "skipped"]}),
    ));
    assert_eq!(purged["deleted"], json!([plain]), "{purged}");
    assert_eq!(
        purged["retained"],
        json!([format!("{run_id}.decide"), format!("{run_id}.review")]),
        "{purged}"
    );
    assert_eq!(purged["runs"], json!([]), "{purged}");
}

/// 있는 실행의 머리나 job 기록을 해석하지 못한 답은 실행이 없다는 답과 코드가 다르다.
#[test]
fn an_unreadable_run_is_answered_differently_from_an_absent_one() {
    use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = test_core_builder()
        .with_memory(memory.clone())
        .build()
        .expect("core");
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    let head = format!("tasty.agent.workflow_run.{run_id}");
    let job = format!("tasty.agent.workflow_job.{run_id}.issue");
    let scope = Scope::Workspace(1);
    let broken = [
        MemoryValue::Json(json!({"record_format": "something/else"})),
        MemoryValue::Text("not json".into()),
    ];
    for key in [&job, &head] {
        for value in &broken {
            let mut mem = memory.lock().unwrap();
            let kept = mem.get(&scope, key).unwrap().expect("record").value;
            let opts = PutOpts::default();
            mem.put(HOST_OWNER, &scope, key, value, &opts).unwrap();
            drop(mem);
            let get = json!({"workspace_id": 1, "id": format!("w:{run_id}"), "format": "json"});
            let (code, _) = refusal(call(&mut core, "agent.workflow_get", get));
            assert_eq!(code, -32603, "{key}");
            if key == &head {
                let preview = json!({"workspace_id": 1, "run_id": run_id, "dry_run": true});
                let (code, _) = refusal(call(&mut core, "agent.workflow_delete", preview));
                assert_eq!(code, -32603);
            }
            let mut mem = memory.lock().unwrap();
            mem.put(HOST_OWNER, &scope, key, &kept, &opts).unwrap();
        }
    }
    let absent = json!({"workspace_id": 1, "id": "w:w-1-000999", "format": "json"});
    let (code, _) = refusal(call(&mut core, "agent.workflow_get", absent));
    assert_eq!(code, -32602);
}

/// 디스크가 차서 접수를 저장하지 못한 제출의 답. 다른 머신에 실행을 맡기는 쪽이 이 모양으로 판정하며, 맡기기의
/// 통합 시험이 같은 파일의 답을 쓴다.
#[test]
fn a_submission_that_meets_a_full_disk_answers_that_its_outcome_is_unknown() {
    use crate::ipc::handler::pipeline::deferred::tests::{
        make_request, run_request, writer_core_with,
    };
    use tasty_utils::local_path::LocalPathExt as _;
    let answered: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/attach_common/unstored_submission.json"
    ))
    .expect("json");
    let dir = tempfile::tempdir().expect("dir");
    let store =
        tasty_memory::MemoryStore::open(&dir.path().join_local("memory.db")).expect("store");
    tasty_memory::testing::stop_growing(&store);
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = writer_core_with(memory, usize::MAX);
    let mut large = workflow();
    large["jobs"][0]["graph"]["tasks"][0]["command"]["params"] =
        json!({"text": "x".repeat(64 * 1024)});
    let params = json!({"workspace_id": 1, "workflow": large});
    let key = Some("meets-a-full-disk");
    // 둘째 답은 키와 함께 보관한 것이다.
    for id in [1, 2] {
        let request = make_request(id, "agent.workflow_submit", params.clone(), key);
        let (response, _) = run_request(&mut core, &request);
        let error = serde_json::to_value(response.error.expect("an error")).expect("json");
        assert_eq!(error, answered);
    }
    let lookup = json!({"workspace_id": 1, "request_key": "meets-a-full-disk"});
    let (response, _) = run_request(
        &mut core,
        &make_request(3, "agent.workflow_list", lookup, None),
    );
    assert_eq!(ok(response)["total"], json!(0));
}

/// 같은 `request_key` 의 실행 둘 가운데 하나의 job 기록을 읽지 못해도 키 조회는 두 실행을 모두
/// 낸다(요약은 실행 머리와 task 로 만든다).
#[test]
fn a_request_key_lookup_lists_a_run_whose_job_record_is_unreadable() {
    use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = test_core_builder()
        .with_memory(memory.clone())
        .build()
        .expect("core");
    let first = ok(call_keyed(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
        Some("unreadable-job-1"),
    ));
    let mut other = workflow();
    other["jobs"][0]["graph"]["tasks"][0]["id"] = json!("review_2");
    other["jobs"][1]["graph"]["tasks"][0]["id"] = json!("decide_2");
    let second = ok(call_keyed(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": other}),
        Some("unreadable-job-2"),
    ));
    let first_id = first["run_id"].as_str().expect("run id").to_string();
    let second_id = second["run_id"].as_str().expect("run id").to_string();
    {
        let mut mem = memory.lock().unwrap();
        let scope = Scope::Workspace(1);
        // 둘째 실행을 같은 키로 둔다(재전송이 아닌 두 접수가 같은 키를 쓴 꼴).
        let head_key = format!("tasty.agent.workflow_run.{second_id}");
        let MemoryValue::Json(mut head) = mem.get(&scope, &head_key).unwrap().expect("head").value
        else {
            panic!("head is not json");
        };
        head["request_key"] = json!("unreadable-job-1");
        mem.put(
            HOST_OWNER,
            &scope,
            &head_key,
            &MemoryValue::Json(head),
            &PutOpts::default(),
        )
        .unwrap();
        mem.put(
            HOST_OWNER,
            &scope,
            &format!("tasty.agent.workflow_job.{second_id}.issue"),
            &MemoryValue::Json(json!({"record_format": "something/else"})),
            &PutOpts::default(),
        )
        .unwrap();
    }
    let found = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": "unreadable-job-1", "workspace_id": 1}),
    ));
    assert_eq!(found["total"], json!(2), "{found}");
    let ids: Vec<&str> = found["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|w| w["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        vec![format!("w:{first_id}"), format!("w:{second_id}")],
        "{found}"
    );
}

/// `request_key` 가 문자열이 아니면 거르지 않은 목록 대신 -32602 다.
#[test]
fn a_non_string_request_key_is_refused() {
    let mut core = core();
    ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let resp = call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": 123, "workspace_id": 1}),
    );
    let e = resp.error.expect("refused");
    assert_eq!(i64::from(e.code), -32602, "{e:?}");
    assert!(e.message.contains("request_key"), "{}", e.message);
    // null 은 키를 주지 않은 것과 같은 목록을 낸다.
    let with_null = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"request_key": null, "workspace_id": 1}),
    ));
    let without = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1}),
    ));
    assert_eq!(with_null, without);
    assert_ne!(without["total"], json!(0), "{without}");
}

/// 목록은 세 kind 를 한 번씩만 낸다: 실행 하나는 원소 하나이고 그 task 는 keyed·connected 원소에
/// 다시 나오지 않는다. report 는 세 kind 를 모두 받고 실행이면 job 층을 싣는다.
#[test]
fn the_list_and_the_report_cover_a_run_a_keyed_group_and_a_connected_group() {
    let mut core = core();
    let submitted = ok(call(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id");
    let run = format!("w:{run_id}");
    let (decide, review) = (format!("{run_id}.decide"), format!("{run_id}.review"));
    let ping = json!({"kind": "custom", "ipc_method": "system.ping"});
    ok(call(
        &mut core,
        "agent.task_graph_submit",
        json!({"workspace_id": 1, "graph": {"contract_version": 2, "tasks": [
            {"id": "keyed_t", "metadata": {"workflow": "nightly"}, "command": ping}]}}),
    ));
    // 그래프 제출은 묶음 키를 넣으므로, 연결성 그룹은 따로 만든 task 로 만든다.
    let solo = ok(call(
        &mut core,
        "agent.task_create",
        json!({"workspace_id": 1, "name": "solo", "command": ping}),
    ));
    let solo_id = solo["id"].as_str().expect("task id").to_string();
    let connected = format!("c:{solo_id}");

    let listed = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id": 1, "include_tasks": true}),
    ));
    let rows: Vec<(String, String, String, Vec<String>)> = listed["workflows"]
        .as_array()
        .expect("workflows")
        .iter()
        .map(|w| {
            let text = |k: &str| w[k].as_str().expect(k).to_string();
            let tasks = w["task_ids"].as_array().expect("task_ids");
            (
                text("id"),
                text("kind"),
                text("name"),
                tasks.iter().map(|t| t.as_str().unwrap().into()).collect(),
            )
        })
        .collect();
    let row = |id: &str, kind: &str, name: &str, tasks: &[&str]| {
        (
            id.to_string(),
            kind.to_string(),
            name.to_string(),
            tasks.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        rows,
        vec![
            row(&connected, "connected", "solo", &[&solo_id]),
            row("m:nightly", "keyed", "nightly", &["keyed_t"]),
            row(&run, "run", "batch", &[&decide, &review]),
        ],
        "{listed}"
    );
    assert_eq!(listed["total"], json!(3));

    let report = |core: &mut crate::app::services::AppServices, id: &str| {
        ok(call(
            core,
            "agent.workflow_report",
            json!({"id": id, "workspace_id": 1}),
        ))
    };
    let of_run = report(&mut core, &run);
    assert_eq!(of_run["kind"], json!("run"), "{of_run}");
    assert_eq!(of_run["name"], json!("batch"));
    let jobs: Vec<(&str, &str)> = of_run["run"]["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .map(|j| (j["id"].as_str().unwrap(), j["state"].as_str().unwrap()))
        .collect();
    assert_eq!(jobs, vec![("issue", "active"), ("merge", "pending")]);
    let by_job: Vec<(&str, &str)> = of_run["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .map(|t| (t["task_id"].as_str().unwrap(), t["job"].as_str().unwrap()))
        .collect();
    assert_eq!(
        by_job,
        vec![(decide.as_str(), "merge"), (review.as_str(), "issue")]
    );

    for (id, kind) in [("m:nightly", "keyed"), (connected.as_str(), "connected")] {
        let other = report(&mut core, id);
        assert_eq!(other["kind"], json!(kind), "{other}");
        assert!(other.get("run").is_none(), "{other}");
        assert!(other["tasks"][0].get("job").is_none(), "{other}");
    }

    // 실행의 task 는 옛 연결성 id 로 찾을 수 없다.
    let gone = call(
        &mut core,
        "agent.workflow_get",
        json!({"id": "c:review", "workspace_id": 1}),
    );
    assert_eq!(gone.error.expect("unknown id").code, -32602);
}

#[test]
fn workflow_validation_does_not_create_runs_and_rejects_invalid_graphs() {
    let mut core = core();
    let mut body = json!({"workspace_id": 1, "workflow": workflow()});
    let plan = ok(call(&mut core, "agent.workflow_validate", body.clone()));
    assert_eq!(plan["activated"], false);
    assert_eq!(plan["tasks"], 2);
    assert!(plan.get("run_id").is_none());
    body["workflow"]["jobs"][1]["needs"] = json!(["missing"]);
    assert!(
        call(&mut core, "agent.workflow_validate", body)
            .error
            .is_some()
    );
    let list = ok(call(
        &mut core,
        "agent.workflow_list",
        json!({"workspace_id":1}),
    ));
    assert_eq!(list["workflows"], json!([]));
}

/// 해석하지 못한 실행 기록은 키를 알 수 없으므로 빼지 않고 따로 알린다. 다른 키로 접수한 것이 분명한
/// 기록은 알리지 않는다.
#[test]
fn a_request_key_lookup_names_the_runs_it_could_not_read() {
    use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
    let store = tasty_memory::MemoryStore::open_in_memory().expect("store");
    let memory = std::sync::Arc::new(std::sync::Mutex::new(store));
    let mut core = test_core_builder()
        .with_memory(memory.clone())
        .build()
        .expect("core");
    let submitted = ok(call_keyed(
        &mut core,
        "agent.workflow_submit",
        json!({"workspace_id": 1, "workflow": workflow()}),
        Some("mine"),
    ));
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    let mut look = || {
        ok(call(
            &mut core,
            "agent.workflow_list",
            json!({"request_key": "mine", "workspace_id": 1}),
        ))
    };
    let readable = look();
    assert_eq!(readable["total"], json!(1));
    assert_eq!(readable["unreadable"], json!([]));
    for (broken, named) in [
        (MemoryValue::Text("not json".into()), true),
        (MemoryValue::Json(json!({"record_format": "other"})), true),
        (
            MemoryValue::Json(json!({"record_format": "other", "request_key": "mine"})),
            true,
        ),
        (
            MemoryValue::Json(json!({"record_format": "other", "request_key": "theirs"})),
            false,
        ),
        (
            MemoryValue::Json(json!({"record_format": "other", "request_key": null})),
            false,
        ),
    ] {
        memory
            .lock()
            .unwrap()
            .put(
                HOST_OWNER,
                &Scope::Workspace(1),
                &format!("tasty.agent.workflow_run.{run_id}"),
                &broken,
                &PutOpts::default(),
            )
            .unwrap();
        let listed = look();
        assert_eq!(listed["total"], json!(0), "{listed}");
        let unreadable = listed["unreadable"].as_array().expect("unreadable");
        assert_eq!(unreadable.len(), usize::from(named), "{broken:?}: {listed}");
        if named {
            assert_eq!(unreadable[0]["workspace_id"], json!(1));
            assert_eq!(unreadable[0]["run_id"], json!(run_id));
            assert!(unreadable[0]["error"].is_string(), "{listed}");
        }
    }
}
