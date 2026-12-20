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
use super::super::{
    timing::{Timing, wall},
    workflow::Attention,
};
use super::TaskStore;
use crate::Result;

/// 실행 하나의 조회 결과.
#[derive(Debug, Clone, Serialize)]
pub struct RunView {
    pub timing: Timing,
    pub attention: Vec<Attention>,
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

/// `request_key` 로 찾은 실행.
#[derive(Debug, Default)]
pub struct RunsByKey {
    pub runs: Vec<WorkflowSummary>,
    /// 읽지 못해 이 키의 실행인지 모르는 기록.
    pub unreadable: Vec<UnreadableRun>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnreadableRun {
    pub workspace_id: WorkspaceId,
    pub run_id: String,
    pub error: String,
}

/// 목록에서 실행마다 workspace 전체를 다시 걸으며 task 본문과 결과를 복제하지 않는다.
#[derive(Default)]
struct RunIndex<'a> {
    tasks: HashMap<&'a str, Vec<&'a Task>>,
    children: HashMap<&'a str, Vec<&'a str>>,
    blocked: std::collections::BTreeSet<String>,
}

impl<'a> RunIndex<'a> {
    fn new(tasks: &'a [Task], heads: &'a [record::RunHead]) -> Self {
        let mut index = Self {
            blocked: blocked_ids(tasks),
            ..Self::default()
        };
        for t in tasks {
            if let Some(id) = run_of(t) {
                index.tasks.entry(id).or_default().push(t);
            }
        }
        for h in heads {
            index.children.insert(
                &h.run_id,
                h.children.values().flatten().map(String::as_str).collect(),
            );
        }
        index
    }
    fn overview(&self, head: &record::RunHead, now: u64) -> (Timing, Vec<Attention>) {
        let mut tasks = Vec::new();
        let mut attention = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![head.run_id.as_str()];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(own) = self.tasks.get(id) {
                let workflow = format!("w:{id}");
                for t in own {
                    tasks.push(*t);
                    let recovered =
                        super::super::workflow::recovered_by_fallback(t, own, &mut Vec::new());
                    if let Some(a) =
                        Attention::of(t, &workflow, self.blocked.contains(&t.id), recovered)
                    {
                        attention.push(a);
                    }
                }
            }
            if let Some(ids) = self.children.get(id) {
                stack.extend(ids.iter().rev().copied());
            }
        }
        (
            wall(
                tasks.into_iter(),
                head.created_at,
                head.finished_at.unwrap_or(now),
            ),
            attention,
        )
    }
}

