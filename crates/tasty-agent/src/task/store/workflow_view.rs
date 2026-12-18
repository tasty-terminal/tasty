//! workflow 실행 조회 — job 층(상태·시작 조건·시작하지 않은 이유·결과)과 판정 대기 표시.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use serde_json::Value;
use tasty_utils::id::WorkspaceId;

use super::super::workflow::record::{self, Blocking, RunState};
use super::super::workflow::run::{JobState, StartWhen, job_of, run_of};
use super::super::workflow::staged::StagedMemory;
use super::super::workflow::{
    WorkflowSummary, blocked_ids, group_tasks_into_workflows_named, summarize_run,
};
use super::super::{GraphDurability, Task, TaskId};
use super::TaskStore;
use crate::Result;

/// 실행 하나의 조회 결과.
#[derive(Debug, Clone, Serialize)]
pub struct RunView {
    pub run_id: String,
    pub name: Option<String>,
    pub state: RunState,
    pub created_at: u64,
    pub finished_at: Option<u64>,
    pub durability: GraphDurability,
    pub request_key: Option<String>,
    /// 제출 때 검증한 workflow 입력 값. 입력 선언이 없으면 싣지 않는다.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub inputs: Value,
    /// job 상태별 job 수. 상태 여섯을 모두 싣는다. 실행 집계는 task 수가 아니라 이것이다.
    pub job_state_counts: BTreeMap<&'static str, usize>,
    pub jobs: Vec<JobView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<super::super::workflow::call::Parent>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub children: BTreeMap<String, Vec<String>>,
}

/// 실행에 속한 task 의 소속과 그 job 의 지금 상태. task 목록·단건 조회에 함께 싣는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunMembership {
    pub run_id: String,
    pub job_id: String,
    /// job 기록을 읽지 못하면(손상, 다른 형식) `None` 이다. 그 task 만 상태 없이 싣고 목록은 계속한다.
    pub job_state: Option<JobState>,
}

const JOB_STATES: [JobState; 6] = [
    JobState::Pending,
    JobState::Active,
    JobState::Succeeded,
    JobState::Failed,
    JobState::Cancelled,
    JobState::NotStarted,
];

/// job 하나의 조회 결과.
#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub graph_id: String,
    pub state: JobState,
    pub opened_at: Option<u64>,
    pub finished_at: Option<u64>,
    /// 시작하지 않은 job 을 막은 선행 job 과 그 상태.
    pub not_started: Option<Vec<Blocking>>,
    /// 종결한 job 의 결과 문서.
    pub result: Option<Value>,
    pub task_ids: Vec<TaskId>,
    /// 열린 job 이 기다리는 task 와 그 상태. 막힌 대기는 `blocked` 다.
    pub waiting_on: Vec<WaitingOn>,
    /// 다음 판정이 이 job 을 열거나 종결한다. runner 가 멈춘 workspace 에서는 다음 판정까지 남는다.
    pub judgment_pending: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WaitingOn {
    pub task: TaskId,
    pub state: String,
}

