//! A small summary next to each task run record.
//!
//! A run record holds the task definition, its input and its result, and can be a hundred
//! kilobytes. Counting runs by state through the records reads and parses every record, finished
//! runs included. The summary holds only what such a count needs. The runner tick also picks the
//! runs it has to read by their summaries ([`TaskStore::list_open_in`]). Every write of a run record
//! writes its summary in the same batch, and deleting the record deletes the summary.
//!
//! A store written before summaries existed has records without one.
//! [`TaskStore::rebuild_summaries`] writes the missing summaries and is called once when the host
//! starts. When a summary cannot be read, it writes that one again from the run record. Every other
//! reader of the summaries fails on such a summary.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use tasty_memory::{ListOpts, MemoryStorage, MemoryValue, PutOpts, Scope, WriteOp};

use super::super::input_wait::question_key;
use super::super::task_run::{SUMMARY_KEY_PREFIX, summary_key};
use super::super::{Task, TaskId, TaskState};
use super::TaskStore;
use crate::{AgentError, Result};

/// What counting task runs and picking the open ones need from one run.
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

    pub fn is_terminal(&self) -> bool {
        TaskState::name_is_terminal(&self.state)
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
        Self::decoded_summaries(mem)?
            .map(|(id, summary)| Ok((id, summary?)))
            .collect()
    }

    /// Like [`Self::read_summaries`], with `None` for a summary that cannot be read. Only the
    /// rebuild uses it. Failing to list the summaries is still an error.
    fn read_summaries_leniently(
        mem: &dyn MemoryStorage,
    ) -> Result<BTreeMap<TaskId, Option<RunSummary>>> {
        Ok(Self::decoded_summaries(mem)?
            .map(|(id, summary)| (id, summary.ok()))
            .collect())
    }

    fn decoded_summaries(
        mem: &dyn MemoryStorage,
    ) -> Result<impl Iterator<Item = (TaskId, Result<RunSummary>)>> {
        let opts = ListOpts {
            prefix: Some(SUMMARY_KEY_PREFIX.to_string()),
            ..Default::default()
        };
        let entries = mem.list(&Scope::Global, &opts)?;
        Ok(entries.into_iter().map(|entry| {
            let id = entry.key[SUMMARY_KEY_PREFIX.len()..].to_string();
            (id, decode(&entry.key, entry.value))
        }))
    }

    /// The runs of the workspace that have not ended, and those in `also` whether ended or not, in
    /// id order. Reads the summaries and then only the records of these runs. A record that cannot
    /// be read is an error. A run without a summary is not found.
    pub fn list_open_in(&self, workspace_id: u32, also: &HashSet<TaskId>) -> Result<Vec<Task>> {
        let mut found = Vec::new();
        for (id, summary) in Self::read_summaries(&*self.mem)? {
            if summary.workspace_id == workspace_id
                && (!summary.is_terminal() || also.contains(&id))
            {
                found.extend(self.get(workspace_id, &id)?);
            }
        }
        Ok(found)
    }

    /// The runs that wait for an answer now, on the whole host or in one workspace, in id order.
    /// Reads the summaries and then only the records of running runs.
    pub fn open_questions(mem: &dyn MemoryStorage, workspace: Option<u32>) -> Result<Vec<Task>> {
        let mut found = Vec::new();
        for (id, summary) in Self::read_summaries(mem)? {
            if summary.state != TaskState::Running.name()
                || workspace.is_some_and(|wanted| summary.workspace_id != wanted)
            {
                continue;
            }
            let run = Self::locate(mem, &id)?.map(|(task, _)| task);
            found.extend(run.filter(|task| question_key(task).is_some()));
        }
        Ok(found)
    }

    /// The number of ready and of running runs, on the whole host or in one workspace. Reads only
    /// the summaries.
    pub fn count_ready_running(
        mem: &dyn MemoryStorage,
        workspace: Option<u32>,
    ) -> Result<(u32, u32)> {
        let summaries = Self::read_summaries(mem)?;
        let count = |state: TaskState| {
            summaries
                .values()
                .filter(|s| workspace.is_none_or(|id| s.workspace_id == id))
                .filter(|s| s.state == state.name())
                .count() as u32
        };
        Ok((count(TaskState::Ready), count(TaskState::Running)))
    }

    /// The workspaces the stored runs are designated for, in ascending order. Reads only the
    /// summaries.
    pub fn summary_workspaces(mem: &dyn MemoryStorage) -> Result<Vec<u32>> {
        let found: BTreeSet<u32> = Self::read_summaries(mem)?
            .values()
            .map(|summary| summary.workspace_id)
            .collect();
        Ok(found.into_iter().collect())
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

    /// Makes the summaries match the run records: writes each summary that is missing, differs
    /// or cannot be read, and deletes each summary whose record is gone, readable or not. Reads
    /// every record, so call it once at start, not from a lookup.
    pub fn rebuild_summaries(&mut self) -> Result<()> {
        let mut stale = Self::read_summaries_leniently(&*self.mem)?;
        let mut ops = Vec::new();
        for task in self.list_runs()? {
            if stale.remove(&task.id).flatten() != Some(RunSummary::of(&task)) {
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
