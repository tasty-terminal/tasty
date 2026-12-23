//! v2 입력 binding 의 실행 경계 — 그래프 활성화 전 tick, 입력 snapshot, argv·stdin·params 매핑.

use serde_json::{Value, json};
use tasty_agent::TaskState;
use tasty_agent::runner::RunnerLoop;
use tasty_agent::task::contract::FailureStage;
use tasty_agent::task::{TaskGraphSpec, TaskStore};
#[cfg(unix)]
use tasty_utils::local_path::LocalPathExt as _;

use super::tests::fresh_ctx;
use super::*;

fn spec(v: Value) -> TaskGraphSpec {
    serde_json::from_value(v).expect("graph spec")
}

fn store_op<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    ctx.with_store(|mem| {
        let seq = ctx.agent_seq.clone();
        let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
        f(&mut store)
    })
}

fn get(ctx: &RunnerContext, id: &str) -> Task {
    store_op(ctx, |s| s.get(1, &id.to_string()).unwrap().expect("task"))
}

/// 러너 스레드의 한 tick 과 같은 일을 한다. 저장소 snapshot 을 읽고 상태·결과를 기록한다.
fn tick(ctx: &RunnerContext, runner: &mut RunnerLoop<HostExecutor>, now: u64) {
    let snapshot = store_op(ctx, |s| s.list(1).unwrap());
    let set_ctx = ctx.clone();
    let res_ctx = ctx.clone();
    runner.tick(
        1,
        now,
        &snapshot,
        move |ws, id, st, n| store_op(&set_ctx, |s| s.set_state(ws, id, st, n).map(|_| ())),
        move |ws, id, c, n| store_op(&res_ctx, |s| s.complete(ws, id, c, n).map(|_| ())),
    );
}

fn tick_until_terminal(ctx: &RunnerContext, runner: &mut RunnerLoop<HostExecutor>, id: &str) {
    for n in 0..200 {
        tick(ctx, runner, 10 + n);
        if get(ctx, id).state.is_terminal() {
            return;
        }
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
    // 마지막 sleep 뒤 러너를 더 돌리지 않고 한 번 더 읽는다.
    let state = get(ctx, id).state;
    assert!(state.is_terminal(), "{id} did not finish: {state:?}");
}

fn finish(ctx: &RunnerContext, id: &str, output: Value) {
    store_op(ctx, |s| {
        let id = id.to_string();
        s.set_state(1, &id, TaskState::Running, 1).unwrap();
        s.set_result(
            1,
            &id,
            TaskResult {
                exit_code: None,
                output: Some(output),
                error: None,
            },
        )
        .unwrap();
        s.set_state(1, &id, TaskState::Succeeded, 2).unwrap();
    });
}

#[cfg(unix)]
#[test]
fn a_tick_between_staging_and_activation_dispatches_nothing() {
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "first", "command": {"kind": "run", "command": ["true"]}},
        {"id": "second", "command": {"kind": "run", "command": ["true"]},
         "depends_on": ["first"]}
    ]});
    let plan = store_op(&ctx, |s| {
        let plan = s.plan_graph(1, spec(graph), 0).unwrap();
        s.stage_graph(&plan).unwrap();
        plan
    });
    // 저장은 끝났지만 활성화 전이다. 실제 tick 이 돌아도 아무것도 실행되지 않는다.
    for n in 0..3 {
        tick(&ctx, &mut runner, n);
    }
    assert_eq!(get(&ctx, "first").state, TaskState::Waiting);
    assert_eq!(get(&ctx, "first").started_at, None);

    store_op(&ctx, |s| s.activate_graph(&plan, 5).unwrap());
    tick_until_terminal(&ctx, &mut runner, "second");
    assert_eq!(get(&ctx, "first").state, TaskState::Succeeded);
    assert_eq!(get(&ctx, "second").state, TaskState::Succeeded);
}

