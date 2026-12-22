//! 풀 요소의 소유 이전. 성공한 task 의 요소는 정의의 연결대로 그것을 받는 task 하나로 옮기고, 받는 task 가
//! 없는 요소는 task 가 끝날 때 풀로 돌려준다. 끝난 task 에 요소가 이어진 채 남으면 주기 점검이 돌려준다.

use serde_json::json;
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::task::contract::TaskContract;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::elements::Claim;
use super::tests::fresh_ctx;
use super::{HostExecutor, RunnerContext, handle_key, now_ms};
use crate::pool::Owner;
use crate::pool::fixture::{define_slots, holders, outsider_takes, receives, wants};

/// 저장된 Ready task. `shape` 로 요소 입력을 정한다.
pub(super) fn stored(
    ctx: &RunnerContext,
    name: &str,
    shape: impl FnOnce(&mut Option<TaskContract>),
) -> Task {
    let seq = ctx.agent_seq.clone();
    let mut contract = None;
    shape(&mut contract);
    ctx.with_store(|mem| {
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 1,
            name: name.into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                workspace_id: 1,
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: json!({}),
            now_ms: 1000,
        };
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .create_typed(opts, contract.expect("a contract"))
            .unwrap()
    })
}

/// task 가 `state` 로 `finished_at` 에 끝났다고 저장한다.
pub(super) fn finish(ctx: &RunnerContext, task: &Task, state: TaskState, finished_at: u64) {
    let seq = ctx.agent_seq.clone();
    let mut ended = task.clone();
    ended.state = state;
    ended.finished_at = Some(finished_at);
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .put(&ended)
            .unwrap()
    });
}

/// `wt` 풀의 요소 하나를 받는 `build` 와, 그 요소를 이어받는 `clean`. 앞 task 에는 넘긴다는 표기가 없다.
pub(super) fn build_and_clean(ctx: &RunnerContext) -> (Task, Task) {
    let build = stored(ctx, "build", |task| wants(task, "tree", "wt"));
    let from = build.id.clone();
    let clean = stored(ctx, "clean", |task| receives(task, "dir", &from, "tree"));
    (build, clean)
}

fn connected(ctx: &RunnerContext) -> usize {
    ctx.pools.held_by_tasks(None).len()
}

#[test]
fn an_element_moves_to_the_task_that_receives_it_and_returns_when_that_task_ends() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());

    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));
    // 앞 task 가 끝나기 전에는 받는 task 가 기다린다.
    assert_eq!(exec.claim(&clean), Ok(Claim::Pending));

    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&clean.id),
        "the element moves to the receiver without going back to the pool"
    );
    let held = ctx.pools.held_by_tasks(Some((1, &clean.id)));
    assert_eq!(
        held[0].slot, "dir",
        "it is connected to the receiving field"
    );
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_none());
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(connected(&ctx), 1, "one connection while the receiver runs");

    finish(&ctx, &clean, TaskState::Succeeded, now_ms());
    exec.release_resources(&clean.id);
    assert_eq!(connected(&ctx), 0);
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_some());
}

#[test]
fn the_receiver_pulls_the_element_when_it_is_dispatched_before_the_sender_is_settled() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));

    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
    // 뒤늦은 앞 task 의 정리는 넘어간 요소를 건드리지 않는다.
    exec.release_resources(&build.id);
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}

#[test]
fn an_element_nobody_receives_goes_back_to_the_pool_when_its_task_ends() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let plain = stored(&ctx, "plain", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());

    assert_eq!(exec.claim(&plain), Ok(Claim::Ready));
    assert_eq!(connected(&ctx), 1);
    finish(&ctx, &plain, TaskState::Succeeded, now_ms());
    exec.release_resources(&plain.id);
    assert_eq!(connected(&ctx), 0, "no task receives it, so it is returned");
}

