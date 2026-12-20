//! 저장하지 못한 실행 handle. 실행은 이미 시작됐으므로 되돌리지 않고, 저장될 때까지 다시 저장한다. 그동안
//! 호스트가 꺼지면 남은 프로세스를 찾을 기록이 없다.

use std::sync::atomic::AtomicU64;

use serde_json::Value;
use tasty_agent::{TaskId, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::{
    HANDLE_ATTEMPT_FIELD, HostExecutor, handle_key, network, process_of_record,
    release_own_holdings,
};
use crate::task_waker::StartingTask;

/// 저장하지 못한 handle.
pub(super) struct Unsaved {
    ws: u32,
    value: MemoryValue,
    /// 저장할 때까지 회차를 시작하는 중으로 둔다. 러너 밖의 정리가 저장된 앞의 handle(끝난 전처리)만 보고
    /// 도는 실행의 점유를 놓지 않게 한다.
    _starting: StartingTask,
}

impl HostExecutor {
    /// handle 값을 저장한다. 저장하지 못했으면 값을 남겨 다음 tick 에 다시 저장한다.
    pub(super) fn save_handle(&mut self, ws: u32, task_id: &TaskId, value: MemoryValue) {
        let starting = self.ctx.task_waker_hub.begin_start(ws, task_id);
        self.unsaved_handles.remove(task_id);
        let (key, put) = (handle_key(task_id), value.clone());
        let saved = self.ctx.with_memory(move |mem| {
            mem.put(
                HOST_OWNER,
                &Scope::Workspace(ws),
                &key,
                &put,
                &PutOpts::default(),
            )
        });
        if let Err(e) = saved {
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

    /// 저장하지 못한 handle 을 다시 저장한다.
    pub(crate) fn save_unsaved_handles(&mut self) {
        self.retry_unsaved(false);
    }

    /// 러너가 끝날 때 남은 handle 을 마지막으로 저장한다. 가리킬 실행이 없는 것은 저장하지 않고, 그
    /// handle 을 정리할 때처럼 task 의 점유를 돌려준다. 이 뒤로는 그 일을 할 곳이 없다.
    pub(crate) fn settle_unsaved_handles(&mut self) {
        self.retry_unsaved(true);
    }

    /// 끝내 저장하지 못한 handle 의 시작 표시를 이 executor 가 사라진 뒤에도 남긴다.
    pub(super) fn keep_unsaved_marks(&self) {
        for (task_id, unsaved) in &self.unsaved_handles {
            self.ctx.task_waker_hub.keep_starting(unsaved.ws, task_id);
        }
    }

    fn retry_unsaved(&mut self, last: bool) {
        let ctx = &self.ctx;
        self.unsaved_handles.retain(|task_id, unsaved| {
            let (seq, id) = (ctx.agent_seq.clone(), task_id.clone());
            let (ws, value) = (unsaved.ws, unsaved.value.clone());
            let settled = ctx
                .with_memory(move |mem| save_if_needed(mem, seq.as_ref(), ws, &id, &value, last));
            match settled {
                Ok(true) => {
                    tracing::info!("persist handle {task_id}: settled after an earlier failure");
                    false
                }
                Ok(false) => true,
                Err(e) => {
                    tracing::debug!("persist handle {task_id}: {e}");
                    true
                }
            }
        });
    }
}

/// 이 handle 로 찾을 실행이 남았으면 저장한다. 더 할 일이 없으면 참이다.
///
/// 저장했다는 답을 잃었을 뿐 실제로는 저장됐고, 러너 밖의 정리가 그 회차를 이미 끝냈을 수 있다. 그때 다시
/// 저장하면 끝난 회차의 handle 이 되살아난다. 그래서 task 가 이 회차로 돌고 있거나 프로세스가 남았을 때만
/// 저장한다. 정리는 프로세스가 끝난 것을 확인한 뒤에만 handle 을 지운다. 확인과 저장은 같은 단위에서 한다.
fn save_if_needed(
    mem: &mut dyn MemoryStorage,
    seq: &AtomicU64,
    ws: u32,
    id: &TaskId,
    value: &MemoryValue,
    last: bool,
) -> tasty_agent::Result<bool> {
    let (scope, key) = (Scope::Workspace(ws), handle_key(id));
    // 맡긴 곳이 적힌 handle 은 더 새로운 기록이라 덮지 않는다.
    let stored = mem.get(&scope, &key)?.map(|entry| entry.value);
    if stored.as_ref().is_some_and(network::names_a_place) {
        return Ok(true);
    }
    let MemoryValue::Json(handle) = value else {
        return Ok(true);
    };
    let task = TaskStore::new(&mut *mem, HOST_OWNER, seq).get(ws, id)?;
    let running = task
        .as_ref()
        .filter(|task| matches!(task.state, TaskState::Running));
    let attempt = handle.get(HANDLE_ATTEMPT_FIELD).and_then(Value::as_str);
    let runs_this = running.is_some_and(|task| {
        attempt.is_none_or(|of| task.attempt.as_ref().is_some_and(|now| now.id == of))
    });
    if runs_this || process_of_record(handle).is_some_and(|proc| !proc.has_ended()) {
        mem.put(HOST_OWNER, &scope, &key, value, &PutOpts::default())?;
        return Ok(true);
    }
    // 러너가 도는 동안의 점유는 이 task 를 놓는 tick 이 돌려준다.
    if last
        && running.is_none()
        && let Some(task) = &task
    {
        release_own_holdings(mem, ws, task)?;
    }
    Ok(last)
}