#[cfg(unix)]
#[test]
fn run_inputs_reach_argv_and_stdin_as_values_without_reinterpretation() {
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let tricky = "${task.p.output} $(echo injected) ${other.value}";
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "p", "command": {"kind": "custom", "ipc_method": "system.ping"},
         "output_schema": {"type": "object", "fields": {"msg": {"type": "string"}}}},
        {"id": "c",
         "command": {"kind": "run",
             "command": ["sh", "-c", "printf '%s|' \"$@\"; cat", "sh"]},
         "input_schema": {"type": "object", "fields": {
             "text": {"type": "string"}, "n": {"type": "int64"}}},
         "bindings": {"text": {"from_task": "p", "pointer": "/msg"},
                      "n": {"literal": "9007199254740993"}},
         "input_mapping": {"args": ["/text", "/n"], "stdin": true}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    finish(&ctx, "p", json!({"msg": tricky}));
    tick_until_terminal(&ctx, &mut runner, "c");

    let c = get(&ctx, "c");
    assert_eq!(c.state, TaskState::Succeeded, "{:?}", c.result);
    let stdout = c
        .typed_result
        .as_ref()
        .unwrap()
        .raw
        .execution
        .as_ref()
        .unwrap()["stdout"]["text"]
        .as_str()
        .unwrap()
        .to_string();
    let wire = format!(r#"{{"n":"9007199254740993","text":{}}}"#, json!(tricky));
    assert_eq!(stdout, format!("{tricky}|9007199254740993|{wire}"));

    // 원본 command 는 그대로이고 해석한 실행값은 snapshot 에 따로 있다.
    let TaskCommand::Run { command, .. } = &c.command else {
        panic!("run");
    };
    assert_eq!(command.len(), 4);
    let snap = c.input_snapshot.expect("snapshot");
    assert_eq!(
        snap.execution.args,
        vec![tricky.to_string(), "9007199254740993".into()]
    );
    assert!(snap.execution.stdin);
    assert_eq!(snap.sources[0].from_task, "p");
}

#[test]
fn custom_params_receive_typed_values_at_declared_pointers() {
    let (_td, ctx) = fresh_ctx();
    let mut exec = HostExecutor::new(ctx.clone());
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "c", "command": {"kind": "custom", "ipc_method": "system.ping",
             "params": {"keep": "$(not run)", "nested": {}}},
         "input_schema": {"type": "object", "fields": {
             "n": {"type": "int64"}, "rows": {"type": "list", "items": {"type": "string"}}}},
         "bindings": {"n": {"literal": 9007199254740993_i64},
                      "rows": {"literal": ["a", "$(b)"]}},
         "input_mapping": {"params": {"/surface": "/n", "/nested/rows": "/rows"}}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    let c = get(&ctx, "c");
    // injector 가 없어 IPC 는 실패하지만 입력 해석과 저장은 그 전에 끝난다.
    match exec.dispatch(&c) {
        DispatchOutcome::PermanentFail(e) => assert!(e.contains(INJECTOR_UNINIT_MSG), "{e}"),
        other => panic!("expected an injector failure, got {other:?}"),
    }
    let snap = get(&ctx, "c").input_snapshot.expect("snapshot");
    assert_eq!(
        snap.execution.params,
        Some(
            json!({"keep": "$(not run)", "nested": {"rows": ["a", "$(b)"]},
                    "surface": 9007199254740993_i64})
        )
    );
}

#[test]
fn an_unresolvable_input_fails_at_the_input_stage_without_running() {
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "p", "command": {"kind": "custom", "ipc_method": "system.ping"}},
        {"id": "c",
         "command": {"kind": "run", "command": ["touch", "should-not-exist"]},
         "input_schema": {"type": "object", "fields": {"n": {"type": "int64"}}},
         "bindings": {"n": {"from_task": "p", "pointer": "/count", "convert": "assert"}},
         "input_mapping": {"args": ["/n"]}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    // json 출력의 assert 는 실행 시 검증한다. 값이 없으면 실행하지 않는다.
    finish(&ctx, "p", json!({"other": 1}));
    tick_until_terminal(&ctx, &mut runner, "c");
    let c = get(&ctx, "c");
    assert!(matches!(c.state, TaskState::Failed { .. }), "{:?}", c.state);
    let err = c.typed_result.unwrap().error.unwrap();
    assert_eq!(err.stage, FailureStage::Input);
    assert_eq!(err.location.as_deref(), Some("/bindings/n"));
    assert!(err.message.contains("/count"), "{}", err.message);
    assert!(c.input_snapshot.unwrap().failure.is_some());
}

/// task 가 지정한 workspace 의 저장 범위가 지워져도(그 workspace 가 닫혔다) 기다리던 barrier 는 남는다.
#[test]
fn a_wait_barrier_outlives_the_storage_scope_of_its_workspace() {
    use tasty_agent::BarrierStore;
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "w", "command": {"kind": "wait_barrier", "name": "gate"}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    ctx.with_store(|mem| BarrierStore::new(mem, HOST_OWNER).create("gate", 1, None, 0))
        .unwrap();
    for n in 0..5 {
        tick(&ctx, &mut runner, 10 + n);
    }
    assert_eq!(get(&ctx, "w").state, TaskState::Running);
    ctx.with_store(|mem| mem.purge_scope(&tasty_memory::Scope::Workspace(1)))
        .unwrap();
    for n in 0..5 {
        tick(&ctx, &mut runner, 20 + n);
    }
    assert_eq!(get(&ctx, "w").state, TaskState::Running);
    ctx.with_store(|mem| BarrierStore::new(mem, HOST_OWNER).signal("gate", 40))
        .unwrap();
    tick_until_terminal(&ctx, &mut runner, "w");
    assert_eq!(get(&ctx, "w").state, TaskState::Succeeded);
}

/// 입력에서 받은 이름의 barrier 를 기다린다. 그 barrier 가 닫혀야 끝난다.
#[test]
fn a_wait_barrier_waits_on_the_barrier_named_by_its_input() {
    use tasty_agent::BarrierStore;
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "p", "command": {"kind": "custom", "ipc_method": "system.ping"},
         "output_schema": {"type": "object", "fields": {"gate": {"type": "string"}}}},
        {"id": "w", "command": {"kind": "wait_barrier"},
         "input_schema": {"type": "object", "fields": {"gate": {"type": "string"}}},
         "bindings": {"gate": {"from_task": "p", "pointer": "/gate"}},
         "input_mapping": {"barrier": "/gate"}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    ctx.with_store(|mem| {
        let mut b = BarrierStore::new(mem, HOST_OWNER);
        b.create("gate.a", 1, None, 0).unwrap();
        b.create("gate.b", 1, None, 0).unwrap();
    });
    finish(&ctx, "p", json!({"gate": "gate.b"}));
    for n in 0..5 {
        tick(&ctx, &mut runner, 10 + n);
    }
    let w = get(&ctx, "w");
    assert_eq!(w.state, TaskState::Running);
    assert_eq!(w.barrier_name(), Some("gate.b"));
    // 다른 barrier 가 닫혀도 끝나지 않는다.
    ctx.with_store(|mem| BarrierStore::new(mem, HOST_OWNER).signal("gate.a", 20))
        .unwrap();
    for n in 0..5 {
        tick(&ctx, &mut runner, 30 + n);
    }
    assert_eq!(get(&ctx, "w").state, TaskState::Running);
    ctx.with_store(|mem| BarrierStore::new(mem, HOST_OWNER).signal("gate.b", 40))
        .unwrap();
    tick_until_terminal(&ctx, &mut runner, "w");
    let w = get(&ctx, "w");
    assert_eq!(w.state, TaskState::Succeeded, "{:?}", w.result);
    let raw = w.typed_result.unwrap().raw;
    assert_eq!(raw.execution.unwrap()["barrier"], json!("gate.b"));
    assert_eq!(
        w.input_snapshot.unwrap().execution.barrier.as_deref(),
        Some("gate.b")
    );
}

#[cfg(unix)]
fn run_with_file_arg(path: &str, cwd: Option<&std::path::Path>, marker: &std::path::Path) -> Value {
    let mut command = json!({"kind": "run",
        "command": ["sh", "-c", "touch \"$1\"; cat \"$2\"", "sh", marker]});
    if let Some(cwd) = cwd {
        command["cwd"] = json!(cwd);
    }
    json!({"id": "r", "command": command,
        "input_schema": {"type": "object", "fields": {"path": {"type": "string"}}},
        "bindings": {"path": {"literal": path}},
        "input_mapping": {"args": [{"file": "/path"}]}})
}

/// 이미 있는 파일의 경로를 argv 로 넘긴다. 실행 직전에 읽을 수 있는지만 보고 내용은 프로그램이
/// 읽는다. 없거나 읽을 수 없는 경로는 실행하지 않고 input 단계로 실패한다.
#[cfg(unix)]
#[test]
fn a_file_argument_passes_an_existing_readable_path_and_refuses_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join_local("in.txt");
    std::fs::write(&data, "file body").unwrap();
    let marker = dir.path().join_local("ran");
    let cases: Vec<(&str, Value, Option<&str>)> = vec![
        (
            "abs",
            run_with_file_arg(data.to_str().unwrap(), None, &marker),
            None,
        ),
        (
            "rel",
            run_with_file_arg("in.txt", Some(dir.path()), &marker),
            None,
        ),
        (
            "missing",
            run_with_file_arg(
                dir.path().join_local("nope").to_str().unwrap(),
                None,
                &marker,
            ),
            Some("cannot be read"),
        ),
        (
            "dir",
            run_with_file_arg(dir.path().to_str().unwrap(), None, &marker),
            Some("not a regular file"),
        ),
        (
            "rel-no-cwd",
            run_with_file_arg("in.txt", None, &marker),
            Some("relative path but the run has no cwd"),
        ),
    ];
    for (label, task, refusal) in cases {
        let (_td, ctx) = fresh_ctx();
        let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
        if marker.exists() {
            std::fs::remove_file(&marker).unwrap();
        }
        let graph = json!({"contract_version": 2, "tasks": [task]});
        store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
        tick_until_terminal(&ctx, &mut runner, "r");
        let r = get(&ctx, "r");
        let typed = r.typed_result.clone().unwrap();
        match refusal {
            None => {
                assert_eq!(r.state, TaskState::Succeeded, "{label}: {:?}", r.result);
                let out = &typed.raw.execution.unwrap()["stdout"]["text"];
                assert_eq!(out, &json!("file body"), "{label}");
                let args = &r.input_snapshot.unwrap().execution.args;
                assert_eq!(args.len(), 1, "{label}");
            }
            Some(why) => {
                assert!(matches!(r.state, TaskState::Failed { .. }), "{label}");
                let err = typed.error.unwrap();
                assert_eq!(err.stage, FailureStage::Input, "{label}");
                assert_eq!(
                    err.location.as_deref(),
                    Some("/input_mapping/args/0/file"),
                    "{label}"
                );
                assert!(err.message.contains(why), "{label}: {}", err.message);
                assert!(!marker.exists(), "{label}: the run must not start");
            }
        }
    }
    // Tasty 는 파일을 만들거나 지우지 않는다.
    assert_eq!(std::fs::read_to_string(&data).unwrap(), "file body");
}

