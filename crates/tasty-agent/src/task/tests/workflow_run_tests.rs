//! workflow 실행 제출 검증 — job 층 규칙, job 사이 참조 경계, `from_job` 타입, 예약 키.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tempfile::TempDir;

use super::workflow::run::{META_JOB, META_RUN, WorkflowSpec};
use super::*;
use crate::AgentError;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

fn wf(v: Value) -> WorkflowSpec {
    serde_json::from_value(v).expect("workflow spec")
}

fn failure(e: AgentError) -> contract::TaskFailure {
    match e {
        AgentError::TypeContract(f) => *f,
        other => panic!("expected a contract error, got {other:?}"),
    }
}

/// 이슈 job 둘과 병합 job 하나. 병합 task 는 `merge_input` 을 입력 binding 으로 받는다.
fn merge_workflow(merge_bindings: Value, merge_fields: Value) -> Value {
    json!({"contract_version": 2, "name": "batch",
    "types": {"Verdict": {"type": "object", "fields": {
        "verdict": {"type": "enum", "values": ["pass", "revise"]},
        "sha": {"type": "string"}}}},
    "jobs": [
        {"id": "issue_a", "graph": {"tasks": [
            {"id": "a_review", "command": custom(), "output_schema": {"ref": "Verdict"}}]},
         "result": {"verdict": {"from_task": "a_review", "pointer": "/verdict"},
                    "sha": {"from_task": "a_review", "pointer": "/sha"}}},
        {"id": "issue_b", "graph": {"tasks": [
            {"id": "b_review", "command": custom(), "output_schema": {"ref": "Verdict"}}]},
         "result": {"verdict": {"from_task": "b_review", "pointer": "/verdict"}}},
        {"id": "merge", "needs": ["issue_a", "issue_b"], "start_when": "all_finished",
         "graph": {"tasks": [
            {"id": "merge_decide", "command": custom(),
             "input_schema": {"type": "object", "fields": merge_fields},
             "bindings": merge_bindings}]}}
    ]})
}

#[test]
fn a_merge_job_binds_whole_result_documents_and_single_fields() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let doc = json!({"type": "json"});
    let plan = store
        .plan_workflow(
            1,
            wf(merge_workflow(
                json!({"a": {"from_job": "issue_a", "pointer": ""},
                       "b_verdict": {"from_job": "issue_b", "pointer": "/outputs/verdict"},
                       "a_state": {"from_job": "issue_a", "pointer": "/state"}}),
                json!({"a": doc,
                       "b_verdict": {"type": "enum", "values": ["pass", "revise"], "nullable": true},
                       "a_state": {"type": "enum",
                                   "values": ["succeeded", "failed", "cancelled", "not_started"]}}),
            )),
            7,
        )
        .expect("valid workflow");
    assert!(plan.run_id.starts_with("w-7-"), "{}", plan.run_id);
    assert_eq!(plan.jobs.len(), 3);
    let merge = plan.jobs.iter().find(|j| j.id == "merge").unwrap();
    let task = &merge.graph.tasks[0];
    assert_eq!(task.metadata[META_RUN], json!(plan.run_id));
    assert_eq!(task.metadata[META_JOB], json!("merge"));
    // 실행으로 묶이므로 표시 그룹 키를 넣지 않는다.
    assert!(task.metadata.get("workflow").is_none());
    // 두 job 의 결과 문서를 합쳐 받는 task 는 입력 합계 경고를 받는다.
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
    assert!(plan.warnings[0].contains("merge_decide"));
    // 검증은 아무것도 쓰지 않는다.
    assert!(store.list(1).unwrap().is_empty());
}

