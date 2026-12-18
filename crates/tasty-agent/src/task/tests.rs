use super::*;
use crate::AgentError;
use std::sync::atomic::AtomicU64;
use tasty_memory::MemoryStore;
use tasty_utils::local_path::LocalPathExt as _;
use tempfile::TempDir;

fn fresh_store() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn run_cmd() -> TaskCommand {
    TaskCommand::Run {
        command: vec!["echo".into(), "hi".into()],
        workspace_id: 1,
        cwd: None,
    }
}

fn reduce_cmd(inputs: Vec<TaskId>) -> TaskCommand {
    TaskCommand::Reduce {
        inputs,
        strategy: ReducerStrategy::All,
    }
}

#[test]
fn create_single_task_starts_ready() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let t = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "a".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    assert_eq!(t.state, TaskState::Ready);
    assert_eq!(t.workspace_id, 1);
}

#[test]
fn linear_workflow_transitions_downstream() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![b.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    assert_eq!(a.state, TaskState::Ready);
    assert_eq!(b.state, TaskState::Waiting);
    assert_eq!(c.state, TaskState::Waiting);

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    let (_, cascaded) = store
        .set_state(1, &a.id, TaskState::Succeeded, 3000)
        .unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Ready);
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(c_after.state, TaskState::Waiting);
    assert!(cascaded.iter().any(|t| t.id == b.id));
}

#[test]
fn diamond_workflow_parallel_then_join() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    let d = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "D".to_string(),
            command: run_cmd(),
            depends_on: vec![b.id.clone(), c.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1003,
        })
        .unwrap();

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Succeeded, 3000)
        .unwrap();
    assert_eq!(
        store.get(1, &b.id).unwrap().unwrap().state,
        TaskState::Ready
    );
    assert_eq!(
        store.get(1, &c.id).unwrap().unwrap().state,
        TaskState::Ready
    );
    assert_eq!(
        store.get(1, &d.id).unwrap().unwrap().state,
        TaskState::Waiting
    );

    store.set_state(1, &b.id, TaskState::Running, 4000).unwrap();
    store
        .set_state(1, &b.id, TaskState::Succeeded, 5000)
        .unwrap();
    assert_eq!(
        store.get(1, &d.id).unwrap().unwrap().state,
        TaskState::Waiting
    );

    store.set_state(1, &c.id, TaskState::Running, 6000).unwrap();
    store
        .set_state(1, &c.id, TaskState::Succeeded, 7000)
        .unwrap();
    assert_eq!(
        store.get(1, &d.id).unwrap().unwrap().state,
        TaskState::Ready
    );
}

#[test]
fn abort_propagates_skip() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Skipped);
}

#[test]
fn continue_downstream_keeps_going() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::ContinueDownstream,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Failed { error: "x".into() }, 3000)
        .unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Ready);
}

#[test]
fn cycle_detected() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    // 직접 사이클을 만들 수 없으니, 내부 함수로 시도.
    // A -> B (created with dep A) ; 만약 A를 update해서 dep=B 추가하면 cycle.
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let err = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "X".to_string(),
            command: run_cmd(),
            depends_on: vec!["nonexistent".into()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap_err();
    assert!(matches!(err, AgentError::UnknownDependency(_)));

    // 영속을 우회해 강제로 cycle 만든 뒤 detect
    let mut a_mut = a.clone();
    a_mut.depends_on = vec![b.id.clone()];
    store.put(&a_mut).unwrap();
    let all = store.list(1).unwrap();
    let graph = TaskGraph::build(&all);
    let err = graph.detect_cycles().unwrap_err();
    assert!(matches!(err, AgentError::DependencyCycle(_)));
}

#[test]
fn cancel_pending_task() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let (cancelled, _) = store.cancel(1, &a.id, 1500).unwrap();
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert_eq!(cancelled.finished_at, Some(1500));
}

#[test]
fn retry_resets_state() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Failed { error: "e".into() }, 3000)
        .unwrap();
    let retried = store.retry(1, &a.id, false, 4000).unwrap();
    assert_eq!(retried.state, TaskState::Ready);
    assert!(retried.finished_at.is_none());
}

#[test]
fn retry_with_reset_downstream() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Failed { error: "e".into() }, 3000)
        .unwrap();
    assert_eq!(
        store.get(1, &b.id).unwrap().unwrap().state,
        TaskState::Skipped
    );

    store.retry(1, &a.id, true, 4000).unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Waiting);
}

#[test]
fn cascade_skip_sets_finished_at() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Skipped);
    assert_eq!(
        b_after.finished_at,
        Some(3000),
        "cascade 로 skip 된 downstream 도 upstream 이 종결된 시각을 finished_at 으로 받아야 한다"
    );
    assert!(b_after.started_at.is_none());
}

#[test]
fn retry_reset_downstream_then_reskip_refreshes_finished_at() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Failed { error: "e1".into() }, 3000)
        .unwrap();
    let b_first_skip = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_first_skip.state, TaskState::Skipped);
    assert_eq!(b_first_skip.finished_at, Some(3000));

    store.retry(1, &a.id, true, 4000).unwrap();
    let b_reset = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_reset.state, TaskState::Waiting);
    assert!(b_reset.finished_at.is_none());

    store.set_state(1, &a.id, TaskState::Running, 5000).unwrap();
    store
        .set_state(1, &a.id, TaskState::Failed { error: "e2".into() }, 6000)
        .unwrap();
    let b_reskip = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_reskip.state, TaskState::Skipped);
    assert_eq!(b_reskip.finished_at, Some(6000));
}

#[test]
fn plan_sweep_ages_skipped_task_from_finish_time_not_creation_time() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "late".into(),
            },
            50_000,
        )
        .unwrap();
    let b_after = store.get(1, &b.id).unwrap().unwrap();
    assert_eq!(b_after.state, TaskState::Skipped);
    assert_eq!(b_after.finished_at, Some(50_000));

    // now_ms=55_000, older_than_ms=10_000:
    // - 생성 시각(1000) 기준이면 age=54_000 >= 10_000 → 후보(버그).
    // - skip 시각(50_000) 기준이면 age=5_000 < 10_000 → 후보 아님(수정 후 정답).
    let filter = TaskPurgeFilter {
        states: Some(vec!["skipped".to_string()]),
        older_than_ms: Some(10_000),
        now_ms: 55_000,
    };
    let plan = store.plan_sweep(1, &filter, &Default::default()).unwrap();
    assert!(
        plan.deleted.is_empty() && plan.retained.is_empty(),
        "방금 skip 된 task 가 생성 시각 기준으로 오판돼 즉시 purge 후보가 되면 안 된다: {plan:?}"
    );
}