#[cfg(unix)]
#[test]
fn mapped_cwd_is_resolved_when_the_task_runs() {
    let (td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let dir = td.path().join_local("new $(dir)");
    let task = |id: &str| {
        json!({"id":id,
        "command":{"kind":"run","command":["sh","-c","test -f marker"]},
        "input_schema":{"type":"object","fields":{"path":{"type":"string"}}},
        "bindings":{"path":{"literal":dir}},"input_mapping":{"cwd":"/path"}})
    };
    let mut graph = json!({"contract_version":2,"tasks":[task("mapped")]});
    graph["tasks"][0]["command"]["cwd"] = json!(".");
    assert!(store_op(&ctx, |s| s.plan_graph(1, spec(graph), 0)).is_err());
    for (id, expected) in [("mapped", "succeeded"), ("missing", "failed")] {
        store_op(&ctx, |s| {
            s.submit_graph(1, spec(json!({"contract_version":2,"tasks":[task(id)]})), 0)
                .unwrap()
        });
        if id == "mapped" {
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join_local("marker"), "").unwrap();
        } else {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        tick_until_terminal(&ctx, &mut runner, id);
        let result = get(&ctx, id);
        assert_eq!(result.state.name(), expected, "{:?}", result.result);
        assert_eq!(
            result.input_snapshot.unwrap().execution.cwd.as_deref(),
            dir.to_str()
        );
    }
}

/// 요소 타입 입력 필드는 이 task 에 이어진 풀 요소의 문서를 받는다. 문서는 입력 snapshot 에 들어가고 매핑한
/// 자리(cwd·argv)로 실행에 넘어간다.
#[cfg(unix)]
#[test]
fn a_pool_element_taken_for_the_task_reaches_the_input_snapshot_and_the_command() {
    use crate::pool::fixture;

    let (td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let dir = td.path().join_local("element dir");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join_local("marker"), "").unwrap();
    fixture::define(
        &ctx.pools,
        td.path(),
        json!({"name": "wt", "elements": [{"id": "wt-a", "value": dir}]}),
    );
    let graph = json!({"contract_version": 2, "tasks": [
        {"id": "c",
         "command": {"kind": "run",
             "command": ["sh", "-c", "test -f marker && printf '%s' \"$1\"", "sh"]},
         "input_schema": {"type": "object", "fields": {
             "tree": {"type": "pool_element", "pool": "wt", "value": {"type": "string"}}}},
         "bindings": {"tree": {"take": "wt"}},
         "input_mapping": {"cwd": "/tree/value", "args": ["/tree/id"]}}
    ]});
    store_op(&ctx, |s| s.submit_graph(1, spec(graph), 0).unwrap());
    tick_until_terminal(&ctx, &mut runner, "c");

    let c = get(&ctx, "c");
    assert_eq!(c.state, TaskState::Succeeded, "{:?}", c.result);
    let snap = c.input_snapshot.expect("snapshot");
    assert_eq!(
        snap.value.to_internal(),
        json!({"tree": {"pool": "wt", "id": "wt-a", "value": dir}})
    );
    assert_eq!(snap.execution.cwd.as_deref(), dir.to_str());
    assert_eq!(snap.execution.args, vec!["wt-a".to_string()]);
    let raw = c.typed_result.expect("typed result").raw;
    assert_eq!(raw.execution.expect("raw output")["stdout"]["text"], "wt-a");
    // 끝난 task 는 요소를 돌려준다.
    assert!(fixture::holders(&ctx.pools, "wt").is_empty());
}

#[cfg(unix)]
#[test]
fn workflow_call_repeat_and_foreach_use_actual_commands() {
    for (max_rounds, command, expected) in [
        (2, "grep -q previous || test \"$1\" = B", "succeeded"),
        (1, "test \"$1\" = B", "skipped"),
        (2, "test \"$1\" = B || exit 2", "failed"),
    ] {
        run_nested_batch(max_rounds, command, expected);
    }
}

#[cfg(unix)]
fn run_nested_batch(max_rounds: usize, command: &str, expected: &str) {
    use tasty_agent::task::workflow::run::WorkflowSpec;
    let (_td, ctx) = fresh_ctx();
    let child = json!({"contract_version":2,"inputs":{"value":{"type":"string"},"previous":{"type":"json","optional":true}},
        "jobs":[{"id":"out","graph":{"tasks":[{"id":"check",
        "command":{"kind":"run","command":["sh","-c",command,"check"]},
        "input_schema":{"type":"object","fields":{"value":{"type":"string"},"previous":{"type":"json","optional":true}}},
        "bindings":{"value":{"from_input":"value"},"previous":{"from_input":"previous"}},
        "input_mapping":{"args":["/value"],"stdin":true},"allowed_exit_codes":[0,1]}]},
        "result":{"code":{"from_task":"check"}}}]});
    let cycle = json!({"contract_version":2,"inputs":{"value":{"type":"string"}},"jobs":[{"id":"middle","graph":{"tasks":[{
        "id":"loop","command":{"kind":"workflow","job":"out","definition":child,
        "repeat":{"max_iterations":max_rounds,"previous":"previous","until":{"compare":{"path":"/outputs/code","op":"eq","value":0}}}},
        "input_schema":{"type":"object","fields":{"value":{"type":"string"}}},"bindings":{"value":{"from_input":"value"}}
    }]},"result":{"code":{"from_task":"loop","pointer":"/outputs/code"},"exhausted":{"from_task":"loop","pointer":"/exhausted"}}}]});
    let parent = json!({"contract_version":2,"jobs":[{"id":"all","graph":{"tasks":[{
        "id":"batch","command":{"kind":"workflow","definition":cycle,"job":"middle","foreach":{"field":"items","item":"value","concurrency":2}},
        "input_schema":{"type":"object","fields":{"items":{"type":"list","items":{"type":"string"}}}},
        "bindings":{"items":{"literal":["A","B"]}},
        "transitions":{"cases":[{"when":{"all":[
            {"compare":{"path":"/0/outputs/exhausted","op":"eq","value":false}},
            {"compare":{"path":"/1/outputs/exhausted","op":"eq","value":false}}
        ]},"to":["c"]}],"no_match":"finish"}
    },{"id":"c","command":{"kind":"run","command":["true"]}}]}}]});
    let id = store_op(&ctx, |s| {
        let plan = s
            .plan_workflow(1, WorkflowSpec::from_json(&parent).unwrap(), 1)
            .unwrap();
        s.submit_workflow(&plan).unwrap();
        s.judge_workflow_run(1, &plan.run_id, 2).unwrap();
        format!("{}.batch", plan.run_id)
    });
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let mut restored = false;
    let c_id = id.replace(".batch", ".c");
    for n in 1..220 {
        tick(&ctx, &mut runner, 100 + n);
        crate::workflow_run::judge_open_runs(&ctx, 1);
        if !restored
            && expected == "succeeded"
            && store_op(&ctx, |s| {
                s.list(1)
                    .unwrap()
                    .iter()
                    .filter(|t| t.id.ends_with(".check"))
                    .count()
            }) == 3
        {
            let mut resumed = RunnerLoop::new(HostExecutor::new(ctx.clone()));
            resumed
                .running
                .extend(crate::runner_thread::reload_persistent_handles(&ctx, 1));
            assert!(resumed.running.contains_key(&id));
            runner = resumed;
            restored = true;
        }
        if get(&ctx, &c_id).state.is_terminal() {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(15));
    }
    let task = get(&ctx, &id);
    let tasks = store_op(&ctx, |s| s.list(1).unwrap());

    let c = get(&ctx, &c_id);
    if expected == "failed" {
        assert_eq!(task.state.name(), "failed", "{:?}", task.result);
        assert!(c.started_at.is_none());
        assert!(
            tasks
                .iter()
                .any(|t| t.id.ends_with(".check") && t.state == TaskState::Succeeded)
        );
        return;
    }
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.result);
    assert_eq!(c.state.name(), expected);
    assert_eq!(restored, expected == "succeeded");
    assert_eq!(
        tasks.iter().filter(|t| t.id.ends_with(".check")).count(),
        max_rounds + 1
    );
    let result = task.result.unwrap().output.unwrap();
    assert_eq!(result[0]["outputs"]["exhausted"], max_rounds == 1);
    assert_eq!(result[1]["outputs"]["exhausted"], false);
}

