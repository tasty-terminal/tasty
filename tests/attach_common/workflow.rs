use super::*;
use common::TastyInstance;
use std::time::Instant;
use tasty_utils::local_path::LocalPathExt as _;

fn runner(host: &TastyInstance) -> u64 {
    let ws = host.create_workspace("workflow").id;
    host.call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );
    ws
}

#[test]
fn competing_runs_cannot_both_take_the_last_cpu() {
    let server = TastyInstance::spawn();
    let ws = runner(&server);
    server.call("agent.budget_set", json!({"cpu":"1"}));
    let submit = |id: &str, mode: &str| {
        server.call(
            "agent.workflow_submit",
            json!({"workspace_id":ws,"workflow":{
            "contract_version":2,"jobs":[{"id":"execute","graph":{"tasks":[
              {"id":id,"metadata":{"workflow_admission":mode,"resources":{"cpu":"1"}},
              "command":{"workspace_id":ws,"kind":"run","command":["sleep","10"]}}
            ]}}]}}),
        )
    };
    let first = submit("first", "try");
    assert!(first["id"].is_string(), "{first}");
    let second = submit("second", "try");
    assert_eq!(second, json!({"admission":"busy"}));
    let list = server.call("agent.workflow_list", json!({"workspace_id":ws}));
    assert_eq!(list["total"], 1, "{list}");
    let budget = server.call("agent.budget_list", json!({}));
    assert_eq!(budget["used"]["cpu_millis"], 1000, "{budget}");
    // 실행의 task 는 `<실행 id>.<정의의 id>` 로 저장된다.
    let stored = |submitted: &Value, id: &str| {
        format!("{}.{id}", submitted["run_id"].as_str().expect("run id"))
    };
    let waiting = submit("queued", "queue");
    assert!(waiting["id"].is_string());
    let waiting = stored(&waiting, "queued");
    let queued = server.call("agent.budget_list", json!({}));
    assert!(
        queued["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["task_id"] == waiting.as_str() && row["state"] == "waiting"),
        "{queued}"
    );
    server.call("agent.task_cancel", json!({"workspace_id":ws,"id":waiting}));
    server.call(
        "agent.task_cancel",
        json!({"workspace_id":ws,"id":stored(&first, "first")}),
    );
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(15),
        Duration::from_millis(100),
        |_| { server.call("agent.budget_list", json!({}))["used"]["cpu_millis"] == 0 }
    ));
    let second = submit("second", "try");
    assert!(second["id"].is_string());
    server.call(
        "agent.task_cancel",
        json!({"workspace_id":ws,"id":stored(&second, "second")}),
    );
}

/// 실행이 끝날 때까지 기다려 `workflow_get` 의 `run` 을 돌려준다.
fn finished_run(server: &TastyInstance, ws: u64, submitted: &Value) -> Value {
    let id = submitted["id"].as_str().expect("workflow id").to_string();
    let mut last = Value::Null;
    let done = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(30),
        Duration::from_millis(100),
        |_| {
            last = server.call(
                "agent.workflow_get",
                json!({"workspace_id":ws,"id":id,"format":"json"}),
            );
            last["run"]["state"] == "finished"
        },
    );
    assert!(done, "the run did not finish: {last}");
    last["run"].clone()
}

/// 선언한 task 를 job 에서 참조해 workflow 입력을 넘기면 그 값이 스크립트의 표준 입력까지 간다.
/// 같은 정의에서 그 task 하나만 골라 입력을 직접 채워 실행할 수도 있고, 같은 정의를 다시 제출해도
/// task id 가 겹치지 않는다. run 의 출력은 종료 코드라서, 스크립트가 표준 입력에서 기대한 값을
/// 찾았을 때만 0 으로 끝나게 해 값이 닿았는지 본다.
#[test]
fn a_declared_task_gets_the_workflow_input_in_a_job_and_alone() {
    let server = TastyInstance::spawn();
    let ws = runner(&server);
    let definition = json!({
        "contract_version":2,
        "inputs":{"commit":{"type":"string"}},
        "tasks":{"check":{
            "input_schema":{"type":"object","fields":{"sha":{"type":"string"}}},
            "command":{"workspace_id":ws,"kind":"run",
                "command":["sh","-c","grep -q -e abc123 -e def456"]},
            "input_mapping":{"stdin":true}}},
        "jobs":[{"id":"main",
            "graph":{"tasks":[
                {"id":"first","use":"check","bindings":{"sha":{"from_input":"commit"}}}]},
            "result":{"out":{"from_task":"first"}}}]});
    let job_state = |run: &Value| run["jobs"][0]["state"].clone();

    let in_job = server.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":definition,"inputs":{"commit":"abc123"}}),
    );
    let run = finished_run(&server, ws, &in_job);
    assert_eq!(run["inputs"], json!({"commit":"abc123"}));
    assert_eq!(job_state(&run), "succeeded", "{run}");
    assert_eq!(run["jobs"][0]["result"]["outputs"]["out"], 0, "{run}");

    let alone = server.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":definition,"task":"check",
               "inputs":{"sha":"def456"}}),
    );
    let run = finished_run(&server, ws, &alone);
    assert_eq!(job_state(&run), "succeeded", "{run}");

    // 같은 정의를 다른 값으로 다시 제출해도 받고, 그 값은 스크립트가 찾는 값이 아니라서 실패한다.
    let again = server.call(
        "agent.workflow_submit",
        json!({"workspace_id":ws,"workflow":definition,"inputs":{"commit":"other"}}),
    );
    assert_ne!(again["run_id"], in_job["run_id"]);
    let run = finished_run(&server, ws, &again);
    assert_ne!(job_state(&run), "succeeded", "{run}");
}

