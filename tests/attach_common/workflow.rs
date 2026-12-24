use super::*;
use common::{ISOLATED_SHELL, TastyInstance};
use std::time::Instant;
use tasty_utils::local_path::LocalPathExt as _;

fn runner(host: &TastyInstance) {
    host.call("agent.task_run", json!({"action":"start"}));
}

#[test]
fn competing_runs_cannot_both_take_the_last_cpu() {
    let server = TastyInstance::spawn();
    runner(&server);
    server.call("agent.budget_set", json!({"cpu":"1"}));
    let submit = |mode: &str| {
        server.call(
            "agent.workflow_submit",
            json!({"workflow":{"contract_version":2,"local":true,"jobs":[{"id":"execute","graph":{"tasks":[
              {"id":"hold","task":{
                "metadata":{"workflow_admission":mode,"resources":{"cpu":"1"}},
                "command":{"kind":"run","command":[ISOLATED_SHELL,"-c","sleep 10"]}}}
            ]}}]}}),
        )
    };
    let cancel = |submitted: &Value| {
        server.call(
            "agent.workflow_cancel",
            json!({"run_id":submitted["run_id"],"slot":"hold"}),
        );
    };
    let first = submit("try");
    assert!(first["run_id"].is_string(), "{first}");
    let second = submit("try");
    assert_eq!(second["admission"], "busy", "{second}");
    assert!(second["reason"].is_string(), "{second}");
    // 받지 못한 제출은 실행을 남기지 않는다.
    let list = server.call("agent.workflow_list", json!({}));
    assert_eq!(list["total"], 1, "{list}");
    let budget = server.call("agent.budget_list", json!({}));
    assert_eq!(budget["used"]["cpu_millis"], 1000, "{budget}");
    let queued = submit("queue");
    let waiting = common::task_run_of(
        |m, p| server.call(m, p),
        queued["run_id"].as_str().expect("run id"),
        "hold",
    );
    let mut budget = Value::Null;
    let listed = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(15),
        Duration::from_millis(100),
        |_| {
            budget = server.call("agent.budget_list", json!({}));
            budget["entries"]
                .as_array()
                .expect("entries")
                .iter()
                .any(|row| row["task_id"] == waiting.as_str() && row["state"] == "waiting")
        },
    );
    assert!(listed, "{budget}");
    cancel(&queued);
    cancel(&first);
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(15),
        Duration::from_millis(100),
        |_| {
            // 취소한 실행이 줄에 남아 있는 동안에는 뒤에 온 실행이 앞지르지 못한다.
            let budget = server.call("agent.budget_list", json!({}));
            budget["used"]["cpu_millis"] == 0 && budget["entries"] == json!([])
        }
    ));
    let second = submit("try");
    assert!(second["run_id"].is_string(), "{second}");
    cancel(&second);
}

/// 실행이 끝날 때까지 기다려 `workflow_get` 의 `workflow` 를 돌려준다.
fn finished_run(server: &TastyInstance, submitted: &Value) -> Value {
    let id = submitted["run_id"].as_str().expect("run id").to_string();
    let mut last = Value::Null;
    let done = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(30),
        Duration::from_millis(100),
        |_| {
            last = server.call("agent.workflow_get", json!({"run_id":id}));
            last["workflow"]["state"] == "finished"
        },
    );
    assert!(done, "the run did not finish: {last}");
    last["workflow"].clone()
}

