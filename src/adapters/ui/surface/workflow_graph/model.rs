//! Task 레코드를 workflow 화면에서 사용할 데이터로 바꾼다.

use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::{Task, TaskCommand, TaskState, WorkflowSummary};

use crate::i18n::{t, t_fmt, t_fmt2};
use tasty_task_runtime::graph_view::{
    collect_graph_edges, drawn_edges, on_failure_kind, task_command_kind,
};

pub mod budget;
pub mod run;
pub mod wait;

pub use budget::{BudgetWaitData, apply_budget_waits};
pub use run::{JobData, JobStatus, RunData, job_key, run_count_suffix};
pub use wait::{InputWaitData, WaitClosedWhy, WaitFrom};

/// 색·기호·번역 라벨로 함께 표시하는 노드 상태. 색·기호는 공통 workflow 카드가 가진다.
pub use tasty_ui_widgets::WorkflowStatus;

/// 노드 상태의 task 상태 변환과 번역 라벨.
pub trait WorkflowStatusText {
    fn from_state(state: &TaskState) -> Self;
    /// 철자 라벨(번역).
    fn label(self) -> &'static str;
    /// 호버 첫 줄에 쓰는 문장형 라벨(번역).
    fn tooltip_label(self) -> &'static str;
}

impl WorkflowStatusText for WorkflowStatus {
    fn from_state(state: &TaskState) -> Self {
        match state {
            TaskState::Waiting => WorkflowStatus::Waiting,
            TaskState::Ready => WorkflowStatus::Ready,
            TaskState::Running => WorkflowStatus::Running,
            TaskState::Succeeded => WorkflowStatus::Succeeded,
            TaskState::Failed { .. } => WorkflowStatus::Failed,
            TaskState::Cancelled => WorkflowStatus::Cancelled,
            TaskState::Skipped => WorkflowStatus::Skipped,
            TaskState::Unknown { .. } => WorkflowStatus::Unknown,
        }
    }

    fn label(self) -> &'static str {
        match self {
            WorkflowStatus::Waiting => t("workflow.status.waiting"),
            WorkflowStatus::Ready => t("workflow.status.ready"),
            WorkflowStatus::Running => t("workflow.status.running"),
            WorkflowStatus::Succeeded => t("workflow.status.succeeded"),
            WorkflowStatus::Failed => t("workflow.status.failed"),
            WorkflowStatus::Cancelled => t("workflow.status.cancelled"),
            WorkflowStatus::Skipped => t("workflow.status.skipped"),
            WorkflowStatus::Unknown => t("workflow.status.unknown"),
            WorkflowStatus::PartiallyFailed => t("workflow.status.partially_failed"),
        }
    }

    fn tooltip_label(self) -> &'static str {
        match self {
            WorkflowStatus::Waiting => t("workflow.tooltip.waiting"),
            WorkflowStatus::Ready => t("workflow.tooltip.ready"),
            WorkflowStatus::Running => t("workflow.tooltip.running"),
            WorkflowStatus::Succeeded => t("workflow.tooltip.succeeded"),
            WorkflowStatus::Failed => t("workflow.tooltip.failed"),
            WorkflowStatus::Cancelled => t("workflow.tooltip.cancelled"),
            WorkflowStatus::Skipped => t("workflow.tooltip.skipped"),
            WorkflowStatus::Unknown => t("workflow.tooltip.unknown"),
            WorkflowStatus::PartiallyFailed => t("workflow.tooltip.partially_failed"),
        }
    }
}

/// 노드 사이 엣지 관계 5종과 job 에서 task 로 가는 `FromJob`. dash 패턴과 색 **둘 다**로 구분한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRelation {
    DependsOn,
    Fallback,
    Reduce,
    /// v2 입력 binding — 값이 원본에서 받는 task 로 넘어간다.
    Binding,
    /// v2 전이 — 원본의 성공 출력으로 고른 경로.
    Transition,
    /// 앞 job 의 결과 문서가 task 의 입력으로 넘어간다. job 틀에서 task 로 간다.
    FromJob,
}

impl WorkflowRelation {
    pub fn from_kind(kind: &str) -> Self {
        match kind {
            "fallback" => WorkflowRelation::Fallback,
            "reduce" => WorkflowRelation::Reduce,
            "binding" => WorkflowRelation::Binding,
            "transition" => WorkflowRelation::Transition,
            _ => WorkflowRelation::DependsOn,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WorkflowRelation::DependsOn => t("workflow.rel.depends_on"),
            WorkflowRelation::Fallback => t("workflow.rel.fallback"),
            WorkflowRelation::Reduce => t("workflow.rel.reduce"),
            WorkflowRelation::Binding => t("workflow.rel.binding"),
            WorkflowRelation::Transition => t("workflow.rel.transition"),
            WorkflowRelation::FromJob => t("workflow.rel.from_job"),
        }
    }

    /// 선·틈 길이를 번갈아 적은 파선 패턴. `None` 이면 실선.
    ///
    /// 디자인 토큰 `workflow-edge-dash-*`(fallback "6 3" · reduce "2 3" · binding "8 2 2 2" ·
    /// transition "10 4" · from-job "8 2 2 2 2 2")는 SVG `stroke-dasharray` 라 색/길이 토큰 타입 체계 밖이다(생성기가
    /// 다루지 않는다). 시험 `edge_dashes_match_the_vendor_tokens` 가 토큰 JSON 과 대조한다.
    pub fn dash(self) -> Option<&'static [f32]> {
        match self {
            WorkflowRelation::DependsOn => None,
            WorkflowRelation::Fallback => Some(&[6.0, 3.0]),
            WorkflowRelation::Reduce => Some(&[2.0, 3.0]),
            WorkflowRelation::Binding => Some(&[8.0, 2.0, 2.0, 2.0]),
            WorkflowRelation::Transition => Some(&[10.0, 4.0]),
            WorkflowRelation::FromJob => Some(&[8.0, 2.0, 2.0, 2.0, 2.0, 2.0]),
        }
    }
}

