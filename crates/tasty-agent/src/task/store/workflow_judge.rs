//! workflow 실행의 접수와 판정.
//!
//! 접수는 모든 job 의 task 레코드·실행 머리(`open`)·job 레코드(`pending`)를 원자 묶음 하나로 쓴다.
//! 판정은 job 을 열거나(`needs` 가 모두 종결이고 시작 조건이 참), 시작하지 않은 job 으로 끝내거나,
//! task 가 모두 종결된 job 을 종결한다. 판정에 필요한 쓰기(활성화 레코드, readiness, skip, job
//! 레코드, 실행 머리)는 메모리에서 모두 계산한 뒤 원자 묶음 하나로 쓴다. 묶음이 거절되거나 저장에
//! 실패하면 아무것도 남지 않고 다음 판정이 처음부터 다시 한다. 판정은 멱등이다: "열렸다"의 정본은
//! 그래프 활성화 레코드이고, 이미 활성화된 job 은 다시 열지 않는다.

use serde_json::json;
use tasty_memory::{MemoryValue, PutOpts, Scope};
use tasty_utils::id::WorkspaceId;

use super::super::workflow::record::{
    self, Blocking, HeadJob, JobRecord, NotStarted, RunHead, RunState,
};
use super::super::workflow::resources::{self, NoProbe, SessionProbe};
use super::super::workflow::result;
use super::super::workflow::run::{JobState, RUN_RECORD_FORMAT, StartWhen, job_of, run_of};
use super::super::workflow::staged::StagedMemory;
use super::super::{SkipReason, TASK_GRAPH_RECORD_FORMAT, Task, TaskId, TaskState};
use super::{TaskStore, WorkflowPlan, graph_key};
use crate::{AgentError, Result};

/// 판정 한 번의 결과.
#[derive(Debug, Default, Clone)]
pub struct JudgeReport {
    /// 이번에 연 job.
    pub opened: Vec<String>,
    /// 이번에 종결한 job 과 그 상태.
    pub finished: Vec<(String, JobState)>,
    /// 이번 판정으로 모든 job 이 종결됐다.
    pub run_finished: bool,
    /// 이번 판정이 상태를 바꾼 task.
    pub tasks: Vec<Task>,
    /// 확정한 쓰기 수. 0 이면 바꿀 것이 없었다.
    pub written: usize,
}

fn batch_error(e: tasty_memory::BatchFailure) -> AgentError {
    AgentError::from(e.error)
}

/// task 가 모두 종결된 job 의 상태. 미회복 실패가 남으면 failed, cancelled·skip 이 섞이면 cancelled.
fn classify(tasks: &[Task]) -> JobState {
    match super::super::workflow::terminal_rollup(tasks) {
        "succeeded" => JobState::Succeeded,
        "failed" | "partially_failed" => JobState::Failed,
        _ => JobState::Cancelled,
    }
}