#[test]
fn succeeded_and_failed_still_set_finished_at_via_set_state() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    let (succeeded, _) = store
        .set_state(1, &a.id, TaskState::Succeeded, 3000)
        .unwrap();
    assert_eq!(succeeded.finished_at, Some(3000));

    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store.set_state(1, &b.id, TaskState::Running, 2000).unwrap();
    let (failed, _) = store
        .set_state(
            1,
            &b.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3500,
        )
        .unwrap();
    assert_eq!(failed.finished_at, Some(3500));
}

#[test]
fn fallback_triggers_when_main_fails() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a_prime = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A_prime".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(a_prime.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    let a_prime_dormant = store.get(1, &a_prime.id).unwrap().unwrap();
    assert_eq!(a_prime_dormant.state, TaskState::Waiting);
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(c_after.state, TaskState::Waiting, "C 는 fallback 대기");
    let a_prime_after = store.get(1, &a_prime.id).unwrap().unwrap();
    assert_eq!(a_prime_after.state, TaskState::Ready);
}

#[test]
fn fallback_success_propagates_to_main_downstream() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a_prime = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A_prime".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(a_prime.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    store
        .set_state(1, &a_prime.id, TaskState::Running, 3500)
        .unwrap();
    store
        .set_state(1, &a_prime.id, TaskState::Succeeded, 4000)
        .unwrap();
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(c_after.state, TaskState::Ready, "fallback 성공으로 C 진행");
}

#[test]
fn fallback_failure_also_skips_main_downstream() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a_prime = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A_prime".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(a_prime.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    store
        .set_state(1, &a_prime.id, TaskState::Running, 3500)
        .unwrap();
    store
        .set_state(
            1,
            &a_prime.id,
            TaskState::Failed {
                error: "boom2".into(),
            },
            4000,
        )
        .unwrap();
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(
        c_after.state,
        TaskState::Skipped,
        "fallback 도 실패면 C 도 Skip"
    );
}

#[test]
fn fallback_task_never_runs_when_main_succeeds() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let fb = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "fallback".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    assert_eq!(fb.state, TaskState::Ready);
    let main = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "main".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(fb.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let fb_after_main_create = store.get(1, &fb.id).unwrap().unwrap();
    assert_eq!(fb_after_main_create.state, TaskState::Waiting);

    store
        .set_state(1, &main.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(1, &main.id, TaskState::Succeeded, 3000)
        .unwrap();

    let fb_final = store.get(1, &fb.id).unwrap().unwrap();
    assert_eq!(
        fb_final.state,
        TaskState::Skipped,
        "main 성공으로 다시는 승격될 일이 없는 fallback 은 waiting 에 잔류하지 \
         않고 skipped 로 마감돼야 한다"
    );
}

#[test]
fn fallback_ready_then_run_succeeded_and_downstream_proceeds() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let fb = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "fallback".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let main = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "main".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(fb.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let downstream = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "downstream".to_string(),
            command: run_cmd(),
            depends_on: vec![main.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();

    store
        .set_state(1, &main.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(
            1,
            &main.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let fb_ready = store.get(1, &fb.id).unwrap().unwrap();
    assert_eq!(
        fb_ready.state,
        TaskState::Ready,
        "main 실패로 fallback 승격"
    );
    let downstream_waiting = store.get(1, &downstream.id).unwrap().unwrap();
    assert_eq!(
        downstream_waiting.state,
        TaskState::Waiting,
        "fallback 결과가 나오기 전까지 downstream 은 대기"
    );

    store
        .set_state(1, &fb.id, TaskState::Running, 3500)
        .unwrap();
    store
        .set_state(1, &fb.id, TaskState::Succeeded, 4000)
        .unwrap();

    let downstream_after = store.get(1, &downstream.id).unwrap().unwrap();
    assert_eq!(
        downstream_after.state,
        TaskState::Ready,
        "fallback 성공으로 main 에 의존하던 downstream 이 정상 진행"
    );
}

#[test]
fn fallback_finalized_skipped_when_main_cancelled() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let fb = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "fallback".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let main = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "main".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(fb.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    store.cancel(1, &main.id, 2000).unwrap();

    let fb_after = store.get(1, &fb.id).unwrap().unwrap();
    assert_eq!(
        fb_after.state,
        TaskState::Skipped,
        "main 이 cancelled 로 끝나 다시 실패할 일이 없는 fallback 은 waiting \
         에 영구 잔류하지 않아야 한다"
    );
}

/// 상위 main이 끝나 dormant fallback이 Skipped가 된 경우, 그 아래 fallback도 정리되는지 확인한다.
#[test]
fn fallback_finalized_skipped_when_main_ends_skipped_via_chained_fallback() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let leaf_fb = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "leaf_fallback".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let main = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "main".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(leaf_fb.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let grandparent = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "grandparent".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(main.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();

    store
        .set_state(1, &grandparent.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(1, &grandparent.id, TaskState::Succeeded, 3000)
        .unwrap();

    let main_after = store.get(1, &main.id).unwrap().unwrap();
    assert_eq!(
        main_after.state,
        TaskState::Skipped,
        "grandparent 성공으로 main 은 다시 깨어날 일이 없다"
    );
    let leaf_fb_after = store.get(1, &leaf_fb.id).unwrap().unwrap();
    assert_eq!(
        leaf_fb_after.state,
        TaskState::Skipped,
        "main 이 skipped 로 마감되면 그 자신의 fallback 도 연쇄로 마감돼야 \
         waiting 에 영구 잔류하지 않는다"
    );
}

#[test]
fn list_returns_all_tasks() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 2,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    let ws1 = store.list(1).unwrap();
    assert_eq!(ws1.len(), 2);
    let ws2 = store.list(2).unwrap();
    assert_eq!(ws2.len(), 1);
}

#[test]
fn fallback_inline_materializes_on_failed_transition() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: None,
                inline: Some(Box::new(InlineFallbackSpec {
                    name: "A_prime".into(),
                    command: run_cmd(),
                    depends_on_override: None,
                    on_failure: OnFailure::Abort,
                    metadata: serde_json::json!({}),
                })),
            },
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".to_string(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();

    let all = store.list(1).unwrap();
    let a_prime = all
        .iter()
        .find(|t| t.metadata.get("fallback_of").and_then(|v| v.as_str()) == Some(a.id.as_str()))
        .expect("inline fallback materialized");
    assert_eq!(a_prime.name, "A_prime");
    assert_eq!(a_prime.state, TaskState::Ready);
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(c_after.state, TaskState::Waiting);

    let a_prime_id = a_prime.id.clone();
    store
        .set_state(1, &a_prime_id, TaskState::Running, 3500)
        .unwrap();
    store
        .set_state(1, &a_prime_id, TaskState::Succeeded, 4000)
        .unwrap();
    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(c_after.state, TaskState::Ready, "fallback 성공 → C Ready");
}

#[test]
fn fallback_inline_idempotent_on_repeated_failed_calls() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: None,
                inline: Some(Box::new(InlineFallbackSpec {
                    name: "A_prime".into(),
                    command: run_cmd(),
                    depends_on_override: None,
                    on_failure: OnFailure::Abort,
                    metadata: serde_json::json!({}),
                })),
            },
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();

    let count_first = store
        .list(1)
        .unwrap()
        .iter()
        .filter(|t| t.metadata.get("fallback_of").and_then(|v| v.as_str()) == Some(a.id.as_str()))
        .count();
    assert_eq!(count_first, 1);

    store.retry(1, &a.id, false, 3100).unwrap();
    store.set_state(1, &a.id, TaskState::Running, 3200).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom2".into(),
            },
            3300,
        )
        .unwrap();
    let count_second = store
        .list(1)
        .unwrap()
        .iter()
        .filter(|t| t.metadata.get("fallback_of").and_then(|v| v.as_str()) == Some(a.id.as_str()))
        .count();
    assert_eq!(count_second, 1, "inline fallback must not duplicate");
}