/// 전이 엣지의 선택 상태. 색·파선은 같고 굵기와 불투명도만 바뀐다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeSelection {
    /// 원본이 아직 끝나지 않았다.
    Pending,
    Selected,
    NotSelected,
    /// 원본이 성공 결과를 내지 못했다. 죽은 경로와 같이 흐리게 그린다.
    Unavailable,
}

impl EdgeSelection {
    pub fn from_name(name: &str) -> Self {
        match name {
            "selected" => EdgeSelection::Selected,
            "not_selected" => EdgeSelection::NotSelected,
            "unavailable" => EdgeSelection::Unavailable,
            _ => EdgeSelection::Pending,
        }
    }

    /// 흐리게 그리는 상태.
    pub fn is_dimmed(self) -> bool {
        matches!(
            self,
            EdgeSelection::NotSelected | EdgeSelection::Unavailable
        )
    }
}

/// 건너뛴 task 의 이유. 카드 모양은 skipped 그대로이고 라벨·툴팁만 다르다.
/// 툴팁은 시안대로 이유의 종류만 적는다. 어느 선행이 실패했는지는 의존성 행이 보인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeSkip {
    BranchNotSelected,
    UpstreamUnavailable,
    /// 소속 job 이 시작하지 않았다.
    JobNotStarted,
}

impl NodeSkip {
    fn from_reason(reason: &tasty_agent::SkipReason) -> Self {
        match reason {
            tasty_agent::SkipReason::BranchNotSelected => NodeSkip::BranchNotSelected,
            tasty_agent::SkipReason::UpstreamUnavailable { .. } => NodeSkip::UpstreamUnavailable,
            tasty_agent::SkipReason::JobNotStarted => NodeSkip::JobNotStarted,
        }
    }
}

/// 완료/전체 뒤에 붙이는 건너뜀 수 ` · {n} skipped ({k} not selected)`.
/// 건너뛴 task 가 없으면 빈 문자열이고, 괄호는 미선택이 있을 때만 붙는다.
pub fn skip_count_suffix(skipped: usize, not_selected: usize) -> String {
    if skipped == 0 {
        return String::new();
    }
    let mut text = format!(
        " \u{b7} {}",
        t_fmt("workflow.count.skipped", &skipped.to_string())
    );
    if not_selected > 0 {
        text.push(' ');
        text.push_str(&t_fmt(
            "workflow.count.not_selected",
            &not_selected.to_string(),
        ));
    }
    text
}

/// task 종류의 철자 라벨.
pub fn kind_label(command_kind: &str) -> &'static str {
    match command_kind {
        "custom" => t("workflow.kind.custom"),
        "agent" => t("workflow.kind.agent"),
        "reduce" => t("workflow.kind.reduce"),
        "wait_barrier" => t("workflow.kind.wait_barrier"),
        "human_input" => t("workflow.kind.human_input"),
        _ => t("workflow.kind.run"),
    }
}

/// 노드 하나가 화면에 필요로 하는 전부.
#[derive(Debug, Clone)]
pub struct WorkflowNodeData {
    pub id: String,
    pub name: String,
    pub status: WorkflowStatus,
    pub command_kind: &'static str,
    pub on_failure_kind: &'static str,
    /// 상세 패널의 `Command` 블록에 그대로 실리는 사람이 읽는 형태.
    pub command_text: String,
    pub activity: Option<tasty_agent::task::timing::Activity>,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    /// 실패 사유 tail. 상세 패널이 복사 가능한 블록으로 보여준다.
    pub error_tail: Option<String>,
    /// 표준 출력 tail.
    pub output_tail: Option<String>,
    /// 이 노드로 **들어오는** 엣지 — `(상대 노드 인덱스, 관계)`. 상세 패널의
    /// 의존성 행이 그대로 쓴다(클릭하면 그 노드로 선택 점프).
    pub incoming: Vec<(usize, WorkflowRelation)>,
    /// 건너뛴 이유. 이유가 기록된 v2 task 만 있다.
    pub skip: Option<NodeSkip>,
    /// 실행 중인 v2 task 중 화면이 따로 보이는 세부 단계. `executing` 과 v1 task 는 없다.
    pub phase: Option<NodePhase>,
    /// `unknown` 이 된 이유. 기록된 task 만 있다.
    pub unknown_reason: Option<String>,
    /// 실행에 속한 task 의 소속 job.
    pub job: Option<NodeJob>,
    /// 열려 있는 입력 대기(human_input task, 또는 agent·run task 가 선언한 대기).
    pub wait: Option<InputWaitData>,
    /// 답 없이 닫힌 대기의 이유. 실패·취소한 task 만 있다.
    pub wait_closed: Option<WaitClosedWhy>,
    /// 예산 게이트가 미룬 Ready task 의 이유.
    pub budget: Option<BudgetWaitData>,
}

/// task 가 속한 job 의 이름과 지금 상태. 호버와 상세가 읽는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeJob {
    /// [`RunData::jobs`] 의 인덱스.
    pub index: usize,
    pub name: String,
    pub status: JobStatus,
}

/// 실행 중 세부 단계. 입력 대기만 자기 색을 쓰고 후처리 두 단계는 실행 중 색에 라벨만 바꾼다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodePhase {
    /// agent 세션이 사람의 입력을 기다린다. `since` 는 기다리기 시작한 시각(epoch ms).
    AwaitingInput {
        provider: String,
        surface_id: u32,
        since: u64,
    },
    /// 후처리 `run` 번째 실행.
    Postprocessing { run: u32 },
    /// 후처리 `run` 번째 실행을 기다린다(재시도).
    RetryWait { run: u32 },
}

impl NodePhase {
    fn from_task(t: &Task) -> Option<Self> {
        let attempt = t.attempt.as_ref()?;
        match t.phase()? {
            "awaiting_input" => {
                let link = attempt.agent.as_ref()?;
                Some(NodePhase::AwaitingInput {
                    provider: link.provider.clone(),
                    surface_id: link.surface_id,
                    since: link.awaiting_input_since?,
                })
            }
            name @ ("postprocessing" | "retry_wait") => {
                let run = match attempt.postprocess.as_ref()?.phase {
                    PostprocessPhase::Pending { run, .. }
                    | PostprocessPhase::Started { run, .. }
                    | PostprocessPhase::Finished { run } => run,
                };
                Some(if name == "retry_wait" {
                    NodePhase::RetryWait { run }
                } else {
                    NodePhase::Postprocessing { run }
                })
            }
            _ => None,
        }
    }

