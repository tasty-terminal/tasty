//! workflow 실행에 속한 task 의 보호와 실행 단위 삭제.
//!
//! 공개 task 명령(취소·재시도·상태 변경)은 job 상태에 따라 받거나 거절한다. 아직 열리지 않은
//! job 의 task 는 모두 거절하고(`job_not_open`), 결과를 굳힌 job 의 task 는 재시도·상태 변경을
//! 거절한다(`job_result_frozen`). 실행에 속한 task 는 하나씩 지우지 않는다(`workflow_owned`).
//! purge·GC 는 실행 전체가 조건을 채울 때만 실행 단위로 지우고, 실행 단위 삭제는 task·job
//! 레코드·실행 머리를 원자 묶음 하나로 지운다.

use std::collections::{BTreeMap, HashSet};

use tasty_memory::Scope;
use tasty_utils::id::WorkspaceId;

use super::super::workflow::record::{self, RunState};
use super::super::workflow::run::{job_of, run_of};
use super::super::workflow::staged::StagedMemory;
use super::super::{Task, TaskId, TaskState, referencing_task_ids};
use super::{TaskStore, graph_key};
use crate::{AgentError, Result, WorkflowRefusal};

/// 실행에 속한 task 에 대한 공개 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunTaskOp {
    Cancel,
    Retry,
    SetState,
}

/// [`TaskStore::delete_workflow_run`] 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowDeleteReport {
    pub run_id: String,
    /// 지운(또는 `dry_run` 이면 지울) task id.
    pub deleted: Vec<TaskId>,
    /// 지운 job id.
    pub jobs: Vec<String>,
    pub dry_run: bool,
}

pub(super) fn refused(
    run_id: &str,
    job_id: Option<&str>,
    task_id: Option<&TaskId>,
    reason: WorkflowRefusal,
    detail: String,
) -> AgentError {
    AgentError::WorkflowRefused {
        run_id: run_id.to_string(),
        job_id: job_id.map(str::to_string),
        task_id: task_id.cloned(),
        reason,
        detail,
    }
}

/// 삭제 대상에 실행 task 가 있으면 그 첫 task 로 거절한다.
pub(super) fn refuse_owned_targets(targets: &[TaskId], all: &[Task]) -> Result<()> {
    for id in targets {
        if let Some(t) = all.iter().find(|t| &t.id == id)
            && let Some(run) = run_of(t)
        {
            return Err(refused(
                run,
                job_of(t),
                Some(id),
                WorkflowRefusal::WorkflowOwned,
                format!(
                    "task {id} belongs to workflow run {run}; delete the whole run with \
                     workflow-delete once it has finished"
                ),
            ));
        }
    }
    Ok(())
}

/// 정리 계획에서 실행 하나의 몫.
pub(super) enum RunSweep {
    /// 실행 전체를 지운다.
    Delete(Vec<TaskId>),
    /// 조건을 채우지 못해 남긴다(`retained`).
    Retain(Vec<TaskId>),
    /// 정리 중 handle 이 있어 남긴다(`skipped`).
    Skip(Vec<TaskId>),
}