#[test]
fn fallback_validation_rejects_both_task_and_inline() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let helper = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "helper".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let err = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "bad".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(helper.id),
                inline: Some(Box::new(InlineFallbackSpec {
                    name: "x".into(),
                    command: run_cmd(),
                    depends_on_override: None,
                    on_failure: OnFailure::Abort,
                    metadata: serde_json::json!({}),
                })),
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap_err();
    assert!(
        matches!(err, AgentError::InvalidArgument(_)),
        "expected InvalidArgument, got {err:?}"
    );
}

#[test]
fn fallback_validation_rejects_neither_task_nor_inline() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let err = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "bad".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: None,
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap_err();
    assert!(
        matches!(err, AgentError::InvalidArgument(_)),
        "expected InvalidArgument, got {err:?}"
    );
}

#[test]
fn create_rejects_unknown_reduce_input() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let err = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "R".into(),
            command: reduce_cmd(vec!["t-does-not-exist".into()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap_err();
    assert!(
        matches!(err, AgentError::UnknownDependency(ref id) if id == "t-does-not-exist"),
        "expected UnknownDependency, got {err:?}"
    );
}

#[test]
fn create_rejects_unknown_fallback_task() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let err = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some("t-does-not-exist".into()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap_err();
    assert!(
        matches!(err, AgentError::UnknownDependency(ref id) if id == "t-does-not-exist"),
        "expected UnknownDependency, got {err:?}"
    );
}

#[test]
fn fallback_inline_is_not_rejected_as_unknown_target() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let t = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: None,
                inline: Some(Box::new(InlineFallbackSpec {
                    name: "A_prime".into(),
                    command: run_cmd(),
                    depends_on_override: None,
                    on_failure: OnFailure::Abort,
                    metadata: serde_json::json!({}),
                })),
            },
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    assert_eq!(t.state, TaskState::Ready);
}

#[test]
fn reduce_waits_for_inputs_to_terminate_before_ready() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A (slow)".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let r = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "R".into(),
            command: reduce_cmd(vec![a.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    assert_eq!(
        r.state,
        TaskState::Waiting,
        "A 가 아직 미완이므로 R 은 생성 즉시 Ready 가 되면 안 된다"
    );

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    let r_mid = store.get(1, &r.id).unwrap().unwrap();
    assert_eq!(r_mid.state, TaskState::Waiting);

    let (_, cascaded) = store
        .set_state(1, &a.id, TaskState::Succeeded, 3000)
        .unwrap();
    let r_after = store.get(1, &r.id).unwrap().unwrap();
    assert_eq!(r_after.state, TaskState::Ready);
    assert!(cascaded.iter().any(|t| t.id == r.id));
}

#[test]
fn reduce_becomes_ready_after_failed_input_not_skipped() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let r = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "R".into(),
            command: reduce_cmd(vec![a.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();
    let r_after = store.get(1, &r.id).unwrap().unwrap();
    assert_eq!(
        r_after.state,
        TaskState::Ready,
        "실패한 입력도 종결이므로 Reduce 는 Ready — Skipped 로 몰지 않는다"
    );
}

#[test]
fn reduce_input_cycle_via_implicit_edge_is_detected() {
    // A -> R (Reduce.inputs 로 R 이 A 에 의존). 이후 A 에 depends_on=[R] 을
    // 강제로 주입(create 검증 우회, cycle_detected 테스트와 동일 기법)하면
    // A -> R -> A 사이클이 만들어진다. depends_on 만 엣지였다면 못 잡는다.
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let r = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "R".into(),
            command: reduce_cmd(vec![a.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let mut a_mut = a.clone();
    a_mut.depends_on = vec![r.id.clone()];
    store.put(&a_mut).unwrap();
    let all = store.list(1).unwrap();
    let err = TaskGraph::build(&all).detect_cycles().unwrap_err();
    assert!(matches!(err, AgentError::DependencyCycle(_)));
}

#[test]
fn legacy_dangling_fallback_target_leaves_downstream_waiting() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".into(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    // create() 를 우회해 dangling fallback 참조를 강제로 주입 (레거시 데이터 재현).
    let mut a_mut = a.clone();
    a_mut.on_failure = OnFailure::Fallback {
        task: Some("t-does-not-exist".into()),
        inline: None,
    };
    store.put(&a_mut).unwrap();

    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();
    let (_, _cascaded) = store
        .set_state(
            1,
            &a.id,
            TaskState::Failed {
                error: "boom".into(),
            },
            3000,
        )
        .unwrap();

    let c_after = store.get(1, &c.id).unwrap().unwrap();
    assert_eq!(
        c_after.state,
        TaskState::Waiting,
        "dangling fallback 은 관측 가능한 경고만 남기고 downstream 은 영구 Waiting"
    );
}

#[test]
fn delete_checked_rejects_when_referenced_by_depends_on() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".into(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let err = store
        .delete_checked(1, &a.id, TaskDeleteOpts::default())
        .unwrap_err();
    match err {
        AgentError::TaskReferenced {
            task,
            referenced_by,
        } => {
            assert_eq!(task, a.id);
            assert_eq!(referenced_by, vec![b.id.clone()]);
        }
        other => panic!("expected TaskReferenced, got {other:?}"),
    }
    assert!(store.get(1, &a.id).unwrap().is_some());
}

#[test]
fn delete_checked_rejects_when_referenced_by_fallback_task() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let fb = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "FB".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let main = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "MAIN".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Fallback {
                task: Some(fb.id.clone()),
                inline: None,
            },
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let err = store
        .delete_checked(1, &fb.id, TaskDeleteOpts::default())
        .unwrap_err();
    match err {
        AgentError::TaskReferenced {
            task,
            referenced_by,
        } => {
            assert_eq!(task, fb.id);
            assert_eq!(referenced_by, vec![main.id.clone()]);
        }
        other => panic!("expected TaskReferenced, got {other:?}"),
    }
}

#[test]
fn delete_checked_rejects_when_referenced_by_reduce_inputs() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let input = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "IN".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let reducer = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "REDUCE".into(),
            command: reduce_cmd(vec![input.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let err = store
        .delete_checked(1, &input.id, TaskDeleteOpts::default())
        .unwrap_err();
    match err {
        AgentError::TaskReferenced {
            task,
            referenced_by,
        } => {
            assert_eq!(task, input.id);
            assert_eq!(referenced_by, vec![reducer.id.clone()]);
        }
        other => panic!("expected TaskReferenced, got {other:?}"),
    }
}

#[test]
fn cascade_delete_removes_referencers_and_workspace_stays_creatable() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".into(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let report = store
        .delete_checked(
            1,
            &a.id,
            TaskDeleteOpts {
                cascade: true,
                force: false,
            },
        )
        .unwrap();
    assert_eq!(report.deleted.len(), 2);
    assert!(report.deleted.contains(&a.id));
    assert!(report.deleted.contains(&b.id));
    assert!(store.get(1, &a.id).unwrap().is_none());
    assert!(store.get(1, &b.id).unwrap().is_none());

    let c = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "C".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 2000,
        })
        .unwrap();
    assert_eq!(c.state, TaskState::Ready);
}