    /// 입력 대기라면 그 세션.
    pub fn awaiting(&self) -> Option<(&str, u32, u64)> {
        match self {
            NodePhase::AwaitingInput {
                provider,
                surface_id,
                since,
            } => Some((provider, *surface_id, *since)),
            _ => None,
        }
    }
}

/// 카드 라벨과 호버 라벨이 함께 쓰는 라벨 종류.
#[derive(Clone, Copy)]
enum LabelPart {
    AwaitingInput,
    DeadlinePassed,
    JobNotStarted,
    Postprocessing(u32),
    RetryWait(u32),
    NotSelected,
    BudgetWait,
    WaitingFor(&'static str),
    Status(WorkflowStatus),
}

impl WorkflowNodeData {
    /// 카드·상세의 상태 라벨. 실행 중 세부 단계가 있으면 그 단계를, 경로가 선택되지 않았거나 job 이
    /// 시작하지 않은 skipped 는 그 사실을 적는다. 라틴 문자는 카드처럼 대문자다.
    pub fn status_label(&self, now_ms: u64) -> String {
        match self.label_part(now_ms) {
            LabelPart::AwaitingInput => t("workflow.phase.awaiting_input").to_string(),
            LabelPart::DeadlinePassed => t("workflow.phase.deadline_passed").to_uppercase(),
            LabelPart::JobNotStarted => t("workflow.status.job_not_started").to_uppercase(),
            LabelPart::Postprocessing(run) => format!(
                "{}{}",
                t("workflow.phase.postprocessing"),
                t_fmt("workflow.phase.run", &run.to_string())
            ),
            LabelPart::RetryWait(run) => format!(
                "{}{}",
                t("workflow.phase.retry_wait"),
                t_fmt("workflow.phase.run", &run.to_string())
            ),
            LabelPart::NotSelected => t("workflow.status.not_selected").to_string(),
            LabelPart::WaitingFor(text) => text.to_string(),
            LabelPart::BudgetWait => t("workflow.budget.label").to_uppercase(),
            LabelPart::Status(status) => status.label().to_string(),
        }
    }

    /// 호버 첫 줄의 상태 라벨. `status_label` 과 같은 경우를 고르되 시안 `nodeTitle` 처럼
    /// 문장형 문구(`workflow.tooltip.*`)를 쓴다.
    pub fn tooltip_label(&self, now_ms: u64) -> String {
        match self.label_part(now_ms) {
            LabelPart::AwaitingInput => t("workflow.tooltip.awaiting_input").to_string(),
            LabelPart::DeadlinePassed => t("workflow.tooltip.deadline_passed").to_string(),
            LabelPart::JobNotStarted => t("workflow.tooltip.job_not_started").to_string(),
            LabelPart::Postprocessing(run) => format!(
                "{}{}",
                t("workflow.tooltip.postprocessing"),
                t_fmt("workflow.tooltip.run", &run.to_string())
            ),
            LabelPart::RetryWait(run) => format!(
                "{}{}",
                t("workflow.tooltip.retry_wait"),
                t_fmt("workflow.tooltip.run", &run.to_string())
            ),
            LabelPart::NotSelected => t("workflow.tooltip.not_selected").to_string(),
            LabelPart::WaitingFor(text) => text.to_string(),
            LabelPart::BudgetWait => t("workflow.budget.tooltip").to_string(),
            LabelPart::Status(status) => status.tooltip_label().to_string(),
        }
    }

    fn label_part(&self, now_ms: u64) -> LabelPart {
        if let Some(wait) = &self.wait {
            return if wait.deadline_passed(now_ms) {
                LabelPart::DeadlinePassed
            } else {
                LabelPart::AwaitingInput
            };
        }
        match self.activity.as_ref().map(|a| a.phase) {
            Some("postprocess_wait") => {
                return LabelPart::WaitingFor(t("workflow.phase.postprocess_wait"));
            }
            Some("child_wait") => return LabelPart::WaitingFor(t("workflow.phase.child_wait")),
            Some("barrier_wait") => return LabelPart::WaitingFor(t("workflow.phase.barrier_wait")),
            _ => {}
        }
        match (&self.phase, self.status, &self.skip) {
            (Some(NodePhase::AwaitingInput { .. }), _, _) => LabelPart::AwaitingInput,
            (Some(NodePhase::Postprocessing { run }), _, _) => LabelPart::Postprocessing(*run),
            (Some(NodePhase::RetryWait { run }), _, _) => LabelPart::RetryWait(*run),
            (None, WorkflowStatus::Skipped, Some(NodeSkip::BranchNotSelected)) => {
                LabelPart::NotSelected
            }
            (None, WorkflowStatus::Skipped, Some(NodeSkip::JobNotStarted)) => {
                LabelPart::JobNotStarted
            }
            (None, WorkflowStatus::Ready, _) if self.budget.is_some() => LabelPart::BudgetWait,
            (None, status, _) => LabelPart::Status(status),
        }
    }

    /// 카드의 상태 기호. 입력 대기는 `!` 다.
    pub fn glyph(&self) -> &'static str {
        if self.needs_input() {
            "!"
        } else {
            self.status.glyph()
        }
    }

    /// provider 입력 대기라면 그 세션 `(provider, surface_id, since)`.
    pub fn awaiting(&self) -> Option<(&str, u32, u64)> {
        self.phase.as_ref().and_then(NodePhase::awaiting)
    }

    /// 사람의 답을 기다린다(출처 무관). 카드가 입력 대기 색을 쓴다.
    pub fn needs_input(&self) -> bool {
        self.wait.is_some() || self.awaiting().is_some()
    }