impl TaskStore<'_> {
    /// 실행에 속한 task 에 대한 공개 명령을 job 상태로 검사한다. 실행 밖 task 는 그대로 통과한다.
    pub(super) fn guard_run_task(
        &self,
        workspace_id: WorkspaceId,
        task: &Task,
        op: RunTaskOp,
    ) -> Result<()> {
        let (Some(run), Some(job)) = (run_of(task), job_of(task)) else {
            return Ok(());
        };
        let Some(rec) = record::read_job(&*self.mem, workspace_id, run, job)? else {
            return Ok(());
        };
        if rec.state.is_terminal() {
            if op == RunTaskOp::Cancel {
                return Ok(());
            }
            return Err(refused(
                run,
                Some(job),
                Some(&task.id),
                WorkflowRefusal::JobResultFrozen,
                format!(
                    "job {job} has finished and its result is frozen; task {} cannot change",
                    task.id
                ),
            ));
        }
        let opened = self
            .mem
            .get(&Scope::Workspace(workspace_id), &graph_key(&rec.graph_id)?)?
            .is_some();
        if !opened {
            return Err(refused(
                run,
                Some(job),
                Some(&task.id),
                WorkflowRefusal::JobNotOpen,
                format!(
                    "job {job} has not opened yet; task {} waits for the jobs it needs",
                    task.id
                ),
            ));
        }
        Ok(())
    }

    /// 정리 계획에서 실행 task 를 실행 단위로 나눈다. `passes` 는 필터를 채운 task 다. 필터를 채운
    /// task 가 하나도 없는 실행은 보고하지 않는다. 남기는 실행은 그 task 전체를 보고한다. 머리를 읽지
    /// 못한 실행은 지우지 않고 남기며(warn 로그), 다른 실행과 실행 밖 task 의 정리는 계속한다.
    pub(super) fn plan_run_sweep(
        &self,
        workspace_id: WorkspaceId,
        all: &[Task],
        passes: &HashSet<TaskId>,
        keep: &HashSet<TaskId>,
    ) -> Result<Vec<RunSweep>> {
        let mut runs: BTreeMap<&str, Vec<&Task>> = BTreeMap::new();
        for t in all {
            if let Some(run) = run_of(t) {
                runs.entry(run).or_default().push(t);
            }
        }
        let mut out = Vec::new();
        for (run, tasks) in runs {
            let matched: Vec<TaskId> = tasks
                .iter()
                .filter(|t| passes.contains(&t.id))
                .map(|t| t.id.clone())
                .collect();
            if matched.is_empty() {
                continue;
            }
            let whole: Vec<TaskId> = tasks.iter().map(|t| t.id.clone()).collect();
            if tasks.iter().any(|t| keep.contains(&t.id)) {
                out.push(RunSweep::Skip(whole));
                continue;
            }
            let finished = match record::read_head(&*self.mem, workspace_id, run) {
                Ok(Some(head)) => {
                    head.state == RunState::Finished && !self.parent_waits(workspace_id, &head)?
                }
                Ok(None) => false,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        run_id = run,
                        "workflow run head unreadable; its tasks are kept by the sweep"
                    );
                    false
                }
            };
            let ids: HashSet<&TaskId> = tasks.iter().map(|t| &t.id).collect();
            let referenced_outside = tasks.iter().any(|t| {
                referencing_task_ids(all, &t.id)
                    .iter()
                    .any(|r| !ids.contains(r))
            });
            if finished && matched.len() == tasks.len() && !referenced_outside {
                out.push(RunSweep::Delete(whole));
            } else {
                out.push(RunSweep::Retain(whole));
            }
        }
        Ok(out)
    }

    /// 종결된 실행 하나를 통째로 지운다. task·job 레코드·실행 머리와, task 가 사라진 job 그래프의
    /// 활성화 레코드를 원자 묶음 하나로 지운다. `dry_run` 이면 검사만 하고 지울 목록을 돌려준다.
    /// 정리 중 handle 검사는 호출자 몫이다.
    pub fn delete_workflow_run(
        &mut self,
        workspace_id: WorkspaceId,
        run_id: &str,
        dry_run: bool,
    ) -> Result<WorkflowDeleteReport> {
        let head = record::read_head(&*self.mem, workspace_id, run_id)?.ok_or_else(|| {
            refused(
                run_id,
                None,
                None,
                WorkflowRefusal::RunNotFound,
                format!("no workflow run {run_id} in workspace {workspace_id}"),
            )
        })?;
        if self.parent_waits(workspace_id, &head)? {
            return Err(refused(
                run_id,
                None,
                None,
                WorkflowRefusal::WorkflowNotFinished,
                format!("workflow run {run_id} still supplies a parent call"),
            ));
        }
        if head.state != RunState::Finished {
            return Err(refused(
                run_id,
                None,
                None,
                WorkflowRefusal::WorkflowNotFinished,
                format!("workflow run {run_id} has not finished; cancel its tasks and wait"),
            ));
        }
        let all = self.list(workspace_id)?;
        let tasks: Vec<&Task> = all.iter().filter(|t| run_of(t) == Some(run_id)).collect();
        let ids: HashSet<&TaskId> = tasks.iter().map(|t| &t.id).collect();
        for t in &tasks {
            if matches!(t.state, TaskState::Running) {
                return Err(AgentError::TaskRunning(t.id.clone()));
            }
            let outside: Vec<TaskId> = referencing_task_ids(&all, &t.id)
                .into_iter()
                .filter(|r| !ids.contains(r))
                .collect();
            if !outside.is_empty() {
                return Err(AgentError::TaskReferenced {
                    task: t.id.clone(),
                    referenced_by: outside,
                });
            }
        }
        let mut deleted: Vec<TaskId> = tasks.iter().map(|t| t.id.clone()).collect();
        deleted.sort();
        let jobs: Vec<String> = head.jobs.iter().map(|j| j.id.clone()).collect();
        if !dry_run {
            self.delete_run_records(workspace_id, run_id, &deleted, &jobs)?;
        }
        Ok(WorkflowDeleteReport {
            run_id: run_id.to_string(),
            deleted,
            jobs,
            dry_run,
        })
    }

    /// 실행의 task·job 레코드·머리를 원자 묶음 하나로 지운다.
    pub(super) fn delete_run_records(
        &mut self,
        workspace_id: WorkspaceId,
        run_id: &str,
        tasks: &[TaskId],
        jobs: &[String],
    ) -> Result<()> {
        let (owner, seq) = (self.owner.clone(), self.seq);
        let scope = Scope::Workspace(workspace_id);
        let mut staged = StagedMemory::new(&mut *self.mem);
        {
            let mut store = TaskStore::new(&mut staged, owner.clone(), seq);
            for id in tasks {
                store.delete(workspace_id, id)?;
            }
            for job in jobs {
                store
                    .mem
                    .delete(&owner, &scope, &record::job_key(run_id, job)?, None)?;
            }
            store
                .mem
                .delete(&owner, &scope, &record::run_key(run_id)?, None)?;
            store.prune_graph_records(workspace_id)?;
        }
        staged
            .commit()
            .map_err(|e| AgentError::from(e.error))
            .map(|_| ())
    }
}
