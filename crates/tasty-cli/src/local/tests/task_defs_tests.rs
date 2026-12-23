use serde_json::json;
use tasty_utils::local_path::LocalPathExt as _;

use super::*;

/// 저장된 workflow 정의가 가리키는 task 는 지우지 않고 가리키는 정의를 알린다. 그 정의를 지우면 지워진다.
#[test]
fn a_task_a_saved_workflow_definition_names_is_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let workflows = dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    let content = json!({"name": "check", "command": {"kind": "run", "command": ["true"]}});
    let first = files::save(&tasks, Some("check"), &content).unwrap();
    let mut changed = content.clone();
    changed["command"]["command"] = json!(["false"]);
    files::save(&tasks, Some("check"), &changed).unwrap();
    files::save(&tasks, Some("free"), &content).unwrap();
    let definition = json!({"contract_version": 2, "name": "review", "version": "3",
        "jobs": [{"id": "main", "graph": {"tasks": [{"id": "a", "task": "check"}]}}]});
    workflow_defs::save(&workflows, &tasks, &definition, None, None).unwrap();

    assert_eq!(used_by(&workflows, "check").unwrap(), ["review@3"]);
    assert!(used_by(&workflows, "free").unwrap().is_empty());
    let refused = delete(&tasks, &workflows, "check").unwrap_err().to_string();
    assert!(refused.contains("review@3"), "{refused}");
    assert!(first.path.exists());
    assert_eq!(files::versions(&tasks, "check").len(), 2);

    let gone = delete(&tasks, &workflows, "free").unwrap();
    assert_eq!(gone.len(), 1);
    assert!(files::find(&tasks, "free", None).is_err());
    assert!(
        delete(&tasks, &workflows, "free").is_err(),
        "이미 없는 task"
    );

    workflow_defs::delete(&workflows, "review@3", false).unwrap();
    assert_eq!(delete(&tasks, &workflows, "check").unwrap().len(), 2);
    assert!(!tasks.join_local("check").exists());
}

fn library(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let tasks = dir.join_local("tasks");
    let content = json!({"name": "check", "command": {"kind": "run", "command": ["true"]}});
    files::save(&tasks, Some("check"), &content).unwrap();
    (dir.join_local("workflows"), tasks)
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// 읽지 못한 정의가 task 를 가리키는지는 알 수 없다. 그 파일이나 폴더의 위치를 알리고 지우지 않는다.
#[test]
fn a_task_is_not_deleted_while_a_definition_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let (workflows, tasks) = library(dir.path());
    let path = workflows.join_local("review").join_local("1.json");
    for text in [
        // 손으로 고치다 쉼표를 하나 더 남긴 정의.
        r#"{"jobs": [{"graph": {"tasks": [{"id": "a", "task": "check"},]}}]}"#,
        // 자리가 task id 를 가리키지 않아 실행도 거절하는 정의.
        r#"{"jobs": [{"graph": {"tasks": [{"id": "a", "use": "check"}]}}]}"#,
    ] {
        put(&path, text);
        let refused = delete(&tasks, &workflows, "check").unwrap_err().to_string();
        assert!(refused.contains(path.to_str().unwrap()), "{refused}");
        assert!(files::find(&tasks, "check", None).is_ok());
    }
    std::fs::remove_file(&path).unwrap();
    assert!(delete(&tasks, &workflows, "check").is_ok());

    // 폴더 자리를 읽지 못하는 경우. 없는 폴더는 정의가 없는 것이다.
    let dir = tempfile::tempdir().unwrap();
    let (workflows, tasks) = library(dir.path());
    put(&workflows, "not a folder");
    let refused = delete(&tasks, &workflows, "check").unwrap_err().to_string();
    assert!(refused.contains(workflows.to_str().unwrap()), "{refused}");
    assert!(files::find(&tasks, "check", None).is_ok());
}

/// 실행이 받는 모양의 참조는 모두 본다: 하위 호출이 품은 정의, inline fallback 과 그 안의 하위 호출.
#[test]
fn a_reference_in_any_shape_a_run_accepts_keeps_the_task() {
    let call = json!({"kind": "workflow", "job": "main", "definition":
        {"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "in", "task": "check"}]}}]}});
    let fallback = |inline: Value| json!({"id": "a", "task": "other", "on_failure": {"kind": "fallback", "inline": inline}});
    for slot in [
        json!({"id": "child", "command": call}),
        fallback(json!({"task": "check"})),
        fallback(json!({"command": call})),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (workflows, tasks) = library(dir.path());
        let path = workflows.join_local("review").join_local("1.json");
        let definition = json!({"jobs": [{"id": "main", "graph": {"tasks": [slot]}}]});
        put(&path, &definition.to_string());
        assert_eq!(
            used_by(&workflows, "check").unwrap(),
            ["review@1"],
            "{definition}"
        );
        assert!(delete(&tasks, &workflows, "check").is_err());
    }
}