#[test]
fn an_element_whose_only_receiver_already_ended_goes_back_to_the_pool() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));

    // 받는 task 가 건너뛰어져 먼저 끝났다. 끝나지 않은 받는 task 가 없으므로 회수한다.
    finish(&ctx, &clean, TaskState::Skipped, now_ms());
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(connected(&ctx), 0);
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_some());
}

#[test]
fn an_element_two_unfinished_tasks_receive_goes_back_to_the_pool() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, _clean) = build_and_clean(&ctx);
    // 제출 검사를 거치지 않고 저장된 두 번째 받는 task.
    let from = build.id.clone();
    stored(&ctx, "lint", |task| receives(task, "dir", &from, "tree"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));

    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(connected(&ctx), 0, "it is connected to neither receiver");
}

#[test]
fn a_failed_task_hands_nothing_on_and_its_receiver_fails() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));

    let failed = TaskState::Failed {
        error: "exit 1".into(),
    };
    finish(&ctx, &build, failed, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(connected(&ctx), 0, "a failed task's element is returned");
    let reason = exec.claim(&clean).expect_err("nothing was handed on");
    assert!(reason.contains("passed no pool element"), "{reason}");
}

#[test]
fn a_task_that_goes_back_to_ready_keeps_its_element_for_the_next_attempt() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let plain = stored(&ctx, "plain", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&plain), Ok(Claim::Ready));
    let first = ctx.pools.held_by_tasks(Some((1, &plain.id)));

    // 자동 재시도는 task 를 끝내지 않고 Ready 로 돌린다. 그 회차의 정리는 요소를 놓지 않는다.
    exec.release_resources(&plain.id);
    assert_eq!(ctx.pools.held_by_tasks(Some((1, &plain.id))), first);
    assert_eq!(exec.claim(&plain), Ok(Claim::Ready));
    assert_eq!(ctx.pools.held_by_tasks(Some((1, &plain.id))), first);
}

#[test]
fn the_sweep_returns_an_element_still_connected_to_a_task_that_ended_a_while_ago() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 3);
    let ended = stored(&ctx, "ended", |task| wants(task, "tree", "wt"));
    let recent = stored(&ctx, "recent", |task| wants(task, "tree", "wt"));
    let watched = stored(&ctx, "watched", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    for task in [&ended, &recent, &watched] {
        assert_eq!(exec.claim(task), Ok(Claim::Ready));
    }
    let long_ago = now_ms() - 60_000;
    finish(&ctx, &ended, TaskState::Cancelled, long_ago);
    finish(&ctx, &recent, TaskState::Cancelled, now_ms());
    // 프로세스가 끝난 것을 아직 확인하지 못한 task 다(handle 이 남았다).
    finish(&ctx, &watched, TaskState::Cancelled, long_ago);
    let key = handle_key(&watched.id);
    ctx.with_store(|mem| {
        let handle = MemoryValue::Json(json!({"kind": "shell_process", "data": {"pid": 1}}));
        mem.put(
            HOST_OWNER,
            &Scope::Workspace(1),
            &key,
            &handle,
            &PutOpts::default(),
        )
        .unwrap();
    });
    assert_eq!(connected(&ctx), 3);

    exec.sweep_elements();
    let mut left = holders(&ctx.pools, "wt");
    left.sort();
    let mut expected = vec![recent.id.clone(), watched.id.clone()];
    expected.sort();
    assert_eq!(
        left, expected,
        "only the long-ended task without a handle is swept"
    );
}