#[test]
fn a_result_field_keeps_its_source_type_and_becomes_nullable() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    // nullable 이 아닌 입력에는 null 일 수 있는 결과 출력을 그대로 받을 수 없다.
    let e = store
        .plan_workflow(
            1,
            wf(merge_workflow(
                json!({"v": {"from_job": "issue_b", "pointer": "/outputs/verdict"}}),
                json!({"v": {"type": "enum", "values": ["pass", "revise"]}}),
            )),
            0,
        )
        .unwrap_err();
    let f = failure(e);
    assert_eq!(
        f.location.as_deref(),
        Some("/jobs/2/graph/tasks/0/bindings/v")
    );
    // 다른 타입에는 받을 수 없다.
    let e = store
        .plan_workflow(
            1,
            wf(merge_workflow(
                json!({"v": {"from_job": "issue_b", "pointer": "/outputs/verdict"}}),
                json!({"v": {"type": "int64", "nullable": true}}),
            )),
            0,
        )
        .unwrap_err();
    assert!(failure(e).message.contains("issue_b"));
}

#[test]
fn from_job_must_name_a_job_in_needs() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let mut v = merge_workflow(
        json!({"a": {"from_job": "issue_a", "pointer": ""}}),
        json!({"a": {"type": "json"}}),
    );
    v["jobs"][2]["needs"] = json!(["issue_b"]);
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(
        f.message.contains("not in this job's needs"),
        "{}",
        f.message
    );
    assert_eq!(
        f.location.as_deref(),
        Some("/jobs/2/graph/tasks/0/bindings/a/from_job")
    );
}

#[test]
fn a_plain_task_graph_cannot_read_a_job_result() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2, "tasks": [
        {"id": "x", "command": custom(),
         "input_schema": {"type": "object", "fields": {"a": {"type": "json"}}},
         "bindings": {"a": {"from_job": "issue_a"}}}]}))
    .unwrap();
    let f = failure(store.submit_graph(1, graph, 0).unwrap_err());
    assert!(f.message.contains("workflow job"), "{}", f.message);
}

#[test]
fn two_jobs_cannot_share_a_task_id() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][1]["graph"]["tasks"][0]["id"] = json!("a_review");
    v["jobs"][1]["result"]["verdict"]["from_task"] = json!("a_review");
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("another job"), "{}", f.message);
    assert_eq!(f.location.as_deref(), Some("/jobs/1/graph/tasks/0/id"));
}

#[test]
fn a_task_cannot_reference_a_task_of_another_job_directly() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    for (field, value) in [
        ("depends_on", json!(["a_review"])),
        (
            "bindings",
            json!({"v": {"from_task": "a_review", "pointer": "/verdict"}}),
        ),
    ] {
        let mut v = merge_workflow(json!({}), json!({}));
        let task = &mut v["jobs"][2]["graph"]["tasks"][0];
        task[field] = value;
        if field == "bindings" {
            task["input_schema"] = json!({"type": "object", "fields": {"v": {"type": "enum", "values": ["pass", "revise"]}}});
        }
        let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
        assert!(
            f.message.contains("outside job merge"),
            "{field}: {}",
            f.message
        );
    }
}

#[test]
fn a_job_task_cannot_reference_a_stored_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let graph: TaskGraphSpec = serde_json::from_value(
        json!({"contract_version": 2, "tasks": [{"id": "outside", "command": custom()}]}),
    )
    .unwrap();
    store.submit_graph(1, graph, 0).unwrap();
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][0]["graph"]["tasks"][0]["depends_on"] = json!(["outside"]);
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("outside job issue_a"), "{}", f.message);
}

/// 정의를 고치는 함수, 기대 메시지 조각, 기대 위치.
type Case = (Box<dyn Fn(&mut Value)>, &'static str, &'static str);

