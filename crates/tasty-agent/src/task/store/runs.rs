//! task 실행 기록의 저장. 모양과 키는 [`super::super::task_run`] 에 있다.

use std::collections::HashSet;

use serde_json::Value;
use tasty_memory::{BatchMode, ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp};

use super::super::task_run::{RUN_LIST_PREFIX, decode, encode, request_key, run_key};
use super::super::{Task, TaskId};
use super::TaskStore;
use crate::{AgentError, Result};

impl TaskStore<'_> {
    /// 그 요청 키로 만든 실행의 id. 만든 적이 없을 때만 없다.
    pub fn run_by_key(&self, key: &str) -> Result<Option<TaskId>> {
        let at = request_key(key)?;
        match self.mem.get(&Scope::Global, &at)?.map(|e| e.value) {
            None => Ok(None),
            Some(MemoryValue::Json(Value::String(id))) => Ok(Some(id)),
            Some(_) => Err(AgentError::UnreadableRecord(format!(
                "{at} does not name a task run"
            ))),
        }
    }

    /// 실행 기록과 요청 키 색인을 한 묶음으로 쓴다. 그 키로 만든 실행이 이미 있으면 아무것도 쓰지 않고
    /// 그 id 를 돌려준다. 반환: 실행 id, 새로 만들었는가.
    pub fn create_run(&mut self, task: &Task) -> Result<(TaskId, bool)> {
        let origin = &task.run;
        if let Some(existing) = self.run_by_key(&origin.key)? {
            return Ok((existing, false));
        }
        let put = |key: String, value: Value| WriteOp::Put {
            owner: self.owner.clone(),
            scope: Scope::Global,
            key,
            value: MemoryValue::Json(value),
            opts: PutOpts::default(),
        };
        let ops = [
            put(run_key(&task.id)?, encode(task)?),
            put(request_key(&origin.key)?, Value::String(task.id.clone())),
            super::summary::put_op(&self.owner, task)?,
        ];
        self.apply_all(&ops)?;
        Ok((task.id.clone(), true))
    }

    /// 실행 기록과 색인을 한 묶음으로 지운다.
    pub(super) fn delete_run_record(&mut self, task: &Task) -> Result<()> {
        let delete = |key: String| WriteOp::Delete {
            owner: self.owner.clone(),
            scope: Scope::Global,
            key,
            cas: None,
        };
        let mut ops = vec![
            delete(run_key(&task.id)?),
            delete(request_key(&task.run.key)?),
        ];
        ops.extend(self.summary_delete_op(task)?);
        self.apply_all(&ops)
    }

    pub(super) fn apply_all(&mut self, ops: &[WriteOp]) -> Result<()> {
        let outcomes = self
            .mem
            .write_batch(BatchMode::Atomic, ops)
            .map_err(|e| e.error)?;
        for outcome in outcomes {
            outcome?;
        }
        Ok(())
    }

    /// 이 호스트의 실행 기록 전체. 끝난 실행까지 모두 읽어 해석하므로 tick 이나 요청마다 부르지 않는다.
    pub fn list_runs(&self) -> Result<Vec<Task>> {
        Self::read_runs(&*self.mem)
    }

    /// 쓰지 않는 읽기에서 부르는 [`Self::list_runs`]. 기록 전체를 읽는 것도 같다.
    pub fn read_runs(mem: &dyn MemoryStorage) -> Result<Vec<Task>> {
        let opts = ListOpts {
            prefix: Some(RUN_LIST_PREFIX.to_string()),
            ..Default::default()
        };
        mem.list(&Scope::Global, &opts)?
            .into_iter()
            .map(|entry| decode(entry.value, &entry.key))
            .collect()
    }

    /// 그 workspace 에서 도는 실행 전체. 호스트의 기록 전체를 읽은 뒤 거르므로 tick 이나 요청마다 부르지
    /// 않는다. 끝나지 않은 실행만 필요하면 [`Self::list_open_in`] 을 쓴다.
    pub fn list_in(&self, workspace_id: u32) -> Result<Vec<Task>> {
        let mut all = self.list_runs()?;
        all.retain(|t| t.workspace_id == workspace_id);
        Ok(all)
    }

    /// 종결된 지 `older_than_ms` 가 지났고 `keep` 에 없는 실행을 지운다. 지운 실행의 id 를 돌려준다.
    pub fn delete_old_runs(
        &mut self,
        workspace_id: u32,
        older_than_ms: u64,
        now_ms: u64,
        keep: &HashSet<TaskId>,
    ) -> Result<Vec<TaskId>> {
        let old: Vec<TaskId> = self
            .list_in(workspace_id)?
            .into_iter()
            .filter(|t| t.state.is_terminal())
            .filter(|t| {
                t.finished_at
                    .is_some_and(|at| now_ms.saturating_sub(at) >= older_than_ms)
            })
            .filter(|t| !keep.contains(&t.id))
            .map(|t| t.id)
            .collect();
        for id in &old {
            self.delete(workspace_id, id)?;
        }
        Ok(old)
    }
}
