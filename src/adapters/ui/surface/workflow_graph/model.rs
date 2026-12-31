//! 실행 하나와 그 task 실행들을 workflow 화면에서 사용할 데이터로 바꾼다.

use std::collections::HashMap;

use tasty_agent::TaskState;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_task_runtime::run_card::TaskRunCard;
use tasty_workflow::SkipReason;
use tasty_workflow_runtime::view::{
    EdgeFrom, EdgeKind, FailurePolicy, Selection, SlotView, SlotWork, WorkflowRun,
};

use crate::i18n::{t, t_fmt, t_fmt2};
use crate::runtime::workflow_query::summary::{Cards, card_of, run_name, slot_status};
use crate::runtime::workflow_query::{TaskDefs, def_key};

pub mod budget;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod run;
pub mod wait;

pub use budget::BudgetWaitData;
pub use run::{JobData, JobStatus, RunData, job_key, run_count_suffix};
pub use wait::{InputWaitData, WaitClosedWhy, WaitFrom, WaitOwner};

/// 색·기호·번역 라벨로 함께 표시하는 노드 상태. 색·기호는 공통 workflow 카드가 가진다.
pub use tasty_ui_widgets::WorkflowStatus;

/// 노드 상태의 번역 라벨.
pub trait WorkflowStatusText {
    /// 철자 라벨(번역).
    fn label(self) -> &'static str;
    /// 호버 첫 줄에 쓰는 문장형 라벨(번역).
    fn tooltip_label(self) -> &'static str;
}

impl WorkflowStatusText for WorkflowStatus {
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
    /// 입력 binding — 값이 원본에서 받는 task 로 넘어간다.
    Binding,
    /// 전이 — 원본의 성공 출력으로 고른 경로.
    Transition,
    /// 앞 job 의 결과 문서가 task 의 입력으로 넘어간다. job 틀에서 task 로 간다.
    FromJob,
}