#[test]
fn an_empty_job_a_cycle_and_bad_needs_are_rejected() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let cases: Vec<Case> = vec![
        (
            Box::new(|v| v["jobs"][0]["graph"]["tasks"] = json!([])),
            "at least one task",
            "/jobs/0/graph/tasks",
        ),
        (
            Box::new(|v| v["jobs"][0]["needs"] = json!(["merge"])),
            "cycle",
            "/jobs",
        ),
        (
            Box::new(|v| v["jobs"][0]["needs"] = json!(["nope"])),
            "unknown job nope",
            "/jobs/0/needs/0",
        ),
        (
            Box::new(|v| v["jobs"][0]["needs"] = json!(["issue_a"])),
            "itself",
            "/jobs/0/needs/0",
        ),
        (
            Box::new(|v| v["jobs"][1]["id"] = json!("issue_a")),
            "more than once",
            "/jobs/1/id",
        ),
        (
            Box::new(|v| v["jobs"][1]["id"] = json!("issue.b")),
            "'.'",
            "/jobs/1/id",
        ),
        (
            Box::new(|v| v["jobs"] = json!([])),
            "at least one job",
            "/jobs",
        ),
    ];
    for (edit, needle, location) in cases {
        let mut v = merge_workflow(json!({}), json!({}));
        edit(&mut v);
        let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
        assert!(f.message.contains(needle), "{needle}: {}", f.message);
        assert_eq!(f.location.as_deref(), Some(location), "{needle}");
    }
}

#[test]
fn result_sources_stay_in_their_job_and_name_rules_hold() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][0]["result"]["other"] = json!({"from_task": "b_review"});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("not in this job"), "{}", f.message);

    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][0]["result"]["x"] = json!({"from_task": "a_review", "pointer": "/missing"});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert_eq!(f.location.as_deref(), Some("/jobs/0/result/x/pointer"));

    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][0]["result"]["Bad-Name"] = json!({"from_task": "a_review"});
    assert!(store.plan_workflow(1, wf(v), 0).is_err());

    let mut v = merge_workflow(json!({}), json!({}));
    let many: serde_json::Map<String, Value> = (0..65)
        .map(|i| (format!("r{i}"), json!({"from_task": "a_review"})))
        .collect();
    v["jobs"][0]["result"] = Value::Object(many);
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("at most 64"), "{}", f.message);
}

#[test]
fn the_task_limit_applies_to_the_whole_workflow() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let tasks = |prefix: &str, n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!({"id": format!("{prefix}{i}"), "command": custom()}))
            .collect()
    };
    let v = json!({"contract_version": 2, "jobs": [
        {"id": "a", "graph": {"tasks": tasks("a", 600)}},
        {"id": "b", "graph": {"tasks": tasks("b", 401)}}]});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("at most 1000"), "{}", f.message);
}

#[test]
fn reserved_metadata_keys_are_refused_on_every_creation_path() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    for key in [META_RUN, META_JOB] {
        let opts = TaskCreateOpts {
            workspace_id: 1,
            name: "x".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                workspace_id: 1,
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::default(),
            metadata: json!({ key: "w-1-000000" }),
            now_ms: 0,
            created_by_surface: None,
        };
        let e = store.create(opts.clone()).unwrap_err();
        assert!(e.to_string().contains("reserved"), "{e}");
        let e = store.create_reserved_for_fallback(opts).unwrap_err();
        assert!(e.to_string().contains("reserved"), "{e}");
        let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2,
            "tasks": [{"id": "g", "command": custom(), "metadata": { key: "x" }}]}))
        .unwrap();
        let f = failure(store.submit_graph(1, graph, 0).unwrap_err());
        assert!(f.message.contains("reserved"), "{}", f.message);
        let mut v = merge_workflow(json!({}), json!({}));
        v["jobs"][0]["graph"]["tasks"][0]["metadata"] = json!({ key: "x" });
        let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
        assert!(f.message.contains("reserved"), "{}", f.message);

        // inline fallback 정의는 실패 때 task 가 되므로 그 metadata 도 생성 때 거절한다(중첩 포함).
        let inline = json!({"kind": "fallback", "inline": {"name": "fb", "command": custom(),
            "on_failure": {"kind": "fallback", "inline": {"name": "fb2", "command": custom(),
                "metadata": { key: "x" }}}}});
        let opts = TaskCreateOpts {
            on_failure: serde_json::from_value(inline.clone()).unwrap(),
            metadata: json!({}),
            ..opts_with(key)
        };
        let e = store.create(opts).unwrap_err();
        assert!(e.to_string().contains("reserved"), "{e}");
        assert!(
            e.to_string().contains(&format!(
                "/on_failure/inline/on_failure/inline/metadata/{key}"
            )),
            "{e}"
        );
        let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2,
            "tasks": [{"id": "g", "command": custom(), "on_failure": inline}]}))
        .unwrap();
        let f = failure(store.submit_graph(1, graph, 0).unwrap_err());
        assert!(f.message.contains("reserved"), "{}", f.message);
        assert_eq!(
            f.location.as_deref(),
            Some(format!("/tasks/0/on_failure/inline/on_failure/inline/metadata/{key}").as_str())
        );
        let mut v = merge_workflow(json!({}), json!({}));
        v["jobs"][0]["graph"]["tasks"][0]["on_failure"] = inline;
        let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
        assert!(f.message.contains("reserved"), "{}", f.message);
    }
    assert!(store.list(1).unwrap().is_empty());
}

