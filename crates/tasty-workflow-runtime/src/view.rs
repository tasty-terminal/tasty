//! 실행 하나의 보기. 화면, 다른 머신으로 보내는 사본, IPC 응답, CLI 가 함께 쓰는 모양이다.
//!
//! 자리의 상태까지만 담는다. 도는 중인 task 실행의 자세한 상태(대기열, 입력 대기, 명령)는
//! [`SlotView::task_run`] 으로 task 쪽에서 읽는다.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_workflow::{
    Answering, CancelCause, Child, Failure, JobState, NotStarted, Parent, PinnedTask, Produced,
    RanOn, RunState, SkipReason, SlotState, StartWhen,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answerer: Option<String>,
    #[serde(default, skip_serializing_if = "Answering::is_empty")]
    pub answering: Answering,
    pub state: RunState,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_surface: Option<u32>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub inputs: Value,
    /// 정의에 적힌 순서.
    pub jobs: Vec<JobView>,
    pub edges: Vec<EdgeView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Parent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Child>,
    /// 다른 머신에서 돌고 기록만 옮겨 온 실행이면 그 흔적.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_on: Option<RanOn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobView {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub state: JobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_started: Option<NotStarted>,
    /// 굳힌 결과 문서.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// 정의에 적힌 순서.
    pub slots: Vec<SlotView>,
}

/// 자리가 하는 일.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlotWork {
    Task(PinnedTask),
    /// 다른 workflow 의 job 을 부른다. 연 실행은 [`WorkflowRun::children`] 에 있다.
    Call {
        job: String,
    },
    /// 다른 곳에서 돌고 끝난 모양만 받는다.
    Given,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailurePolicy {
    Abort,
    ContinueDownstream,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlotView {
    /// 실행 하나 안에서 겹치지 않는다.
    pub id: String,
    pub work: SlotWork,
    pub on_failure: FailurePolicy,
    pub state: SlotState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    /// 끝난 명령의 종료 코드. 다른 머신에서 돈 것도 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<SkipReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    /// 취소를 명령한 까닭. 명령 없이 함께 닫힌 자리에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_cause: Option<CancelCause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// 자리의 출력. 옮겨 온 실행에만 있다. 이 머신에서 돈 자리의 출력은 [`Self::task_run`] 으로 읽는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Produced>,
    /// 실패했지만 대신할 자리가 성공했다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recovered: bool,
    /// 기다리는 중인데 앞 자리의 상태 때문에 저절로는 열리지 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked: bool,
}

/// 간선의 시작.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeFrom {
    Slot(String),
    Job(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    DependsOn,
    Fallback,
    Binding,
    /// 여러 자리의 결과를 레코드 목록으로 읽는다(`records_of`).
    Reduce,
    Transition,
    /// 앞 job 의 결과를 입력으로 읽는다.
    FromJob,
}

/// 전이 간선의 선택 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    Pending,
    Selected,
    NotSelected,
    Unavailable,
}

/// 자리로 들어가는 간선. 선언한 것을 모두 싣는다. 같은 쌍의 `depends_on` 과 `binding` 을 한 줄로 줄이는
/// 것은 그리는 쪽이 한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeView {
    pub from: EdgeFrom,
    /// 자리 id.
    pub to: String,
    pub kind: EdgeKind,
    /// `transition` 만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
}
