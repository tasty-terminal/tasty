//! A small summary next to each task run record.
//!
//! A run record holds the task definition, its input and its result, and can be a hundred
//! kilobytes. Counting runs by state through the records reads and parses every record, finished
//! runs included. The summary holds only what such a count needs. Every write of a run record
//! writes its summary in the same batch, and deleting the record deletes the summary.
//!
//! A store written before summaries existed has records without one.
//! [`TaskStore::rebuild_summaries`] writes the missing summaries and is called once when the host
//! starts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tasty_memory::{ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp};

use super::super::task_run::{SUMMARY_KEY_PREFIX, summary_key};
use super::super::{Task, TaskId};
use super::TaskStore;
use crate::{AgentError, Result};

/// What a count of task runs needs from one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    pub workspace_id: u32,
    /// [`crate::TaskState::name`] of the run.
    pub state: String,
}

impl RunSummary {
    pub fn of(task: &Task) -> Self {
        Self {
            workspace_id: task.workspace_id,
            state: task.state.name().to_string(),
        }
    }
}

/// The write that stores the summary of `task`. It goes into the batch that writes the record.
pub(in crate::task) fn put_op(owner: &str, task: &Task) -> Result<WriteOp> {
    Ok(WriteOp::Put {
        owner: owner.to_string(),
        scope: Scope::Global,
        key: summary_key(&task.id)?,
        value: MemoryValue::Json(serde_json::to_value(RunSummary::of(task))?),
        opts: PutOpts::default(),
    })
}

fn decode(key: &str, value: MemoryValue) -> Result<RunSummary> {
    let unreadable = || AgentError::UnreadableRecord(format!("{key} is not a task run summary"));
    match value {
        MemoryValue::Json(value) => serde_json::from_value(value).map_err(|_| unreadable()),
        _ => Err(unreadable()),
    }
}

impl TaskStore<'_> {
    /// The summary of every task run on this host, by run id.
    pub fn read_summaries(mem: &dyn MemoryStorage) -> Result<BTreeMap<TaskId, RunSummary>> {
        let opts = ListOpts {
            prefix: Some(SUMMARY_KEY_PREFIX.to_string()),
            ..Default::default()
        };
        mem.list(&Scope::Global, &opts)?
            .into_iter()
            .map(|entry| {
                let id = entry.key[SUMMARY_KEY_PREFIX.len()..].to_string();
                Ok((id, decode(&entry.key, entry.value)?))
            })
            .collect()
    }

    /// The delete of the summary of `task`, when the store has one. Deleting a missing key fails,
    /// and a record written before summaries existed has none.
    pub(super) fn summary_delete_op(&self, task: &Task) -> Result<Option<WriteOp>> {
        let key = summary_key(&task.id)?;
        let exists = self.mem.get(&Scope::Global, &key)?.is_some();
        Ok(exists.then(|| WriteOp::Delete {
            owner: self.owner.clone(),
            scope: Scope::Global,
            key,
            cas: None,
        }))
    }

    /// Makes the summaries match the run records: writes each summary that is missing or differs
    /// and deletes each summary whose record is gone. Reads every record, so call it once at
    /// start, not from a lookup.
    pub fn rebuild_summaries(&mut self) -> Result<()> {
        let mut stale = Self::read_summaries(&*self.mem)?;
        let mut ops = Vec::new();
        for task in self.list_runs()? {
            if stale.remove(&task.id) != Some(RunSummary::of(&task)) {
                ops.push(put_op(&self.owner, &task)?);
            }
        }
        for id in stale.into_keys() {
            ops.push(WriteOp::Delete {
                owner: self.owner.clone(),
                scope: Scope::Global,
                key: summary_key(&id)?,
                cas: None,
            });
        }
        if ops.is_empty() {
            return Ok(());
        }
        self.apply_all(&ops)
    }
}
