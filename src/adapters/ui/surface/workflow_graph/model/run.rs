//! workflow 실행(run)의 job 층을 화면 데이터로 바꾼다. job 은 자기 색 없이 task 상태 하나의 모양을 빌린다.

use tasty_agent::task::workflow::record::RunState;
use tasty_agent::task::workflow::run::{JobState, StartWhen};
use tasty_agent::task::{JobView, RunView};
use tasty_dag_layout::{RunJob, RunShape};

use super::WorkflowStatus;
use crate::i18n::{t, t_fmt, t_fmt2};

/// job 상태 여섯.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Active,
    Succeeded,
    Failed,
    Cancelled,
    NotStarted,
}

impl JobStatus {
    pub fn from_state(state: JobState) -> Self {
        match state {
            JobState::Pending => JobStatus::Pending,
            JobState::Active => JobStatus::Active,
            JobState::Succeeded => JobStatus::Succeeded,
            JobState::Failed => JobStatus::Failed,
            JobState::Cancelled => JobStatus::Cancelled,
            JobState::NotStarted => JobStatus::NotStarted,
        }
    }

    /// 빌리는 task 상태 모양: 대기는 waiting, 활성은 running, 미시작은 skipped.
    pub fn tone(self) -> WorkflowStatus {
        match self {
            JobStatus::Pending => WorkflowStatus::Waiting,
            JobStatus::Active => WorkflowStatus::Running,
            JobStatus::Succeeded => WorkflowStatus::Succeeded,
            JobStatus::Failed => WorkflowStatus::Failed,
            JobStatus::Cancelled => WorkflowStatus::Cancelled,
            JobStatus::NotStarted => WorkflowStatus::Skipped,
        }
    }

    pub fn glyph(self) -> &'static str {
        self.tone().glyph()
    }

    /// 종결 상태. 실행 집계의 완료 수가 이것을 센다.
    pub fn is_final(self) -> bool {
        !matches!(self, JobStatus::Pending | JobStatus::Active)
    }

    /// succeeded 가 아닌 종결. 모두 성공을 요구하는 뒤 job 을 막는다.
    pub fn is_dead(self) -> bool {
        matches!(
            self,
            JobStatus::Failed | JobStatus::Cancelled | JobStatus::NotStarted
        )
    }

    /// 머리 띠 라벨. 머리 띠가 대문자로 그린다.
    fn status_label(self) -> &'static str {
        match self {
            JobStatus::Pending => t("workflow.job_status.pending"),
            JobStatus::Active => t("workflow.job_status.active"),
            JobStatus::Succeeded => t("workflow.job_status.succeeded"),
            JobStatus::Failed => t("workflow.job_status.failed"),
            JobStatus::Cancelled => t("workflow.job_status.cancelled"),
            JobStatus::NotStarted => t("workflow.job_status.not_started"),
        }
    }

    /// 호버·상세의 문장형 라벨.
    pub fn tooltip_label(self) -> &'static str {
        match self {
            JobStatus::Pending => t("workflow.job_tooltip.pending"),
            JobStatus::Active => t("workflow.job_tooltip.active"),
            JobStatus::Succeeded => t("workflow.job_tooltip.succeeded"),
            JobStatus::Failed => t("workflow.job_tooltip.failed"),
            JobStatus::Cancelled => t("workflow.job_tooltip.cancelled"),
            JobStatus::NotStarted => t("workflow.job_tooltip.not_started"),
        }
    }
}

/// job 하나가 화면에 필요로 하는 전부.
#[derive(Debug, Clone)]
pub struct JobData {
    pub id: String,
    pub status: JobStatus,
    /// 시작 조건이 "모두 종결"인가. 아니면 "모두 성공"이다.
    pub all_finished: bool,
    /// 필요로 하는 job 의 인덱스.
    pub needs: Vec<usize>,
    /// 시작하지 않은 job 을 막은 선행 job 과 그 상태.
    pub blocking: Vec<(String, JobStatus)>,
    /// 열린 job 이 기다리는 task 의 노드 인덱스.
    pub waiting_on: Vec<usize>,
    /// task 는 모두 종결했지만 판정이 아직 쓰이지 않았다(runner 가 멈춘 동안).
    pub judgment_pending: bool,
    pub tasks_total: usize,
    pub tasks_final: usize,
}

impl JobData {
    /// 머리 띠 라벨. 결과 확정 대기는 색을 바꾸지 않고 라벨 뒤에 붙는다.
    pub fn status_label(&self) -> String {
        self.with_pending(
            self.status.status_label(),
            "workflow.job_status.judgment_pending",
        )
    }

    pub fn tooltip_label(&self) -> String {
        self.with_pending(
            self.status.tooltip_label(),
            "workflow.job_tooltip.judgment_pending",
        )
    }

    fn with_pending(&self, label: &str, pending_key: &str) -> String {
        if self.judgment_pending {
            format!("{label} \u{b7} {}", t(pending_key))
        } else {
            label.to_string()
        }
    }
}

/// 한 실행의 job 층.
#[derive(Debug, Clone)]
pub struct RunData {
    pub jobs: Vec<JobData>,
    /// 틀마다의 선택 식별자(`job:<id>`). job 과 같은 순서다.
    pub keys: Vec<String>,
    pub shape: RunShape,
    /// 실행이 열려 있는가(`open`). 아니면 종결(`finished`)이다. job 수에서 계산하지 않는다.
    pub open: bool,
}

/// 틀의 선택 식별자.
pub fn job_key(id: &str) -> String {
    format!("job:{id}")
}

