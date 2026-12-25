//! runner 가 workspace 메모리에 남기는 실행 handle·실행 결과·맡긴 자리의 상태의 키와 그 읽기.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tasty_agent::runner::DispatchHandle;
use tasty_memory::{HOST_OWNER, MemoryError, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::RunnerContext;

/// 재시작 뒤 실행 중인 작업을 복원할 workspace별 handle 키. 즉시 끝나는 handle은 저장하지 않는다.
pub(crate) const HANDLE_KEY_PREFIX: &str = "tasty.agent.handle.";

pub(crate) fn handle_key(task_id: &str) -> String {
    format!("{HANDLE_KEY_PREFIX}{task_id}")
}

/// 저장한 handle 값에 적는, 그 task 가 지정한 workspace. handle 을 읽는 쪽은 이 키를 무시한다.
pub(crate) const HANDLE_WORKSPACE_FIELD: &str = "workspace_id";

/// handle 값에 지정 workspace 를 적은 값. JSON object 가 아닌 값은 그대로다.
pub(crate) fn with_workspace(value: &MemoryValue, workspace_id: u32) -> MemoryValue {
    let mut value = value.clone();
    if let MemoryValue::Json(Value::Object(handle)) = &mut value {
        handle.insert(HANDLE_WORKSPACE_FIELD.into(), workspace_id.into());
    }
    value
}

/// 저장된 handle 이 지정한 workspace 전체.
pub(crate) fn handle_workspaces(mem: &dyn MemoryStorage) -> tasty_memory::Result<Vec<u32>> {
    let opts = tasty_memory::ListOpts {
        prefix: Some(HANDLE_KEY_PREFIX.to_string()),
        ..Default::default()
    };
    Ok(mem
        .list(&Scope::Global, &opts)?
        .into_iter()
        .filter_map(|entry| match entry.value {
            MemoryValue::Json(handle) => handle.get(HANDLE_WORKSPACE_FIELD)?.as_u64(),
            _ => None,
        })
        .filter_map(|workspace| u32::try_from(workspace).ok())
        .collect())
}

/// 그 workspace 를 지정한 task 의 저장된 handle 전체.
pub(crate) fn list_handles(
    mem: &dyn MemoryStorage,
    workspace_id: u32,
) -> tasty_memory::Result<Vec<tasty_memory::MemoryEntry>> {
    let opts = tasty_memory::ListOpts {
        prefix: Some(HANDLE_KEY_PREFIX.to_string()),
        ..Default::default()
    };
    let mut entries = mem.list(&Scope::Global, &opts)?;
    entries.retain(|entry| match &entry.value {
        MemoryValue::Json(handle) => {
            handle.get(HANDLE_WORKSPACE_FIELD).and_then(Value::as_u64)
                == Some(u64::from(workspace_id))
        }
        _ => false,
    });
    Ok(entries)
}

/// task 한 건의 handle 이 남았는가. 키 하나만 읽는다(목록 읽기는 워크스페이스의 레코드 수에
/// 비례한다). 읽기에 실패하면 경고를 남기고 남지 않은 것으로 본다.
pub(crate) fn has_stored_handle(mem: &dyn MemoryStorage, task_id: &str) -> bool {
    match mem.get(&Scope::Global, &handle_key(task_id)) {
        Ok(entry) => entry.is_some(),
        Err(error) => {
            tracing::warn!(%error, "agent task {task_id}: handle read failed");
            false
        }
    }
}

/// 저장된 handle 레코드. 없으면 `None` 이고 읽지 못하면 오류다. JSON 이 아닌 값은 프로세스도 맡긴 곳도 없는
/// 것으로 읽는다.
pub(crate) fn read_handle(
    mem: &dyn MemoryStorage,
    _workspace_id: u32,
    task_id: &str,
) -> tasty_agent::Result<Option<Value>> {
    let entry = mem.get(&Scope::Global, &handle_key(task_id))?;
    Ok(entry.map(|entry| match entry.value {
        MemoryValue::Json(value) => value,
        _ => Value::Null,
    }))
}

/// IPC 조회가 외부 완료 신호의 wait_key·deadline도 보여줄 수 있도록 저장된 handle을 읽는다.
pub(crate) fn load_dispatch_handle(ctx: &RunnerContext, task_id: &str) -> Option<DispatchHandle> {
    let id = task_id.to_string();
    ctx.store(move |mem| load_dispatch_handle_in(mem, &id))
        .ok()
        .flatten()
}

pub(crate) fn load_dispatch_handle_in(
    mem: &dyn MemoryStorage,
    task_id: &str,
) -> Option<DispatchHandle> {
    let entry = mem
        .get(&Scope::Global, &handle_key(task_id))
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

/// 네트워크의 머신에 함께 맡긴 자리마다의 상태. handle 과 달리 실행이 끝난 뒤에도 남고, 새 회차를 열거나 실행의
/// 기록을 지울 때 지운다.
const SLOTS_KEY_PREFIX: &str = "tasty.agent.slots.";

fn slots_key(task_id: &str) -> String {
    format!("{SLOTS_KEY_PREFIX}{task_id}")
}

/// `attempt` 회차의 자리마다의 상태를 적는다.
pub(crate) fn write_slots(
    mem: &mut dyn MemoryStorage,
    task_id: &str,
    attempt: Option<&str>,
    slots: &BTreeMap<String, Value>,
) -> tasty_memory::Result<()> {
    let value = MemoryValue::Json(json!({"attempt": attempt, "slots": slots}));
    let (key, opts) = (slots_key(task_id), PutOpts::default());
    mem.put(HOST_OWNER, &Scope::Global, &key, &value, &opts)
        .map(drop)
}

/// `attempt` 회차의 자리마다의 상태. 적은 것이 없거나 다른 회차의 것이면 비어 있다.
pub(crate) fn read_slots(
    mem: &dyn MemoryStorage,
    task_id: &str,
    attempt: Option<&str>,
) -> tasty_memory::Result<BTreeMap<String, Value>> {
    let entry = mem.get(&Scope::Global, &slots_key(task_id))?;
    let Some(MemoryValue::Json(mut kept)) = entry.map(|entry| entry.value) else {
        return Ok(BTreeMap::new());
    };
    if kept["attempt"].as_str() != attempt {
        return Ok(BTreeMap::new());
    }
    Ok(serde_json::from_value(kept["slots"].take()).unwrap_or_default())
}

pub(crate) fn delete_slots(mem: &mut dyn MemoryStorage, task_id: &str) -> tasty_memory::Result<()> {
    delete_if_present(mem, &slots_key(task_id))
}

/// 키를 지운다. 저장한 적이 없거나 이미 지운 키는 성공으로 본다.
pub(crate) fn delete_if_present(
    mem: &mut dyn MemoryStorage,
    key: &str,
) -> tasty_memory::Result<()> {
    match mem.delete(HOST_OWNER, &Scope::Global, key, None) {
        Ok(_) | Err(MemoryError::NotFound { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}