fn opts_with(key: &str) -> TaskCreateOpts {
    TaskCreateOpts {
        workspace_id: 1,
        name: "x".into(),
        command: TaskCommand::Run {
            command: vec!["true".into()],
            workspace_id: 1,
            cwd: None,
        },
        depends_on: vec![],
        on_failure: OnFailure::default(),
        metadata: json!({ key: "w-1-000000" }),
        now_ms: 0,
        created_by_surface: None,
    }
}

#[test]
fn a_run_task_does_not_take_the_display_group_key() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][1]["graph"]["tasks"][0]["metadata"] = json!({"workflow": "mine", "note": 1});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("grouped by the run"), "{}", f.message);
    assert_eq!(
        f.location.as_deref(),
        Some("/jobs/1/graph/tasks/0/metadata/workflow")
    );
    // 다른 metadata 는 그대로 받는다.
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][1]["graph"]["tasks"][0]["metadata"] = json!({"note": 1});
    let plan = store.plan_workflow(1, wf(v), 0).expect("valid workflow");
    let task = &plan.jobs[1].graph.tasks[0];
    assert_eq!(task.metadata["note"], json!(1));
    assert!(task.metadata.get("workflow").is_none());
}

#[test]
fn an_inline_fallback_cannot_cross_the_run_boundary() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2,
        "tasks": [{"id": "member", "command": custom()}, {"id": "plain", "command": custom()}]}))
    .unwrap();
    store.submit_graph(1, graph, 0).unwrap();
    let mut member = store.get(1, &"member".to_string()).unwrap().unwrap();
    member.metadata = json!({ META_RUN: "w-1-000000", META_JOB: "j" });
    store.put(&member).unwrap();

    // 실행 밖 task 의 inline fallback 이 실행 task 를 가리키면 생성·그래프 제출에서 거절한다.
    for inline in [
        json!({"name": "fb", "command": custom(), "depends_on_override": ["member"]}),
        json!({"name": "fb", "command": custom(),
               "on_failure": {"kind": "fallback", "task": "member"}}),
        json!({"name": "fb", "command": {"kind": "reduce", "inputs": ["member"], "strategy": {"kind": "all"}}}),
    ] {
        let on_failure = json!({"kind": "fallback", "inline": inline});
        let opts = TaskCreateOpts {
            on_failure: serde_json::from_value(on_failure.clone()).unwrap(),
            metadata: json!({}),
            ..opts_with("x")
        };
        let e = store.create(opts).unwrap_err();
        assert!(e.to_string().contains("belongs to workflow run"), "{e}");
        let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2,
            "tasks": [{"id": "g", "command": custom(), "on_failure": on_failure}]}))
        .unwrap();
        let f = failure(store.submit_graph(1, graph, 0).unwrap_err());
        assert!(
            f.message.contains("belongs to workflow run"),
            "{}",
            f.message
        );
    }

    // job task 의 inline fallback 이 job 밖 task 를 가리키면 workflow 제출에서 거절한다.
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][1]["graph"]["tasks"][0]["on_failure"] = json!({"kind": "fallback",
        "inline": {"name": "fb", "command": custom(), "depends_on_override": ["a_review"]}});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("outside job issue_b"), "{}", f.message);
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][0]["graph"]["tasks"][0]["on_failure"] = json!({"kind": "fallback",
        "inline": {"name": "fb", "command": custom(), "depends_on_override": ["plain"]}});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("outside job issue_a"), "{}", f.message);

    // 실패 때 만들어지는 fallback 도 그때 저장된 행과 대조한다. 실행 task 의 fallback 이
    // job 밖 task 에 기대면 만들지 않는다.
    let mut run_main = store.get(1, &"plain".to_string()).unwrap().unwrap();
    run_main.metadata = json!({ META_RUN: "w-1-000000", META_JOB: "j" });
    store.put(&run_main).unwrap();
    let outside = store.create(opts_with_meta(json!({}))).unwrap();
    let mut fallback_main = store.get(1, &"member".to_string()).unwrap().unwrap();
    fallback_main.on_failure = serde_json::from_value(json!({"kind": "fallback",
        "inline": {"name": "fb", "command": custom(), "depends_on_override": [outside.id]}}))
    .unwrap();
    store.put(&fallback_main).unwrap();
    store
        .set_state(1, &"member".to_string(), TaskState::Running, 1)
        .unwrap();
    let e = store
        .set_state(
            1,
            &"member".to_string(),
            TaskState::Failed {
                error: "boom".into(),
            },
            2,
        )
        .unwrap_err();
    assert!(e.to_string().contains("outside job j"), "{e}");
}