impl TaskStore<'_> {
    /// workspace 의 task 전체와 그것을 묶은 workflow 목록(`run`·`keyed`·`connected`). 목록·단건
    /// 조회와 화면이 함께 쓴다. 실행의 이름은 실행 머리에서 읽는다. 읽지 못한 머리의 실행은 이름
    /// 자리에 실행 id 를 쓰고 목록에 남긴다(그 실행의 단건 조회가 오류를 낸다). 실행에 속한 task 가
    /// 없으면 머리를 읽지 않는다.
    pub fn workflow_groups(&self, ws: WorkspaceId) -> Result<(Vec<Task>, Vec<WorkflowSummary>)> {
        let tasks = self.list(ws)?;
        let (groups, _) = self.groups_and_heads(ws, &tasks)?;
        Ok((tasks, groups))
    }

    fn groups_and_heads(
        &self,
        ws: WorkspaceId,
        tasks: &[Task],
    ) -> Result<(Vec<WorkflowSummary>, Vec<record::RunHead>)> {
        let heads = if tasks.iter().any(|t| run_of(t).is_some()) {
            let list = record::list_heads(&*self.mem, ws)?;
            for broken in &list.broken {
                tracing::warn!(error = %broken.error, run_id = %broken.run_id, "workflow run head unreadable; listed under its id");
            }
            list.heads
        } else {
            vec![]
        };
        let names: HashMap<_, _> = heads
            .iter()
            .filter_map(|h| h.name.as_ref().map(|name| (h.run_id.as_str(), name)))
            .collect();
        let groups =
            group_tasks_into_workflows_named(tasks, &|_, id| names.get(id).copied().cloned());
        Ok((groups, heads))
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
        let heads = if head.children.is_empty() {
            vec![]
        } else {
            record::list_heads(&*self.mem, ws)?.heads
        };
        let index = RunIndex::new(&all, &heads);
        let view = self.run_view_of(ws, head, &index, now_ms)?;
        let tasks: Vec<Task> = all
            .into_iter()
            .filter(|t| run_of(t) == Some(run_id))
            .collect();

        Ok(Some((summary, tasks, view)))
    }

    /// 머리 하나의 job 층. `tasks` 는 그 실행의 task, `blocked` 는 막힌 대기의 task id 다.
    fn run_view_of(
        &mut self,
        ws: WorkspaceId,
        head: record::RunHead,
        index: &RunIndex<'_>,
        now_ms: u64,
    ) -> Result<RunView> {
        let (timing, attention) = index.overview(&head, now_ms);
        let tasks = index
            .tasks
            .get(head.run_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let blocked = &index.blocked;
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
            timing,
            attention,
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
        let tasks = self.list(ws)?;
        let (groups, heads) = self.groups_and_heads(ws, &tasks)?;
        let mut runs = Vec::new();
        if !heads.is_empty() {
            let index = RunIndex::new(&tasks, &heads);
            for head in &heads {
                if index.tasks.contains_key(head.run_id.as_str()) {
                    runs.push(self.run_view_of(ws, head.clone(), &index, now_ms)?);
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

    /// `request_key` 로 접수한 실행 id. 오래된 것부터. 읽지 못한 머리는 건너뛰고 로그로 남긴다.
    pub fn workflow_runs_by_request_key(&self, ws: WorkspaceId, key: &str) -> Result<Vec<String>> {
        Ok(self
            .heads_by_request_key(ws, key)?
            .0
            .into_iter()
            .map(|h| h.run_id)
            .collect())
    }

    /// `request_key` 로 접수한 실행의 요약. 오래된 것부터. 요약은 실행 머리와 그 실행의 task 로만
    /// 만들고 job 기록은 읽지 않는다. 그래서 job 기록 하나를 읽지 못해도 그 실행이 목록에 남는다
    /// (제출 응답을 잃은 호출자가 키로 실행을 찾는 경로). 읽지 못한 머리 가운데 이 키의 실행일 수 있는
    /// 것은 따로 돌려준다. 그런 것이 있으면 요약이 비었어도 실행이 없다고 할 수 없다.
    pub fn workflow_run_summaries_by_request_key(
        &self,
        ws: WorkspaceId,
        key: &str,
    ) -> Result<RunsByKey> {
        let (heads, broken) = self.heads_by_request_key(ws, key)?;
        let unreadable = broken
            .into_iter()
            .map(|broken| UnreadableRun {
                workspace_id: ws,
                run_id: broken.run_id,
                error: broken.error.to_string(),
            })
            .collect();
        if heads.is_empty() {
            return Ok(RunsByKey {
                runs: Vec::new(),
                unreadable,
            });
        }
        let all = self.list(ws)?;
        let runs = heads
            .iter()
            .map(|h| summarize_run(&all, ws, &h.run_id, h.name.as_deref()))
            .collect();
        Ok(RunsByKey { runs, unreadable })
    }

    /// 이 키로 접수한 머리와, 읽지 못해 이 키의 것인지 모르는 머리.
    fn heads_by_request_key(
        &self,
        ws: WorkspaceId,
        key: &str,
    ) -> Result<(Vec<record::RunHead>, Vec<record::BrokenHead>)> {
        let mut list = record::list_heads(&*self.mem, ws)?;
        list.broken.retain(|broken| broken.may_have_key(key));
        for broken in &list.broken {
            tracing::warn!(error = %broken.error, run_id = %broken.run_id, "workflow run head unreadable in a request key lookup");
        }
        let mut heads = list.heads;
        heads.retain(|h| h.request_key.as_deref() == Some(key));
        heads.sort_by(|a, b| (a.created_at, &a.run_id).cmp(&(b.created_at, &b.run_id)));
        Ok((heads, list.broken))
    }
}