#[test]
fn delete_checked_force_bypasses_reference_check_but_not_running() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".into(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();

    let report = store
        .delete_checked(
            1,
            &a.id,
            TaskDeleteOpts {
                cascade: false,
                force: true,
            },
        )
        .unwrap();
    assert_eq!(report.deleted, vec![a.id.clone()]);
    assert!(store.get(1, &a.id).unwrap().is_none());
    // force 는 상태 제약은 못 뚫는다 — 남은 B 는 dangling 참조 위에서 그냥
    // 영구 Waiting 으로 남는다(사용자가 명시적으로 감수한 결과).
    assert_eq!(
        store.get(1, &b.id).unwrap().unwrap().state,
        TaskState::Waiting
    );
}

#[test]
fn delete_checked_rejects_running_regardless_of_cascade_or_force() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    store.set_state(1, &a.id, TaskState::Running, 2000).unwrap();

    for opts in [
        TaskDeleteOpts::default(),
        TaskDeleteOpts {
            cascade: false,
            force: true,
        },
        TaskDeleteOpts {
            cascade: true,
            force: false,
        },
    ] {
        let err = store.delete_checked(1, &a.id, opts).unwrap_err();
        assert!(
            matches!(err, AgentError::TaskRunning(ref id) if *id == a.id),
            "expected TaskRunning, got {err:?}"
        );
    }
    assert!(store.get(1, &a.id).unwrap().is_some());
}

#[test]
fn delete_checked_allows_waiting_ready_and_terminal_states() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);

    let ready = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "READY".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    assert_eq!(ready.state, TaskState::Ready);
    store
        .delete_checked(1, &ready.id, TaskDeleteOpts::default())
        .unwrap();

    let input = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "IN".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    let waiting = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "WAIT".into(),
            command: reduce_cmd(vec![input.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1002,
        })
        .unwrap();
    assert_eq!(waiting.state, TaskState::Waiting);
    store
        .delete_checked(1, &waiting.id, TaskDeleteOpts::default())
        .unwrap();

    let term = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "TERM".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1003,
        })
        .unwrap();
    store
        .set_state(1, &term.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(1, &term.id, TaskState::Succeeded, 3000)
        .unwrap();
    store
        .delete_checked(1, &term.id, TaskDeleteOpts::default())
        .unwrap();

    assert!(store.get(1, &ready.id).unwrap().is_none());
    assert!(store.get(1, &waiting.id).unwrap().is_none());
    assert!(store.get(1, &term.id).unwrap().is_none());
}

#[test]
fn plan_sweep_drains_entangled_waiting_reduce_graph() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let y = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "Y".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    assert_eq!(y.state, TaskState::Ready);
    let x = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "X".into(),
            command: reduce_cmd(vec![y.id.clone()]),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    assert_eq!(
        x.state,
        TaskState::Waiting,
        "Y 가 terminal 이 아니라 X 는 영원히 Waiting — 방치된 Reduce 재현"
    );

    let filter = TaskPurgeFilter {
        states: None,
        older_than_ms: Some(1000),
        now_ms: 50_000,
    };
    let plan = store.plan_sweep(1, &filter, &Default::default()).unwrap();
    assert!(plan.retained.is_empty(), "retained: {:?}", plan.retained);
    assert!(plan.deleted.contains(&x.id));
    assert!(plan.deleted.contains(&y.id));

    store.apply_sweep_plan(1, &plan).unwrap();
    assert!(store.get(1, &x.id).unwrap().is_none());
    assert!(store.get(1, &y.id).unwrap().is_none());
}

#[test]
fn plan_sweep_retains_task_referenced_from_outside_candidate_set() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let a = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "A".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    // B 는 A 에 의존하지만 최근에 생성됨(older_than_ms 필터에 안 걸림) → 후보
    // 집합 밖에서 A 를 참조하는 상황을 만든다.
    let _b = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "B".into(),
            command: run_cmd(),
            depends_on: vec![a.id.clone()],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 49_500,
        })
        .unwrap();

    let filter = TaskPurgeFilter {
        states: None,
        older_than_ms: Some(10_000),
        now_ms: 50_000,
    };
    let plan = store.plan_sweep(1, &filter, &Default::default()).unwrap();
    assert_eq!(plan.deleted, Vec::<TaskId>::new());
    assert_eq!(plan.retained, vec![a.id.clone()]);

    store.apply_sweep_plan(1, &plan).unwrap();
    assert!(store.get(1, &a.id).unwrap().is_some());
}

#[test]
fn plan_sweep_filters_by_state_name() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let ready = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "READY".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let term = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "TERM".into(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1001,
        })
        .unwrap();
    store
        .set_state(1, &term.id, TaskState::Running, 2000)
        .unwrap();
    store
        .set_state(1, &term.id, TaskState::Succeeded, 3000)
        .unwrap();

    let filter = TaskPurgeFilter {
        states: Some(vec!["succeeded".to_string()]),
        older_than_ms: None,
        now_ms: 50_000,
    };
    let plan = store.plan_sweep(1, &filter, &Default::default()).unwrap();
    assert_eq!(plan.deleted, vec![term.id.clone()]);
    assert!(!plan.deleted.contains(&ready.id));
}