fn opts_with_meta(metadata: Value) -> TaskCreateOpts {
    TaskCreateOpts {
        metadata,
        ..opts_with("x")
    }
}

#[test]
fn tasks_outside_a_run_cannot_reference_its_tasks() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let graph: TaskGraphSpec = serde_json::from_value(
        json!({"contract_version": 2, "tasks": [{"id": "member", "command": custom()}]}),
    )
    .unwrap();
    store.submit_graph(1, graph, 0).unwrap();
    // 저장된 task 를 실행 소속으로 만든다(엔진이 쓰는 모양).
    let mut member = store.get(1, &"member".to_string()).unwrap().unwrap();
    member.metadata = json!({ META_RUN: "w-1-000000", META_JOB: "j" });
    store.put(&member).unwrap();

    let opts = TaskCreateOpts {
        workspace_id: 1,
        name: "outside".into(),
        command: TaskCommand::Run {
            command: vec!["true".into()],
            workspace_id: 1,
            cwd: None,
        },
        depends_on: vec!["member".into()],
        on_failure: OnFailure::default(),
        metadata: json!({}),
        now_ms: 0,
        created_by_surface: None,
    };
    let e = store.create(opts).unwrap_err();
    assert!(e.to_string().contains("belongs to workflow run"), "{e}");
    let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2,
        "tasks": [{"id": "g", "command": custom(), "depends_on": ["member"]}]}))
    .unwrap();
    let f = failure(store.submit_graph(1, graph, 0).unwrap_err());
    assert!(
        f.message.contains("belongs to workflow run"),
        "{}",
        f.message
    );
}