impl TaskStore<'_> {
    /// workspace 의 task 전체와 그것을 묶은 workflow 목록(`run`·`keyed`·`connected`). 목록·단건
    /// 조회와 화면이 함께 쓴다. 실행의 이름은 실행 머리에서 읽는다. 읽지 못한 머리의 실행은 이름
    /// 자리에 실행 id 를 쓰고 목록에 남긴다(그 실행의 단건 조회가 오류를 낸다). 실행에 속한 task 가
    /// 없으면 머리를 읽지 않는다.
    pub fn workflow_groups(&self, ws: WorkspaceId) -> Result<(Vec<Task>, Vec<WorkflowSummary>)> {
        let tasks = self.list(ws)?;
        let mut names: HashMap<String, String> = HashMap::new();
        if tasks.iter().any(|t| run_of(t).is_some()) {
            let list = record::list_heads(&*self.mem, ws)?;
            for (run_id, error) in &list.broken {
                tracing::warn!(%error, run_id, "workflow run head unreadable; listed under its id");
            }
            names.extend(
                list.heads
                    .into_iter()
                    .filter_map(|h| h.name.map(|name| (h.run_id, name))),
            );
        }
        let groups =
            group_tasks_into_workflows_named(&tasks, &|_, run_id| names.get(run_id).cloned());
        Ok((tasks, groups))
    }

    /// 실행 하나의 요약·task·job 층. 실행이 없으면 없다. 판정 대기는 판정을 메모리에서만 돌려 보고
    /// 쓰지 않는다.
    pub fn workflow_run_view(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        now_ms: u64,
    ) -> Result<Option<(WorkflowSummary, Vec<Task>, RunView)>> {
        let Some(head) = record::read_head(&*self.mem, ws, run_id)? else {
            return Ok(None);
        };
        let all = self.list(ws)?;
        let summary = summarize_run(&all, ws, run_id, head.name.as_deref());
        let blocked = blocked_ids(&all);
        let tasks: Vec<Task> = all
            .into_iter()
            .filter(|t| run_of(t) == Some(run_id))
            .collect();
        let view = self.run_view_of(ws, head, &tasks, &blocked, now_ms)?;
        Ok(Some((summary, tasks, view)))
    }

    /// 머리 하나의 job 층. `tasks` 는 그 실행의 task, `blocked` 는 막힌 대기의 task id 다.
    fn run_view_of(
        &mut self,
        ws: WorkspaceId,
        head: record::RunHead,
        tasks: &[Task],
        blocked: &std::collections::BTreeSet<String>,
        now_ms: u64,
    ) -> Result<RunView> {
        let pending = self.pending_judgment(ws, &head.run_id, now_ms)?;
        let mut jobs = Vec::with_capacity(head.jobs.len());
        for job in &head.jobs {
            let rec = record::read_job(&*self.mem, ws, &head.run_id, &job.id)?;
            let state = rec.as_ref().map_or(JobState::Pending, |r| r.state);
            let mut task_ids: Vec<TaskId> = tasks
                .iter()
                .filter(|t| job_of(t) == Some(job.id.as_str()))
                .map(|t| t.id.clone())
                .collect();
            task_ids.sort();
            let waiting_on = if state == JobState::Active {
                tasks
                    .iter()
                    .filter(|t| job_of(t) == Some(job.id.as_str()) && !t.state.is_terminal())
                    .map(|t| WaitingOn {
                        task: t.id.clone(),
                        state: if blocked.contains(t.id.as_str()) {
                            "blocked".to_string()
                        } else {
                            t.state.name().to_string()
                        },
                    })
                    .collect()
            } else {
                Vec::new()
            };
            jobs.push(JobView {
                id: job.id.clone(),
                needs: job.needs.clone(),
                start_when: job.start_when,
                graph_id: job.graph_id.clone(),
                state,
                opened_at: rec.as_ref().and_then(|r| r.opened_at),
                finished_at: rec.as_ref().and_then(|r| r.finished_at),
                not_started: rec
                    .as_ref()
                    .and_then(|r| r.not_started.as_ref())
                    .map(|n| n.blocking.clone()),
                result: rec.and_then(|r| r.result),
                task_ids,
                waiting_on,
                judgment_pending: pending.contains(&job.id),
            });
        }
        let mut job_state_counts: BTreeMap<&'static str, usize> =
            JOB_STATES.iter().map(|s| (s.name(), 0)).collect();
        for job in &jobs {
            *job_state_counts.entry(job.state.name()).or_default() += 1;
        }
        let view = RunView {
            job_state_counts,
            run_id: head.run_id,
            name: head.name,
            state: head.state,
            created_at: head.created_at,
            finished_at: head.finished_at,
            durability: head.durability,
            request_key: head.request_key,
            inputs: head.inputs,
            parent: head.parent,
            children: head.children,
            jobs,
        };
        Ok(view)
    }

    /// [`Self::workflow_groups`] 에 실행마다의 job 층을 더한다. 화면이 한 번의 읽기로 목록과 그래프를
    /// 함께 그린다. 머리를 읽지 못한 실행은 job 층 없이 목록에만 남는다.
    pub fn workflow_groups_with_runs(
        &mut self,
        ws: WorkspaceId,
        now_ms: u64,
    ) -> Result<(Vec<Task>, Vec<WorkflowSummary>, Vec<RunView>)> {
        let (tasks, groups) = self.workflow_groups(ws)?;
        let mut runs = Vec::new();
        if tasks.iter().any(|t| run_of(t).is_some()) {
            let blocked = blocked_ids(&tasks);
            for head in record::list_heads(&*self.mem, ws)?.heads {
                let own: Vec<Task> = tasks
                    .iter()
                    .filter(|t| run_of(t) == Some(head.run_id.as_str()))
                    .cloned()
                    .collect();
                if !own.is_empty() {
                    runs.push(self.run_view_of(ws, head, &own, &blocked, now_ms)?);
                }
            }
        }
        Ok((tasks, groups, runs))
    }

    /// 실행에 속한 task 마다 소속과 job 상태. 실행 밖 task 는 싣지 않는다. job 레코드가 없으면
    /// `pending` 이다(접수와 같은 묶음에서 쓰므로 정상 경로에서는 늘 있다). job 레코드를 읽지 못하면
    /// 그 job 의 task 만 상태 없이 싣고 warn 로그를 남긴다. 기록 하나가 목록 전체를 막지 않는다.
    pub fn run_memberships(
        &self,
        ws: WorkspaceId,
        tasks: &[Task],
    ) -> Result<HashMap<TaskId, RunMembership>> {
        let mut states: HashMap<(String, String), Option<JobState>> = HashMap::new();
        let mut out = HashMap::new();
        for t in tasks {
            let (Some(run), Some(job)) = (run_of(t), job_of(t)) else {
                continue;
            };
            let key = (run.to_string(), job.to_string());
            let job_state = match states.get(&key) {
                Some(s) => *s,
                None => {
                    let s = match record::read_job(&*self.mem, ws, run, job) {
                        Ok(rec) => Some(rec.map_or(JobState::Pending, |r| r.state)),
                        Err(error) => {
                            tracing::warn!(
                                %error,
                                run_id = run,
                                job_id = job,
                                "workflow job record unreadable; task listed without its job state"
                            );
                            None
                        }
                    };
                    states.insert(key, s);
                    s
                }
            };
            out.insert(
                t.id.clone(),
                RunMembership {
                    run_id: run.to_string(),
                    job_id: job.to_string(),
                    job_state,
                },
            );
        }
        Ok(out)
    }

    /// 지금 판정하면 열리거나 종결될 job. 쓰기를 모으기만 하고 확정하지 않는다.
    fn pending_judgment(
        &mut self,
        ws: WorkspaceId,
        run_id: &str,
        now_ms: u64,
    ) -> Result<Vec<String>> {
        let (owner, seq) = (self.owner.clone(), self.seq);
        let mut staged = StagedMemory::new(&mut *self.mem);
        let report = {
            let mut store = TaskStore::new(&mut staged, owner, seq);
            store.judge_in_memory(ws, run_id, now_ms)?
        };
        drop(staged);
        let mut out = report.opened;
        out.extend(report.finished.into_iter().map(|(j, _)| j));
        Ok(out)
    }

    /// `request_key` 로 접수한 실행 id. 오래된 것부터. 읽지 못한 머리는 키를 알 수 없으므로 건너뛰고
    /// 남긴다(그 실행의 단건 조회가 오류를 낸다).
    pub fn workflow_runs_by_request_key(&self, ws: WorkspaceId, key: &str) -> Result<Vec<String>> {
        Ok(self
            .heads_by_request_key(ws, key)?
            .into_iter()
            .map(|h| h.run_id)
            .collect())
    }

    /// `request_key` 로 접수한 실행의 요약. 오래된 것부터. 요약은 실행 머리와 그 실행의 task 로만
    /// 만들고 job 기록은 읽지 않는다. 그래서 job 기록 하나를 읽지 못해도 그 실행이 목록에 남는다
    /// (제출 응답을 잃은 호출자가 키로 실행을 찾는 경로).
    pub fn workflow_run_summaries_by_request_key(
        &self,
        ws: WorkspaceId,
        key: &str,
    ) -> Result<Vec<WorkflowSummary>> {
        let heads = self.heads_by_request_key(ws, key)?;
        if heads.is_empty() {
            return Ok(Vec::new());
        }
        let all = self.list(ws)?;
        Ok(heads
            .iter()
            .map(|h| summarize_run(&all, ws, &h.run_id, h.name.as_deref()))
            .collect())
    }

    fn heads_by_request_key(&self, ws: WorkspaceId, key: &str) -> Result<Vec<record::RunHead>> {
        let list = record::list_heads(&*self.mem, ws)?;
        for (run_id, error) in &list.broken {
            tracing::warn!(%error, run_id, "workflow run head unreadable; skipped in request key lookup");
        }
        let mut heads = list.heads;
        heads.retain(|h| h.request_key.as_deref() == Some(key));
        heads.sort_by(|a, b| (a.created_at, &a.run_id).cmp(&(b.created_at, &b.run_id)));
        Ok(heads)
    }
}
