//! 끝난 실행의 삭제. 지우는 단위는 최상위 실행이고 그 아래의 하위 실행을 함께 지운다.

use std::collections::BTreeSet;

use super::Engine;
use crate::error::{Error, Refusal, Result};
use crate::ports::Write;
use crate::record::{RUN_FORMAT, RUN_KEY_PREFIX, RunRecord, RunState, RunView, decode, index_key};

impl Engine<'_> {
    /// 끝난 실행과 그 하위 실행의 기록을 지운다. task 와 task 실행 기록은 그대로다. 반환: 지운 실행 id.
    /// 하위 실행 하나라도 끝나지 않았으면 거절한다.
    pub fn delete_run(&mut self, run_id: &str) -> Result<Vec<String>> {
        let views = self.deletable(run_id)?;
        let mut writes = Vec::new();
        let mut keys = crate::key_index::Changes::default();
        for view in &views {
            if let Some(request_key) = &view.run.request_key {
                keys.remove(&*self.store, request_key, &view.run.run_id)?;
            }
            let indexes = view
                .slots
                .values()
                .filter_map(|r| r.task_run.as_deref().map(index_key));
            // 함께 맡긴 자리들은 task 실행이 하나다.
            let keys: BTreeSet<String> = view.entries()?.into_keys().chain(indexes).collect();
            writes.extend(keys.into_iter().map(|key| Write::Delete { key }));
        }
        writes.extend(keys.writes()?);
        self.store.commit(writes).map_err(Error::Store)?;
        Ok(views.into_iter().map(|v| v.run.run_id).collect())
    }

    /// [`Self::delete_run`] 이 지울 실행. 지울 수 없으면 거절한다.
    pub fn deletable(&self, run_id: &str) -> Result<Vec<RunView>> {
        let refuse = |reason, detail: String| Err(Error::Refused { reason, detail });
        let top = self.existing(run_id)?;
        if let Some(parent) = &top.run.parent {
            return refuse(
                Refusal::ChildRun,
                format!(
                    "workflow run {run_id} was called by {}; delete that run",
                    parent.run_id
                ),
            );
        }
        let mut found = Vec::new();
        let mut left = vec![top];
        while let Some(view) = left.pop() {
            if view.run.state != RunState::Finished {
                return refuse(
                    Refusal::RunOpen,
                    format!(
                        "workflow run {} has not finished; cancel its tasks and wait",
                        view.run.run_id
                    ),
                );
            }
            for child in &view.run.children {
                left.extend(self.load(&child.run_id)?);
            }
            found.push(view);
        }
        Ok(found)
    }

    /// `cutoff_ms` 이전에 끝난 최상위 실행을 하위 실행과 함께 지운다. 읽지 못하는 기록, 지울 수 없는 실행,
    /// 요청 키가 `kept_keys` 에 있는 실행은 남긴다. 반환: 지운 실행 id.
    pub fn delete_finished_before(
        &mut self,
        cutoff_ms: u64,
        kept_keys: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        let old: Vec<String> = self
            .store
            .list(RUN_KEY_PREFIX)
            .map_err(Error::Store)?
            .into_iter()
            .filter_map(|(key, value)| decode::<RunRecord>(&key, value, Some(RUN_FORMAT)).ok())
            .filter(|run| run.parent.is_none() && run.finished_at.is_some_and(|at| at <= cutoff_ms))
            .filter(|run| {
                !run.request_key
                    .as_ref()
                    .is_some_and(|key| kept_keys.contains(key))
            })
            .map(|run| run.run_id)
            .collect();
        let mut deleted = Vec::new();
        for run_id in old {
            match self.delete_run(&run_id) {
                Ok(ids) => deleted.extend(ids),
                Err(Error::Refused { .. } | Error::Unreadable(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(deleted)
    }
}
