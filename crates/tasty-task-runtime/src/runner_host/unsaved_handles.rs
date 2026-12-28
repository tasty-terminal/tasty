//! 저장하지 못한 실행 handle. 실행은 이미 시작됐으므로 되돌리지 않고, 저장될 때까지 다시 저장한다. 그동안
//! 호스트가 꺼지면 남은 프로세스를 찾을 기록이 없다.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tasty_agent::{TaskId, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, Scope};

use super::holdings::{put_handle, release_own_holdings};
use super::starting::Opening;
use super::{HANDLE_ATTEMPT_FIELD, HostExecutor, Recorded, handle_key, network};
use crate::task_waker::StartingTask;

/// 저장하지 못한 handle.
pub(super) struct Unsaved {
    ws: u32,
    value: MemoryValue,
    /// 저장할 때까지 회차를 시작하는 중으로 둔다. 러너 밖의 정리가 저장된 앞의 handle(끝난 전처리)만 보고
    /// 도는 실행의 점유를 놓지 않게 한다.
    _starting: StartingTask,
}

/// 저장하지 못한 handle 하나를 다시 저장하는 데 쓰는 값.
struct Save {
    ws: u32,
    id: TaskId,
    value: MemoryValue,
    opening: Option<Opening>,
    /// 실행 폴더를 두는 곳.
    root: Arc<PathBuf>,
    /// 러너가 끝나는 중이라 다음 기회가 없다.
    last: bool,
}

/// 저장하지 못한 handle 을 다시 본 결과.
enum Settled {
    /// 더 저장할 것이 없다.
    Dropped,
    /// 아직 저장하지 못했다.
    Waiting,
    /// 저장했다. 감독이 승인을 기다리면 그 회차가 아직 열려 있었는지가 함께 있다.
    Saved(bool),
}

impl HostExecutor {
    /// handle 값을 얻은 점유와 함께 저장한다. 저장하지 못했으면 값을 남겨 다음 tick 에 다시 저장한다. 감독이 이
    /// handle 의 저장을 기다리고 있으면, 저장하는 단위에서 회차가 아직 열려 있는지 보고 명령을 승인한다.
    pub(super) fn save_handle(&mut self, ws: u32, task_id: &TaskId, value: MemoryValue) {
        let starting = self.ctx.task_waker_hub.begin_start(ws, task_id);
        self.unsaved_handles.remove(task_id);
        let (id, put) = (task_id.clone(), value.clone());
        let opening = self.opening(task_id, &value);
        let saved = self
            .ctx
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                let open = is_open(mem, ws, &id, opening.as_ref())?;
                put_handle(mem, ws, &id, &put)?;
                Ok(open)
            });
        match saved {
            Ok(open) => self.handle_saved(task_id, open),
            Err(e) => {
                tracing::warn!(
                    "persist handle {task_id}: {e}; saving it again on later ticks, and until then a host exit leaves no record of this run"
                );
                let unsaved = Unsaved {
                    ws,
                    value,
                    _starting: starting,
                };
                self.unsaved_handles.insert(task_id.clone(), unsaved);
            }
        }
    }

    /// 저장하지 못한 handle 을 다시 저장한다.
    pub(crate) fn save_unsaved_handles(&mut self) {
        self.retry_unsaved(false);
    }

    /// 러너가 끝날 때 남은 handle 을 마지막으로 저장한다. 가리킬 실행이 없는 것은 저장하지 않고, 그
    /// handle 을 정리할 때처럼 task 의 점유를 돌려준다. 이 뒤로는 그 일을 할 곳이 없다. 그래도 승인하지 못한
    /// 감독은 끝낸다.
    pub(crate) fn settle_unsaved_handles(&mut self) {
        self.retry_unsaved(true);
        self.retry_approvals();
        self.end_unapproved();
    }

    /// 끝내 저장하지 못한 handle 의 시작 표시를 이 executor 가 사라진 뒤에도 남긴다.
    pub(super) fn keep_unsaved_marks(&self) {
        for (task_id, unsaved) in &self.unsaved_handles {
            self.ctx.task_waker_hub.keep_starting(unsaved.ws, task_id);
        }
    }

    fn retry_unsaved(&mut self, last: bool) {
        let waiting: Vec<TaskId> = self.unsaved_handles.keys().cloned().collect();
        for task_id in waiting {
            let unsaved = &self.unsaved_handles[&task_id];
            let save = Save {
                ws: unsaved.ws,
                id: task_id.clone(),
                value: unsaved.value.clone(),
                opening: self.opening(&task_id, &unsaved.value),
                root: self.ctx.run_root.clone(),
                last,
            };
            let settled = self
                .ctx
                .settling(&[(save.ws, task_id.as_str())], move |mem, ops| {
                    save_if_needed(mem, ops, &save)
                });
            match settled {
                Ok(Settled::Waiting) => continue,
                Ok(Settled::Dropped) => {}
                Ok(Settled::Saved(open)) => self.handle_saved(&task_id, open),
                Err(e) => {
                    tracing::debug!("persist handle {task_id}: {e}");
                    continue;
                }
            }
            tracing::info!("persist handle {task_id}: settled after an earlier failure");
            self.unsaved_handles.remove(&task_id);
        }
    }
}