    /// 기다리기 시작한 시각. 입력 대기의 경과 시간은 기다린 시간이다.
    pub fn input_since(&self) -> Option<u64> {
        self.wait
            .as_ref()
            .map(|w| w.since)
            .or_else(|| self.awaiting().map(|(_, _, since)| since))
    }

    /// 호버 문구 — `이름 — 라벨` 다음에 건너뜀·job 대기·알 수 없음·입력 대기·닫힌 대기의 이유 줄.
    pub fn hover_text(&self, now_ms: u64) -> String {
        let mut lines = vec![format!(
            "{} \u{2014} {}",
            self.name,
            self.tooltip_label(now_ms)
        )];
        let why = |text: &str| t_fmt("workflow.why.lead", text);
        let job_name = self.job.as_ref().map_or("", |j| j.name.as_str());
        if self.status == WorkflowStatus::Skipped
            && let Some(skip) = &self.skip
        {
            lines.push(why(&match skip {
                NodeSkip::BranchNotSelected => t("workflow.why.not_selected").to_string(),
                NodeSkip::UpstreamUnavailable => t("workflow.why.upstream_failed").to_string(),
                NodeSkip::JobNotStarted => t_fmt("workflow.why.job_not_started", job_name),
            }));
        }
        if self.waits_for_its_job() {
            lines.push(why(&t_fmt("workflow.why.job_pending", job_name)));
        }
        if self.status == WorkflowStatus::Unknown
            && let Some(reason) = &self.unknown_reason
        {
            lines.push(why(reason));
            lines.push(t("workflow.why.retry_or_cancel").to_string());
        }
        if let Some(budget) = &self.budget {
            lines.extend(budget.why_texts().map(&why));
        }
        if let Some(line) = self.wait_why(now_ms) {
            lines.push(line);
        }
        if let Some(closed) = self.wait_closed {
            lines.push(why(closed.text()));
        }
        lines.join("\n")
    }

    /// 아직 열리지 않은 job 의 task 다. 저장은 됐지만 job 이 열려야 쓸 수 있다.
    pub fn waits_for_its_job(&self) -> bool {
        self.status == WorkflowStatus::Waiting
            && self
                .job
                .as_ref()
                .is_some_and(|j| j.status == JobStatus::Pending)
    }

    /// 입력 대기의 이유 줄. 출처마다 있는 것만 적는다.
    fn wait_why(&self, now_ms: u64) -> Option<String> {
        let waited = |since: u64| format_duration_ms(now_ms.saturating_sub(since));
        let Some(wait) = &self.wait else {
            let (provider, _, since) = self.awaiting()?;
            return Some(t_fmt2("workflow.why.awaiting", provider, &waited(since)));
        };
        if let Some(deadline) = wait.deadline_ms.filter(|_| wait.deadline_passed(now_ms)) {
            return Some(t_fmt(
                "workflow.why.deadline_passed",
                &format_clock(deadline),
            ));
        }
        Some(match &wait.from {
            WaitFrom::Node => t_fmt("workflow.why.input_node", &waited(wait.since)),
            WaitFrom::DeclaredAgent { provider, .. } => t_fmt2(
                "workflow.why.input_declared_agent",
                provider,
                &waited(wait.since),
            ),
            WaitFrom::DeclaredRun => t_fmt("workflow.why.input_declared_run", &waited(wait.since)),
        })
    }
}

/// 엣지 하나.
#[derive(Debug, Clone, Copy)]
pub struct WorkflowEdgeData {
    pub from: usize,
    pub to: usize,
    pub relation: WorkflowRelation,
    /// 전이 엣지의 선택 상태. 다른 관계는 `None`.
    pub selection: Option<EdgeSelection>,
}

/// 한 workflow 의 그래프 전부.
#[derive(Debug, Clone)]
pub struct WorkflowGraphData {
    pub id: String,
    pub name: String,
    pub nodes: Vec<WorkflowNodeData>,
    pub edges: Vec<WorkflowEdgeData>,
    /// 사이클을 이루는 task id 나열(`detect_cycles` 결과). 배너 문구와 사이클
    /// 노드 강조에 모두 쓰이므로 문자열로 접지 않고 id 목록 그대로 들고 있는다.
    pub cycle: Option<Vec<String>>,
    /// terminal 상태 개수 / 전체 — 헤더의 `7/12` 표시.
    pub done: usize,
    /// 실행(`kind: run`)의 job 층. 그 밖의 workflow 와 job 층을 받지 못한 실행은 없다.
    pub run: Option<RunData>,
}

impl WorkflowGraphData {
    pub fn total(&self) -> usize {
        self.nodes.len()
    }

    /// 건너뛴 task 수와 그중 경로가 선택되지 않은 수.
    pub fn skip_counts(&self) -> (usize, usize) {
        let skipped = self
            .nodes
            .iter()
            .filter(|n| n.status == WorkflowStatus::Skipped);
        let not_selected = skipped
            .clone()
            .filter(|n| matches!(n.skip, Some(NodeSkip::BranchNotSelected)))
            .count();
        (skipped.count(), not_selected)
    }
}

impl tasty_ui_widgets::GraphNodeData for WorkflowNodeData {
    fn node_id(&self) -> &str {
        &self.id
    }
}

impl tasty_ui_widgets::GraphEdgeData for WorkflowEdgeData {
    fn ends(&self) -> (usize, usize) {
        (self.from, self.to)
    }
}

/// 공통 그래프 뷰가 읽는 workflow 스냅샷. 그래프 신원은 workflow id 다.
impl tasty_ui_widgets::GraphData for WorkflowGraphData {
    type Node = WorkflowNodeData;
    type Edge = WorkflowEdgeData;

    fn graph_key(&self) -> &str {
        &self.id
    }

    fn nodes(&self) -> &[WorkflowNodeData] {
        &self.nodes
    }

    fn edges(&self) -> &[WorkflowEdgeData] {
        &self.edges
    }

    fn run_shape(&self) -> Option<&tasty_dag_layout::RunShape> {
        self.run.as_ref().map(|run| &run.shape)
    }