/// task 의 입력을 workflow 입력에 이으면 그 값이 스크립트의 표준 입력까지 간다. 같은 task 하나만 입력을 직접
/// 채워 실행할 수도 있고, 같은 정의를 다른 값으로 다시 제출할 수도 있다. run 의 출력은 종료 코드라서,
/// 스크립트가 표준 입력에서 기대한 값을 찾았을 때만 0 으로 끝나게 해 값이 닿았는지 본다.
#[test]
fn a_task_gets_the_workflow_input_in_a_job_and_alone() {
    let server = TastyInstance::spawn();
    runner(&server);
    let check = json!({
        "local":true,
        "input_schema":{"type":"object","fields":{"sha":{"type":"string"}}},
        "command":{"kind":"run","command":[ISOLATED_SHELL,"-c","grep -q -e abc123 -e def456"]},
        "input_mapping":{"stdin":true}});
    let definition = json!({
        "contract_version":2,"local":true,
        "inputs":{"commit":{"type":"string"}},
        "jobs":[{"id":"main",
            "graph":{"tasks":[
                {"id":"first","task":check,"bindings":{"sha":{"from_input":"commit"}}}]},
            "result":{"out":{"from_task":"first"}}}]});
    let submit = |commit: &str| {
        server.call(
            "agent.workflow_submit",
            json!({"workflow":definition,"inputs":{"commit":commit}}),
        )
    };
    let job_state = |run: &Value| run["jobs"][0]["state"].clone();

    let in_job = submit("abc123");
    let run = finished_run(&server, &in_job);
    assert_eq!(run["inputs"], json!({"commit":"abc123"}));
    assert_eq!(job_state(&run), "succeeded", "{run}");
    assert_eq!(run["jobs"][0]["result"]["outputs"]["out"], 0, "{run}");

    let alone = server.call(
        "agent.task_create",
        json!({"task":check,"inputs":{"sha":"def456"}}),
    );
    assert_eq!(alone["slot"], "task", "{alone}");
    let run = finished_run(&server, &alone);
    assert_eq!(job_state(&run), "succeeded", "{run}");

    let again = submit("other");
    assert_ne!(again["run_id"], in_job["run_id"]);
    let run = finished_run(&server, &again);
    assert_eq!(job_state(&run), "failed", "{run}");
}

/// 전처리는 본 작업보다 먼저 돌고 이 회차의 입력을 표준 입력으로 받는다. 전처리가 입력에서 꺼내
/// 적어 둔 파일을 본 작업이 읽으므로, 본 작업의 종료 코드로 순서와 입력 전달을 함께 본다.
/// 전처리가 0 이 아닌 코드로 끝나면 본 작업은 시작하지 않고 실패 사유에 전처리임이 남는다.
#[test]
fn a_preprocess_runs_before_the_command_and_stops_it_when_it_fails() {
    let server = TastyInstance::spawn();
    runner(&server);
    let dir = tempfile::tempdir().expect("temp dir");
    let note = dir.path().join_local("note.txt");
    let started = dir.path().join_local("started");
    let definition = |pre: &str| {
        json!({
            "local":true,
            "input_schema":{"type":"object","fields":{"brief":{"type":"string"}}},
            "preprocess":{"command":[ISOLATED_SHELL,"-c",pre,"pre",note.to_str().expect("path")],
                "timeout_ms":10000},
            "command":{"kind":"run","command":[ISOLATED_SHELL,"-c",
                "touch \"$2\"; grep -q 'ship it' \"$1\"","main",
                note.to_str().expect("path"),started.to_str().expect("path")]}})
    };
    let submit = |pre: &str| {
        server.call(
            "agent.task_create",
            json!({"task":definition(pre),"inputs":{"brief":"ship it"}}),
        )
    };

    let ok = submit("cat > \"$1\"");
    let run = finished_run(&server, &ok);
    assert_eq!(run["jobs"][0]["state"], "succeeded", "{run}");
    let written = std::fs::read_to_string(&note).expect("the preprocess wrote the note");
    assert!(written.contains("\"brief\":\"ship it\""), "{written}");
    assert!(started.exists());

    std::fs::remove_file(&started).expect("remove the marker");
    let bad = submit("echo no room >&2; exit 3");
    let run = finished_run(&server, &bad);
    assert_eq!(run["jobs"][0]["state"], "failed", "{run}");
    assert!(
        !started.exists(),
        "the command ran after a failed preprocess"
    );
    let error = &common::slot(&run, "task")["error"];
    let message = error["message"].as_str().expect("message");
    assert!(
        message.starts_with("preprocess: ")
            && message.contains("exited with code 3")
            && message.contains("no room"),
        "{error}"
    );
}

