//! 어떤 handle 도 가리키지 않는 `run` 의 실행 폴더를 지운다. 끝난 실행의 폴더는 handle 을 지우며 함께 지우므로
//! ([`crate::runner_host::supervised`]), 여기서는 그때 지우지 못했거나 그 사이 호스트가 꺼져 남은 것을 본다.

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tasty_memory::{ListOpts, MemoryValue, Scope};
use tasty_run_supervisor::files::{RunDir, run_ids};
use tasty_run_supervisor::protocol::RunId;
use tasty_utils::local_path::LocalPathExt as _;

use super::task_gc::AGENT_TASK_GC_MIN_AGE_MS;
use crate::runner_host::supervised::SupervisedRun;
use crate::runner_host::{HANDLE_KEY_PREFIX, RunnerContext};

/// `now` 보다 보존 기간 넘게 앞선 폴더 가운데, 가리키는 handle 이 없고 감독도 그 묶음도 남지 않은 것을 지운다.
/// handle 을 읽지 못하면 아무것도 지우지 않는다. 지우지 못한 것은 다음 부팅이 다시 본다.
pub(crate) fn sweep(ctx: &RunnerContext, now: SystemTime) {
    let root = ctx.run_root.as_path();
    let ids = match run_ids(root) {
        Ok(ids) => ids,
        Err(e) => return tracing::warn!("old run folders not listed: {e}"),
    };
    let mut deleted = 0;
    for id in ids {
        match delete_unused(ctx, root, &id, now) {
            Ok(true) => deleted += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!("old run folder {} not deleted: {e}", id.as_str()),
        }
    }
    if deleted > 0 {
        tracing::info!("deleted {deleted} old run folder(s)");
    }
}

fn delete_unused(
    ctx: &RunnerContext,
    root: &Path,
    id: &RunId,
    now: SystemTime,
) -> io::Result<bool> {
    let dir = RunDir::open(&root.join_local(id.as_str()), id)?;
    let changed = std::fs::metadata(dir.path())?.modified()?;
    let age = tasty_utils::time::duration_since(now, changed).unwrap_or_default();
    if age <= Duration::from_millis(AGENT_TASK_GC_MIN_AGE_MS)
        || !SupervisedRun::has_left(&dir, root)?
    {
        return Ok(false);
    }
    // 신원을 적지 못한 감독도 도는 동안에는 잠금을 쥔다.
    match dir.hold_owner_lock() {
        Ok(lock) => drop(lock),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        Err(e) => return Err(e),
    }
    // 지우기 바로 전에 읽는다. 앞에서 읽어 두면 그 사이 저장된 handle 을 놓친다.
    let referenced = referenced(ctx).map_err(io::Error::other)?;
    if referenced.contains(id) {
        return Ok(false);
    }
    dir.remove()?;
    Ok(true)
}

/// 모든 workspace 의 handle 이 가리키는 실행.
fn referenced(ctx: &RunnerContext) -> tasty_agent::Result<HashSet<RunId>> {
    ctx.with_memory(|mem| {
        let opts = ListOpts {
            prefix: Some(HANDLE_KEY_PREFIX.to_string()),
            ..Default::default()
        };
        let entries = mem.list(&Scope::Global, &opts)?;
        let runs = entries.iter().filter_map(|entry| match &entry.value {
            MemoryValue::Json(handle) => SupervisedRun::of_record(handle),
            _ => None,
        });
        Ok(runs.map(|run| run.nonce).collect())
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};

    use tasty_memory::testing::faults::{Faults, FaultyStore};
    use tasty_memory::{HOST_OWNER, PutOpts};
    use tasty_run_supervisor::protocol::Ready;

    use super::*;
    use crate::process_gone_tests_support::live_leader;
    use crate::runner_host::handle_key;
    use crate::runner_host::store_keys::with_workspace;
    use crate::test_runs::supervised_handle;

    fn ctx(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
        let (dir, ctx) = super::super::tests::fresh_ctx();
        let store = Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
        let ctx = RunnerContext {
            memory: tasty_memory::writer::MemoryAccess::inline(store),
            run_root: Arc::new(dir.path().join_local("runs")),
            ..ctx
        };
        (dir, ctx)
    }

    /// `pid` 를 감독으로 적은 실행 폴더.
    fn folder(ctx: &RunnerContext, digit: char, pid: u32) -> RunDir {
        let id = RunId::parse(&digit.to_string().repeat(32)).unwrap();
        let dir = RunDir::create(&ctx.run_root, &id).unwrap();
        let started_at = tasty_agent::platform::process_start::start_time(pid);
        dir.publish_ready(&Ready {
            nonce: id,
            supervisor_pid: pid,
            supervisor_started_at: started_at.unwrap_or(1),
            boot_id: None,
        })
        .unwrap();
        dir
    }

    fn left(ctx: &RunnerContext) -> Vec<char> {
        let ids = run_ids(&ctx.run_root).unwrap();
        let mut left: Vec<_> = ids
            .iter()
            .filter_map(|id| id.as_str().chars().next())
            .collect();
        left.sort_unstable();
        left
    }

    /// 오래됐고 아무도 쓰지 않는 폴더만 지운다. handle 이 어느 workspace 의 것이든, 감독이 살아 있든, 잠금을 쥔 것이
    /// 있든 하나면 남긴다. handle 을 읽지 못하면 모두 남긴다.
    #[test]
    fn only_old_folders_that_nothing_uses_are_deleted() {
        const DEAD_PID: u32 = 0xFFFF_FFFE;
        let faults = Arc::new(Faults::default().listing(HANDLE_KEY_PREFIX));
        let (_dir, ctx) = ctx(&faults);
        let (alive, _left) = live_leader();
        folder(&ctx, 'a', DEAD_PID);
        folder(&ctx, 'b', DEAD_PID);
        folder(&ctx, 'c', alive);
        let _lock = folder(&ctx, 'd', DEAD_PID).hold_owner_lock().unwrap();
        ctx.with_store(|mem| {
            let mut handle = supervised_handle(DEAD_PID);
            handle["supervised"]["nonce"] = "b".repeat(32).into();
            let handle = with_workspace(&MemoryValue::Json(handle), 7);
            let (scope, key) = (Scope::Global, handle_key("tr-elsewhere"));
            mem.put(HOST_OWNER, &scope, &key, &handle, &PutOpts::default())
                .unwrap();
        });
        let now = tasty_utils::time::now_system();
        sweep(&ctx, now);
        assert_eq!(
            left(&ctx),
            ['a', 'b', 'c', 'd'],
            "a young folder was deleted"
        );

        let later = now + Duration::from_millis(2 * AGENT_TASK_GC_MIN_AGE_MS);
        Faults::arm(&faults.prefix_lists, u32::MAX);
        sweep(&ctx, later);
        Faults::arm(&faults.prefix_lists, 0);
        assert_eq!(left(&ctx), ['a', 'b', 'c', 'd']);

        sweep(&ctx, later);
        assert_eq!(left(&ctx), ['b', 'c', 'd']);
    }
}
