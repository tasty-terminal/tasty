//! 저장하는 기록 — 실행, 자리, job, 그리고 task 실행에서 자리를 찾는 색인.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::entrust::BundlePlan;
use crate::error::{Error, Failure, Result};
use crate::finished::RanOn;
use crate::given::Outcome;
use crate::plan::{Job, Slot};
use crate::ports::{RunStore, TaskRunState};
use crate::resolve::SlotInput;
use crate::result::bytes_of;
use crate::transition::RouteDecision;

pub(crate) const RUN_KEY_PREFIX: &str = "tasty.workflow.run.";
pub(crate) const SLOT_KEY_PREFIX: &str = "tasty.workflow.node.";
pub(crate) const JOB_KEY_PREFIX: &str = "tasty.workflow.job.";
pub(crate) const INDEX_KEY_PREFIX: &str = "tasty.workflow.by_task_run.";
pub(crate) const RELEASE_KEY_PREFIX: &str = "tasty.workflow.release.";
pub(crate) const BUNDLE_KEY_PREFIX: &str = "tasty.workflow.bundle.";

pub(crate) const RUN_FORMAT: &str = "tasty.workflow_run/v2";
pub(crate) const SLOT_FORMAT: &str = "tasty.workflow_node/v1";
pub(crate) const JOB_FORMAT: &str = "tasty.workflow_job/v2";
pub(crate) const BUNDLE_FORMAT: &str = "tasty.workflow_bundle/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Open,
    /// 모든 job 이 끝났다.
    Finished,
}

/// 실행을 가진 머신.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    #[default]
    ThisMachine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnswerSession {
    pub provider: String,
    pub surface_id: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answering {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sessions: BTreeMap<String, AnswerSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_after_ms: Option<u64>,
}

impl Answering {
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.handoff_after_ms.is_none()
    }
}

/// 실행 하나. 제출 때 고정한 구조와 실행 입력을 모두 싣는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    pub record_format: String,
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub created_at: u64,
    /// 제출 요청의 키. 응답을 잃은 호출자가 실행을 찾는 데 쓴다.
    pub request_key: Option<String>,
    /// 키를 준 제출의 정의와 입력에서 만든 해시. 같은 키로 온 제출이 같은 요청인지 가린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_digest: Option<String>,
    /// 제출한 surface. 목록을 거르는 데만 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_surface: Option<u32>,
    /// 검증하고 기본값을 채운 실행 입력. 입력 선언이 없으면 null 이다.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub inputs: Value,
    /// 값을 받지 못한 필수 실행 입력. 이것을 읽는 자리는 기다린다.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unfilled: BTreeSet<String>,
    /// 제출한 머신에서만 도는가.
    #[serde(default)]
    pub local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answerer: Option<String>,
    #[serde(default, skip_serializing_if = "Answering::is_empty")]
    pub answering: Answering,
    #[serde(default)]
    pub held_by: HeldBy,
    pub state: RunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// 부른 자리가 취소돼 남은 자리를 모두 닫는 중이다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    pub jobs: Vec<Job>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Parent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Child>,
    /// 다른 머신에서 돌고 기록만 옮겨 온 실행이면 그 흔적.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_on: Option<RanOn>,
    /// 한 머신에 함께 맡길 자리들. 자리가 하나뿐인 묶음은 적지 않는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bundles: Vec<BundlePlan>,
}

/// 기록을 끝낼 때 더 붙는 값(끝난 시각, 취소 표지, task 실행 id)의 몫.
const CLOSING_BYTES: usize = 256;

/// 기록이 저장 상한을 넘는가. 넘으면 그 크기다. 끝낼 때 붙는 값의 자리를 남긴다.
pub(crate) fn oversize(record: &impl Serialize, limit: usize) -> Option<usize> {
    let size = bytes_of(record) + CLOSING_BYTES;
    (size > limit).then_some(size)
}

/// 이 실행을 부른 자리.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parent {
    pub run_id: String,
    pub slot_id: String,
    pub round: u32,
    /// 원소나 되풀이의 순번(0부터).
    pub index: usize,
}

/// 호출 자리가 연 하위 실행. 같은 자리·같은 회차 안에서는 연 순서대로 적는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Child {
    pub slot_id: String,
    pub round: u32,
    pub run_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotState {
    /// 실행 조건이 아직 안 됐다.
    Pending,
    /// 요청 키를 적었다. 요청이 닿았는지는 모른다.
    Requesting,
    /// task 실행 id 를 받았다. 호출 자리는 하위 실행을 열었다.
    Requested,
    /// task 실행의 결과를 알 수 없다. 종결이 아니다.
    Unknown,
    Succeeded,
    Failed,
    Cancelled,
    /// 돌지 않고 끝났다.
    Skipped,
}