#[test]
fn an_attempt_that_never_started_returns_what_it_took_and_keeps_what_it_was_handed() {
    use super::dispatch::DispatchFailure;
    use tasty_agent::runner::DispatchOutcome;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    define_slots(&ctx.pools, td.path(), "gpu", 1);
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let from = build.id.clone();
    // 앞 task 의 요소를 넘겨받고, 다른 풀에서 하나를 새로 받는 task.
    let clean = stored(&ctx, "clean", |task| {
        receives(task, "dir", &from, "tree");
        wants(task, "card", "gpu");
    });
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "gpu"), std::slice::from_ref(&clean.id));

    // 회차를 시작하지 못하고 Ready 로 남는다.
    let outcome = exec.settle_dispatch(&clean, Err(DispatchFailure::NothingRan("expired".into())));
    assert!(matches!(outcome, DispatchOutcome::Deferred));
    assert!(ctx.pools.wait_settled(std::time::Duration::from_secs(30)));
    assert!(
        holders(&ctx.pools, "gpu").is_empty(),
        "the element taken for this attempt is back in the pool"
    );
    assert!(outsider_takes(&ctx.pools, "gpu", 7).is_some());
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&clean.id),
        "the handed-over element stays with the task"
    );
    // 다음 시도는 새로 받아야 하는 것만 다시 본다.
    assert_eq!(
        exec.claim(&clean),
        Ok(Claim::Unavailable(super::elements::Short::Pool(
            "gpu".into()
        )))
    );
}

#[test]
fn a_receiver_is_held_back_not_failed_while_the_saved_assignments_cannot_be_read() {
    use tasty_utils::local_path::LocalPathExt as _;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());

    // 다시 뜬 호스트가 배정 표를 읽지 못한다. 앞 task 의 요소가 없는 것이 아니라 모르는 것이다.
    let file = td.path().join_local(".assignments.json");
    let saved = std::fs::read_to_string(&file).expect("the saved assignments");
    std::fs::write(&file, "{ not json").expect("a broken file");
    let mut restarted = ctx.clone();
    restarted.pools = crate::pool::PoolManager::new();
    restarted.pools.set_dir(td.path().to_path_buf());
    let mut exec = HostExecutor::new(restarted.clone());
    assert_eq!(
        exec.claim(&clean),
        Ok(Claim::Unavailable(super::elements::Short::Store))
    );

    // 파일을 되돌리면 넘겨받는다.
    std::fs::write(&file, saved).expect("the file repaired");
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(
        holders(&restarted.pools, "wt"),
        std::slice::from_ref(&clean.id)
    );
}

#[test]
fn an_element_stays_connected_while_handing_it_on_cannot_be_saved_and_moves_once_it_can() {
    use tasty_utils::local_path::LocalPathExt as _;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());

    // 배정 표 파일 자리에 폴더가 있어 새 표를 쓰지 못한다.
    let file = td.path().join_local(".assignments.json");
    std::fs::remove_file(&file).expect("the file removed");
    std::fs::create_dir(&file).expect("a folder in its place");
    exec.release_resources(&build.id);
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&build.id),
        "the element is not returned to the pool; its receiver still needs it"
    );
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_none());
    // 받는 task 는 실패하지 않고 미뤄진다.
    assert_eq!(
        exec.claim(&clean),
        Ok(Claim::Unavailable(super::elements::Short::Store))
    );
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));

    // 쓸 수 있게 되면 넘겨받는다.
    std::fs::remove_dir(&file).expect("the folder removed");
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}

/// 저장된 handle 을 뒤늦게 정리하는 길(`release_own_holdings`)도 넘기지 못해 이어 둔 요소를 돌려주지 않는다.
#[test]
fn the_cleanup_of_a_stored_handle_keeps_an_element_whose_handing_on_was_not_saved() {
    use tasty_utils::local_path::LocalPathExt as _;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());

    let file = td.path().join_local(".assignments.json");
    std::fs::remove_file(&file).expect("the file removed");
    std::fs::create_dir(&file).expect("a folder in its place");
    let (ops, id) = (super::PoolOps::new(ctx.pools.clone()), build.id.clone());
    let inside = ops.clone();
    ctx.with_store(move |mem| {
        super::holdings::release_own_holdings(mem, &inside, 1, &id).expect("the cleanup")
    });
    ops.apply();
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&build.id),
        "the element stays connected for its receiver"
    );
    // 주기 점검도 받는 task 가 있는 동안에는 풀로 돌려주지 않는다.
    tasty_agent::runner::TaskExecutor::maintain(&mut exec);
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));

    std::fs::remove_dir(&file).expect("the folder removed");
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}