/// 전처리는 본 작업보다 먼저 돌고 이 회차의 입력을 표준 입력으로 받는다. 전처리가 입력에서 꺼내
/// 적어 둔 파일을 본 작업이 읽으므로, 본 작업의 종료 코드로 순서와 입력 전달을 함께 본다.
/// 전처리가 0 이 아닌 코드로 끝나면 본 작업은 시작하지 않고 실패 사유에 전처리임이 남는다.
#[test]
fn a_preprocess_runs_before_the_command_and_stops_it_when_it_fails() {
    let server = TastyInstance::spawn();
    let ws = runner(&server);
    let dir = tempfile::tempdir().expect("temp dir");
    let note = dir.path().join_local("note.txt");
    let started = dir.path().join_local("started");
    let definition = |pre: &str| {
        json!({
            "contract_version":2,
            "tasks":{"build":{
                "input_schema":{"type":"object","fields":{"brief":{"type":"string"}}},
                "preprocess":{"command":["sh","-c",pre,"pre",note.to_str().expect("path")],
                    "timeout_ms":10000},
                "command":{"workspace_id":ws,"kind":"run","command":["sh","-c",
                    "touch \"$2\"; grep -q 'ship it' \"$1\"","main",
                    note.to_str().expect("path"),started.to_str().expect("path")]}}}})
    };
    let submit = |pre: &str| {
        server.call(
            "agent.workflow_submit",
            json!({"workspace_id":ws,"workflow":definition(pre),"task":"build",
                   "inputs":{"brief":"ship it"}}),
        )
    };

    let ok = submit("cat > \"$1\"");
    let run = finished_run(&server, ws, &ok);
    assert_eq!(run["jobs"][0]["state"], "succeeded", "{run}");
    let written = std::fs::read_to_string(&note).expect("the preprocess wrote the note");
    assert!(written.contains("\"brief\":\"ship it\""), "{written}");
    assert!(started.exists());

    std::fs::remove_file(&started).expect("remove the marker");
    let bad = submit("echo no room >&2; exit 3");
    let run = finished_run(&server, ws, &bad);
    assert_eq!(run["jobs"][0]["state"], "failed", "{run}");
    assert!(
        !started.exists(),
        "the command ran after a failed preprocess"
    );
    let stored = format!("{}.build", bad["run_id"].as_str().expect("run id"));
    let task = server.call("agent.task_get", json!({"workspace_id":ws,"id":stored}));
    let text = task.to_string();
    assert!(
        text.contains("preprocess: exited with code 3") && text.contains("no room"),
        "{task}"
    );
}

#[test]
fn a_workflow_call_passes_a_directory_and_returns_the_child_job_document() {
    let server = TastyInstance::spawn();
    let ws = runner(&server);
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join_local("working folder");
    let child = json!({"contract_version":2,"inputs":{"dir":{"type":"string"}},"jobs":[
        {"id":"read","graph":{"tasks":[{"id":"check",
            "command":{"kind":"run","workspace_id":ws,"command":["sh","-c","test -f marker"]},
            "input_schema":{"type":"object","fields":{"dir":{"type":"string"}}},
            "bindings":{"dir":{"from_input":"dir"}},"input_mapping":{"cwd":"/dir"}}]},
         "result":{"code":{"from_task":"check"}}}
    ]});
    let body = json!({"workspace_id":ws,"workflow":{"contract_version":2,"jobs":[
        {"id":"parent","graph":{"tasks":[{"id":"call",
            "command":{"kind":"workflow","definition":child,"job":"read"},
            "input_schema":{"type":"object","fields":{"dir":{"type":"string"}}},
            "bindings":{"dir":{"literal":dir}}}]},
        "result":{"code":{"from_task":"call","pointer":"/outputs/code"}}}
    ]}});
    let plan = server.call("agent.workflow_validate", body.clone());
    assert_eq!(plan["activated"], false);
    assert_eq!(
        server.call("agent.workflow_list", json!({"workspace_id":ws}))["total"],
        0
    );
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join_local("marker"), "").unwrap();
    let submitted = server.call("agent.workflow_submit", body);
    let parent = finished_run(&server, ws, &submitted);
    assert_eq!(
        parent["jobs"][0]["result"]["outputs"]["code"], 0,
        "{parent}"
    );
    let child = parent["children"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()[0]
        .as_str()
        .unwrap();
    let nested = finished_run(&server, ws, &json!({"id":format!("w:{child}")}));
    assert_eq!(nested["parent"]["run_id"], submitted["run_id"]);
}
