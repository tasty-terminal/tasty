//! 목록 조회의 원격 실패 처리.

use super::*;
use crate::runtime::engine_session::EngineSession;
use crate::runtime::workflow_query::{ReadError, ReadResult, WorkspaceSnapshot};
use tasty_ipc::graph_hop::Gap;

fn snapshot(workspace: u32, workflow: &str) -> WorkspaceSnapshot {
    let task: tasty_agent::Task = serde_json::from_value(serde_json::json!({
        "id": format!("t-{workflow}"), "name": workflow, "workspace_id": workspace,
        "state": {"kind": "ready"}, "created_at": 1,
        "command": {"kind": "custom", "ipc_method": "test.read", "params": {}},
        "metadata": {"workflow": workflow},
    }))
    .unwrap();
    let tasks = vec![task];
    WorkspaceSnapshot {
        id: workspace,
        workflows: tasty_agent::group_tasks_into_workflows(&tasks),
        tasks,
        runs: Vec::new(),
        budget_waits: Vec::new(),
        runner: (false, false),
    }
}

/// 조회 하나를 시작해 주어진 결과로 끝내고 목록에 반영한다.
fn read(
    list: &mut WorkflowListState,
    engine: &EngineSession,
    failed: &[(u32, Gap)],
    result: ReadResult,
) {
    list.list_query = None;
    list.last_list_poll = None;
    list.poll_list(&engine.read());
    for (workspace, reason) in failed {
        list.list_query
            .as_mut()
            .unwrap()
            .fail_mirror(*workspace, *reason);
    }
    engine
        .runtime
        .workflow_reads
        .take(engine.journal_binding.as_ref())
        .unwrap()
        .complete(result);
    list.poll_list(&engine.read());
}

fn names(list: &WorkflowListState) -> Vec<&str> {
    let mut names: Vec<_> = list.rows.iter().map(|r| r.name.as_str()).collect();
    names.sort_unstable();
    names
}

/// 로컬 조회가 성공하고 mirror 하나만 시간을 넘기면 그 mirror 의 행은 남고 로컬 행은 새로 바뀐다. 연결이
/// 끊긴 mirror 의 행은 지운다.
#[test]
fn a_timed_out_mirror_keeps_its_rows_beside_fresh_local_rows() {
    let (_, engine) = crate::state::tests::test_state();
    let local = engine.core_state.workspace_at(0).unwrap().id;
    let mirror = local + 1000;
    let mut list = WorkflowListState::default();
    read(
        &mut list,
        &engine,
        &[],
        Ok(vec![snapshot(local, "old"), snapshot(mirror, "remote")]),
    );
    assert_eq!(names(&list), ["old", "remote"]);

    read(
        &mut list,
        &engine,
        &[(mirror, Gap::Timeout)],
        Ok(vec![snapshot(local, "new")]),
    );
    assert_eq!(names(&list), ["new", "remote"]);

    read(
        &mut list,
        &engine,
        &[(mirror, Gap::Disconnected)],
        Ok(vec![snapshot(local, "new")]),
    );
    assert_eq!(names(&list), ["new"]);
}

/// 모든 대상이 mirror 일 때도 시간을 넘긴 것만 남긴다. 남은 행이 없을 때만 이유를 적는다.
#[test]
fn a_failed_remote_only_read_keeps_only_the_timed_out_rows() {
    crate::i18n::init("en");
    let (_, engine) = crate::state::tests::test_state();
    let mut list = WorkflowListState::default();
    read(
        &mut list,
        &engine,
        &[],
        Ok(vec![snapshot(1001, "slow"), snapshot(1002, "cut")]),
    );
    read(
        &mut list,
        &engine,
        &[(1001, Gap::Timeout), (1002, Gap::Disconnected)],
        Err(ReadError::Remote(Gap::Timeout)),
    );
    assert_eq!(names(&list), ["slow"]);
    assert!(list.list_error.is_none());

    read(
        &mut list,
        &engine,
        &[(1001, Gap::Refused)],
        Err(ReadError::Remote(Gap::Refused)),
    );
    assert!(list.rows.is_empty());
    assert!(list.list_error.is_some());
}