/// 접수가 계획을 저장하는 동안에는 저장된 task 가 이미 보여도 요소가 아직 이어지지 않았다. 러너는 그 task 의
/// 요소를 스스로 받으려 들지 않고 미룬다. 접수가 끝나면 이어진 요소로 실행한다.
#[test]
fn a_task_does_not_take_its_own_element_while_a_submit_is_storing_a_plan_in_its_workspace() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 2);
    let build = stored(&ctx, "build", |task| wants(task, "tree", "wt"));
    let mut exec = HostExecutor::new(ctx.clone());
    let gate = ctx.pools.admission_gate(1);
    assert_eq!(exec.claim(&build), Ok(Claim::Pending));
    assert_eq!(connected(&ctx), 0, "it took nothing");
    // 접수가 확보해 둔 요소를 그 task 로 옮기고 끝났다.
    let admission = Owner::Admission { id: 4 };
    let stop = std::sync::Arc::new(crate::script_exec::ScriptStop::new());
    let secured = ctx
        .pools
        .acquire("wt", &admission, None, None, None, &stop)
        .expect("the element the submit secured");
    let to = Owner::task(1, &build.id, "tree");
    assert!(
        ctx.pools
            .try_transfer("wt", &secured.id, &admission, to)
            .is_done()
    );
    // 표지를 이어진 요소보다 먼저 본다. 요소가 이미 이어졌어도 표지가 서 있는 동안에는 미룬다. 거꾸로 보면
    // 요소를 읽은 뒤 표지를 읽기 전에 접수가 요소를 잇고 표지를 내렸을 때, 이어진 요소를 놓치고 스스로 받으려 든다.
    assert_eq!(exec.claim(&build), Ok(Claim::Pending));
    assert_eq!(connected(&ctx), 1, "it took nothing more");
    drop(gate);
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    assert_eq!(connected(&ctx), 1, "it runs with the secured element only");
}

/// 끝난 task 의 요소를 정리하는 저장소 본문은 풀을 바꾸지 않는다. 무엇을 할지만 적고, 본문이 끝난 뒤에
/// 실행한다. 본문이 다시 실행돼도 한 번만 실행된다.
#[test]
fn the_cleanup_body_changes_no_assignment_until_it_has_ended_and_a_rerun_does_it_once() {
    use super::holdings::settle_task_elements;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    let ops = super::PoolOps::new(ctx.pools.clone());
    // 본문이 두 번 돌았다(다시 실행).
    for _ in 0..2 {
        let (inside, id) = (ops.clone(), build.id.clone());
        ctx.with_store(move |mem| {
            inside.begin();
            settle_task_elements(mem, &inside, 1, &id, false)
        })
        .expect("the body");
        assert_eq!(
            holders(&ctx.pools, "wt"),
            std::slice::from_ref(&build.id),
            "the body moved nothing"
        );
    }
    let before = ctx.pools.generation("wt");
    ops.apply();
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
    assert_eq!(ctx.pools.generation("wt"), before, "nothing was returned");
}

/// 받는 task 가 앞 task 의 자리를 보기 직전에, 끝난 task 의 정리가 그 요소를 받는 필드로 이미 옮겼다. 앞 자리가
/// 비었다고 실패하지 않고 넘겨받은 것으로 본다.
#[test]
fn a_receiver_whose_element_was_already_handed_on_by_the_cleanup_counts_it_as_received() {
    use super::elements::Pulled;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    let to = Owner::task(1, &clean.id, "dir");
    // 아직 아무도 옮기지 않았고 앞 자리에도 없으면 넘겨받을 것이 없다.
    let nowhere = Owner::task(1, &clean.id, "other");
    assert!(exec.pull_passed(1, &build.id, "missing", nowhere).is_err());
    // 정리가 먼저 옮겼다.
    exec.settle_elements(&build.id);
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
    assert_eq!(exec.pull_passed(1, &build.id, "tree", to), Ok(Pulled::Done));
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}