impl WorkflowRelation {
    /// 자리 사이의 간선이 뜻하는 관계.
    fn of(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::DependsOn => WorkflowRelation::DependsOn,
            EdgeKind::Fallback => WorkflowRelation::Fallback,
            EdgeKind::Binding => WorkflowRelation::Binding,
            EdgeKind::Reduce => WorkflowRelation::Reduce,
            EdgeKind::Transition => WorkflowRelation::Transition,
            EdgeKind::FromJob => WorkflowRelation::FromJob,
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
    fn of(selection: Selection) -> Self {
        match selection {
            Selection::Pending => EdgeSelection::Pending,
            Selection::Selected => EdgeSelection::Selected,
            Selection::NotSelected => EdgeSelection::NotSelected,
            Selection::Unavailable => EdgeSelection::Unavailable,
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
    fn from_reason(reason: &SkipReason) -> Self {
        match reason {
            SkipReason::BranchNotSelected => NodeSkip::BranchNotSelected,
            SkipReason::UpstreamUnavailable { .. } => NodeSkip::UpstreamUnavailable,
            SkipReason::JobNotStarted => NodeSkip::JobNotStarted,
        }
    }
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
    /// 자리 id. 실행 하나 안에서 겹치지 않고 재시도해도 바뀌지 않는다.
    pub id: String,
    pub name: String,
    pub status: WorkflowStatus,
    /// 이 자리의 task 실행 id. 아직 요청하지 않은 자리와 호출 자리는 없다.
    pub task_run: Option<String>,
    /// task 의 종류. task 실행이 없는 동안은 모른다.
    pub command_kind: Option<String>,
    pub on_failure: FailurePolicy,
    /// 상세 패널의 `Command` 블록에 그대로 실리는 사람이 읽는 형태.
    pub command_text: Option<String>,
    pub activity: Option<tasty_agent::task::timing::Activity>,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    /// 실패 사유 tail. 상세 패널이 복사 가능한 블록으로 보여준다.
    pub error_tail: Option<String>,
    /// 표준 출력 tail.
    pub output_tail: Option<String>,
    /// 버린 출력의 바이트 수. 두 스트림의 합이다. `output_tail` 없이 이것만 있으면 남긴 출력이 없다.
    pub output_dropped: Option<u64>,
    /// 이 노드로 **들어오는** 엣지 — `(상대 노드 인덱스, 관계)`. 상세 패널의
    /// 의존성 행이 그대로 쓴다(클릭하면 그 노드로 선택 점프).
    pub incoming: Vec<(usize, WorkflowRelation)>,
    /// 건너뛴 이유.
    pub skip: Option<NodeSkip>,
    /// 실행 중인 task 중 화면이 따로 보이는 세부 단계. `executing` 은 없다.
    pub phase: Option<NodePhase>,
    /// `unknown` 이 된 이유. 기록된 task 만 있다.
    pub unknown_reason: Option<String>,
    pub job: NodeJob,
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

/// 실행 중 세부 단계. 입력 대기만 자기 색을 쓰고 나머지는 실행 중 색에 라벨만 바꾼다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodePhase {
    /// agent 세션이 사람의 입력을 기다린다. `since` 는 기다리기 시작한 시각(epoch ms).
    AwaitingInput {
        provider: String,
        /// 이 화면에서 열 수 있는 세션일 때만 있다.
        surface_id: Option<u32>,
        since: u64,
    },
    /// 후처리 `run` 번째 실행.
    Postprocessing {
        run: u32,
    },
    /// 후처리 `run` 번째 실행을 기다린다(재시도).
    RetryWait {
        run: u32,
    },
    /// 후처리가 시작되기를 기다린다.
    PostprocessWait,
    /// 부른 workflow 가 끝나기를 기다린다.
    ChildWait,
    BarrierWait,
}

impl NodePhase {
    fn of(slot: &SlotView, card: Option<&TaskRunCard>) -> Option<Self> {
        if matches!(slot.work, SlotWork::Call { .. }) {
            return Some(NodePhase::ChildWait);
        }
        let card = card.filter(|c| matches!(c.state, TaskState::Running))?;
        if let Some(one) = card.together.get(&slot.id) {
            return Some(NodePhase::AwaitingInput {
                provider: one.provider.clone()?,
                surface_id: one.surface_id,
                since: one.awaiting_input_since?,
            });
        }
        let run = || {
            card.postprocess.as_ref().map(|phase| match phase {
                PostprocessPhase::Pending { run, .. }
                | PostprocessPhase::Started { run, .. }
                | PostprocessPhase::Finished { run } => *run,
            })
        };
        match &*card.activity.phase {
            "awaiting_input" => Some(NodePhase::AwaitingInput {
                provider: card.provider.clone()?,
                surface_id: card.surface_id,
                since: card.awaiting_input_since?,
            }),
            "postprocessing" => run().map(|run| NodePhase::Postprocessing { run }),
            "retry_wait" => run().map(|run| NodePhase::RetryWait { run }),
            "postprocess_wait" => Some(NodePhase::PostprocessWait),
            "child_wait" => Some(NodePhase::ChildWait),
            "barrier_wait" => Some(NodePhase::BarrierWait),
            _ => None,
        }
    }

    /// 입력 대기라면 그 세션.
    pub fn awaiting(&self) -> Option<(&str, Option<u32>, u64)> {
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
        match (&self.phase, self.status, &self.skip) {
            (Some(NodePhase::AwaitingInput { .. }), _, _) => LabelPart::AwaitingInput,
            (Some(NodePhase::Postprocessing { run }), _, _) => LabelPart::Postprocessing(*run),
            (Some(NodePhase::RetryWait { run }), _, _) => LabelPart::RetryWait(*run),
            (Some(NodePhase::PostprocessWait), _, _) => {
                LabelPart::WaitingFor(t("workflow.phase.postprocess_wait"))
            }
            (Some(NodePhase::ChildWait), _, _) => {
                LabelPart::WaitingFor(t("workflow.phase.child_wait"))
            }
            (Some(NodePhase::BarrierWait), _, _) => {
                LabelPart::WaitingFor(t("workflow.phase.barrier_wait"))
            }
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
    pub fn awaiting(&self) -> Option<(&str, Option<u32>, u64)> {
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
        let job_name = self.job.name.as_str();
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
        self.status == WorkflowStatus::Waiting && self.job.status == JobStatus::Pending
    }

    /// 돌고 있지만 다른 것을 기다리느라 실행 시간을 쓰지 않는다.
    pub fn is_held(&self) -> bool {
        self.status == WorkflowStatus::Running
            && (self.activity.as_ref().is_some_and(|a| !a.is_executing())
                || self.phase == Some(NodePhase::ChildWait))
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
        if let Some(role) = wait.owner.role() {
            return Some(t_fmt2(
                "workflow.input.owner_agent",
                role,
                &waited(wait.since),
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
    /// job 층.
    pub run: RunData,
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

/// 공통 그래프 뷰가 읽는 workflow 스냅샷. 그래프 신원은 실행 id 다.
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
        Some(&self.run.shape)
    }

    fn frame_keys(&self) -> &[String] {
        &self.run.keys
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
    /// 현재 workflow 안의 Ready 개수. 호스트 전체 개수는 아니다.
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
    /// 관찰 중인 호스트의 workflow 목록(드롭다운).
    pub workflows: Vec<WorkflowListEntry>,
    /// 지금 그리는 workflow. 목록이 비었거나 지정 id 가 사라졌으면 `None`.
    pub current: Option<WorkflowGraphData>,
    pub runner: RunnerBadgeData,
    /// 대상 id 는 있는데 목록에 없을 때 `true` — 빈 상태 문구가 갈린다.
    pub target_missing: bool,
}

/// 실행 하나를 화면 데이터로 바꾼다. 노드는 job 순서, job 안에서는 정의에 적힌 자리 순서다.
pub fn build_graph(run: &WorkflowRun, cards: &Cards, defs: &TaskDefs) -> WorkflowGraphData {
    let slots: Vec<(usize, &SlotView)> = run
        .jobs
        .iter()
        .enumerate()
        .flat_map(|(j, job)| job.slots.iter().map(move |slot| (j, slot)))
        .collect();
    let index: HashMap<&str, usize> = slots
        .iter()
        .enumerate()
        .map(|(i, (_, slot))| (slot.id.as_str(), i))
        .collect();

    let edges = drawn_edges(run, &index);
    let mut incoming: Vec<Vec<(usize, WorkflowRelation)>> = vec![Vec::new(); slots.len()];
    for edge in &edges {
        incoming[edge.to].push((edge.from, edge.relation));
    }

    let answerer = crate::runtime::task_questions::answerer_of(run);
    let run_data = RunData::build(run, &index);
    let nodes = slots
        .into_iter()
        .zip(incoming)
        .map(|((j, slot), incoming)| {
            let job = NodeJob {
                index: j,
                name: run_data.jobs[j].id.clone(),
                status: run_data.jobs[j].status,
            };
            node_data(slot, cards, defs, incoming, job, answerer.as_ref())
        })
        .collect();

    WorkflowGraphData {
        id: run.run_id.clone(),
        name: run_name(run).to_string(),
        nodes,
        edges,
        run: run_data,
    }
}

/// 노드 사이에 그릴 간선. binding 이 이미 순서를 뜻하므로 같은 쌍의 depends_on 은 그리지 않고, 같은 쌍을
/// 잇는 같은 관계는 한 줄로 그린다. job 에서 오는 간선은 [`RunData::shape`] 에 있다.
fn drawn_edges(run: &WorkflowRun, index: &HashMap<&str, usize>) -> Vec<WorkflowEdgeData> {
    let mut edges: Vec<WorkflowEdgeData> = Vec::new();
    for edge in &run.edges {
        let EdgeFrom::Slot(from) = &edge.from else {
            continue;
        };
        let (Some(&from), Some(&to)) = (index.get(from.as_str()), index.get(edge.to.as_str()))
        else {
            continue;
        };
        let relation = WorkflowRelation::of(edge.kind);
        if !edges
            .iter()
            .any(|e| (e.from, e.to, e.relation) == (from, to, relation))
        {
            edges.push(WorkflowEdgeData {
                from,
                to,
                relation,
                selection: edge.selection.map(EdgeSelection::of),
            });
        }
    }
    let bound: Vec<(usize, usize)> = edges
        .iter()
        .filter(|e| e.relation == WorkflowRelation::Binding)
        .map(|e| (e.from, e.to))
        .collect();
    edges.retain(|e| e.relation != WorkflowRelation::DependsOn || !bound.contains(&(e.from, e.to)));
    edges
}

fn node_data(
    slot: &SlotView,
    cards: &Cards,
    defs: &TaskDefs,
    incoming: Vec<(usize, WorkflowRelation)>,
    job: NodeJob,
    answerer: Option<&tasty_task_runtime::question_watch::Answerer>,
) -> WorkflowNodeData {
    let card = card_of(slot, cards);
    // 함께 맡긴 실행의 보기는 여러 자리의 것이다. 이 자리의 끝난 모양은 자리에 있다.
    let together = card.and_then(|c| c.together.get(&slot.id));
    let status = slot_status(slot, cards);
    let running = status == WorkflowStatus::Running;
    let (command_kind, command_text) = match &slot.work {
        SlotWork::Call { job } => (Some("custom".to_string()), Some(format!("call: {job}"))),
        SlotWork::Given => (None, None),
        // task 실행이 없으면 고정한 판의 정의를 보인다.
        SlotWork::Task(task) => together
            .map(|t| (&t.command_kind, &t.command_text))
            .or_else(|| card.map(|c| (&c.command_kind, &c.command_text)))
            .or_else(|| {
                let def = defs.get(&def_key(task))?;
                Some((&def.command_kind, &def.command_text))
            })
            .map(|(kind, text)| (kind.clone(), text.clone()))
            .unzip(),
    };
    WorkflowNodeData {
        id: slot.id.clone(),
        name: slot.id.clone(),
        status,
        task_run: slot.task_run.clone(),
        command_kind,
        on_failure: slot.on_failure,
        command_text,
        activity: card.map(|c| c.activity.clone()),
        started_at: card.and_then(|c| c.started_at),
        finished_at: card.and_then(|c| c.finished_at).or(slot.finished_at),
        exit_code: card
            .and_then(|c| c.exit_code)
            .or(slot.exit_code)
            .or_else(|| slot.error.as_ref()?.exit_code),
        // 자리만 실패하고 task 실행이 없을 수 있다(입력을 만들지 못함, 요청이 거절됨).
        error_tail: card
            .filter(|_| together.is_none())
            .and_then(|c| c.error_tail.clone())
            .or_else(|| slot.error.as_ref().map(|e| e.message.clone()))
            .filter(|e| !e.is_empty()),
        output_tail: match together {
            Some(one) => one.output_tail.clone(),
            // 출력을 버렸으면 후처리한 출력값으로 대신하지 않는다. 남긴 로그로 보이기 때문이다.
            None => card.and_then(|c| match c.output_dropped {
                Some(bytes) if bytes > 0 => c.output_tail.clone(),
                _ => c.output_tail.clone().or_else(|| c.output.clone()),
            }),
        },
        output_dropped: match together {
            Some(one) => one.output_dropped,
            None => card.and_then(|c| c.output_dropped),
        }
        .filter(|bytes| *bytes > 0),
        incoming,
        skip: slot.skip.as_ref().map(NodeSkip::from_reason),
        phase: running.then(|| NodePhase::of(slot, card)).flatten(),
        unknown_reason: match card.map(|c| &c.state) {
            Some(TaskState::Unknown { reason }) => reason.clone(),
            _ => None,
        },
        job,
        wait: card
            .filter(|_| running)
            .and_then(|card| InputWaitData::from_card(card, together, answerer)),
        wait_closed: card.and_then(WaitClosedWhy::from_card),
        budget: card
            .filter(|_| status == WorkflowStatus::Ready)
            .and_then(BudgetWaitData::from_card),
    }
}

/// epoch ms → `HH:MM:SS`(로컬). 상세 패널의 `Started` 행.
pub fn format_clock(epoch_ms: u64) -> String {
    let ms = i64::try_from(epoch_ms).unwrap_or(i64::MAX);
    // 표현 불가능한 타임스탬프(손상된 레코드)는 값을 지어내지 않고 비운다.
    crate::clock::local_epoch_millis(ms, "%H:%M:%S")
        .unwrap_or_else(|| t("workflow.detail.none").to_string())
}

/// [`format_clock`] 에, `now_ms` 와 로컬 날짜가 다르면 날짜를, 해도 다르면 연도까지 붙인다.
pub fn format_clock_dated(epoch_ms: u64, now_ms: u64) -> String {
    clock_dated_in(epoch_ms, now_ms, &crate::clock::local_zone())
        .unwrap_or_else(|| t("workflow.detail.none").to_string())
}

fn clock_dated_in(epoch_ms: u64, now_ms: u64, zone: &jiff::tz::TimeZone) -> Option<String> {
    let at = |ms| jiff::Timestamp::from_millisecond(i64::try_from(ms).ok()?).ok();
    let (then, now) = (at(epoch_ms)?, at(now_ms)?);
    let same = |part| {
        crate::clock::format_in(then, zone, part) == crate::clock::format_in(now, zone, part)
    };
    let pattern = if same("%Y-%m-%d") {
        "%H:%M:%S"
    } else if same("%Y") {
        "%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%d %H:%M:%S"
    };
    Some(crate::clock::format_in(then, zone, pattern))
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
    use crate::runtime::workflow_query::fixtures::{
        activity, card, cards, edge, job, run, run_of, slot, slot_in,
    };
    use tasty_task_runtime::run_card::{TaskDefCard, TogetherTask};
    use tasty_workflow::{Failure, JobState, SlotState};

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

    /// 오늘이 아니면 날짜가, 해가 다르면 연도도 붙는다. 날짜는 UTC 가 아니라 보는 곳의 시간대로 가른다.
    #[test]
    fn a_clock_of_another_day_carries_its_date() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(9));
        let ms = |text: &str| {
            let at: jiff::Timestamp = text.parse().unwrap();
            at.as_millisecond() as u64
        };
        let now = ms("2026-12-28T01:00:00Z");
        for (at, shown) in [
            ("2026-12-27T15:00:00Z", "00:00:00"),
            ("2026-12-27T14:59:59Z", "12-27 23:59:59"),
            ("2025-12-28T01:36:11Z", "2025-12-28 10:36:11"),
        ] {
            assert_eq!(clock_dated_in(ms(at), now, &zone).as_deref(), Some(shown));
        }
        assert_eq!(clock_dated_in(u64::MAX, now, &zone), None);
    }

    /// 자리와 task 실행의 id 가 같은 한 job 짜리 그래프.
    fn graph_of(task_runs: Vec<TaskRunCard>) -> WorkflowGraphData {
        let slots = task_runs
            .iter()
            .map(|c| slot(&c.run_id, Some(&c.run_id)))
            .collect();
        build_graph(
            &run("r1", vec![("build", slots)]),
            &cards(task_runs),
            &TaskDefs::new(),
        )
    }

    fn skipped(id: &str, reason: SkipReason) -> SlotView {
        SlotView {
            skip: Some(reason),
            ..slot_in(id, SlotState::Skipped)
        }
    }

    fn upstream_failed() -> SkipReason {
        SkipReason::UpstreamUnavailable {
            source: "a".into(),
            source_state: "failed".into(),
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

    /// 경로를 고른 뒤 전이 엣지는 선택 상태를, 고르지 않은 노드는 skip 이유를 싣는다. 같은 쌍의
    /// depends_on 은 binding 한 줄로 합쳐지고, 필드마다 있는 binding 도 한 줄이다.
    #[test]
    fn build_graph_carries_selection_skip_and_binding() {
        crate::i18n::init("en");
        let mut run = run(
            "r1",
            vec![(
                "build",
                vec![
                    slot_in("review", SlotState::Succeeded),
                    slot("ship", Some("tr-ship")),
                    skipped("fix", SkipReason::BranchNotSelected),
                    skipped("notify", upstream_failed()),
                ],
            )],
        );
        let transition = |to: &str, selection| tasty_workflow_runtime::view::EdgeView {
            selection: Some(selection),
            ..edge("review", to, EdgeKind::Transition)
        };
        run.edges = vec![
            edge("review", "ship", EdgeKind::DependsOn),
            transition("ship", Selection::Selected),
            transition("fix", Selection::NotSelected),
            edge("review", "ship", EdgeKind::Binding),
            edge("review", "ship", EdgeKind::Binding),
        ];
        let g = build_graph(
            &run,
            &cards(vec![card("tr-ship", TaskState::Running)]),
            &TaskDefs::new(),
        );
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
        assert_eq!(g.nodes[1].task_run.as_deref(), Some("tr-ship"));
        assert_eq!(g.nodes[2].status_label(0), "NOT SELECTED");
        assert_eq!(
            g.nodes[2].hover_text(0),
            "fix — Not selected\nWhy: Not selected by the upstream result"
        );
        assert_eq!(g.nodes[3].status_label(0), "SKIPPED");
        assert_eq!(
            g.nodes[3].hover_text(0),
            "notify — Skipped\nWhy: An upstream task did not succeed"
        );
        assert!(!g.nodes[1].hover_text(0).contains('\n'), "이유 줄이 없다");
    }

    /// 입력 대기는 `!`·자기 라벨·대기 시간을, 후처리 두 단계는 실행 번호를 붙인 라벨을 보인다.
    #[test]
    fn running_phases_change_the_card_label_glyph_and_duration() {
        crate::i18n::init("en");
        let running = |id: &str, phase: &str| TaskRunCard {
            started_at: Some(1_000),
            activity: activity(phase),
            ..card(id, TaskState::Running)
        };
        let awaiting = TaskRunCard {
            provider: Some("claude".into()),
            surface_id: Some(7),
            awaiting_input_since: Some(5_000),
            ..running("review", "awaiting_input")
        };
        let post = TaskRunCard {
            postprocess: Some(PostprocessPhase::Finished { run: 1 }),
            ..running("post", "postprocessing")
        };
        let retry = TaskRunCard {
            postprocess: Some(PostprocessPhase::Finished { run: 2 }),
            ..running("retry", "retry_wait")
        };
        let g = graph_of(vec![awaiting, post, retry, running("plain", "executing")]);
        let n = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap();

        assert_eq!(n("review").awaiting(), Some(("claude", Some(7), 5_000)));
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
        assert!(n("retry").is_held() && !n("post").is_held());
        assert_eq!(n("plain").phase, None, "executing 은 일반 실행 중이다");
        assert_eq!(n("plain").status_label(0), "RUNNING");
    }

    /// 다른 workflow 를 부른 자리는 task 실행이 없고, 그 실행이 끝날 때까지 기다리는 중으로 보인다.
    #[test]
    fn a_call_slot_waits_for_the_workflow_it_called() {
        crate::i18n::init("en");
        let call = SlotView {
            work: SlotWork::Call {
                job: "review".into(),
            },
            ..slot_in("ask", SlotState::Requested)
        };
        let g = build_graph(
            &run("r1", vec![("build", vec![call])]),
            &Cards::new(),
            &TaskDefs::new(),
        );
        let n = &g.nodes[0];
        assert_eq!(n.status, WorkflowStatus::Running);
        assert_eq!(n.status_label(0), t("workflow.phase.child_wait"));
        assert!(n.is_held() && n.task_run.is_none());
    }

    /// task 실행이 없는 자리는 고정한 판의 정의를 보이고, 실행이 있으면 실행의 명령을 보인다.
    #[test]
    fn a_slot_without_a_task_run_shows_the_command_of_its_definition() {
        let waiting = slot("deploy", None);
        let SlotWork::Task(task) = &waiting.work else {
            panic!("task slot");
        };
        let def = TaskDefCard {
            name: "Deploy".into(),
            command_kind: "agent".into(),
            command_text: "claude".into(),
        };
        let defs = TaskDefs::from([(def_key(task), def)]);
        let started = slot("deploy", Some("tr-1"));
        let shown = |slot: SlotView, cards: &Cards, defs: &TaskDefs| {
            let mut graph = build_graph(&run("r1", vec![("build", vec![slot])]), cards, defs);
            let node = graph.nodes.remove(0);
            (node.command_kind, node.command_text)
        };
        let text = |s: &str| Some(s.to_string());
        let none = Cards::new();
        assert_eq!(
            shown(waiting.clone(), &none, &defs),
            (text("agent"), text("claude"))
        );
        assert_eq!(shown(waiting, &none, &TaskDefs::new()), (None, None));
        assert_eq!(
            shown(
                started,
                &cards(vec![card("tr-1", TaskState::Running)]),
                &defs
            ),
            (text("run"), text("true"))
        );
    }

    /// 알 수 없음의 이유는 호버에 이유 줄과 재시도·취소 안내로 실린다.
    #[test]
    fn unknown_reason_reaches_the_hover_text() {
        crate::i18n::init("en");
        let unknown = |id: &str| SlotView {
            state: SlotState::Unknown,
            ..slot(id, Some(id))
        };
        let lost = TaskState::Unknown {
            reason: Some("run result lost".into()),
        };
        let g = build_graph(
            &run(
                "r1",
                vec![("build", vec![unknown("deploy"), unknown("bare")])],
            ),
            &cards(vec![
                card("deploy", lost),
                card("bare", TaskState::Unknown { reason: None }),
            ]),
            &TaskDefs::new(),
        );
        assert_eq!(
            g.nodes[0].hover_text(0),
            "deploy — Unknown\nWhy: run result lost\nRetry or cancel it to let the graph continue."
        );
        assert_eq!(g.nodes[1].hover_text(0), "bare — Unknown");
    }

    /// 함께 맡긴 실행은 여러 자리가 나눠 가리킨다. 자리마다 자기 명령과 끝난 모양을 보인다.
    #[test]
    fn slots_placed_together_show_their_own_command_and_end() {
        let one = |text: &str| TogetherTask {
            command_kind: "run".into(),
            command_text: text.into(),
            surface_id: None,
            input_wait: None,
            answer_command: None,
            awaiting_input_since: None,
            provider: None,
            exit_code: None,
            error_tail: None,
            output_tail: Some(format!("{text} said")),
            output_dropped: (text == "check").then_some(7),
        };
        let shared = TaskRunCard {
            command_kind: "custom".into(),
            command_text: "ipc: machines.run".into(),
            error_tail: Some("the entrusted run failed".into()),
            output_dropped: Some(99),
            together: [("a".into(), one("make")), ("b".into(), one("check"))].into(),
            ..card("tr-1", TaskState::Succeeded)
        };
        let ended = |id: &str, state, code, error| SlotView {
            state,
            exit_code: Some(code),
            error,
            ..slot(id, Some("tr-1"))
        };
        let why = Failure::new("execution", "Run exited with code 3");
        let g = build_graph(
            &run(
                "r1",
                vec![(
                    "build",
                    vec![
                        ended("a", SlotState::Succeeded, 0, None),
                        ended("b", SlotState::Failed, 3, Some(why)),
                    ],
                )],
            ),
            &cards(vec![shared]),
            &TaskDefs::new(),
        );
        let shown = |i: usize| {
            let n: &WorkflowNodeData = &g.nodes[i];
            let (kind, text) = (n.command_kind.as_deref(), n.command_text.as_deref());
            (kind, text, n.exit_code, n.error_tail.as_deref())
        };
        assert_eq!(shown(0), (Some("run"), Some("make"), Some(0), None));
        let why = Some("Run exited with code 3");
        assert_eq!(shown(1), (Some("run"), Some("check"), Some(3), why));
        assert_eq!(g.nodes[1].output_tail.as_deref(), Some("check said"));
        assert_eq!(g.nodes[0].output_dropped, None);
        assert_eq!(g.nodes[1].output_dropped, Some(7));
    }

    /// 버린 출력의 양은 남긴 출력이 없어도 노드에 온다. 0 은 버린 것이 없는 것이다.
    #[test]
    fn the_dropped_output_of_the_card_reaches_the_node() {
        let node = |tail: Option<&str>, dropped| {
            let shown = TaskRunCard {
                output_tail: tail.map(str::to_string),
                output_dropped: dropped,
                ..card("tr-1", TaskState::Succeeded)
            };
            let slots = vec![slot("build", Some("tr-1"))];
            let run = run("r1", vec![("the-job", slots)]);
            let node = build_graph(&run, &cards(vec![shown]), &TaskDefs::new())
                .nodes
                .remove(0);
            (node.output_tail, node.output_dropped)
        };
        let tail = || Some("end".to_string());
        assert_eq!(node(Some("end"), Some(7)), (tail(), Some(7)));
        assert_eq!(node(Some("end"), None), (tail(), None));
        assert_eq!(node(Some("end"), Some(0)), (tail(), None));
        assert_eq!(node(None, Some(7)), (None, Some(7)));
    }

    /// 후처리한 출력값은 버린 출력이 없을 때만 남긴 로그를 대신한다.
    #[test]
    fn the_output_value_does_not_stand_in_for_a_dropped_log() {
        let node = |tail: Option<&str>, dropped| {
            let shown = TaskRunCard {
                output_tail: tail.map(str::to_string),
                output: Some("value".to_string()),
                output_dropped: dropped,
                ..card("tr-1", TaskState::Succeeded)
            };
            let slots = vec![slot("build", Some("tr-1"))];
            let run = run("r1", vec![("the-job", slots)]);
            let node = build_graph(&run, &cards(vec![shown]), &TaskDefs::new())
                .nodes
                .remove(0);
            (node.output_tail, node.output_dropped)
        };
        let text = |s: &str| Some(s.to_string());
        assert_eq!(node(None, Some(7)), (None, Some(7)));
        assert_eq!(node(None, None), (text("value"), None));
        assert_eq!(node(None, Some(0)), (text("value"), None));
        assert_eq!(node(Some("end"), Some(7)), (text("end"), Some(7)));
    }

    /// 요청하기 전에 실패한 자리는 task 실행이 없으므로 자리의 오류를 보인다.
    #[test]
    fn a_slot_that_failed_before_its_request_shows_its_own_error() {
        let failed = SlotView {
            error: Some(Failure::new("input", "no such field")),
            ..slot_in("deploy", SlotState::Failed)
        };
        let g = build_graph(
            &run_of(
                "r1",
                vec![job("build", JobState::Active, &[], vec![failed])],
            ),
            &Cards::new(),
            &TaskDefs::new(),
        );
        assert_eq!(g.nodes[0].error_tail.as_deref(), Some("no such field"));
        assert_eq!(g.nodes[0].command_kind, None);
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
}