    fn frame_keys(&self) -> &[String] {
        self.run.as_ref().map_or(&[], |run| &run.keys)
    }
}

/// 헤더 드롭다운 한 줄.
#[derive(Debug, Clone)]
pub struct WorkflowListEntry {
    pub id: String,
    pub name: String,
    pub rollup: WorkflowStatus,
    pub task_count: usize,
}

/// 러너 배지 4값.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunnerBadgeData {
    pub running: bool,
    pub crashed: bool,
    /// 현재 workflow 안의 Ready 개수. 워크스페이스 전체 개수는 아니다.
    pub ready: usize,
    pub running_count: usize,
    pub waiting_count: usize,
}

impl RunnerBadgeData {
    /// 할 일이 남았지만 러너가 진행하지 않는 상태.
    pub fn is_stalled(&self) -> bool {
        !self.running && !self.crashed && self.ready > 0
    }
}

/// 한 번의 폴링이 만들어낸 화면 데이터 전부.
#[derive(Debug, Clone)]
pub struct WorkflowData {
    /// 관찰 중인 workspace.
    pub workspace_id: u32,
    /// 그 workspace 의 workflow 목록(드롭다운).
    pub workflows: Vec<WorkflowListEntry>,
    /// 지금 그리는 workflow. 목록이 비었거나 지정 id 가 사라졌으면 `None`.
    pub current: Option<WorkflowGraphData>,
    pub runner: RunnerBadgeData,
    /// 대상 id 는 있는데 목록에 없을 때 `true` — 빈 상태 문구가 갈린다.
    pub target_missing: bool,
}

/// 해당 workflow에 속하는 task만 받아 화면 데이터로 바꾼다. `run` 은 그 workflow 가 실행일 때의 job 층이다.
pub fn build_graph(
    summary: &WorkflowSummary,
    tasks: &[Task],
    run: Option<&tasty_agent::task::RunView>,
) -> WorkflowGraphData {
    let index: std::collections::HashMap<&str, usize> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), i))
        .collect();

    let mut edges = Vec::new();
    let mut incoming: Vec<Vec<(usize, WorkflowRelation)>> = vec![Vec::new(); tasks.len()];
    for edge in drawn_edges(collect_graph_edges(tasks)) {
        let (Some(&from), Some(&to)) = (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
        else {
            continue;
        };
        let relation = WorkflowRelation::from_kind(edge.kind);
        edges.push(WorkflowEdgeData {
            from,
            to,
            relation,
            selection: edge.selection.map(EdgeSelection::from_name),
        });
        incoming[to].push((from, relation));
    }

    let mut nodes: Vec<WorkflowNodeData> = tasks
        .iter()
        .zip(incoming)
        .map(|(t, incoming)| WorkflowNodeData {
            id: t.id.clone(),
            name: t.name.clone(),
            status: WorkflowStatus::from_state(&t.state),
            command_kind: task_command_kind(&t.command),
            on_failure_kind: on_failure_kind(&t.on_failure),
            command_text: command_text(t),
            activity: Some(t.activity()),
            started_at: t.started_at,
            finished_at: t.finished_at,
            exit_code: t.result.as_ref().and_then(|r| r.exit_code),
            error_tail: error_tail(t),
            output_tail: t
                .result
                .as_ref()
                .and_then(|r| r.output.as_ref())
                .map(output_tail),
            incoming,
            skip: t.skip.as_ref().map(NodeSkip::from_reason),
            phase: NodePhase::from_task(t),
            unknown_reason: match &t.state {
                TaskState::Unknown { reason } => reason.clone(),
                _ => None,
            },
            job: None,
            wait: InputWaitData::from_task(t),
            wait_closed: WaitClosedWhy::from_task(t),
            budget: None,
        })
        .collect();

    let done = nodes.iter().filter(|n| n.status.is_terminal()).count();
    let run = run.map(|view| run_data(view, tasks, &mut nodes));

    WorkflowGraphData {
        id: summary.id.clone(),
        name: summary.name.clone(),
        nodes,
        edges,
        cycle: None, // 호출자가 사이클 검출 결과로 채운다
        done,
        run,
    }
}

/// job 층을 만들고 노드마다 소속 job 을 적는다.
fn run_data(
    view: &tasty_agent::task::RunView,
    tasks: &[Task],
    nodes: &mut [WorkflowNodeData],
) -> RunData {
    let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    let finals: Vec<bool> = nodes.iter().map(|n| n.status.is_terminal()).collect();
    let from_job: Vec<Vec<&str>> = tasks
        .iter()
        .map(|t| {
            t.contract
                .iter()
                .flat_map(|c| c.bindings.values())
                .filter_map(|b| b.job_source())
                .map(|s| s.from_job.as_str())
                .collect()
        })
        .collect();
    let run = RunData::build(view, &ids, &finals, &from_job);
    for (index, (job, shape)) in run.jobs.iter().zip(&run.shape.jobs).enumerate() {
        for &n in &shape.nodes {
            nodes[n].job = Some(NodeJob {
                index,
                name: job.id.clone(),
                status: job.status,
            });
        }
    }
    run
}

/// 상세 패널이 보여줄 명령 문자열. dot 렌더의 라벨과 달리 사람이 읽는 형태다.
fn command_text(task: &Task) -> String {
    match &task.command {
        TaskCommand::Run { command, .. } => command.join(" "),
        TaskCommand::Custom { ipc_method, .. } => format!("ipc: {ipc_method}"),
        TaskCommand::Reduce { inputs, .. } => {
            format!("reduce: {}", inputs.join(", "))
        }
        // 입력에서 이름을 받는 barrier 는 해석 전이면 이름이 없다.
        TaskCommand::WaitBarrier { .. } => {
            format!("barrier: {}", task.barrier_name().unwrap_or("-"))
        }
        TaskCommand::Agent { provider, .. } => format!("agent: {provider}"),
        // 기다리는 내용은 상세의 질문 자리에 보인다.
        TaskCommand::HumanInput { .. } => String::new(),
    }
}