/// 감독이 승인을 기다리는 회차가 아직 열려 있는가. 기다리는 감독이 없으면 볼 것이 없다.
fn is_open(
    mem: &mut dyn MemoryStorage,
    ws: u32,
    id: &TaskId,
    opening: Option<&Opening>,
) -> tasty_agent::Result<bool> {
    let Some(opening) = opening else {
        return Ok(true);
    };
    let now = TaskStore::new(mem, HOST_OWNER).get(ws, id)?;
    Ok(now.is_some_and(|now| opening.holds(&now)))
}

/// 이 handle 로 찾을 실행이 남았으면 저장한다.
///
/// 저장했다는 답을 잃었을 뿐 실제로는 저장됐고, 러너 밖의 정리가 그 회차를 이미 끝냈을 수 있다. 그때 다시
/// 저장하면 끝난 회차의 handle 이 되살아난다. 그래서 task 가 이 회차로 돌고 있거나 프로세스가 남았을 때만
/// 저장한다. 정리는 프로세스가 끝난 것을 확인한 뒤에만 handle 을 지운다. 확인과 저장은 같은 단위에서 한다.
fn save_if_needed(
    mem: &mut dyn MemoryStorage,
    ops: &super::PoolOps,
    save: &Save,
) -> tasty_agent::Result<Settled> {
    let Save { ws, id, value, .. } = save;
    let ws = *ws;
    let (scope, key) = (Scope::Global, handle_key(id));
    // 맡긴 곳이 적힌 handle 은 더 새로운 기록이라 덮지 않는다.
    let stored = mem.get(&scope, &key)?.map(|entry| entry.value);
    if stored.as_ref().is_some_and(network::names_a_place) {
        return Ok(Settled::Dropped);
    }
    let MemoryValue::Json(handle) = value else {
        return Ok(Settled::Dropped);
    };
    let task = TaskStore::new(&mut *mem, HOST_OWNER).get(ws, id)?;
    let running = task
        .as_ref()
        .filter(|task| matches!(task.state, TaskState::Running));
    let attempt = handle.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    let runs_this = running.is_some_and(|task| {
        attempt.is_none_or(|of| task.attempt.as_ref().is_some_and(|now| now.id == of))
    });
    if runs_this || Recorded::of(handle).is_some_and(|run| !run.has_ended(&save.root)) {
        let open = save
            .opening
            .as_ref()
            .is_none_or(|opening| task.as_ref().is_some_and(|now| opening.holds(now)));
        put_handle(mem, ws, id, value)?;
        return Ok(Settled::Saved(open));
    }
    // 러너가 도는 동안의 점유는 이 task 를 놓는 tick 이 돌려준다.
    if save.last && running.is_none() && task.is_some() {
        release_own_holdings(mem, ops, ws, id)?;
    }
    Ok(if save.last {
        Settled::Dropped
    } else {
        Settled::Waiting
    })
}