impl SlotState {
    pub fn name(self) -> &'static str {
        match self {
            SlotState::Pending => "pending",
            SlotState::Requesting => "requesting",
            SlotState::Requested => "requested",
            SlotState::Unknown => "unknown",
            SlotState::Succeeded => "succeeded",
            SlotState::Failed => "failed",
            SlotState::Cancelled => "cancelled",
            SlotState::Skipped => "skipped",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SlotState::Succeeded | SlotState::Failed | SlotState::Cancelled | SlotState::Skipped
        )
    }

    pub(crate) fn of(state: TaskRunState) -> Self {
        match state {
            TaskRunState::Ready | TaskRunState::Running => SlotState::Requested,
            TaskRunState::Unknown => SlotState::Unknown,
            TaskRunState::Succeeded => SlotState::Succeeded,
            TaskRunState::Failed => SlotState::Failed,
            TaskRunState::Cancelled => SlotState::Cancelled,
        }
    }
}

/// 자리가 돌지 않고 끝난 이유.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
pub enum SkipReason {
    /// 들어오는 경로가 모두 선택되지 않았다. 실패가 아니다.
    BranchNotSelected,
    /// 필요한 앞 자리가 성공 결과를 내지 못했다.
    UpstreamUnavailable {
        source: String,
        source_state: String,
    },
    /// job 이 시작하지 않았다.
    JobNotStarted,
}

/// 자리를 취소한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelCause {
    /// 그 자리를 가리켜 취소했다.
    Requested,
    /// 실행을 멈추느라 취소했다. 맡긴 쪽은 이런 자리가 있는 실행을 다시 돌린다.
    Stopped,
}

/// 확정된 출력. 실제 null 출력과 출력 없음을 구별하려고 한 겹 싼다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Produced {
    pub value: Value,
}

/// 자리의 진행과 결과 사본.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotRecord {
    pub record_format: String,
    pub run_id: String,
    pub slot_id: String,
    pub state: SlotState,
    /// 호출 자리는 몇 번째 여는 중인지(1부터)이고, 그 밖의 자리는 사용자가 다시 돌린 횟수다.
    #[serde(default)]
    pub round: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    /// 자리를 열 때 정한 입력. 다시 요청하거나 하위 실행을 더 열 때도 이것을 쓴다. 끝나면 지운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<SlotInput>,
    /// 다시 돌릴 때 사용자가 손으로 넣은 앞 자리의 출력(앞 자리 id → 값). 앞 자리에 기록된 출력보다 먼저 읽는다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub supplied: BTreeMap<String, Produced>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_run: Option<String>,
    /// 결과를 낸 task 실행의 회차.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// 끝난 task 실행의 명령이 낸 종료 코드. 성공해도 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Produced>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<SkipReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    /// 취소를 명령한 까닭. 끝나지 않은 자리에 있으면 task 실행에 취소를 전하는 중이거나 전하지 못했다. 명령 없이 함께
    /// 닫힌 자리에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_cause: Option<CancelCause>,
    /// 뒤 자리에 넘기려고 이 자리의 task 실행이 쥐고 있는 요소 필드. 회수하면 빠진다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
}

impl SlotRecord {
    pub(crate) fn pending(run_id: &str, slot_id: &str) -> Self {
        Self {
            record_format: SLOT_FORMAT.to_string(),
            run_id: run_id.to_string(),
            slot_id: slot_id.to_string(),
            state: SlotState::Pending,
            round: 0,
            request_key: None,
            input: None,
            supplied: BTreeMap::new(),
            task_run: None,
            attempt_id: None,
            exit_code: None,
            output: None,
            session: None,
            route: None,
            skip: None,
            error: None,
            cancel_cause: None,
            elements: Vec::new(),
            finished_at: None,
        }
    }

    /// 앞 결과를 지우고 `state` 로 되돌린다. 요청에 쓴 값(키, 입력, task 실행 id)은 그대로 둔다.
    pub(crate) fn reopen(&mut self, state: SlotState) {
        *self = Self {
            state,
            round: self.round,
            request_key: self.request_key.take(),
            input: self.input.take(),
            task_run: self.task_run.take(),
            ..Self::pending(&self.run_id, &self.slot_id)
        };
    }