impl RunData {
    /// `node_ids` 는 그래프의 노드 순서, `node_final` 은 노드마다 종결 여부, `from_job` 은 노드마다
    /// 입력으로 읽는 job id 다.
    pub fn build(
        view: &RunView,
        node_ids: &[&str],
        node_final: &[bool],
        from_job: &[Vec<&str>],
    ) -> Self {
        let index_of_job = |id: &str| view.jobs.iter().position(|j| j.id == id);
        let index_of_node = |id: &str| node_ids.iter().position(|n| *n == id);
        let mut shape = RunShape::default();
        let jobs = view
            .jobs
            .iter()
            .map(|job| {
                let nodes: Vec<usize> = job
                    .task_ids
                    .iter()
                    .filter_map(|t| index_of_node(t))
                    .collect();
                let needs: Vec<usize> = job.needs.iter().filter_map(|n| index_of_job(n)).collect();
                let data = job_data(job, &needs, &nodes, node_final, &index_of_node);
                shape.jobs.push(RunJob { needs, nodes });
                data
            })
            .collect();
        for (node, sources) in from_job.iter().enumerate() {
            for source in sources {
                if let Some(job) = index_of_job(source) {
                    shape.from_job.push((job, node));
                }
            }
        }
        Self {
            jobs,
            keys: view.jobs.iter().map(|j| job_key(&j.id)).collect(),
            shape,
            open: view.state == RunState::Open,
        }
    }

    /// 종결한 job 수와 그중 시작하지 않은 수.
    pub fn counts(&self) -> (usize, usize) {
        let done = self.jobs.iter().filter(|j| j.status.is_final()).count();
        let not_started = self
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::NotStarted)
            .count();
        (done, not_started)
    }

    /// needs 선이 흐려지는가: 이 선으로는 뒤 job 이 열릴 수 없을 때만이다. 뒤 job 이 막은 job 으로
    /// 적었거나, 시작 조건이 모두 성공인데 앞 job 이 succeeded 가 아닌 종결이다.
    pub fn needs_blocked(&self, from: usize, to: usize) -> bool {
        let (Some(a), Some(b)) = (self.jobs.get(from), self.jobs.get(to)) else {
            return false;
        };
        b.blocking.iter().any(|(id, _)| *id == a.id) || (!b.all_finished && a.status.is_dead())
    }

    /// job 호버 문구 — `이름 — 라벨` 다음에 이유 줄.
    pub fn hover_text(&self, job: usize) -> String {
        let Some(j) = self.jobs.get(job) else {
            return String::new();
        };
        let mut lines = vec![format!("{} \u{2014} {}", j.id, j.tooltip_label())];
        let why = |text: &str| t_fmt("workflow.why.lead", text);
        if j.status == JobStatus::Pending && !j.needs.is_empty() {
            let names: Vec<&str> = j
                .needs
                .iter()
                .filter_map(|n| self.jobs.get(*n))
                .map(|n| n.id.as_str())
                .collect();
            lines.push(why(&t_fmt("workflow.job_why.pending", &names.join(", "))));
        }
        if j.status == JobStatus::NotStarted {
            lines.push(why(t("workflow.job_why.not_started")));
        }
        if j.status == JobStatus::Active && !j.waiting_on.is_empty() {
            lines.push(why(&t_fmt(
                "workflow.job_why.waiting_on",
                &j.waiting_on.len().to_string(),
            )));
        }
        if j.judgment_pending {
            lines.push(why(t("workflow.job_why.judgment_pending")));
        }
        lines.join("\n")
    }

    /// 헤더·목록의 실행 집계 뒤에 붙는 ` · {n} not started` 와 ` · open|closed`.
    pub fn count_suffix(&self) -> String {
        run_count_suffix(self.counts().1, self.open)
    }

    /// 그래프 헤더의 `{done} / {total} jobs done` 과 그 뒤 꼬리.
    pub fn header_count(&self) -> String {
        let (done, _) = self.counts();
        format!(
            "{}{}",
            t_fmt2(
                "workflow.header.job_progress",
                &done.to_string(),
                &self.jobs.len().to_string()
            ),
            self.count_suffix()
        )
    }
}

/// 실행 집계의 꼬리. 시작하지 않은 job 이 있을 때만 그 수를 적고, 실행의 상태 값을 그대로 적는다.
pub fn run_count_suffix(not_started: usize, open: bool) -> String {
    let mut text = String::new();
    if not_started > 0 {
        text.push_str(" \u{b7} ");
        text.push_str(&t_fmt(
            "workflow.count.not_started",
            &not_started.to_string(),
        ));
    }
    text.push_str(" \u{b7} ");
    text.push_str(if open {
        t("workflow.run_state.open")
    } else {
        t("workflow.run_state.closed")
    });
    text
}

fn job_data(
    job: &JobView,
    needs: &[usize],
    nodes: &[usize],
    node_final: &[bool],
    index_of_node: &dyn Fn(&str) -> Option<usize>,
) -> JobData {
    JobData {
        id: job.id.clone(),
        status: JobStatus::from_state(job.state),
        all_finished: job.start_when == StartWhen::AllFinished,
        needs: needs.to_vec(),
        blocking: job
            .not_started
            .iter()
            .flatten()
            .map(|b| (b.job.clone(), JobStatus::from_state(b.state)))
            .collect(),
        waiting_on: job
            .waiting_on
            .iter()
            .filter_map(|w| index_of_node(&w.task))
            .collect(),
        judgment_pending: job.judgment_pending,
        tasks_total: nodes.len(),
        tasks_final: nodes
            .iter()
            .filter(|n| node_final.get(**n).copied().unwrap_or(false))
            .count(),
    }
}

#[cfg(test)]
#[path = "tests/run_tests.rs"]
mod tests;