#[test]
fn workflow_call_cancellation_only_closes_its_own_children() {
    use tasty_agent::task::workflow::run::WorkflowSpec;
    let (_td, ctx) = fresh_ctx();
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let child = json!({"contract_version":2,"inputs":{"n":{"type":"string"}},"jobs":[
        {"id":"first","graph":{"tasks":[{"id":"q","command":{"kind":"human_input","prompt":"choose"}}]}},
        {"id":"last","needs":["first"],"start_when":"all_finished","graph":{"tasks":[
            {"id":"end","command":{"kind":"human_input","prompt":"end"}}]},"result":{"answer":{"from_task":"end"}}}
    ]});
    let start = |items: Value| {
        store_op(&ctx, |s| {
            let def = json!({"contract_version":2,"jobs":[{"id":"top","graph":{"tasks":[
                {"id":"batch","command":{"kind":"workflow","definition":child,"job":"last","foreach":{"field":"items","item":"n","concurrency":1}},
                 "input_schema":{"type":"object","fields":{"items":{"type":"list","items":{"type":"string"}}}},
                 "bindings":{"items":{"literal":items}}}
            ]}}]});
            let plan = s
                .plan_workflow(1, WorkflowSpec::from_json(&def).unwrap(), 1)
                .unwrap();
            s.submit_workflow(&plan).unwrap();
            s.judge_workflow_run(1, &plan.run_id, 2).unwrap();
            plan.run_id
        })
    };
    let first = start(json!(["A", "B"]));
    let other = start(json!(["X"]));
    let empty = start(json!([]));
    for n in 1..6 {
        tick(&ctx, &mut runner, 100 + n);
    }
    let batch = |run: &str| format!("{run}.batch");
    assert_eq!(
        get(&ctx, &batch(&empty)).result.unwrap().output,
        Some(json!([]))
    );
    let child_id = |run: &str| {
        store_op(&ctx, |s| {
            let (_, _, view) = s.workflow_run_view(1, run, 120).unwrap().unwrap();
            let ids = view.children.values().next().unwrap();
            assert_eq!(ids.len(), 1);
            let (_, _, child) = s.workflow_run_view(1, &ids[0], 120).unwrap().unwrap();
            assert_eq!(child.parent.unwrap().run_id, run);
            ids[0].clone()
        })
    };
    let a = child_id(&first);
    let x = child_id(&other);
    store_op(&ctx, |s| s.cancel(1, &batch(&first), 130).unwrap());
    tick(&ctx, &mut runner, 140);
    assert_eq!(child_id(&first), a);
    for name in ["q", "end"] {
        assert_eq!(
            get(&ctx, &format!("{a}.{name}")).state,
            TaskState::Cancelled
        );
    }
    assert_eq!(get(&ctx, &batch(&other)).state, TaskState::Running);
    assert!(!get(&ctx, &format!("{x}.q")).state.is_terminal());
}