fn workflow_task(id: &str, depends_on: &[&str], created_at: u64) -> Task {
    Task {
        id: id.to_string(),
        workspace_id: 1,
        name: id.to_string(),
        command: run_cmd(),
        depends_on: depends_on.iter().map(|s| s.to_string()).collect(),
        state: TaskState::Waiting,
        created_at,
        started_at: None,
        finished_at: None,
        result: None,
        on_failure: OnFailure::Abort,
        metadata: serde_json::Value::Null,
        reserved_for_fallback: false,
        created_by_surface: None,
        contract: None,
        typed_result: None,
        graph_id: None,
        input_snapshot: None,
        accepted: None,
        report_token: None,
        attempt: None,
        route: None,
        skip: None,
    }
}

fn two_disconnected_pairs() -> Vec<Task> {
    vec![
        workflow_task("t-a", &[], 1000),
        workflow_task("t-b", &["t-a"], 1001),
        workflow_task("t-c", &[], 1002),
        workflow_task("t-d", &["t-c"], 1003),
    ]
}

#[test]
fn groups_disconnected_graphs_into_separate_workflows() {
    let workflows = group_tasks_into_workflows(&two_disconnected_pairs());
    assert_eq!(workflows.len(), 2);
    assert!(workflows.iter().all(|d| d.task_count == 2));
    assert!(workflows.iter().all(|d| d.kind == "connected"));
    assert!(workflows.iter().all(|d| !d.has_cycle));
    let ids: Vec<&str> = workflows.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, vec!["c:t-a", "c:t-c"]);
    assert_eq!(workflows[0].root_task_ids, vec!["t-a".to_string()]);
    assert_eq!(workflows[1].root_task_ids, vec!["t-c".to_string()]);
}

/// fallback 은 main 이 참조하지만 흐름은 main 에서 fallback 으로 간다(`task_graph` 의 fallback
/// 간선 방향). 그래프의 시작점은 main 이다.
#[test]
fn a_task_with_a_fallback_stays_a_workflow_root() {
    let mut main = workflow_task("main", &[], 1000);
    main.on_failure = OnFailure::Fallback {
        task: Some("fb".to_string()),
        inline: None,
    };
    let tasks = vec![
        main,
        workflow_task("fb", &[], 1001),
        workflow_task("use", &["main"], 1002),
    ];
    let workflows = group_tasks_into_workflows(&tasks);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].root_task_ids, vec!["main".to_string()]);
}

fn failed_with(id: &str, fallback: Option<&str>, at: u64) -> Task {
    let mut t = workflow_task(id, &[], at);
    t.state = TaskState::Failed {
        error: "boom".into(),
    };
    if let Some(fb) = fallback {
        t.on_failure = OnFailure::Fallback {
            task: Some(fb.to_string()),
            inline: None,
        };
    }
    t
}

fn with_state(mut t: Task, state: TaskState) -> Task {
    t.state = state;
    t
}

/// 자기 실패에 쓸 fallback 을 둔 v1 task 는 선행이 실패하면 건너뛰지 않고 대기에 남는다.
/// 이 대기는 더 진행되지 않으므로 rollup 은 진행 상태로 두지 않는다.
#[test]
fn a_waiting_task_its_failed_upstream_blocks_does_not_keep_the_workflow_running() {
    let mut stuck = workflow_task("use", &["main"], 1002);
    stuck.on_failure = OnFailure::Fallback {
        task: Some("use_fb".into()),
        inline: None,
    };
    let in_g = |mut ts: Vec<Task>| {
        for t in &mut ts {
            t.metadata = serde_json::json!({"workflow": "g"});
        }
        ts
    };
    let tasks = in_g(vec![
        failed_with("main", None, 1000),
        with_state(workflow_task("other", &[], 1001), TaskState::Succeeded),
        stuck.clone(),
    ]);
    let d = &group_tasks_into_workflows(&tasks)[0];
    assert_eq!((d.state_counts.waiting, d.state_counts.blocked), (1, 1));
    assert_eq!(d.rollup_state, "partially_failed");

    let d = &group_tasks_into_workflows(&[failed_with("main", None, 1000), stuck.clone()])[0];
    assert_eq!(d.rollup_state, "failed");

    // 선행이 아직 끝나지 않은 대기는 막힌 것이 아니다.
    let mut pending = in_g(vec![
        failed_with("x", None, 999),
        with_state(workflow_task("main", &[], 1000), TaskState::Running),
        stuck.clone(),
    ]);
    let d = &group_tasks_into_workflows(&pending)[0];
    assert_eq!(d.state_counts.blocked, 0);
    assert_eq!(d.rollup_state, "running");
    pending[1].state = TaskState::Succeeded;
    let d = &group_tasks_into_workflows(&pending)[0];
    assert_eq!(d.state_counts.blocked, 0);
    assert_eq!(d.rollup_state, "waiting");

    // 실패 없이 막힌 대기(선행 취소)는 이전처럼 대기로 보인다.
    let tasks = vec![
        with_state(workflow_task("main", &[], 1000), TaskState::Cancelled),
        stuck,
    ];
    let d = &group_tasks_into_workflows(&tasks)[0];
    assert_eq!(d.state_counts.blocked, 1);
    assert_eq!(d.rollup_state, "waiting");
}

/// 부분 오류는 끝까지 성공한 갈래가 있을 때만이다. 앞단만 성공한 단일 사슬은 실패다.
/// fallback 이 대신 성공한 끝은 성공한 끝으로 세고, 건너뛴 fallback 은 끝이 아니다.
#[test]
fn only_a_branch_that_succeeded_to_its_end_makes_the_workflow_partially_failed() {
    let ok = TaskState::Succeeded;
    let skip = TaskState::Skipped;

    // a 성공 → b 실패 → c 건너뜀: 끝 c 가 성공하지 않았다.
    let chain = vec![
        with_state(workflow_task("a", &[], 1000), ok.clone()),
        with_state(
            failed_with("b", None, 1001),
            TaskState::Failed { error: "x".into() },
        ),
        with_state(workflow_task("c", &["b"], 1002), skip.clone()),
    ];
    let mut chain = chain;
    chain[1].depends_on = vec!["a".into()];
    let d = &group_tasks_into_workflows(&chain)[0];
    assert_eq!(d.state_counts.succeeded_ends, 0);
    assert_eq!(d.rollup_state, "failed");

    // 두 갈래 중 하나가 끝까지 성공했다.
    let mut b = failed_with("b", None, 1001);
    b.depends_on = vec!["a".into()];
    let two = vec![
        with_state(workflow_task("a", &[], 1000), ok.clone()),
        b.clone(),
        with_state(workflow_task("c", &["b"], 1002), skip.clone()),
        with_state(workflow_task("x", &["a"], 1003), ok.clone()),
        with_state(workflow_task("y", &["x"], 1004), ok.clone()),
    ];
    let d = &group_tasks_into_workflows(&two)[0];
    assert_eq!(d.state_counts.succeeded_ends, 1);
    assert_eq!(d.rollup_state, "partially_failed");

    // 끝 m 이 실패했지만 fallback 이 대신 성공했다. 다른 갈래의 끝 c 는 실패로 건너뛰었다.
    let mut m = failed_with("m", Some("fb"), 1001);
    m.depends_on = vec!["a".into()];
    let recovered_end = vec![
        with_state(workflow_task("a", &[], 1000), ok.clone()),
        m,
        with_state(workflow_task("fb", &[], 1002), ok.clone()),
        b.clone(),
        with_state(workflow_task("c", &["b"], 1003), skip.clone()),
    ];
    let d = &group_tasks_into_workflows(&recovered_end)[0];
    assert_eq!(d.state_counts.succeeded_ends, 1);
    assert_eq!(d.rollup_state, "partially_failed");

    // 끝 m 이 성공해 fallback 은 건너뛰었다. 건너뛴 fallback 은 끝이 아니다.
    let mut m = with_state(workflow_task("m", &["a"], 1001), ok);
    m.on_failure = OnFailure::Fallback {
        task: Some("fb".into()),
        inline: None,
    };
    let fallback_skipped = vec![
        with_state(workflow_task("a", &[], 1000), TaskState::Succeeded),
        m,
        with_state(workflow_task("fb", &[], 1002), skip.clone()),
        b,
        with_state(workflow_task("c", &["b"], 1003), skip),
    ];
    let d = &group_tasks_into_workflows(&fallback_skipped)[0];
    assert_eq!(d.state_counts.succeeded_ends, 1);
    assert_eq!(d.rollup_state, "partially_failed");
}

