//! 풀 요소의 소유 이전. 성공한 실행이 남기기로 한 요소는 그 실행의 것으로 있다가 넘겨받는 실행으로 옮겨 가고,
//! 그 밖의 요소는 실행이 끝날 때 풀로 돌아간다. 끝난 실행에 남은 요소는 주기 점검이 돌려준다.

use serde_json::json;
use tasty_agent::{Task, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::elements::Claim;
use super::tests::fresh_ctx;
use super::{HostExecutor, RunnerContext, handle_key, now_ms};
use crate::pool::fixture::{define_slots, holders, outsider_takes, receives, wants};
use crate::test_runs::{run_of, sh, stored_in};

/// 저장된 Ready 실행. 풀 `pool` 의 요소 하나를 입력 `field` 로 받는다.
pub(super) fn taking(ctx: &RunnerContext, id: &str, field: &str, pool: &str) -> Task {
    stored_in(ctx, wants(run_of(id, sh("true")), field, pool))
}

/// task 가 `state` 로 `finished_at` 에 끝났다고 저장한다.
pub(super) fn finish(ctx: &RunnerContext, task: &Task, state: TaskState, finished_at: u64) {
    let mut ended = task.clone();
    ended.state = state;
    ended.finished_at = Some(finished_at);
    ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).put(&ended).unwrap());
}

/// `wt` 풀의 요소 하나를 받아 성공하면 남기는 `build` 와, 그 요소를 넘겨받는 `clean`.
fn build_and_clean(ctx: &RunnerContext) -> (Task, Task) {
    let mut build = wants(run_of("tr-build", sh("true")), "tree", "wt");
    build.run.keep = vec!["tree".into()];
    let build = stored_in(ctx, build);
    let clean = receives(run_of("tr-clean", sh("true")), "dir", &build.id, "tree");
    (build, stored_in(ctx, clean))
}

fn connected(ctx: &RunnerContext) -> usize {
    ctx.pools.held_by_tasks(None).len()
}

#[test]
fn a_kept_element_moves_to_the_run_that_takes_it_over_and_returns_when_that_run_ends() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());

    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));
    // 앞 실행이 끝나기 전에는 넘겨받는 실행이 기다린다.
    assert_eq!(exec.claim(&clean), Ok(Claim::Pending));

    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    exec.release_resources(&build.id);
    assert_eq!(
        holders(&ctx.pools, "wt"),
        std::slice::from_ref(&build.id),
        "the element stays with the run that kept it"
    );
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_none());
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    let held = ctx.pools.held_by_tasks(Some((1, &clean.id)));
    assert_eq!(
        held[0].slot, "dir",
        "it is connected to the receiving field"
    );
    assert_eq!(connected(&ctx), 1, "one connection while the receiver runs");

    finish(&ctx, &clean, TaskState::Succeeded, now_ms());
    exec.release_resources(&clean.id);
    assert_eq!(connected(&ctx), 0);
    assert!(outsider_takes(&ctx.pools, "wt", 7).is_some());
}

/// 러너가 앞 실행의 종결을 정리하기 전에 넘겨받아도 뒤늦은 정리가 넘어간 요소를 건드리지 않는다.
#[test]
fn a_late_cleanup_of_the_giving_run_leaves_the_moved_element_alone() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let (build, clean) = build_and_clean(&ctx);
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&build), Ok(Claim::Ready));
    finish(&ctx, &build, TaskState::Succeeded, now_ms());
    assert_eq!(exec.claim(&clean), Ok(Claim::Ready));
    exec.release_resources(&build.id);
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&clean.id));
}

#[test]
fn an_element_the_request_did_not_keep_goes_back_to_the_pool_when_its_run_ends() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let plain = taking(&ctx, "tr-plain", "tree", "wt");
    let mut exec = HostExecutor::new(ctx.clone());

    assert_eq!(exec.claim(&plain), Ok(Claim::Ready));
    assert_eq!(connected(&ctx), 1);
    finish(&ctx, &plain, TaskState::Succeeded, now_ms());
    exec.release_resources(&plain.id);
    assert_eq!(connected(&ctx), 0, "it was not kept, so it is returned");
}

