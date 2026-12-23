//! 기본 출력이 부모 ID 표인지 실제 바이너리로 확인한다. 표 갈래는 응답을 stdout 에 쓰는 자리라
//! 단위 시험이 지나지 못한다. 인스턴스를 띄우지 않고 임시 TASTY_HOME 의 포트 파일로 가짜 호스트에 붙인다.

use crate::spawn_diag;

use tasty_utils::local_path::LocalPathExt as _;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};

use serde_json::{Value, json};

/// 모든 요청에 `result` 로 답하는 가짜 호스트. 받은 요청은 돌려준 채널로 읽는다.
fn fake_host(home: &Path, result: Value) -> Receiver<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::fs::write(home.join_local("tasty.port"), port.to_string()).expect("port file");
    tasty_ipc::connection_record::PublishedRecord::publish(
        tasty_ipc::connection_record::InstanceIdentity::issue().unwrap(),
        port,
        &tasty_ipc::connection_record::record_path_for(&home.join_local("tasty.port")),
    )
    .expect("test listener record");
    let (sent, received) = channel();
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let mut writer = stream.try_clone().expect("clone");
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let request: Value = serde_json::from_str(&line).expect("request json");
                let reply = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
                if writer.write_all(format!("{reply}\n").as_bytes()).is_err() {
                    return;
                }
                // 요청을 읽지 않는 시험도 있어 받는 쪽이 없어도 계속 답한다.
                drop(sent.send(request));
                line.clear();
            }
        }
    });
    received
}

fn tasty(home: &Path, args: &[&str]) -> Output {
    Command::new(spawn_diag::instance_bin())
        .env("TASTY_HOME", home)
        .env_remove("TASTY_SURFACE_ID")
        .env_remove("TASTY_SESSION_TOKEN")
        .env_remove("TASTY_AGENT_ID")
        .env_remove("TASTY_PARENT_HOME")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run tasty")
}

fn stdout(out: &Output) -> String {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8(out.stdout.clone()).expect("utf-8 stdout")
}

fn workflow_response() -> Value {
    let slot = |id: &str, state: &str, task_run: Value| {
        json!({"id": id, "work": {"kind": "task", "task_id": "t", "version": "v"},
            "on_failure": "abort", "state": state, "task_run": task_run})
    };
    json!({
        "workflow": {"run_id": "r1", "state": "open", "created_at": 1,
            "jobs": [{"id": "work", "needs": [], "start_when": "all_succeeded", "state": "active",
                "slots": [slot("lint", "requested", json!("tr-2")),
                    slot("merge", "pending", Value::Null),
                    slot("build", "succeeded", json!("tr-1"))]}],
            "edges": [
                {"from": {"slot": "lint"}, "to": "merge", "kind": "depends_on"},
                {"from": {"slot": "build"}, "to": "merge", "kind": "depends_on"},
                {"from": {"slot": "build"}, "to": "merge", "kind": "binding"}],
            "children": []},
        "task_runs": {"tr-1": {"state": {"kind": "succeeded"}},
            "tr-2": {"state": {"kind": "ready"}}},
        "runner": {"running": false, "crashed": false, "ready_count": 1, "running_count": 0},
    })
}

const WORKFLOW_TABLE: &str = "| id | parents | start_when | state | note |\n\
     |---|---|---|---|---|\n\
     | work | - | all_succeeded | active | - |\n\
     \n\
     | id | parents | state | job | task_run | note |\n\
     |---|---|---|---|---|---|\n\
     | build | - | succeeded | work | tr-1 | - |\n\
     | merge | build,lint | pending | work | - | - |\n\
     | lint | - | ready | work | tr-2 | - |\n";

const WORKFLOW_GET: [&str; 4] = ["agent", "workflow-get", "--id", "r1"];

/// 표·json·dot 은 모두 같은 응답으로 CLI 가 만든다.
#[test]
fn workflow_get_prints_the_table_by_default_and_keeps_notes_on_stderr() {
    let home = tempfile::tempdir().expect("tempdir");
    let requests = fake_host(home.path(), workflow_response());
    let out = tasty(home.path(), &WORKFLOW_GET);
    assert_eq!(stdout(&out), WORKFLOW_TABLE);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("runner: stopped"), "{stderr}");
    let request = requests.recv().expect("request");
    assert_eq!(request["method"], "agent.workflow_get");
    assert_eq!(request["params"]["run_id"], "r1");
}

