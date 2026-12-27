//! 호스트 범위의 러너 상태와 조회. 러너 제어는 호스트에 하나이고, 스레드는 task 가 지정한 workspace
//! 마다 돈다.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tasty_agent::{TaskState, TaskStore};
use tasty_memory::HOST_OWNER;

use super::{RunnerControl, RunnerRegistry, RunnerStatus, RunnerStopObservation};
use crate::runner_host::RunnerContext;

impl RunnerRegistry {
    pub(crate) fn host(&self) -> &crate::service::HostScope {
        &self.host
    }
    /// 그 workspace 에 등록된 러너 스레드가 없는가. 멈춘 채 남은 것(crash)은 있는 것으로 본다.
    pub(crate) fn is_vacant(&self, workspace: u32) -> bool {
        !self.lock_recovering().contains_key(&workspace)
    }
    /// 호스트 러너의 상태. 켜져 있는가는 호스트의 값이고, crash·정지 중·목록 실패는 러너 스레드
    /// 가운데 하나라도 그러면 그렇다.
    pub(crate) fn host_status(&self, ctx: &RunnerContext) -> RunnerStatus {
        self.host_status_with(ctx.with_memory(move |mem| count_host_ready_running_in(mem)))
    }

    /// 호스트 러너가 도는가, 비정상 종료한 러너 스레드가 있는가. 저장소를 읽지 않는다.
    pub(crate) fn host_liveness(&self) -> (bool, bool) {
        let crashed = self
            .lock_recovering()
            .values()
            .any(|control| control.crashed.load(Ordering::Acquire));
        (self.host.on.load(Ordering::Acquire) && !crashed, crashed)
    }

    /// 저장소에서 센 호스트 전체의 Ready·Running 수에 러너 상태를 더한다.
    pub(crate) fn host_status_with(&self, counts: Result<(u32, u32), String>) -> RunnerStatus {
        let controls: Vec<Arc<RunnerControl>> = self.lock_recovering().values().cloned().collect();
        let (running, crashed) = self.host_liveness();
        let stopping = controls.iter().any(|control| {
            control.stopping.load(Ordering::Acquire)
                && control.observe_join() == RunnerStopObservation::Waiting
        });
        let list_failures = controls
            .iter()
            .map(|control| control.list_failures.load(Ordering::Relaxed))
            .max()
            .unwrap_or(0);
        let (ready_count, running_count, store_error) = match counts {
            Ok((ready, running)) => (Some(ready), Some(running), None),
            Err(error) => (None, None, Some(error)),
        };
        RunnerStatus {
            running,
            crashed,
            stopping,
            ready_count,
            running_count,
            store_error,
            list_failures,
        }
    }
}

/// 부팅 정리가 볼 workspace: 받은 것(살아 있는 workspace)과 task·handle 이 지정한 workspace 전체.
/// 읽지 못하면 받은 것만 돌려준다.
pub(crate) fn designated_workspaces(ctx: &RunnerContext, live: &[u32]) -> Vec<u32> {
    let stored = ctx.with_memory(move |mem| -> tasty_agent::Result<Vec<u32>> {
        let mut found: Vec<u32> = TaskStore::new(&mut *mem, HOST_OWNER)
            .list_runs()?
            .iter()
            .map(|task| task.workspace_id)
            .collect();
        found.extend(crate::runner_host::store_keys::handle_workspaces(&*mem)?);
        Ok(found)
    });
    let mut all: std::collections::BTreeSet<u32> = live.iter().copied().collect();
    match stored {
        Ok(found) => all.extend(found),
        Err(error) => {
            tracing::warn!(%error, "boot purge: designated workspaces not read; only live workspaces are cleaned")
        }
    }
    all.into_iter().collect()
}

/// 호스트 전체의 Ready·Running task 수.
///
/// Counts the run summaries, not the run records. Status requests call this for every reply, and
/// reading the records parses every finished run as well.
pub(crate) fn count_host_ready_running_in(
    mem: &mut dyn tasty_memory::MemoryStorage,
) -> Result<(u32, u32), String> {
    let summaries = TaskStore::read_summaries(&*mem).map_err(|e| e.to_string())?;
    let count = |state: TaskState| {
        let name = state.name();
        summaries.values().filter(|s| s.state == name).count() as u32
    };
    Ok((count(TaskState::Ready), count(TaskState::Running)))
}

/// Writes the run summaries that a store from before summaries lacks. Until this has run, the
/// counts above miss those runs. A failure is logged and the next start tries again.
pub(crate) fn rebuild_run_summaries(ctx: &RunnerContext) {
    let rebuilt = ctx.with_memory(move |mem| {
        TaskStore::new(&mut *mem, HOST_OWNER)
            .rebuild_summaries()
            .map_err(|e| e.to_string())
    });
    if let Err(error) = rebuilt {
        tracing::warn!(%error, "task run summaries not rebuilt; run counts may miss older runs");
    }
}

/// 저장된 실행이 지정한 workspace 전체(오름차순).
pub(crate) fn run_workspaces(
    mem: &dyn tasty_memory::MemoryStorage,
) -> tasty_agent::Result<Vec<u32>> {
    let found: std::collections::BTreeSet<u32> = TaskStore::read_runs(mem)?
        .iter()
        .map(|task| task.workspace_id)
        .collect();
    Ok(found.into_iter().collect())
}
