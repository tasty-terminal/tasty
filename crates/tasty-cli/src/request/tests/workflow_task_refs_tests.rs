//! `workflow-run`·`workflow-submit` 이 보관함의 정의를 보내는 일.

use clap::Parser;
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

use crate::Cli;
use crate::request::command_to_request;

/// 이 스레드의 데이터 홈을 임시 폴더로 둔다.
struct Home(tempfile::TempDir);
impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        tasty_utils::path::push_home_override(dir.path().to_path_buf());
        Self(dir)
    }
    fn path(&self, parts: &[&str]) -> std::path::PathBuf {
        parts
            .iter()
            .fold(self.0.path().to_path_buf(), |at, part| at.join_local(part))
    }
    fn write(&self, parts: &[&str], value: &Value) {
        let path = self.path(parts);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
    }
    /// `workflow-def-save` 와 같은 일을 한다.
    fn save(&self, definition: &Value) {
        crate::local::workflow_defs::save(
            &self.path(&["workflows"]),
            &self.path(&["tasks"]),
            definition,
            None,
            None,
        )
        .unwrap();
    }
    fn read(&self, parts: &[&str]) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path(parts)).unwrap()).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        tasty_utils::path::pop_home_override();
    }
}

fn req(args: &[&str]) -> tasty_ipc::protocol::JsonRpcRequest {
    let cli = Cli::try_parse_from(args).unwrap();
    command_to_request(&cli.command.unwrap())
}

fn run(command: &str) -> Value {
    json!({"kind": "run", "command": [command]})
}

fn written_form() -> Value {
    json!({"contract_version": 2, "name": "review", "version": "1",
        "tasks": {"check": {"command": run("true")}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "check"},
            {"id": "b", "depends_on": ["a"], "task": {"command": run("false")}}]}}]})
}

/// 저장한 정의를 `workflow-run` 하면 저장된 파일의 내용이 그대로 간다. 자리는 task id 를 가리키고, 판은
/// 호스트가 제출 때 정한다.
#[test]
fn workflow_run_sends_the_stored_definition_and_changes_no_file() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    home.save(&written_form());
    let stored = home.read(&["workflows", "review", "1.json"]);
    let checked = req(&["tasty", "agent", "workflow-run", "review", "--dry-run"]);
    assert_eq!(checked.method, "agent.workflow_validate");
    let sent = req(&[
        "tasty",
        "agent",
        "workflow-run",
        "review",
        "--answerer",
        "qa=codex:7",
    ]);
    assert_eq!(sent.params["answerers"]["qa"]["surface_id"], 7);
    assert_eq!(sent.method, "agent.workflow_submit");
    assert_eq!(sent.params["workflow"], stored);
    assert_eq!(checked.params["workflow"], stored);
    assert_eq!(home.read(&["workflows", "review", "1.json"]), stored);
}

/// 파일로 내는 제출은 적힌 그대로 간다. 직접 적은 task 를 저장하는 것은 호스트다.
#[test]
fn workflow_submit_sends_the_file_as_written_and_stores_nothing() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    home.write(&["submitted"], &written_form());
    let file = home.path(&["submitted"]);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    assert_eq!(r.params["workflow"], written_form());
    assert!(!home.path(&["tasks"]).exists());
}

/// 이름으로 부른 하위 정의는 보관함에서 읽어 그 자리에 넣는다.
#[test]
fn a_called_definition_named_by_reference_is_sent_with_its_content() {
    let _guard = super::SURFACE_ENV_LOCK.lock().unwrap();
    let home = Home::new();
    home.save(&written_form());
    let outer = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "call", "call": {"definition": "review@1", "job": "main"}}]}}]});
    home.write(&["submitted"], &outer);
    let file = home.path(&["submitted"]);
    let r = req(&["tasty", "agent", "workflow-submit", file.to_str().unwrap()]);
    assert_eq!(
        r.params["workflow"]["jobs"][0]["graph"]["tasks"][0]["call"],
        json!({"definition": home.read(&["workflows", "review", "1.json"]), "job": "main"})
    );
}