    /// 열기 전으로 되돌린다. 다음에 열 때 새로 요청한다. 호출 자리(`calls`)의 회차는 하위 실행을 가리키고 열 때
    /// 오르므로 그대로 둔다.
    pub(crate) fn rewind(&mut self, calls: bool) {
        let round = self.round + u32::from(!calls);
        *self = Self {
            round,
            ..Self::pending(&self.run_id, &self.slot_id)
        };
    }

    pub(crate) fn finish(&mut self, state: SlotState, now: u64) {
        self.state = state;
        // 취소가 닿기 전에 스스로 끝난 자리다.
        if state != SlotState::Cancelled {
            self.cancel_cause = None;
        }
        self.input = None;
        self.finished_at = Some(now);
    }
}

/// 다른 실행이 돌리는 자리 하나의 지금 상태.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotReport {
    pub state: SlotState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// 성공했어도 너무 커서 싣지 못했으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Produced>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<SkipReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_cause: Option<CancelCause>,
}

impl SlotReport {
    pub fn of(rec: &SlotRecord) -> Self {
        Self {
            state: rec.state,
            attempt_id: rec.attempt_id.clone(),
            exit_code: rec.exit_code,
            output: rec.output.clone(),
            session: rec.session.clone(),
            route: rec.route.clone(),
            skip: rec.skip.clone(),
            error: rec.error.clone(),
            cancel_cause: rec.cancel_cause,
        }
    }
}

/// 묶음의 진행.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleState {
    /// 맡기지 않았다.
    Waiting,
    /// 요청 키를 적었다. 요청이 닿았는지는 모른다.
    Requesting,
    /// task 실행 id 를 받았다. 자리는 그 실행의 보고로만 바뀐다.
    Requested,
    /// 맡긴 실행에서 더 올 것이 없다.
    Over,
}

/// 묶음 하나의 진행. 안의 자리의 상태는 자리 기록에 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleRecord {
    pub record_format: String,
    pub run_id: String,
    /// 묶음의 첫 자리.
    pub bundle_id: String,
    pub state: BundleState,
    /// 다시 돌린 횟수. 맡은 쪽이 스스로 연 회차도 센다.
    pub round: u32,
    /// 먼저 열려 묶음을 맡기게 한 자리.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_run: Option<String>,
    /// 자리에 옮긴 보고의 회차.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// 맡기기 전에 여기서 끝난 안의 자리. 끝난 모양을 함께 보냈으므로 새 회차에서도 그대로다.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ended: BTreeSet<String>,
    /// 끝난 모양을 받았다고 확인된 밖의 자리.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub filled: BTreeSet<String>,
    /// 전했거나 전하던 밖의 자리가 다시 돌게 됐을 때, 전하던 끝난 모양. 이 묶음에는 끝까지 이것을 전한다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept: BTreeMap<String, Outcome>,
    /// 맡긴 실행이 자리를 모두 끝내지 못한 까닭. 남은 자리는 열릴 때 이것으로 실패한다. 취소됐으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

impl BundleRecord {
    pub(crate) fn waiting(run_id: &str, bundle_id: &str, round: u32) -> Self {
        Self {
            record_format: BUNDLE_FORMAT.to_string(),
            run_id: run_id.to_string(),
            bundle_id: bundle_id.to_string(),
            state: BundleState::Waiting,
            round,
            opener: None,
            request_key: None,
            task_run: None,
            attempt_id: None,
            ended: BTreeSet::new(),
            filled: BTreeSet::new(),
            kept: BTreeMap::new(),
            error: None,
        }
    }

    /// 맡겼고 아직 끝나지 않았다. 요청이 닿았는지 모르는 것도 든다.
    pub(crate) fn is_out(&self) -> bool {
        matches!(self.state, BundleState::Requesting | BundleState::Requested)
    }

    /// 밖의 자리의 끝난 모양을 남긴다. 기록 하나에 다 들지 않으면 큰 출력부터 비운다. 비운 출력은 너무 커서 싣지
    /// 못한 출력과 같다.
    pub(crate) fn keep(&mut self, slot_id: &str, outcome: Outcome, limit: usize) {
        self.kept.entry(slot_id.to_string()).or_insert(outcome);
        while oversize(self, limit).is_some() {
            let outputs = self.kept.values_mut().filter_map(|o| {
                let size = bytes_of(o.output.as_ref()?);
                Some((size, &mut o.output))
            });
            let Some((_, largest)) = outputs.max_by_key(|(size, _)| *size) else {
                return;
            };
            *largest = None;
        }
    }
}