/// 지운 task 를 가리키던 참조(`depends_on`·fallback·inline fallback)가 실행 밖 task 에 남아 있어도
/// 실행 task 는 같은 이름을 쓸 수 있다. 저장 id 가 달라 남은 참조가 새 task 에 붙지 않는다.
#[test]
fn a_run_task_does_not_collide_with_an_id_a_stored_task_still_refers_to() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2, "tasks": [
        {"id": "gone", "command": custom()},
        {"id": "holder", "command": custom(), "depends_on": ["gone"]},
        {"id": "fb", "command": custom()},
        {"id": "main", "command": custom(), "on_failure": {"kind": "fallback", "task": "fb"}},
        {"id": "ghost", "command": custom()}
    ]}))
    .unwrap();
    store.submit_graph(1, graph, 0).unwrap();
    // inline fallback 은 v1 생성으로만 받는다.
    let inline = json!({"kind": "fallback",
        "inline": {"name": "late", "command": custom(), "depends_on_override": ["ghost"]}});
    store
        .create(TaskCreateOpts {
            on_failure: serde_json::from_value(inline).unwrap(),
            metadata: json!({}),
            ..opts_with("x")
        })
        .unwrap();
    let force = TaskDeleteOpts {
        cascade: false,
        force: true,
    };
    for id in ["gone", "fb", "ghost"] {
        store.delete_checked(1, &id.to_string(), force).unwrap();
    }
    let single = |id: &str| {
        wf(json!({"contract_version": 2, "jobs": [
            {"id": "j", "graph": {"tasks": [{"id": id, "command": custom()}]}}]}))
    };
    // 실행의 task 는 실행 id 를 앞에 붙여 저장하므로 남은 참조의 id 와 겹치지 않는다. 그래서 남은
    // 참조가 새 task 에 다시 붙지 않는다.
    for id in ["gone", "fb", "ghost"] {
        let plan = store.plan_workflow(1, single(id), 0).expect("plan");
        let stored: Vec<&str> = plan.tasks().map(|t| t.id.as_str()).collect();
        assert_eq!(stored, [format!("{}.{id}", plan.run_id)]);
    }
    // 아무도 가리키지 않는 id 는 받는다.
    store
        .plan_workflow(1, single("fresh"), 0)
        .expect("valid workflow");
}

/// 실행 task 는 엔진의 inline fallback 표지 `metadata.fallback_of` 를 받지 않는다.
#[test]
fn a_run_task_cannot_declare_fallback_of() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, "_host", &seq);
    let mut v = merge_workflow(json!({}), json!({}));
    v["jobs"][1]["graph"]["tasks"][0]["metadata"] = json!({"fallback_of": "elsewhere"});
    let f = failure(store.plan_workflow(1, wf(v), 0).unwrap_err());
    assert!(f.message.contains("set by the engine"), "{}", f.message);
    assert_eq!(
        f.location.as_deref(),
        Some("/jobs/1/graph/tasks/0/metadata/fallback_of")
    );
}

/// 실행 job `j` 에 inline fallback 을 단 `main` 과 그것을 `depends_on` 으로 기다리는 `down` 을 둔다.
fn run_main_with_downstream(store: &mut TaskStore<'_>) {
    let graph: TaskGraphSpec = serde_json::from_value(json!({"contract_version": 2, "tasks": [
        {"id": "main", "command": custom()},
        {"id": "down", "command": custom(), "depends_on": ["main"]}
    ]}))
    .unwrap();
    store.submit_graph(1, graph, 0).unwrap();
    for id in ["main", "down"] {
        let mut t = store.get(1, &id.to_string()).unwrap().unwrap();
        t.metadata = json!({ META_RUN: "w-1-000000", META_JOB: "j" });
        if id == "main" {
            t.on_failure = serde_json::from_value(
                json!({"kind": "fallback", "inline": {"name": "fb", "command": custom()}}),
            )
            .unwrap();
        }
        store.put(&t).unwrap();
    }
}

fn state_of(store: &TaskStore<'_>, id: &str) -> TaskState {
    store.get(1, &id.to_string()).unwrap().unwrap().state
}

fn finish(store: &mut TaskStore<'_>, id: &TaskId, end: TaskState, at: u64) {
    store.set_state(1, id, TaskState::Running, at).unwrap();
    store.set_state(1, id, end, at + 1).unwrap();
}

