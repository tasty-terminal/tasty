//! runner 가 workspace 메모리에 남기는 실행 handle·실행 결과의 키와 handle 읽기.

use serde_json::Value;
use tasty_agent::runner::DispatchHandle;
use tasty_memory::{MemoryStorage, MemoryValue, Scope};

use super::RunnerContext;

/// 재시작 뒤 실행 중인 작업을 복원할 workspace별 handle 키. 즉시 끝나는 handle은 저장하지 않는다.
pub(crate) const HANDLE_KEY_PREFIX: &str = "tasty.agent.handle.";

pub(crate) fn handle_key(task_id: &str) -> String {
    format!("{HANDLE_KEY_PREFIX}{task_id}")
}

/// task 한 건의 handle 이 남았는가. 키 하나만 읽는다(목록 읽기는 워크스페이스의 레코드 수에
/// 비례한다). 읽기에 실패하면 경고를 남기고 남지 않은 것으로 본다.
pub(crate) fn has_stored_handle(mem: &dyn MemoryStorage, workspace_id: u32, task_id: &str) -> bool {
    match mem.get(&Scope::Workspace(workspace_id), &handle_key(task_id)) {
        Ok(entry) => entry.is_some(),
        Err(error) => {
            tracing::warn!(%error, "agent task {task_id} (ws {workspace_id}): handle read failed");
            false
        }
    }
}

/// 저장된 handle 레코드. 없으면 `None` 이고 읽지 못하면 오류다. JSON 이 아닌 값은 프로세스도 맡긴 곳도 없는
/// 것으로 읽는다.
pub(crate) fn read_handle(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task_id: &str,
) -> tasty_agent::Result<Option<Value>> {
    let entry = mem.get(&Scope::Workspace(workspace_id), &handle_key(task_id))?;
    Ok(entry.map(|entry| match entry.value {
        MemoryValue::Json(value) => value,
        _ => Value::Null,
    }))
}

/// IPC 조회가 외부 완료 신호의 wait_key·deadline도 보여줄 수 있도록 저장된 handle을 읽는다.
pub(crate) fn load_dispatch_handle(
    ctx: &RunnerContext,
    workspace_id: u32,
    task_id: &str,
) -> Option<DispatchHandle> {
    let id = task_id.to_string();
    ctx.store(move |mem| load_dispatch_handle_in(mem, workspace_id, &id))
        .ok()
        .flatten()
}

pub(crate) fn load_dispatch_handle_in(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
    task_id: &str,
) -> Option<DispatchHandle> {
    let entry = mem
        .get(&Scope::Workspace(workspace_id), &handle_key(task_id))
        .ok()
        .flatten()?;
    match entry.value {
        MemoryValue::Json(v) => serde_json::from_value(v).ok(),
        _ => None,
    }
}

/// 자식 종료와 출력 수집 뒤 기록하는 결과 키. 기록 전에 호스트가 종료되거나 저장이 실패하면 남지 않을 수 있다.
const RUN_RESULT_KEY_PREFIX: &str = "tasty.agent.run_result.";

pub(crate) fn run_result_key(task_id: &str) -> String {
    format!("{RUN_RESULT_KEY_PREFIX}{task_id}")
}