/// job 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// `needs` 를 기다린다.
    Pending,
    Active,
    Succeeded,
    Failed,
    Cancelled,
    /// 시작 조건이 거짓이라 열지 않았다.
    NotStarted,
}

impl JobState {
    pub fn name(self) -> &'static str {
        match self {
            JobState::Pending => "pending",
            JobState::Active => "active",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::NotStarted => "not_started",
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, JobState::Pending | JobState::Active)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRecord {
    pub record_format: String,
    pub run_id: String,
    pub job_id: String,
    pub state: JobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_started: Option<NotStarted>,
    /// 끝날 때 굳힌 결과 문서.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

/// 시작하지 않은 이유.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotStarted {
    pub blocking: Vec<Blocking>,
}

/// 시작 조건을 거짓으로 만든 앞 job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocking {
    pub job: String,
    pub state: JobState,
}

impl JobRecord {
    pub(crate) fn pending(run_id: &str, job_id: &str) -> Self {
        Self {
            record_format: JOB_FORMAT.to_string(),
            run_id: run_id.to_string(),
            job_id: job_id.to_string(),
            state: JobState::Pending,
            opened_at: None,
            finished_at: None,
            not_started: None,
            result: None,
        }
    }
}

/// task 실행 id 에서 자리를 찾는 색인.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskRunOwner {
    pub run_id: String,
    pub slot_id: String,
}

/// 아직 전하지 못한 요소 회수. 실행이 끝난 뒤에도 남아 전해질 때까지 다시 보낸다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingRelease {
    pub fields: BTreeSet<String>,
}

/// 실행 하나의 기록 전체.
#[derive(Debug, Clone, PartialEq)]
pub struct RunView {
    pub run: RunRecord,
    /// job id → 기록.
    pub jobs: BTreeMap<String, JobRecord>,
    /// 자리 id → 기록.
    pub slots: BTreeMap<String, SlotRecord>,
    /// 묶음의 첫 자리 id → 기록.
    pub bundles: BTreeMap<String, BundleRecord>,
}

impl RunView {
    /// 자리의 정의.
    pub(crate) fn slot(&self, slot_id: &str) -> Option<&Slot> {
        let (j, s) = self.locate(slot_id)?;
        Some(&self.run.jobs[j].slots[s])
    }

    /// 자리가 든 묶음. 혼자 맡기거나 맡기지 않는 자리면 없다.
    pub(crate) fn bundle(&self, slot_id: &str) -> Option<(&BundlePlan, &BundleRecord)> {
        let plan = self.run.bundles.iter().find(|b| b.has(slot_id))?;
        Some((plan, self.bundles.get(plan.id())?))
    }

    /// 자리가 실패했지만 대신할 자리가 성공했는가.
    pub fn recovered(&self, slot_id: &str) -> bool {
        self.locate(slot_id).is_some_and(|(j, s)| {
            let slots = &self.run.jobs[j].slots;
            let failed = self
                .slots
                .get(slot_id)
                .is_some_and(|r| r.state == SlotState::Failed);
            failed && crate::classify::recovered(&slots[s], slots, &self.slots)
        })
    }

    /// 자리가 든 job 의 순번과 그 안의 순번.
    pub(crate) fn locate(&self, slot_id: &str) -> Option<(usize, usize)> {
        self.run.jobs.iter().enumerate().find_map(|(j, job)| {
            let s = job.slots.iter().position(|s| s.id == slot_id)?;
            Some((j, s))
        })
    }

    /// 저장 키와 값 전부.
    pub(crate) fn entries(&self) -> Result<BTreeMap<String, Value>> {
        let id = &self.run.run_id;
        let mut out = BTreeMap::new();
        out.insert(run_key(id), encode(&self.run)?);
        for (job, rec) in &self.jobs {
            out.insert(job_key(id, job), encode(rec)?);
        }
        for (slot, rec) in &self.slots {
            out.insert(slot_key(id, slot), encode(rec)?);
        }
        for (bundle, rec) in &self.bundles {
            out.insert(bundle_key(id, bundle), encode(rec)?);
        }
        Ok(out)
    }