/// fallback 이 대신 성공한 실패는 workflow 를 실패로 만들지 않는다. fallback 도 실패하면 그 fallback 의
/// fallback 을 따라가고, 끝내 성공하지 못하면 실패다.
#[test]
fn a_failure_its_fallback_recovered_does_not_fail_the_workflow() {
    let ok = TaskState::Succeeded;
    let recovered = vec![
        failed_with("main", Some("fb"), 1000),
        with_state(workflow_task("fb", &[], 1001), ok.clone()),
        with_state(workflow_task("use", &["main"], 1002), ok.clone()),
    ];
    let d = &group_tasks_into_workflows(&recovered)[0];
    assert_eq!((d.state_counts.failed, d.state_counts.recovered), (1, 1));
    assert_eq!(d.rollup_state, "succeeded");

    let chained = vec![
        failed_with("main", Some("fb1"), 1000),
        failed_with("fb1", Some("fb2"), 1001),
        with_state(workflow_task("fb2", &[], 1002), ok.clone()),
    ];
    let d = &group_tasks_into_workflows(&chained)[0];
    assert_eq!((d.state_counts.failed, d.state_counts.recovered), (2, 2));
    assert_eq!(d.rollup_state, "succeeded");

    let unrecovered = vec![
        failed_with("main", Some("fb"), 1000),
        failed_with("fb", None, 1001),
    ];
    let d = &group_tasks_into_workflows(&unrecovered)[0];
    assert_eq!((d.state_counts.failed, d.state_counts.recovered), (2, 0));
    assert_eq!(d.rollup_state, "failed");

    // 서로를 fallback 으로 가리키는 순환은 끝나야 하고 실패로 남는다.
    let cyclic = vec![
        failed_with("x", Some("y"), 1000),
        failed_with("y", Some("x"), 1001),
    ];
    let d = &group_tasks_into_workflows(&cyclic)[0];
    assert_eq!(d.state_counts.recovered, 0);
    assert_eq!(d.rollup_state, "failed");

    // inline fallback 은 실패 뒤 만든 task 가 fallback_of 로 main 을 가리킨다.
    let mut main = failed_with("main", None, 1000);
    main.on_failure = OnFailure::Fallback {
        task: None,
        inline: Some(Box::new(InlineFallbackSpec {
            name: "fb".into(),
            command: run_cmd(),
            depends_on_override: None,
            on_failure: OnFailure::Abort,
            metadata: serde_json::json!({}),
        })),
    };
    let mut fb = with_state(workflow_task("fb", &[], 1001), ok);
    fb.metadata = serde_json::json!({"fallback_of": "main"});
    let d = &group_tasks_into_workflows(&[main, fb])[0];
    assert_eq!(d.state_counts.recovered, 1);
    assert_eq!(d.rollup_state, "succeeded");
}

/// 실패 뒤 만든 inline fallback 은 `metadata.fallback_of` 로 main 을 가리킨다. 이것도 시작점이 아니다.
#[test]
fn a_materialized_inline_fallback_is_not_a_workflow_root() {
    let mut fb = workflow_task("fb", &[], 1001);
    fb.metadata = serde_json::json!({"fallback_of": "main"});
    let tasks = vec![workflow_task("main", &[], 1000), fb];
    let workflows = group_tasks_into_workflows(&tasks);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].root_task_ids, vec!["main".to_string()]);
}

#[test]
fn workflow_id_is_deterministic_across_calls() {
    let tasks = two_disconnected_pairs();
    let a: Vec<String> = group_tasks_into_workflows(&tasks)
        .into_iter()
        .map(|d| d.id)
        .collect();
    let b: Vec<String> = group_tasks_into_workflows(&tasks)
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(a, b);

    let mut reversed = tasks.clone();
    reversed.reverse();
    let c: Vec<String> = group_tasks_into_workflows(&reversed)
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(a, c);
}

#[test]
fn explicit_metadata_workflow_overrides_connectivity() {
    let mut x = workflow_task("t-x", &[], 1000);
    x.metadata = serde_json::json!({ "workflow": "build" });
    let mut y = workflow_task("t-y", &[], 1001);
    y.metadata = serde_json::json!({ "workflow": "build" });

    let workflows = group_tasks_into_workflows(&[x, y]);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].kind, "keyed");
    assert_eq!(workflows[0].id, "m:build");
    assert_eq!(workflows[0].name, "build");
    assert_eq!(workflows[0].task_count, 2);
}

#[test]
fn explicit_workflow_name_overrides_group_key() {
    let mut x = workflow_task("t-x", &[], 1000);
    x.metadata = serde_json::json!({ "workflow": "build", "workflow_name": "Release build" });
    let workflows = group_tasks_into_workflows(&[x]);
    assert_eq!(workflows[0].name, "Release build");
}

/// 이름을 workflow 로 바꾼 뒤 옛 키 `metadata.dag`·`dag_name` 은 그룹을 만들지 않는다.
/// 옛 키만 가진 task 는 연결성 그룹(`c:`)으로 묶이고 이름도 root task 이름이다.
#[test]
fn old_metadata_dag_keys_no_longer_group() {
    let mut x = workflow_task("t-x", &[], 1000);
    x.metadata = serde_json::json!({ "dag": "build", "dag_name": "Release build" });
    let workflows = group_tasks_into_workflows(&[x]);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].kind, "connected");
    assert_eq!(workflows[0].id, "c:t-x");
    assert_eq!(workflows[0].name, "t-x");
}