#[test]
fn a_workflow_call_passes_a_directory_and_returns_the_child_job_document() {
    let server = TastyInstance::spawn();
    runner(&server);
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join_local("working folder");
    let child = json!({"contract_version":2,"inputs":{"dir":{"type":"string"}},"jobs":[
        {"id":"read","graph":{"tasks":[{"id":"check",
            "task":{
                "command":{"kind":"run","command":[ISOLATED_SHELL,"-c","test -f marker"]},
                "input_schema":{"type":"object","fields":{"dir":{"type":"string"}}},
                "input_mapping":{"cwd":"/dir"}},
            "bindings":{"dir":{"from_input":"dir"}}}]},
         "result":{"code":{"from_task":"check"}}}
    ]});
    let body = json!({"workflow":{"contract_version":2,"local":true,"jobs":[
        {"id":"parent","graph":{"tasks":[{"id":"call",
            "call":{"definition":child,"job":"read"},
            "bindings":{"dir":{"literal":dir}}}]},
        "result":{"code":{"from_task":"call","pointer":"/outputs/code"}}}
    ]}});
    let plan = server.call("agent.workflow_validate", body.clone());
    assert_eq!(plan["valid"], true, "{plan}");
    assert_eq!(server.call("agent.workflow_list", json!({}))["total"], 0);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join_local("marker"), "").unwrap();
    let submitted = server.call("agent.workflow_submit", body);
    let parent = finished_run(&server, &submitted);
    assert_eq!(
        parent["jobs"][0]["result"]["outputs"]["code"], 0,
        "{parent}"
    );
    let child = &parent["children"][0];
    assert_eq!(child["slot_id"], "call", "{parent}");
    let nested = finished_run(&server, child);
    assert_eq!(nested["parent"]["run_id"], submitted["run_id"]);
}

/// 바로 받을 수 있을 때만 받는 제출은 빈 요소가 없으면 실행을 남기지 않고 돌아온다. 받은
/// 요소는 task 실행의 것이 되고, 터미널이 받아 둔 요소를 넘겨도 같다. 실행이 끝나면 풀로 돌아간다.
#[test]
fn a_run_takes_a_pool_element_or_is_not_admitted() {
    let server = TastyInstance::spawn();
    runner(&server);
    let workflow = |inputs: Value, from: Value, metadata: Value| {
        json!({"contract_version":2,"local":true,
            "inputs":inputs,
            "jobs":[{"id":"work","graph":{"tasks":[{"id":"build","bindings":{"tree":from},
                "task":{"command":{"kind":"run","command":[ISOLATED_SHELL,"-c","sleep 30"]},"metadata":metadata,
                    "input_schema":{"type":"object","fields":{"tree":{"type":"pool_element"}}}}}]}}]})
    };
    let taking = || {
        let try_only = json!({"workflow_admission":"try"});
        let workflow = workflow(json!({}), json!({"take":"slots"}), try_only);
        server.call("agent.workflow_submit", json!({"workflow":workflow}))
    };
    let element = || {
        let listed = server.call("agent.pool_list", json!({"pool":"slots"}));
        listed["pools"][0]["elements"][0].clone()
    };
    let becomes = |what: &str, ready: &dyn Fn(&Value) -> bool| {
        let mut last = Value::Null;
        let done = tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(100),
            |_| {
                last = element();
                ready(&last)
            },
        );
        assert!(done, "{what}: {last}");
    };
    // 그 실행의 task 실행이 요소의 주인이 되고, 취소하면 요소가 돌아온다.
    let holds_then_returns = |submitted: &Value| {
        let run_id = submitted["run_id"].as_str().expect("a run id");
        let task_run = common::task_run_of(|m, p| server.call(m, p), run_id, "build");
        becomes("the task holds the element", &|e| {
            e["owner"]["kind"] == "task" && e["owner"]["task_id"] == task_run.as_str()
        });
        server.call(
            "agent.workflow_cancel",
            json!({"run_id":run_id,"slot":"build"}),
        );
        becomes("the element is free", &|e| e["state"] == "free");
    };
    let total = || server.call("agent.workflow_list", json!({}))["total"].clone();

    let pools = server.tasty_home().join_local("pools");
    std::fs::create_dir_all(&pools).expect("pools");
    let definition = json!({"name":"slots","elements":[{"id":"e1","value":"/e1"}]});
    std::fs::write(pools.join_local("slots.json"), definition.to_string()).expect("definition");
    let acquire = json!({"pool":"slots","owner":{"pid":std::process::id()}});
    assert_eq!(
        server.call("agent.pool_acquire", acquire.clone())["acquired"],
        true
    );
    let answer = taking();
    assert_eq!(answer["admission"], "busy", "{answer}");
    assert_eq!(total(), 0);
    assert_eq!(element()["owner"]["kind"], "terminal");

    server.call("agent.pool_release", json!({"pool":"slots","element":"e1"}));
    holds_then_returns(&taking());

    assert_eq!(server.call("agent.pool_acquire", acquire)["acquired"], true);
    let inputs = json!({"tree":{"type":"pool_element"}});
    let given = json!({"workflow":workflow(inputs, json!({"from_input":"tree"}), json!({})),
        "inputs":{"tree":{"held":{"pool":"slots","id":"e1"}}}});
    holds_then_returns(&server.call("agent.workflow_submit", given));
}
