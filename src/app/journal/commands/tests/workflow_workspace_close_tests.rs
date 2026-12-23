//! 호스트의 workflow workspace 는 닫을 수 없다.

use super::*;

#[test]
fn closing_the_workflow_workspace_is_refused() {
    let (mut session, mut journal) = boot();
    let created = send(
        &mut journal,
        request(
            "workspace.create",
            serde_json::json!({"name": "Workflow"}),
            None,
            701,
        ),
    );
    let created = finish(&mut journal, &mut session, &created).result.unwrap();
    let workflow = created["id"].as_u64().unwrap() as u32;
    session
        .task_scope
        .runner_registry()
        .set_workflow_workspace(workflow);
    let refused = send(
        &mut journal,
        request(
            "workspace.close",
            serde_json::json!({"id": workflow}),
            None,
            703,
        ),
    );
    let refused = finish(&mut journal, &mut session, &refused).error.unwrap();
    assert!(
        refused
            .message
            .contains("is the workflow workspace of this host"),
        "{}",
        refused.message
    );
    assert!(
        session
            .borrow_mut()
            .workspaces()
            .iter()
            .any(|ws| ws.id == workflow)
    );
}