fn run_task(id: &str, deps: &[&str], at: u64, run: &str, job: &str) -> Task {
    let mut t = workflow_task(id, deps, at);
    t.metadata = serde_json::json!({ "workflow_run": run, "workflow_job": job });
    t
}

/// 실행에 속한 task 는 실행 하나로만 보인다. 실행 안에서 이어지지 않은 job 둘도 한 원소이고,
/// 실행 task 가 `metadata.workflow` 를 가져도 keyed 그룹에 들어가지 않는다.
#[test]
fn a_run_is_one_element_and_its_tasks_leave_the_keyed_and_connected_groups() {
    let mut keyed_in_run = run_task("t-r3", &[], 1002, "w-1", "b");
    keyed_in_run.metadata["workflow"] = serde_json::json!("build");
    let mut keyed = workflow_task("t-k", &[], 1003);
    keyed.metadata = serde_json::json!({ "workflow": "build" });
    let tasks = vec![
        run_task("t-r1", &[], 1000, "w-1", "a"),
        run_task("t-r2", &["t-r1"], 1001, "w-1", "a"),
        keyed_in_run,
        keyed,
        workflow_task("t-p1", &[], 1004),
        workflow_task("t-p2", &["t-p1"], 1005),
    ];

    let workflows = group_tasks_into_workflows(&tasks);
    let seen: Vec<(&str, &str, Vec<&str>)> = workflows
        .iter()
        .map(|w| {
            (
                w.id.as_str(),
                w.kind,
                w.task_ids.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("c:t-p1", "connected", vec!["t-p1", "t-p2"]),
            ("m:build", "keyed", vec!["t-k"]),
            ("w:w-1", "run", vec!["t-r1", "t-r2", "t-r3"]),
        ]
    );
    let listed: usize = workflows.iter().map(|w| w.task_count).sum();
    assert_eq!(listed, tasks.len(), "each task is listed exactly once");
}

/// 실행 둘은 원소 둘이고, 실행이 다른 workspace 에 같은 id 로 있어도 섞이지 않는다.
#[test]
fn runs_are_split_by_run_id_and_workspace() {
    let mut other_ws = run_task("t-o", &[], 1002, "w-1", "a");
    other_ws.workspace_id = 2;
    let tasks = vec![
        run_task("t-a", &[], 1000, "w-1", "a"),
        run_task("t-b", &[], 1001, "w-2", "a"),
        other_ws,
    ];
    let seen: Vec<(u32, String)> = group_tasks_into_workflows(&tasks)
        .into_iter()
        .map(|w| (w.workspace_id, w.id))
        .collect();
    assert_eq!(
        seen,
        vec![
            (1, "w:w-1".to_string()),
            (1, "w:w-2".to_string()),
            (2, "w:w-1".to_string()),
        ]
    );
}

/// 실행 이름은 `metadata.workflow_name` > 받은 실행 이름 > 실행 id 순이다.
#[test]
fn a_run_takes_its_name_from_the_record_name_it_is_given() {
    let tasks = vec![run_task("t-a", &[], 1000, "w-1", "a")];
    assert_eq!(group_tasks_into_workflows(&tasks)[0].name, "w-1");

    let named = |ws: u32, run: &str| (ws == 1 && run == "w-1").then(|| "nightly".to_string());
    assert_eq!(
        group_tasks_into_workflows_named(&tasks, &named)[0].name,
        "nightly"
    );

    let mut labelled = tasks.clone();
    labelled[0].metadata["workflow_name"] = serde_json::json!("Release");
    assert_eq!(
        group_tasks_into_workflows_named(&labelled, &named)[0].name,
        "Release"
    );
}

#[test]
fn derived_workflow_name_falls_back_to_root_task_name() {
    let workflows = group_tasks_into_workflows(&two_disconnected_pairs());
    assert_eq!(workflows[0].name, "t-a");
}

#[test]
fn reduce_fallback_and_fallback_of_edges_join_one_workflow() {
    let p = workflow_task("t-p", &[], 1000);
    let mut r = workflow_task("t-r", &[], 1001);
    r.command = reduce_cmd(vec!["t-p".to_string()]);

    let mut m = workflow_task("t-m", &[], 1002);
    m.on_failure = OnFailure::Fallback {
        task: Some("t-f".to_string()),
        inline: None,
    };
    let f = workflow_task("t-f", &[], 1003);

    let m2 = workflow_task("t-m2", &[], 1004);
    let mut i = workflow_task("t-i", &[], 1005);
    i.metadata = serde_json::json!({ "fallback_of": "t-m2" });

    let workflows = group_tasks_into_workflows(&[p, r, m, f, m2, i]);
    assert_eq!(workflows.len(), 3);
    let by_id: std::collections::HashMap<&str, &WorkflowSummary> =
        workflows.iter().map(|d| (d.id.as_str(), d)).collect();
    assert_eq!(by_id["c:t-p"].task_ids, vec!["t-p", "t-r"]);
    assert_eq!(by_id["c:t-m"].task_ids, vec!["t-m", "t-f"]);
    assert_eq!(by_id["c:t-m2"].task_ids, vec!["t-m2", "t-i"]);
}

#[test]
fn rollup_state_precedence_progress_over_failure_over_terminal() {
    let states = |ss: &[TaskState]| -> &'static str {
        let tasks: Vec<Task> = ss
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut t = workflow_task(&format!("t-{i}"), &[], 1000 + i as u64);
                t.state = s.clone();
                t.metadata = serde_json::json!({ "workflow": "g" });
                t
            })
            .collect();
        let workflows = group_tasks_into_workflows(&tasks);
        assert_eq!(workflows.len(), 1);
        workflows[0].rollup_state
    };
    let failed = || TaskState::Failed {
        error: "x".to_string(),
    };

    assert_eq!(
        states(&[TaskState::Running, failed(), TaskState::Ready]),
        "running"
    );
    // 실패가 있어도 진행할 수 있는 task 가 있으면 진행 상태다.
    assert_eq!(states(&[failed(), TaskState::Ready]), "ready");
    assert_eq!(states(&[failed(), TaskState::Waiting]), "waiting");
    // unknown 은 사람이 개입해야 진행되므로 진행할 수 있는 것으로 보지 않는다.
    assert_eq!(
        states(&[failed(), TaskState::Unknown { reason: None }]),
        "failed"
    );
    assert_eq!(
        states(&[TaskState::Succeeded, TaskState::Unknown { reason: None }]),
        "waiting"
    );
    // 더 진행할 수 없으면 성공이 섞였는지로 부분 오류와 실패를 가른다.
    assert_eq!(
        states(&[failed(), TaskState::Succeeded, TaskState::Skipped]),
        "partially_failed"
    );
    assert_eq!(states(&[failed(), failed(), TaskState::Skipped]), "failed");
    assert_eq!(states(&[failed(), TaskState::Cancelled]), "failed");
    assert_eq!(
        states(&[TaskState::Succeeded, TaskState::Succeeded]),
        "succeeded"
    );
    assert_eq!(
        states(&[TaskState::Succeeded, TaskState::Cancelled]),
        "skipped"
    );
    assert_eq!(states(&[TaskState::Skipped]), "skipped");
    assert_eq!(states(&[TaskState::Waiting, TaskState::Ready]), "ready");
    assert_eq!(
        states(&[TaskState::Waiting, TaskState::Unknown { reason: None }]),
        "waiting"
    );

    let tasks: Vec<Task> = [TaskState::Running, TaskState::Running, TaskState::Waiting]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut t = workflow_task(&format!("t-{i}"), &[], 1000 + i as u64);
            t.state = s.clone();
            t.metadata = serde_json::json!({ "workflow": "g" });
            t
        })
        .collect();
    let workflows = group_tasks_into_workflows(&tasks);
    assert_eq!(workflows[0].state_counts.running, 2);
    assert_eq!(workflows[0].state_counts.waiting, 1);
    assert_eq!(workflows[0].state_counts.succeeded, 0);
}