/// 실패 사유 — 상태에 실린 문자열이 1순위, 없으면 `result.error`.
fn error_tail(task: &Task) -> Option<String> {
    if let TaskState::Failed { error } = &task.state
        && !error.is_empty()
    {
        return Some(error.clone());
    }
    task.result
        .as_ref()
        .and_then(|r| r.error.clone())
        .filter(|e| !e.is_empty())
}

/// `TaskResult::output` 에서 사람이 읽을 tail 을 뽑는다.
///
/// `Run` 성공 결과는 `{"pid", "stdout": {"text", …}, "stderr": {…}}` 형태다 —
/// 그 경우 stdout/stderr 텍스트만 잇는다. 그 외(Custom 의 IPC 응답 등)는 JSON 을
/// 그대로 예쁘게 찍는다.
fn output_tail(output: &serde_json::Value) -> String {
    let stream = |key: &str| {
        output
            .get(key)
            .and_then(|s| s.get("text"))
            .and_then(|t| t.as_str())
            .filter(|t| !t.is_empty())
    };
    match (stream("stdout"), stream("stderr")) {
        (None, None) => serde_json::to_string_pretty(output).unwrap_or_else(|_| output.to_string()),
        (out, err) => {
            let mut buf = String::new();
            if let Some(o) = out {
                buf.push_str(o);
            }
            if let Some(e) = err {
                if !buf.is_empty() && !buf.ends_with('\n') {
                    buf.push('\n');
                }
                buf.push_str(e);
            }
            buf
        }
    }
}

/// epoch ms → `HH:MM:SS`(로컬). 상세 패널의 `Started` 행.
pub fn format_clock(epoch_ms: u64) -> String {
    let ms = i64::try_from(epoch_ms).unwrap_or(i64::MAX);
    // 표현 불가능한 타임스탬프(손상된 레코드)는 값을 지어내지 않고 비운다.
    crate::clock::local_epoch_millis(ms, "%H:%M:%S")
        .unwrap_or_else(|| t("workflow.detail.none").to_string())
}

/// 시간 값의 단위와 자릿수 표기는 번역 키에서 정한다.
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1000 {
        return t_fmt("workflow.duration.ms", &ms.to_string());
    }
    let secs = ms / 1000;
    if secs < 10 {
        return t_fmt2(
            "workflow.duration.sub_ten",
            &secs.to_string(),
            &((ms % 1000) / 100).to_string(),
        );
    }
    if secs < 60 {
        return t_fmt("workflow.duration.seconds", &secs.to_string());
    }
    if secs < 3600 {
        return t_fmt2(
            "workflow.duration.minutes",
            &(secs / 60).to_string(),
            &format!("{:02}", secs % 60),
        );
    }
    t_fmt2(
        "workflow.duration.hours",
        &(secs / 3600).to_string(),
        &format!("{:02}", (secs % 3600) / 60),
    )
}