    pub fn load(store: &dyn RunStore, run_id: &str) -> Result<Option<Self>> {
        let Some(run) = get::<RunRecord>(store, &run_key(run_id), Some(RUN_FORMAT))? else {
            return Ok(None);
        };
        // 딸린 기록의 id 는 실행 기록에 다 있다. 접두사로 찾으면 저장소 전체를 훑는다.
        let job_ids = run.jobs.iter().map(|job| job.id.clone());
        let job_keys: Vec<_> = job_ids.map(|id| (job_key(run_id, &id), id)).collect();
        let slot_ids = run.jobs.iter().flat_map(|job| &job.slots);
        let slot_keys: Vec<_> = slot_ids
            .map(|slot| (slot_key(run_id, &slot.id), slot.id.clone()))
            .collect();
        let bundle_ids = run.bundles.iter().map(|b| b.id().to_string());
        let bundle_keys: Vec<_> = bundle_ids.map(|id| (bundle_key(run_id, &id), id)).collect();
        let bundles = if bundle_keys.is_empty() {
            BTreeMap::new()
        } else {
            get_all(store, bundle_keys, BUNDLE_FORMAT)?
        };
        let view = Self {
            jobs: get_all(store, job_keys, JOB_FORMAT)?,
            slots: get_all(store, slot_keys, SLOT_FORMAT)?,
            bundles,
            run,
        };
        view.check_complete()?;
        Ok(Some(view))
    }

    pub(crate) fn check_complete(&self) -> Result<()> {
        for job in &self.run.jobs {
            let missing = if !self.jobs.contains_key(&job.id) {
                format!("job {}", job.id)
            } else if let Some(slot) = job.slots.iter().find(|s| !self.slots.contains_key(&s.id)) {
                format!("task {}", slot.id)
            } else {
                continue;
            };
            return Err(Error::Unreadable(format!(
                "workflow run {} has no record of {missing}",
                self.run.run_id
            )));
        }
        let mut bundles = self.run.bundles.iter().map(BundlePlan::id);
        if let Some(missing) = bundles.find(|id| !self.bundles.contains_key(*id)) {
            return Err(Error::Unreadable(format!(
                "workflow run {} has no record of the tasks placed with {missing}",
                self.run.run_id
            )));
        }
        Ok(())
    }
}

pub(crate) fn bundle_key(run_id: &str, bundle_id: &str) -> String {
    format!("{BUNDLE_KEY_PREFIX}{run_id}.{bundle_id}")
}

pub(crate) fn run_key(run_id: &str) -> String {
    format!("{RUN_KEY_PREFIX}{run_id}")
}

pub(crate) fn job_key(run_id: &str, job_id: &str) -> String {
    format!("{JOB_KEY_PREFIX}{run_id}.{job_id}")
}

pub(crate) fn slot_key(run_id: &str, slot_id: &str) -> String {
    format!("{SLOT_KEY_PREFIX}{run_id}.{slot_id}")
}

pub(crate) fn index_key(task_run: &str) -> String {
    format!("{INDEX_KEY_PREFIX}{task_run}")
}

pub(crate) fn release_key(task_run: &str) -> String {
    format!("{RELEASE_KEY_PREFIX}{task_run}")
}

pub(crate) fn encode(record: &impl Serialize) -> Result<Value> {
    serde_json::to_value(record).map_err(|e| Error::Unreadable(e.to_string()))
}

/// 기록 하나를 읽는다. `format` 을 주면 형식 표지가 같아야 한다.
pub(crate) fn decode<T: DeserializeOwned>(
    key: &str,
    value: Value,
    format: Option<&str>,
) -> Result<T> {
    if let Some(format) = format {
        let found = value.get("record_format").and_then(Value::as_str);
        if found != Some(format) {
            return Err(Error::Unreadable(format!(
                "{key} has unsupported record_format {found:?} (supported: {format})"
            )));
        }
    }
    serde_json::from_value(value).map_err(|e| Error::Unreadable(format!("{key}: {e}")))
}

pub(crate) fn get<T: DeserializeOwned>(
    store: &dyn RunStore,
    key: &str,
    format: Option<&str>,
) -> Result<Option<T>> {
    store
        .get(key)
        .map_err(Error::Store)?
        .map(|v| decode(key, v, format))
        .transpose()
}

/// (키, id) 의 기록을 한 번에 읽는다. 없는 것은 뺀다.
fn get_all<T: DeserializeOwned>(
    store: &dyn RunStore,
    wanted: Vec<(String, String)>,
    format: &str,
) -> Result<BTreeMap<String, T>> {
    let (keys, ids): (Vec<_>, Vec<_>) = wanted.into_iter().unzip();
    let found = store.get_many(&keys).map_err(Error::Store)?;
    let present = keys.iter().zip(ids).zip(found);
    present
        .filter_map(|((key, id), value)| Some((key, id, value?)))
        .map(|(key, id, value)| Ok((id, decode(key, value, Some(format))?)))
        .collect()
}