/// 실행 밖 task 가 실행 main 의 id 를 `fallback_of` 로 가져도, main 이 실패하면 선언된 inline
/// fallback 을 만들고(실행 밖 표지를 이미 만든 fallback 으로 세지 않는다), main 하류는 그
/// fallback 의 결과로 판정한다(성공한 실행 밖 표지가 실패를 덮지 않는다).
#[test]
fn an_outside_fallback_of_mark_does_not_stand_in_for_a_run_fallback() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    run_main_with_downstream(&mut store);
    // 표지가 여럿이면 순회 순서와 상관없이 거름이 없을 때 거의 늘 표지 하나가 먼저 골린다.
    let mut decoys = Vec::new();
    for i in 0..16 {
        let decoy = store
            .create(opts_with_meta(json!({"fallback_of": "main"})))
            .unwrap();
        finish(&mut store, &decoy.id, TaskState::Succeeded, 10 + i * 2);
        decoys.push(decoy.id);
    }

    finish(
        &mut store,
        &"main".to_string(),
        TaskState::Failed {
            error: "boom".into(),
        },
        100,
    );
    let made: Vec<Task> = store
        .list(1)
        .unwrap()
        .into_iter()
        .filter(|t| {
            !decoys.contains(&t.id) && t.metadata.get("fallback_of") == Some(&json!("main"))
        })
        .collect();
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].metadata[META_RUN], json!("w-1-000000"));
    assert_eq!(made[0].metadata[META_JOB], json!("j"));
    assert_eq!(state_of(&store, "down"), TaskState::Waiting);

    finish(
        &mut store,
        &made[0].id,
        TaskState::Failed {
            error: "fallback boom".into(),
        },
        200,
    );
    assert_eq!(state_of(&store, "down"), TaskState::Skipped);
}

/// 실행 밖 `fallback_of` 표지가 끝나도 실행 main 의 하류를 다시 판정하지 않는다.
#[test]
fn an_outside_fallback_of_mark_finishing_does_not_rejudge_a_run_main_downstream() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    run_main_with_downstream(&mut store);
    let decoy = store
        .create(opts_with_meta(json!({"fallback_of": "main"})))
        .unwrap();
    finish(
        &mut store,
        &"main".to_string(),
        TaskState::Failed {
            error: "boom".into(),
        },
        10,
    );
    assert_eq!(state_of(&store, "down"), TaskState::Waiting);
    // 진짜 fallback 의 성공을 하류 판정 없이 적어 둔다. 하류가 다시 판정되면 Ready 가 된다.
    let mut fb = store
        .list(1)
        .unwrap()
        .into_iter()
        .find(|t| t.id != decoy.id && t.metadata.get("fallback_of") == Some(&json!("main")))
        .expect("inline fallback");
    fb.state = TaskState::Succeeded;
    store.put(&fb).unwrap();

    finish(&mut store, &decoy.id, TaskState::Succeeded, 20);
    assert_eq!(state_of(&store, "down"), TaskState::Waiting);
}

#[test]
fn nested_definition_errors_point_into_the_child() {
    let (_td, mut mem, seq) = fresh();
    let store = TaskStore::new(&mut mem, tasty_memory::HOST_OWNER, &seq);
    let mut root = json!({"contract_version":2,"jobs":[{"id":"root","graph":{"tasks":[{
        "id":"invoke","command":{"kind":"workflow","job":"check","definition":{
            "contract_version":2,"jobs":[{"id":"check","needs":["missing"],"graph":{"tasks":[{"id":"ping","command":custom()}]}}]
        }}
    }]}}]});
    let location = |def: &Value| {
        failure(
            store
                .plan_workflow(1, WorkflowSpec::from_json(def).unwrap(), 1)
                .unwrap_err(),
        )
        .location
        .unwrap()
    };
    assert!(location(&root).starts_with("/jobs/0/graph/tasks/0/command/definition/jobs/0/needs"));
    root["jobs"][0]["graph"]["tasks"][0]["command"]["definition"]["jobs"][0]["needs"] = json!([]);
    root["jobs"][0]["graph"]["tasks"][0]["command"]["job"] = json!("no_such_job");
    assert_eq!(location(&root), "/jobs/0/graph/tasks/0/command/job");
}