/// 노드 meta 행에 보일 duration. `running` 은 경과, terminal 은 소요,
/// `waiting`/`ready` 는 표시하지 않는다.
pub fn node_duration(node: &WorkflowNodeData, now_ms: u64) -> Option<String> {
    // 입력 대기의 경과 시간은 기다린 시간이다.
    if let Some(since) = node.input_since() {
        return Some(format_duration_ms(now_ms.saturating_sub(since)));
    }
    let started = node.started_at?;
    match node.status {
        WorkflowStatus::Waiting | WorkflowStatus::Ready => None,
        WorkflowStatus::Running => Some(format_duration_ms(now_ms.saturating_sub(started))),
        _ => node
            .finished_at
            .map(|end| format_duration_ms(end.saturating_sub(started))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tasty_agent::{OnFailure, RouteDecision, SkipReason};

    /// `Started` 는 로컬 `HH:MM:SS` 이고, 표현할 수 없는 값은 지어내지 않는다.
    #[test]
    fn the_clock_is_local_hours_minutes_seconds() {
        let ms = 1_794_963_723_456_i64;
        let at = jiff::Timestamp::from_millisecond(ms).unwrap();
        let local = crate::clock::format_in(at, &crate::clock::local_zone(), "%H:%M:%S");
        assert_eq!(format_clock(ms as u64), local);
        assert_eq!(local.len(), 8, "{local}");
        assert_eq!(format_clock(u64::MAX), t("workflow.detail.none"));
    }

    fn task(id: &str, state: TaskState) -> Task {
        Task {
            id: id.to_string(),
            workspace_id: 1,
            name: id.to_string(),
            command: TaskCommand::Run {
                command: vec!["true".to_string()],
                workspace_id: 1,
                cwd: None,
            },
            depends_on: Vec::new(),
            state,
            created_at: 0,
            started_at: None,
            finished_at: None,
            result: None,
            on_failure: OnFailure::Abort,
            metadata: serde_json::Value::Null,
            reserved_for_fallback: false,
            created_by_surface: None,
            contract: None,
            typed_result: None,
            graph_id: None,
            input_snapshot: None,
            accepted: None,
            report_token: None,
            attempt: None,
            route: None,
            skip: None,
        }
    }

    fn summary() -> WorkflowSummary {
        WorkflowSummary {
            created_by_surfaces: Vec::new(),
            id: "m:t".to_string(),
            workspace_id: 1,
            name: "t".to_string(),
            kind: "keyed",
            task_count: 0,
            state_counts: Default::default(),
            attention: vec![],
            activity_counts: Default::default(),
            rollup_state: "waiting",
            created_at: 0,
            updated_at: 0,
            root_task_ids: Vec::new(),
            has_cycle: false,
            task_ids: Vec::new(),
        }
    }

    #[test]
    fn every_edge_kind_maps_to_its_own_relation() {
        for (kind, rel) in [
            ("depends_on", WorkflowRelation::DependsOn),
            ("fallback", WorkflowRelation::Fallback),
            ("reduce", WorkflowRelation::Reduce),
            ("binding", WorkflowRelation::Binding),
            ("transition", WorkflowRelation::Transition),
        ] {
            assert_eq!(WorkflowRelation::from_kind(kind), rel, "{kind}");
        }
    }

    /// 파선 배열은 vendor 토큰 `workflow-edge-dash-*` 의 strokeStyle 값과 같아야 한다.
    /// 갤러리 `Rel::dash` 는 tasty-gallery 의 시험이 같은 토큰과 대조한다.
    #[test]
    fn edge_dashes_match_the_vendor_tokens() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/tasty-design-tokens/dtcg/tasty.tokens.json"
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("read vendor tokens"))
                .expect("parse vendor tokens");
        let mut tokens = std::collections::BTreeMap::new();
        let mut stack = vec![&root];
        while let Some(value) = stack.pop() {
            let Some(map) = value.as_object() else {
                continue;
            };
            for (key, child) in map {
                match key.strip_prefix("workflow-edge-dash-") {
                    Some(slug) => {
                        assert_eq!(child["$type"], "strokeStyle", "{key}");
                        let dashes: Vec<f32> = child["$value"]
                            .as_str()
                            .expect("strokeStyle string")
                            .split_whitespace()
                            .map(|n| n.parse().expect("dash number"))
                            .collect();
                        assert!(tokens.insert(slug.to_string(), dashes).is_none(), "{key}");
                    }
                    None => stack.push(child),
                }
            }
        }
        let mut seen = Vec::new();
        for rel in [
            WorkflowRelation::DependsOn,
            WorkflowRelation::Fallback,
            WorkflowRelation::Reduce,
            WorkflowRelation::Binding,
            WorkflowRelation::Transition,
            WorkflowRelation::FromJob,
        ] {
            let slug = match rel {
                WorkflowRelation::DependsOn => None,
                WorkflowRelation::Fallback => Some("fallback"),
                WorkflowRelation::Reduce => Some("reduce"),
                WorkflowRelation::Binding => Some("binding"),
                WorkflowRelation::Transition => Some("transition"),
                WorkflowRelation::FromJob => Some("from-job"),
            };
            match slug {
                Some(slug) => {
                    let want = tokens
                        .get(slug)
                        .unwrap_or_else(|| panic!("no token for {slug}"));
                    assert_eq!(rel.dash(), Some(want.as_slice()), "{rel:?}");
                    seen.push(slug.to_string());
                }
                None => assert_eq!(rel.dash(), None, "{rel:?} is drawn solid"),
            }
        }
        seen.sort();
        assert_eq!(tokens.into_keys().collect::<Vec<_>>(), seen);
    }

    /// 경로를 고른 뒤 전이 엣지는 선택 상태를, 고르지 않은 노드는 skip 이유를 싣는다.
    /// 같은 쌍의 depends_on 은 binding 한 줄로 합쳐진다.
    #[test]
    fn build_graph_carries_selection_skip_and_binding() {
        crate::i18n::init("en");
        let mut review = task("review", TaskState::Succeeded);
        review.contract = Some(
            serde_json::from_value(json!({"contract_version": 2,
                "transitions": {"cases": [
                    {"when": {"compare": {"path": "", "op": "eq", "value": 1}}, "to": ["ship"]},
                    {"when": {"compare": {"path": "", "op": "eq", "value": 2}}, "to": ["fix"]}],
                    "no_match": "finish"}}))
            .expect("contract"),
        );
        review.route = Some(RouteDecision {
            attempt_id: Some("review#1".into()),
            matched: vec![0],
            otherwise: false,
            selected: vec!["ship".into()],
        });
        let mut ship = task("ship", TaskState::Running);
        ship.depends_on = vec!["review".into()];
        ship.contract = Some(
            serde_json::from_value(json!({"contract_version": 2,
                "input_schema": {"type": "object", "fields": {"v": {"type": "json"}}},
                "bindings": {"v": {"from_task": "review"}}}))
            .expect("contract"),
        );
        let mut fix = task("fix", TaskState::Skipped);
        fix.skip = Some(SkipReason::BranchNotSelected);
        let mut notify = task("notify", TaskState::Skipped);
        notify.skip = Some(SkipReason::UpstreamUnavailable {
            source: "ship".into(),
            source_state: "failed".into(),
        });

        let g = build_graph(&summary(), &[review, ship, fix, notify], None);
        let edges: Vec<(usize, usize, WorkflowRelation, Option<EdgeSelection>)> = g
            .edges
            .iter()
            .map(|e| (e.from, e.to, e.relation, e.selection))
            .collect();
        assert_eq!(
            edges,
            vec![
                (
                    0,
                    1,
                    WorkflowRelation::Transition,
                    Some(EdgeSelection::Selected)
                ),
                (
                    0,
                    2,
                    WorkflowRelation::Transition,
                    Some(EdgeSelection::NotSelected)
                ),
                (0, 1, WorkflowRelation::Binding, None),
            ]
        );
        assert_eq!(g.nodes[2].status_label(0), "NOT SELECTED");
        let name = |i: usize| g.nodes[i].name.clone();
        assert_eq!(
            g.nodes[2].hover_text(0),
            format!(
                "{} — Not selected\nWhy: Not selected by the upstream result",
                name(2)
            )
        );
        assert_eq!(g.nodes[3].status_label(0), "SKIPPED");
        assert_eq!(
            g.nodes[3].hover_text(0),
            format!(
                "{} — Skipped\nWhy: An upstream task did not succeed",
                name(3)
            )
        );
        assert!(!g.nodes[1].hover_text(0).contains('\n'), "이유 줄이 없다");
    }

    /// 실행 중인 v2 task 의 회차를 json 으로 붙인다.
    fn running_typed(id: &str, attempt: serde_json::Value) -> Task {
        let mut t = task(id, TaskState::Running);
        t.started_at = Some(1_000);
        t.contract = Some(serde_json::from_value(json!({ "contract_version": 2 })).unwrap());
        t.attempt = Some(serde_json::from_value(attempt).expect("attempt"));
        t
    }

    fn postprocess(phase: serde_json::Value) -> serde_json::Value {
        json!({
            "id": "a#1", "number": 1, "started_at": 1_000,
            "postprocess": {
                "execution": { "exit_code": 0 },
                "main_digest": "0000000000000000",
                "phase": phase,
            },
        })
    }

    /// 입력 대기는 `!`·자기 라벨·대기 시간을, 후처리 두 단계는 실행 번호를 붙인 라벨을 보인다.
    #[test]
    fn running_phases_change_the_card_label_glyph_and_duration() {
        let mut awaiting = running_typed(
            "review",
            json!({
                "id": "a#1", "number": 1, "started_at": 1_000,
                "agent": { "provider": "claude", "surface_id": 7, "awaiting_input_since": 5_000 },
            }),
        );
        awaiting.command = TaskCommand::Agent {
            provider: "claude".into(),
            workspace_id: 1,
            session: tasty_agent::task::agent::AgentSession::Existing { surface_id: 7 },
            instruction: "review".into(),
            timeout_ms: None,
        };
        let post = running_typed(
            "post",
            postprocess(json!({ "state": "started", "run": 1, "started_at": 2_000 })),
        );
        let retry = running_typed(
            "retry",
            postprocess(json!({ "state": "pending", "run": 2, "not_before_ms": 9_000 })),
        );
        let plain = running_typed(
            "plain",
            json!({ "id": "a#1", "number": 1, "started_at": 1_000 }),
        );
        let g = build_graph(&summary(), &[awaiting, post, retry, plain], None);
        let n = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap();

        assert_eq!(n("review").awaiting(), Some(("claude", 7, 5_000)));
        assert_eq!(n("review").glyph(), "!");
        assert_eq!(n("review").status_label(0), "NEEDS INPUT");
        assert_eq!(
            node_duration(n("review"), 65_000).as_deref(),
            Some(format_duration_ms(60_000).as_str()),
            "경과 시간은 기다린 시간이다"
        );
        assert_eq!(
            n("review").hover_text(65_000),
            format!(
                "review — Needs input\nWaiting for a person in the claude session · {}",
                format_duration_ms(60_000)
            )
        );
        assert_eq!(n("post").status_label(0), "POSTPROCESS · RUN 1");
        assert_eq!(n("retry").status_label(0), "RETRY WAIT · RUN 2");
        assert_eq!(
            n("post").tooltip_label(0),
            "Postprocess · run 1",
            "호버는 갤러리·시안 nodeTitle 처럼 문장형이다"
        );
        assert_eq!(n("retry").tooltip_label(0), "Retry wait · run 2");
        assert_eq!(n("retry").glyph(), WorkflowStatus::Running.glyph());
        assert_eq!(n("plain").phase, None, "executing 은 일반 실행 중이다");
        assert_eq!(n("plain").status_label(0), "RUNNING");
    }

    /// 알 수 없음의 이유는 호버에 이유 줄과 재시도·취소 안내로 실린다.
    #[test]
    fn unknown_reason_reaches_the_hover_text() {
        let lost = task(
            "deploy",
            TaskState::Unknown {
                reason: Some("run result lost".into()),
            },
        );
        let g = build_graph(
            &summary(),
            &[lost, task("bare", TaskState::Unknown { reason: None })],
            None,
        );
        assert_eq!(
            g.nodes[0].unknown_reason.as_deref(),
            Some("run result lost")
        );
        assert_eq!(
            g.nodes[0].hover_text(0),
            "deploy — Unknown\nWhy: run result lost\nRetry or cancel it to let the graph continue."
        );
        assert_eq!(g.nodes[1].hover_text(0), "bare — Unknown");
    }

    /// agent 작업은 provider 와 관계없이 전용 글리프로 그리고, 모르는 종류만 run 글리프로 둔다.
    #[test]
    fn agent_tasks_take_the_agent_glyph() {
        use tasty_ui_widgets::workflow_kind_icon as kind_icon;
        assert_eq!(
            kind_icon("agent").uri,
            crate::adapters::ui::chrome::icons::AGENT.uri
        );
        assert_eq!(
            kind_icon("unknown").uri,
            crate::adapters::ui::chrome::icons::TERM.uri
        );
    }

    /// 상태 글리프는 서로 겹치지 않고, 건너뜀은 시안의 ⊘ 를 쓴다.
    #[test]
    fn status_glyphs_are_distinct_and_skipped_is_the_slashed_circle() {
        let all = WorkflowStatus::ALL;
        let glyphs: std::collections::BTreeSet<_> = all.iter().map(|s| s.glyph()).collect();
        assert_eq!(glyphs.len(), all.len(), "{glyphs:?}");
        assert_eq!(WorkflowStatus::Skipped.glyph(), "\u{2298}");
        assert_eq!(WorkflowStatus::Cancelled.glyph(), "\u{2212}");
    }

    /// 건너뜀 수는 하나 이상일 때만, 미선택 괄호는 미선택이 있을 때만 붙는다.
    #[test]
    fn skip_count_suffix_shows_only_what_is_there() {
        crate::i18n::init("en");
        assert_eq!(skip_count_suffix(0, 0), "");
        let skipped = skip_count_suffix(2, 0);
        assert!(skipped.starts_with(" \u{b7} "), "{skipped:?}");
        assert!(
            skipped.contains('2') && !skipped.contains('('),
            "{skipped:?}"
        );
        assert_eq!(
            skip_count_suffix(3, 1),
            " \u{b7} 3 skipped (1 not selected)"
        );
    }

    /// 탭 머리글의 건너뜀 수는 skipped 노드를, 미선택 수는 그중 경로 미선택을 센다.
    #[test]
    fn graph_skip_counts_split_out_the_not_selected_branch() {
        let mut fix = task("fix", TaskState::Skipped);
        fix.skip = Some(SkipReason::BranchNotSelected);
        let mut notify = task("notify", TaskState::Skipped);
        notify.skip = Some(SkipReason::UpstreamUnavailable {
            source: "a".into(),
            source_state: "failed".into(),
        });
        let graph = build_graph(
            &summary(),
            &[task("a", TaskState::Succeeded), fix, notify],
            None,
        );
        assert_eq!(graph.skip_counts(), (2, 1));
    }
}