impl TaskStore<'_> {
    /// 검증한 실행을 원자 묶음 하나로 접수한다. 실패하면 아무 행도 남지 않는다. job 은 아직 열지
    /// 않는다(이어서 [`Self::judge_workflow_run`] 이 연다).
    pub fn submit_workflow(&mut self, plan: &WorkflowPlan) -> Result<()> {
        let (owner, seq) = (self.owner.clone(), self.seq);
        let ws = plan.workspace_id;
        let mut staged = StagedMemory::new(&mut *self.mem);
        {
            let mut store = TaskStore::new(&mut staged, owner.clone(), seq);
            for t in plan.tasks() {
                store.put(t)?;
            }
            let head = RunHead {
                record_format: RUN_RECORD_FORMAT.to_string(),
                run_id: plan.run_id.clone(),
                name: plan.name.clone(),
                created_at: plan.created_at,
                durability: plan.durability,
                request_key: plan.request_key.clone(),
                state: RunState::Open,
                finished_at: None,
                jobs: plan
                    .jobs
                    .iter()
                    .map(|j| HeadJob {
                        id: j.id.clone(),
                        needs: j.needs.clone(),
                        start_when: j.start_when,
                        graph_id: j.graph.graph_id.clone(),
                        result: j.result.clone(),
                        resources: j.resources.clone(),
                    })
                    .collect(),
            };
            record::put_record(
                store.mem,
                &owner,
                ws,
                &record::run_key(&plan.run_id)?,
                &head,
            )?;
            for j in &plan.jobs {
                let rec = JobRecord::pending(&plan.run_id, &j.id, &j.graph.graph_id);
                record::put_record(
                    store.mem,
                    &owner,
                    ws,
                    &record::job_key(&plan.run_id, &j.id)?,
                    &rec,
                )?;
            }
        }
        staged.commit().map_err(batch_error)?;
        Ok(())
    }

    /// 실행 하나를 판정하고 필요한 쓰기를 원자 묶음 하나로 확정한다. 실행이 없거나 이미 종결이면
    /// 아무것도 쓰지 않는다.
    pub fn judge_workflow_run(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        now_ms: u64,
    ) -> Result<JudgeReport> {
        self.judge_workflow_run_with(ws, run_id, now_ms, &NoProbe)
    }

    /// [`Self::judge_workflow_run`] 에 미리 잰 세션 상태를 준다. 세션을 연 리소스가 있는 job 은
    /// 그 세션을 job 의 마지막 task 가 끝난 뒤에 잰 값이 있어야 종결한다.
    pub fn judge_workflow_run_with(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        now_ms: u64,
        probe: &dyn SessionProbe,
    ) -> Result<JudgeReport> {
        let (owner, seq) = (self.owner.clone(), self.seq);
        let mut staged = StagedMemory::new(&mut *self.mem);
        let mut report = {
            let mut store = TaskStore::new(&mut staged, owner, seq);
            store.judge_in_memory(ws, run_id, now_ms, probe)?
        };
        report.written = staged.commit().map_err(batch_error)?;
        Ok(report)
    }

    /// 종결되지 않은 실행 전체를 판정한다. 한 실행의 실패(읽지 못한 머리 포함)는 다른 실행을 막지
    /// 않는다.
    pub fn judge_open_workflow_runs(
        &mut self,
        ws: WorkspaceId,
        now_ms: u64,
    ) -> Result<Vec<(String, Result<JudgeReport>)>> {
        self.judge_open_workflow_runs_with(ws, now_ms, &NoProbe)
    }

    /// [`Self::judge_open_workflow_runs`] 에 미리 잰 세션 상태를 준다.
    pub fn judge_open_workflow_runs_with(
        &mut self,
        ws: WorkspaceId,
        now_ms: u64,
        probe: &dyn SessionProbe,
    ) -> Result<Vec<(String, Result<JudgeReport>)>> {
        let list = record::list_heads(&*self.mem, ws)?;
        // 읽지 못한 머리는 그 실행만의 오류로 돌려주고 나머지 실행은 판정한다.
        let mut out: Vec<(String, Result<JudgeReport>)> = list
            .broken
            .into_iter()
            .map(|(run_id, e)| (run_id, Err(e)))
            .collect();
        for h in list.heads.into_iter().filter(|h| h.state == RunState::Open) {
            let r = self.judge_workflow_run_with(ws, &h.run_id, now_ms, probe);
            out.push((h.run_id, r));
        }
        Ok(out)
    }

    pub(super) fn judge_in_memory(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        now_ms: u64,
        probe: &dyn SessionProbe,
    ) -> Result<JudgeReport> {
        let mut report = JudgeReport::default();
        let Some(mut head) = record::read_head(&*self.mem, ws, run_id)? else {
            return Ok(report);
        };
        if head.state == RunState::Finished {
            return Ok(report);
        }
        // 한 job 의 판정이 다른 job 의 판정 근거를 바꾸므로(열자마자 종결, 종결 뒤 뒤 job) 바뀐 것이
        // 없을 때까지 다시 훑는다. job 하나는 많아야 두 번(열림, 종결) 바뀌므로 2×job+1 번 안에
        // 끝난다. 그 수를 넘으면 불변식이 깨진 것이라 저장소를 붙잡지 않고 멈춘다(다음 판정이 잇는다).
        let max_passes = 2 * head.jobs.len() + 1;
        let mut passes = 0;
        loop {
            passes += 1;
            if passes > max_passes {
                tracing::warn!(
                    run_id,
                    passes = max_passes,
                    "workflow judgment did not settle"
                );
                break;
            }
            let tasks: Vec<Task> = self
                .list(ws)?
                .into_iter()
                .filter(|t| run_of(t) == Some(run_id))
                .collect();
            let mut changed = false;
            for job in &head.jobs {
                changed |=
                    self.judge_job(ws, run_id, &head, job, &tasks, now_ms, probe, &mut report)?;
            }
            if !changed {
                break;
            }
        }
        let mut all_terminal = true;
        for job in &head.jobs {
            all_terminal &= self.job_state(ws, run_id, job)?.is_terminal();
        }
        if all_terminal {
            head.state = RunState::Finished;
            head.finished_at = Some(now_ms);
            let owner = self.owner.clone();
            record::put_record(self.mem, &owner, ws, &record::run_key(run_id)?, &head)?;
            report.run_finished = true;
        }
        Ok(report)
    }

    /// 같은 실행의 job 결과 문서. job 이 종결되지 않았거나 레코드가 없으면 없다. `from_job` 해석이 쓴다.
    pub fn workflow_job_result(
        &self,
        ws: WorkspaceId,
        run_id: &str,
        job_id: &str,
    ) -> Option<serde_json::Value> {
        record::read_job(&*self.mem, ws, run_id, job_id)
            .ok()
            .flatten()
            .filter(|r| r.state.is_terminal())
            .and_then(|r| r.result)
    }

    /// 종결한 job 의 결과 문서를 job 레코드에 굳힌다. 문서는 job 레코드가 memory 항목 상한 안에
    /// 들도록 줄인다.
    fn freeze_result(
        &self,
        ws: WorkspaceId,
        job: &HeadJob,
        rec: &mut JobRecord,
        returned: Option<serde_json::Value>,
    ) -> Result<()> {
        rec.result = None;
        let envelope = serde_json::to_vec(&*rec)?.len();
        let limit = result::doc_limit(self.mem.config().entry_max_bytes, envelope);
        let lookup = |id: &TaskId| self.get(ws, id).ok().flatten();
        rec.result = Some(result::build(
            rec.state,
            &job.result,
            &lookup,
            limit,
            returned,
        ));
        Ok(())
    }

    /// 열린 실행에서 곧 종결할 job 이 돌려줄 수 있는 세션 `(provider, surface)`. 판정 전에 이
    /// 세션들의 상태를 재서 [`Self::judge_open_workflow_runs_with`] 에 준다.
    pub fn workflow_sessions_to_measure(&self, ws: WorkspaceId) -> Result<Vec<(String, u32)>> {
        let mut out: Vec<(String, u32)> = Vec::new();
        for head in record::list_heads(&*self.mem, ws)?.heads {
            if head.state != RunState::Open {
                continue;
            }
            for job in head.jobs.iter().filter(|j| !j.resources.is_empty()) {
                if self.job_state(ws, &head.run_id, job)?.is_terminal() {
                    continue;
                }
                for plan in job.resources.values() {
                    let session = self
                        .get(ws, &plan.opened_by)?
                        .as_ref()
                        .and_then(resources::session_of_opener);
                    if let Some(session) = session
                        && !out.contains(&session)
                    {
                        out.push(session);
                    }
                }
            }
        }
        Ok(out)
    }

    fn job_state(&self, ws: WorkspaceId, run_id: &str, job: &HeadJob) -> Result<JobState> {
        Ok(record::read_job(&*self.mem, ws, run_id, &job.id)?
            .map_or(JobState::Pending, |r| r.state))
    }

    /// job 하나를 판정한다. 바꾼 것이 있으면 참.
    #[allow(clippy::too_many_arguments)] // reason: 실행 문맥과 보고를 함께 넘기는 내부 단계
    fn judge_job(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        head: &RunHead,
        job: &HeadJob,
        tasks: &[Task],
        now_ms: u64,
        probe: &dyn SessionProbe,
        report: &mut JudgeReport,
    ) -> Result<bool> {
        let key = record::job_key(run_id, &job.id)?;
        let mut rec = record::read_job(&*self.mem, ws, run_id, &job.id)?
            .unwrap_or_else(|| JobRecord::pending(run_id, &job.id, &job.graph_id));
        if rec.state.is_terminal() {
            return Ok(false);
        }
        let job_tasks: Vec<&Task> = tasks
            .iter()
            .filter(|t| job_of(t) == Some(job.id.as_str()))
            .collect();
        let owner = self.owner.clone();
        let scope = Scope::Workspace(ws);
        // 이미 활성화된 job 은 다시 열지 않는다. job 레코드만 활성화 레코드에 맞추고 종결을 본다.
        if let Some(activation) = self.mem.get(&scope, &graph_key(&job.graph_id)?)? {
            let mut dirty = false;
            if rec.state == JobState::Pending {
                rec.state = JobState::Active;
                rec.opened_at = match activation.value {
                    MemoryValue::Json(v) => v.get("activated_at").and_then(|a| a.as_u64()),
                    _ => None,
                };
                dirty = true;
            }
            if !job_tasks.is_empty() && job_tasks.iter().all(|t| t.state.is_terminal()) {
                // 돌려줄 세션은 마지막 task 가 끝난 뒤에 잰 상태로 정한다. 잰 값이 없으면 종결을
                // 다음 판정으로 미룬다.
                let returned = if job.resources.is_empty() {
                    Some(None)
                } else {
                    let since = job_tasks.iter().filter_map(|t| t.finished_at).max();
                    let lookup = |id: &TaskId| self.get(ws, id).ok().flatten();
                    resources::settle(&job.resources, &lookup, probe, since.unwrap_or(0)).map(Some)
                };
                if let Some(returned) = returned {
                    let owned: Vec<Task> = job_tasks.iter().map(|t| (*t).clone()).collect();
                    rec.state = classify(&owned);
                    rec.finished_at = Some(now_ms);
                    self.freeze_result(ws, job, &mut rec, returned)?;
                    report.finished.push((job.id.clone(), rec.state));
                    dirty = true;
                }
            }
            if dirty {
                record::put_record(self.mem, &owner, ws, &key, &rec)?;
            }
            return Ok(dirty);
        }
        let mut needs = Vec::with_capacity(job.needs.len());
        for n in &job.needs {
            let state =
                record::read_job(&*self.mem, ws, run_id, n)?.map_or(JobState::Pending, |r| r.state);
            if !state.is_terminal() {
                return Ok(false);
            }
            needs.push(Blocking {
                job: n.clone(),
                state,
            });
        }
        let open = match job.start_when {
            StartWhen::AllFinished => true,
            StartWhen::AllSucceeded => needs.iter().all(|b| b.state == JobState::Succeeded),
        };
        if open {
            let ids: Vec<TaskId> = job_tasks.iter().map(|t| t.id.clone()).collect();
            let activation = json!({
                "record_format": TASK_GRAPH_RECORD_FORMAT,
                "graph_id": job.graph_id,
                "task_ids": ids,
                "activated_at": now_ms,
                "durability": head.durability,
            });
            self.mem.put(
                &owner,
                &scope,
                &graph_key(&job.graph_id)?,
                &MemoryValue::Json(activation),
                &PutOpts::default(),
            )?;
            report
                .tasks
                .extend(self.settle_graph_tasks(ws, &ids, now_ms)?);
            rec.state = JobState::Active;
            rec.opened_at = Some(now_ms);
            report.opened.push(job.id.clone());
        } else {
            for t in job_tasks.iter().filter(|t| !t.state.is_terminal()) {
                let mut skipped = (*t).clone();
                skipped.state = TaskState::Skipped;
                skipped.skip = Some(SkipReason::JobNotStarted);
                skipped.finished_at = Some(now_ms);
                self.put(&skipped)?;
                report.tasks.push(skipped);
            }
            rec.state = JobState::NotStarted;
            rec.finished_at = Some(now_ms);
            rec.not_started = Some(NotStarted {
                blocking: needs
                    .into_iter()
                    .filter(|b| b.state != JobState::Succeeded)
                    .collect(),
            });
            self.freeze_result(ws, job, &mut rec, None)?;
            report.finished.push((job.id.clone(), JobState::NotStarted));
        }
        record::put_record(self.mem, &owner, ws, &key, &rec)?;
        Ok(true)
    }
}
