//! task 실행 기록의 저장. 모양과 키는 [`super::super::task_run`] 에 있다.

use std::collections::HashSet;

use serde_json::Value;
use tasty_memory::{BatchMode, ListOpts, MemoryValue, PutOpts, Scope, WriteOp};

use super::super::task_run::{RUN_LIST_PREFIX, decode, encode, request_key, run_key};
use super::super::{Task, TaskId, TaskState};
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
        let Some(origin) = &task.run else {
            return Err(AgentError::InvalidArgument(format!(
                "task {} is not a task run",
                task.id
            )));
        };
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
        ];
        self.apply_all(&ops)?;
        Ok((task.id.clone(), true))
    }

    /// 실행 기록과 색인을 한 묶음으로 지운다.
    pub(super) fn delete_run_record(&mut self, task: &Task, key: &str) -> Result<()> {
        let delete = |key: String| WriteOp::Delete {
            owner: self.owner.clone(),
            scope: Scope::Global,
            key,
            cas: None,
        };
        let ops = [delete(run_key(&task.id)?), delete(request_key(key)?)];
        self.apply_all(&ops)
    }

    fn apply_all(&mut self, ops: &[WriteOp]) -> Result<()> {
        let outcomes = self
            .mem
            .write_batch(BatchMode::Atomic, ops)
            .map_err(|e| e.error)?;
        for outcome in outcomes {
            outcome?;
        }
        Ok(())
    }

    /// 실행 기록 하나. workspace 를 묻지 않는다.
    pub fn task_run(&self, id: &TaskId) -> Result<Option<Task>> {
        if !super::super::task_run::is_run_id(id) {
            return Ok(None);
        }
        Ok(super::super::task_run::read(&*self.mem, id)?.map(|(task, _)| task))
    }

    /// 이 호스트의 실행 기록 전체.
    pub fn list_runs(&self) -> Result<Vec<Task>> {
        let opts = ListOpts {
            prefix: Some(RUN_LIST_PREFIX.to_string()),
            ..Default::default()
        };
        self.mem
            .list(&Scope::Global, &opts)?
            .into_iter()
            .map(|entry| decode(entry.value, &entry.key))
            .collect()
    }

    /// 러너가 도는 것 전부: 그래프의 task 뒤에 실행 기록. 목록과 그래프를 보이는 쪽은
    /// [`Self::list_all`] 을 쓴다.
    pub fn list_runnable(&self) -> Result<Vec<Task>> {
        let mut all = self.list_all()?;
        all.extend(self.list_runs()?);
        Ok(all)
    }

    /// 그 workspace 에서 러너가 도는 것 전부.
    pub fn list_runnable_in(&self, workspace_id: u32) -> Result<Vec<Task>> {
        let mut all = self.list_runnable()?;
        all.retain(|t| t.workspace_id == workspace_id);
        Ok(all)
    }

    /// 실행 기록이면 삭제 요청을 거절한다. 엔진이 결과를 읽고 쥔 요소를 돌려주려면 기록이 있어야 하므로
    /// [`Self::delete_old_runs`] 만 지운다.
    pub(super) fn refuse_run_delete(&self, id: &TaskId) -> Result<()> {
        if self.task_run(id)?.is_none() {
            return Ok(());
        }
        Err(AgentError::InvalidArgument(format!(
            "task run {id} cannot be deleted; the host removes its record some days after it ends"
        )))
    }

    /// 새 회차를 열 수 있게 실행을 `ready` 로 되돌린다. 입력과 요소의 출처는 요청한 그대로다.
    pub(super) fn retry_run(&mut self, mut task: Task) -> Result<Task> {
        task.state = TaskState::Ready;
        if let Some(run) = &mut task.run {
            run.retried = true;
        }
        self.put(&task)?;
        Ok(task)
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
            .list_runs()?
            .into_iter()
            .filter(|t| t.workspace_id == workspace_id && t.state.is_terminal())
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