#[test]
fn workflow_timestamps_span_the_group() {
    let mut a = workflow_task("t-a", &[], 1000);
    a.started_at = Some(1500);
    a.finished_at = Some(2000);
    let b = workflow_task("t-b", &["t-a"], 1200);

    let workflows = group_tasks_into_workflows(&[a, b]);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].created_at, 1000);
    assert_eq!(workflows[0].updated_at, 2000);
}

#[test]
fn workflows_do_not_span_workspaces() {
    let mut a = workflow_task("t-a", &[], 1000);
    a.metadata = serde_json::json!({ "workflow": "shared" });
    let mut b = workflow_task("t-b", &[], 1001);
    b.workspace_id = 2;
    b.metadata = serde_json::json!({ "workflow": "shared" });

    let workflows = group_tasks_into_workflows(&[a, b]);
    assert_eq!(workflows.len(), 2);
    assert_eq!(workflows[0].workspace_id, 1);
    assert_eq!(workflows[1].workspace_id, 2);
    assert_eq!(workflows[0].id, workflows[1].id);
}

#[test]
fn has_cycle_is_scoped_to_the_group() {
    let a = workflow_task("t-a", &["t-b"], 1000);
    let b = workflow_task("t-b", &["t-a"], 1001);
    let c = workflow_task("t-c", &[], 1002);

    let workflows = group_tasks_into_workflows(&[a, b, c]);
    assert_eq!(workflows.len(), 2);
    let by_id: std::collections::HashMap<&str, &WorkflowSummary> =
        workflows.iter().map(|d| (d.id.as_str(), d)).collect();
    assert!(by_id["c:t-a"].has_cycle);
    assert!(!by_id["c:t-c"].has_cycle);
    assert!(by_id["c:t-a"].root_task_ids.is_empty());
}

#[test]
fn explicit_group_with_outside_dependency_is_not_a_cycle() {
    // explicit 그룹 밖의 task 를 depends_on 하면 부분집합 검출에서
    // `UnknownDependency` 가 나오는데, 그건 사이클이 아니다.
    let outside = workflow_task("t-out", &[], 1000);
    let mut inside = workflow_task("t-in", &["t-out"], 1001);
    inside.metadata = serde_json::json!({ "workflow": "g" });

    let workflows = group_tasks_into_workflows(&[outside, inside]);
    let g = workflows
        .iter()
        .find(|d| d.id == "m:g")
        .expect("explicit group");
    assert!(!g.has_cycle);
    assert_eq!(g.task_count, 1);
}

#[test]
fn list_reports_error_on_corrupt_task_entry() {
    let (_td, mut mem, seq) = fresh_store();
    {
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        store
            .create(TaskCreateOpts {
                created_by_surface: None,
                workspace_id: 1,
                name: "a".to_string(),
                command: run_cmd(),
                depends_on: vec![],
                on_failure: OnFailure::Abort,
                metadata: serde_json::Value::Null,
                now_ms: 0,
            })
            .expect("create");
    }
    mem.put(
        "_host",
        &tasty_memory::Scope::Workspace(1),
        &format!("{TASK_KEY_PREFIX}corrupt"),
        &tasty_memory::MemoryValue::Json(serde_json::json!({ "not": "a task" })),
        &tasty_memory::PutOpts::default(),
    )
    .expect("put");

    let store = TaskStore::new(&mut mem, "_host", &seq);
    assert!(
        store.list(1).is_err(),
        "손상된 엔트리가 빈 목록으로 흡수되면 러너가 실패를 관측할 수 없다"
    );
}

/// revision 은 레코드를 쓸 때마다 커지고, 없는 task 는 `None` 이다.
#[test]
fn revision_grows_with_each_write_of_the_record() {
    let (_td, mut mem, seq) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let t = store
        .create(TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: "a".to_string(),
            command: run_cmd(),
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            now_ms: 1000,
        })
        .unwrap();
    let created = store.revision(1, &t.id).unwrap().expect("revision");
    store.set_state(1, &t.id, TaskState::Running, 1100).unwrap();
    let running = store.revision(1, &t.id).unwrap().expect("revision");
    assert!(running > created, "{created} -> {running}");
    assert_eq!(store.revision(1, &"missing".to_string()).unwrap(), None);
}

/// 재시작 뒤 순번이 0 부터 다시 시작하고 시계가 같은 ms 로 돌아와도 저장된 task 를 덮어쓰지 않는다.
#[test]
fn a_restarted_sequence_does_not_reuse_a_stored_task_id() {
    let (_td, mut mem, seq) = fresh_store();
    let opts = |name: &str| TaskCreateOpts {
        created_by_surface: None,
        workspace_id: 1,
        name: name.to_string(),
        command: run_cmd(),
        depends_on: vec![],
        on_failure: OnFailure::Abort,
        metadata: serde_json::Value::Null,
        now_ms: 1000,
    };
    let first = TaskStore::new(&mut mem, "_host", &seq)
        .create(opts("before"))
        .unwrap();
    let restarted = AtomicU64::new(0);
    let mut store = TaskStore::new(&mut mem, "_host", &restarted);
    let second = store.create(opts("after")).unwrap();
    assert_ne!(second.id, first.id);
    assert_eq!(
        store.get(1, &first.id).unwrap().expect("kept").name,
        "before"
    );
    assert_eq!(store.list(1).unwrap().len(), 2);
}