#[cfg(unix)]
#[test]
fn foreach_preserves_mixed_results_and_references_in_input_order() {
    use tasty_agent::task::workflow::run::WorkflowSpec;
    for mode in ["strict", "settled", "references"] {
        let (_td, ctx) = fresh_ctx();
        let child = json!({"contract_version":2,"inputs":{"x":{"type":"string"}},"jobs":[{"id":"out","graph":{"tasks":[{"id":"cmd",
            "command":{"kind":"run","command":["sh","-c","if test \"$1\" = bad; then exit 7; fi","test"]},
            "input_schema":{"type":"object","fields":{"x":{"type":"string"}}},"bindings":{"x":{"from_input":"x"}},"input_mapping":{"args":["/x"]}}]},
            "result":{"code":{"from_task":"cmd"}}}]});
        let parent = json!({"contract_version":2,"jobs":[{"id":"parent","graph":{"tasks":[{"id":"batch",
            "command":{"kind":"workflow","definition":child,"job":"out","foreach":{"field":"rows","item":"x","concurrency":2,"collect":mode}},
            "input_schema":{"type":"object","fields":{"rows":{"type":"list","items":{"type":"string"}}}},
            "bindings":{"rows":{"literal":["A","bad","C"]}}}]}}]});
        let run = store_op(&ctx, |s| {
            let plan = s
                .plan_workflow(1, WorkflowSpec::from_json(&parent).unwrap(), 1)
                .unwrap();
            s.submit_workflow(&plan).unwrap();
            s.judge_workflow_run(1, &plan.run_id, 2).unwrap();
            plan.run_id
        });
        let id = format!("{run}.batch");
        let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
        for i in 0..200 {
            tick(&ctx, &mut runner, 100 + i);
            crate::workflow_run::judge_open_runs(&ctx, 1);
            if get(&ctx, &id).state.is_terminal() {
                break;
            }
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
        let batch = get(&ctx, &id);
        let refs = store_op(&ctx, |s| {
            let (_, _, view) = s.workflow_run_view(1, &run, 400).unwrap().unwrap();
            s.child_summaries(&batch, &view.children[&batch.attempt.as_ref().unwrap().id])
                .unwrap()
        });
        assert_mixed_child_summaries(&refs);
        if mode == "strict" {
            assert!(matches!(batch.state, TaskState::Failed { .. }));
            continue;
        }
        assert_eq!(
            batch.state,
            TaskState::Succeeded,
            "{mode} {:?}",
            batch.result
        );
        let values = batch.typed_result.unwrap().output.to_wire();
        assert_eq!(values[1]["state"], "failed");
        assert_eq!(values[2]["run_id"], refs[2]["run_id"]);
        if mode == "settled" {
            assert_eq!(values[0]["outputs"]["code"], "0");
            assert!(values[1]["outputs"]["code"].is_null());
        } else {
            assert!(values[0].get("outputs").is_none());
        }
    }
}

#[cfg(unix)]
fn assert_mixed_child_summaries(refs: &[serde_json::Value]) {
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[1]["errors"][0]["exit_code"], 7);
    assert_eq!(refs[1]["errors"][0]["stage"], "execution");
    assert_eq!(
        refs[1]["errors"][0]["location"],
        "/jobs/0/graph/tasks/0/command"
    );
    assert_eq!(refs[1]["output_missing"][0]["reason"], "not_succeeded");
    assert_eq!(refs[2]["state"], "succeeded");
    assert!(refs.iter().all(|r| r.get("outputs").is_none()));
}