#[test]
fn a_failed_run_keeps_nothing_and_its_receiver_fails() {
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
    let reason = exec
        .claim(&clean)
        .expect_err("nothing was left to take over");
    assert!(reason.contains("passed no pool element"), "{reason}");
}

#[test]
fn a_task_that_goes_back_to_ready_keeps_its_element_for_the_next_attempt() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let plain = taking(&ctx, "tr-plain", "tree", "wt");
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
    let ended = taking(&ctx, "tr-ended", "tree", "wt");
    let recent = taking(&ctx, "tr-recent", "tree", "wt");
    let watched = taking(&ctx, "tr-watched", "tree", "wt");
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
            &Scope::Global,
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
    let mut build = wants(run_of("tr-build", sh("true")), "tree", "wt");
    build.run.keep = vec!["tree".into()];
    let build = stored_in(&ctx, build);
    // 앞 실행의 요소를 넘겨받고, 다른 풀에서 하나를 새로 받는 실행.
    let clean = receives(run_of("tr-clean", sh("true")), "dir", &build.id, "tree");
    let clean = stored_in(&ctx, wants(clean, "card", "gpu"));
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
fn a_kept_element_stays_with_its_run_while_the_move_cannot_be_saved() {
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
        "the element is not returned to the pool; its run kept it"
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

/// 저장된 handle 을 뒤늦게 정리하는 길(`release_own_holdings`)과 주기 점검도 남기기로 한 요소를 돌려주지 않는다.
#[test]
fn the_other_cleanups_leave_a_kept_element_with_its_run() {
    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 2);
    let (build, _clean) = build_and_clean(&ctx);
    // 대조: 남기기로 하지 않은 실행의 요소는 같은 정리가 돌려준다.
    let plain = taking(&ctx, "tr-plain", "tree", "wt");
    let mut exec = HostExecutor::new(ctx.clone());
    for run in [&build, &plain] {
        assert_eq!(exec.claim(run), Ok(Claim::Ready));
        finish(&ctx, run, TaskState::Succeeded, now_ms() - 60_000);
    }
    let ops = super::PoolOps::new(ctx.pools.clone());
    for id in [build.id.clone(), plain.id.clone()] {
        let inside = ops.clone();
        ctx.with_store(move |mem| {
            super::holdings::release_own_holdings(mem, &inside, 1, &id).expect("the cleanup")
        });
        ops.apply();
    }
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));
    exec.sweep_elements();
    assert!(ctx.pools.wait_settled(std::time::Duration::from_secs(30)));
    assert_eq!(holders(&ctx.pools, "wt"), std::slice::from_ref(&build.id));
}

/// 끝난 task 의 요소를 정리하는 저장소 본문은 풀을 바꾸지 않는다. 무엇을 할지만 적고, 본문이 끝난 뒤에
/// 실행한다. 본문이 다시 실행돼도 한 번만 실행된다.
#[test]
fn the_cleanup_body_changes_no_assignment_until_it_has_ended_and_a_rerun_does_it_once() {
    use super::holdings::settle_task_elements;

    let (td, ctx) = fresh_ctx();
    define_slots(&ctx.pools, td.path(), "wt", 1);
    let plain = taking(&ctx, "tr-plain", "tree", "wt");
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.claim(&plain), Ok(Claim::Ready));
    finish(&ctx, &plain, TaskState::Succeeded, now_ms());
    let ops = super::PoolOps::new(ctx.pools.clone());
    let before = ctx.pools.generation("wt");
    // 본문이 두 번 돌았다(다시 실행).
    for _ in 0..2 {
        let (inside, id) = (ops.clone(), plain.id.clone());
        ctx.with_store(move |mem| {
            inside.begin();
            settle_task_elements(mem, &inside, 1, &id, false)
        })
        .expect("the body");
        assert_eq!(
            holders(&ctx.pools, "wt"),
            std::slice::from_ref(&plain.id),
            "the body returned nothing"
        );
    }
    ops.apply();
    assert!(holders(&ctx.pools, "wt").is_empty());
    assert_eq!(ctx.pools.generation("wt"), before + 1, "returned once");
}