#[test]
fn workflow_get_keeps_json_and_dot_when_asked() {
    let home = tempfile::tempdir().expect("tempdir");
    let _requests = fake_host(home.path(), workflow_response());
    let asked = |format: &str| {
        let args = [&WORKFLOW_GET[..], &["--format", format]].concat();
        stdout(&tasty(home.path(), &args))
    };
    let printed: Value = serde_json::from_str(&asked("json")).expect("json stdout");
    assert_eq!(printed, workflow_response());
    let dot = asked("dot");
    assert!(dot.starts_with("digraph G {\n"), "{dot}");
    assert!(dot.contains("build") && dot.contains("->"), "{dot}");
}

fn child(id_key: &str) -> Value {
    json!({
        id_key: 12, "index": 1, "nickname": "lane", "state": "idle", "cwd": "/w", "parent": 7,
        "last_report_at": 1_767_613_212_999_u64, "confidence": "reported", "evidence": "hook_idle",
    })
}

const CHILD_TABLE: &str = "| id | parents | nickname | state | cwd | last_report_at | index | confidence | evidence |\n\
     |---|---|---|---|---|---|---|---|---|\n\
     | 12 | 7 | lane | idle | /w | 2026-01-05T11:40:12Z | 1 | reported | hook_idle |\n";

#[test]
fn terminal_children_prints_the_table_by_default() {
    let response = json!({ "children": [child("surface_id")] });
    let home = tempfile::tempdir().expect("tempdir");
    let requests = fake_host(home.path(), response.clone());
    let base = ["terminal", "children", "--surface", "7"];
    assert_eq!(stdout(&tasty(home.path(), &base)), CHILD_TABLE);
    let request = requests.recv().expect("request");
    assert_eq!(request["method"], "terminal.children");
    assert!(request["params"].get("format").is_none(), "{request}");

    let json_args = [&base[..], &["--format", "json"][..]].concat();
    let printed: Value =
        serde_json::from_str(&stdout(&tasty(home.path(), &json_args))).expect("json stdout");
    assert_eq!(printed, response);
}

/// 표를 선언한 `list` 와 선언하지 않은 `other` 를 가진 플러그인을 임시 홈에 둔다.
fn install_plugin(home: &Path) {
    let dir = home.join_local("plugins").join_local("com.example.table");
    std::fs::create_dir_all(&dir).expect("plugin dir");
    let manifest = r#"
manifest_version = 1
id = "com.example.table"
name = "Table"
version = "0.1.0"
api_version = "1"

[entry]
type = "process"
command = "table"

[[contributes.ipc_namespace]]
prefix = "ex"

[[contributes.cli]]
name = "ex"
subcommands = [
  { name = "list", ipc_method = "ex.list", args = "list_args", output = "child_table" },
  { name = "other", ipc_method = "ex.other", args = "list_args" },
]

[contributes.cli.arg_groups.list_args]
flags = [
  { name = "format", type = "string", flag = "--format", required = false },
]
"#;
    std::fs::write(dir.join_local("tasty-plugin.toml"), manifest).expect("manifest");
}

#[test]
fn a_plugin_command_that_declares_the_child_table_prints_it_by_default() {
    for response in [
        json!([child("child_surface_id")]),
        json!({ "children": [child("surface_id")] }),
    ] {
        let home = tempfile::tempdir().expect("tempdir");
        install_plugin(home.path());
        fake_host(home.path(), response.clone());
        assert_eq!(stdout(&tasty(home.path(), &["ex", "list"])), CHILD_TABLE);
        let args = ["ex", "list", "--format", "json"];
        let printed: Value =
            serde_json::from_str(&stdout(&tasty(home.path(), &args))).expect("json stdout");
        assert_eq!(printed, response);
    }
}

#[test]
fn a_plugin_command_without_the_declaration_stays_json() {
    let home = tempfile::tempdir().expect("tempdir");
    install_plugin(home.path());
    let response = json!([child("child_surface_id")]);
    fake_host(home.path(), response.clone());
    let printed: Value =
        serde_json::from_str(&stdout(&tasty(home.path(), &["ex", "other"]))).expect("json stdout");
    assert_eq!(printed, response);
}

#[test]
fn a_plugin_format_outside_table_and_json_is_refused_before_the_request() {
    let home = tempfile::tempdir().expect("tempdir");
    install_plugin(home.path());
    let requests = fake_host(home.path(), json!([]));
    let out = tasty(home.path(), &["ex", "list", "--format", "dot"]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(requests.try_recv().is_err(), "the request must not be sent");
}
