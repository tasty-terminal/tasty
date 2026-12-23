//! Task primitive — DAG, 상태 머신, memory 영속.
//!
//! 의도적으로 IPC/GUI와 독립적이다. 호스트는 본 모듈의 API를 호출해 task 모델을
//! 영속하고, 별도 스케줄러가 `Ready` 상태 task를 실제로 실행한다 (`Run`은 Surface
//! 없는 bare subprocess spawn + stdout/stderr 캡처, `Custom`은 임의 IPC dispatch —
//! 옵션 폴링 포함, `Reduce`는 본 크레이트 내부 reducer로). 실행 완료 신호가 들어오면
//! 호스트가 `TaskStore::set_state`로 진행시키고 downstream의 readiness가 갱신된다.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tasty_utils::id::WorkspaceId;

/// Task의 고유 식별자. 형식 `t-<timestamp_ms>-<seq>` (예: `t-1716800000123-7`).
/// 호스트가 본 크레이트 외부에서 임의 문자열로 생성해도 무방하지만, 본 모듈의
/// 헬퍼는 위 형식으로 발급한다.
pub type TaskId = String;

/// Task의 state 머신.
///
/// 변환 규칙:
/// - `Waiting → Ready` (의존성 모두 Succeeded)
/// - `Waiting → Skipped` (의존성 중 하나 Failed, downstream skip 모드)
/// - `Waiting → Cancelled` (사용자/abort)
/// - `Ready → Running` (스케줄러가 실행 시작)
/// - `Ready → Cancelled`
/// - `Running → Succeeded`
/// - `Running → Failed`
/// - `Running → Cancelled`
/// - `Running → Unknown` (실행 결과를 회수할 수 없게 됨. 재시작 뒤 감시하던 프로세스를 잃은 경우 등)
/// - `Unknown → Ready` (사용자 명시 retry)
/// - `Unknown → Cancelled`
///
/// 재시작 후 핸들 복원과 상태 정리는 호스트가 담당한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskState {
    Waiting,
    Ready,
    Running,
    Succeeded,
    Failed {
        error: String,
    },
    Cancelled,
    Skipped,
    /// 실행이 끝났을 수 있지만 결과를 회수할 수 없다. 종결이 아니며 사람이 retry·cancel 한다.
    Unknown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl TaskState {
    pub fn name(&self) -> &'static str {
        match self {
            TaskState::Waiting => "waiting",
            TaskState::Ready => "ready",
            TaskState::Running => "running",
            TaskState::Succeeded => "succeeded",
            TaskState::Failed { .. } => "failed",
            TaskState::Cancelled => "cancelled",
            TaskState::Skipped => "skipped",
            TaskState::Unknown { .. } => "unknown",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            TaskState::Succeeded
                | TaskState::Failed { .. }
                | TaskState::Cancelled
                | TaskState::Skipped
        )
    }
}

/// Task가 실패했을 때 downstream 처리 정책.
///
/// Abort/ContinueDownstream은 의존하는 downstream 작업에 설정한다.
/// Fallback은 실패할 수 있는 upstream 작업에 설정한다.
/// downstream의 의존성 실패는 그 작업의 정책으로 평가한다. 이때 Fallback을
/// 잘못 설정하면 None을 반환해 Waiting에 남을 수 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[derive(Default)]
pub enum OnFailure {
    /// downstream 모두 `Skipped`로.
    #[default]
    Abort,
    /// downstream을 정상 진행 (의존성 실패를 성공처럼 취급).
    ContinueDownstream,
    /// main 이 `Failed` 로 전이해야만 도는 대체 경로. 그 fallback 이 Succeed 하면
    /// downstream 이 정상 진행.
    ///
    /// 두 형식 지원 (둘 중 정확히 하나):
    /// - `task`: 사전에 존재하는 task id (기존 동작). main 이 `Failed` 가 되기
    ///   전까지는 **dormant** 하다 — `depends_on` 이 비어 있어도 곧장 `Ready`
    ///   로 뜨지 않는다(`TaskGraph::evaluate_readiness` 의 dormant 판정,
    ///   `TaskStore::create` 가 main 생성 시점에 이미 `Ready` 였던 대상을
    ///   `Waiting` 으로 소급 정정). main 이 `Succeeded`/`Cancelled`/`Skipped`
    ///   로 끝나 다시는 `Failed` 가 될 일이 없어지면(`set_state`), 그 fallback
    ///   은 `Waiting` 에 영구 잔류하지 않고 `Skipped` 로 마감된다.
    /// - `inline`: 동적 spec — main 이 Failed 가 되는 set_state 분기에서
    ///   `TaskStore::create` 가 새 fallback task 를 생성. `metadata.fallback_of`
    ///   에 main.id 가 자동 주입되어 idempotency 보장 + downstream 재평가 추적.
    ///   task 자체가 실패 시점에야 생기므로 dormant 상태를 거치지 않는다.
    Fallback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inline: Option<Box<InlineFallbackSpec>>,
    },
}

/// `OnFailure::Fallback { inline: Some(...) }` 의 동적 생성 spec.
///
/// `depends_on_override` 가 `None` 이면 main task 의 `depends_on` 을 그대로 복사한다.
/// 사용자가 inline 의 `on_failure` 를 또 `Fallback{inline=...}` 으로 nested 하는
/// 경우는 runtime 검증 안 함 — 무한 재귀 방지는 사용자 책임 (max depth 1 권고).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineFallbackSpec {
    pub name: String,
    pub command: TaskCommand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on_override: Option<Vec<TaskId>>,
    #[serde(default)]
    pub on_failure: OnFailure,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

/// Task가 실행할 동작.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskCommand {
    /// Surface(Tab) 없는 bare subprocess 로 일반 명령 실행. stdout/stderr 를 각각
    /// 마지막 64KiB(tail)까지 캡처해 `TaskResult.output`(성공 시) 또는 에러 메시지
    /// (실패 시)에 싣는다 — tty 가 필요한 명령은 지원하지 않는다(그건 `pty.*`의 몫).
    Run {
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
    },
    /// 임의 IPC 메서드 호출 위임 (호출자가 해당 메서드의 권한을 보유해야 함).
    ///
    /// `poll` 이 `None` 이면 dispatch 응답으로 즉시 종결한다(`CustomImmediate`).
    /// `Some(..)` 이면 dispatch 후 terminal 상태 도달까지 `poll` 사양대로 폴링한다
    /// — 코어가 모르는 임의 비동기 작업(예: 자식 에이전트 spawn 후 idle 까지 대기)을
    /// 어떤 플러그인이든 표현할 수 있는 범용 메커니즘.
    Custom {
        ipc_method: String,
        #[serde(default)]
        params: serde_json::Value,
        /// 인라인 PollSpec 또는 등록 전략 이름. None이면 호스트가 기본 전략을 찾고,
        /// 기본 전략도 없으면 dispatch 응답으로 즉시 완료한다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        poll: Option<Box<PollSpecRef>>,
    },
    /// 다른 task의 결과를 합성.
    Reduce {
        inputs: Vec<TaskId>,
        strategy: ReducerStrategy,
    },
    /// 명시적 barrier 대기. barrier 가 Closed 되면 Succeeded, TimedOut 이면 Failed.
    /// timeout 은 barrier 자체의 `timeout_ms` 가 단일 출처.
    WaitBarrier {
        /// 기다릴 barrier. 비우면 v2 계약의 `input_mapping.barrier` 가 입력에서 정한다.
        /// 둘 중 정확히 하나가 있어야 한다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// agent 세션 한 턴. v2 계약으로만 만든다. 턴이 끝나고 결과를 수집·검증해야 성공한다
    /// (idle·needs_input 만으로는 끝나지 않는다).
    Agent {
        /// 결과 수집을 지원하는 provider. IPC namespace 이름이며 자격은 [`agent::check_provider`] 가 판정한다.
        provider: String,
        session: agent::AgentSession,
        /// 세션에 보낼 지시. 입력은 계약의 `input_mapping.input_block` 으로 뒤에 붙인다.
        instruction: String,
        /// 턴 전체의 기한(ms). 지나면 실패하고 세션은 그대로 둔다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    /// 사람(또는 다른 agent)의 답을 기다린다. v2 계약으로만 만든다. 프로세스를 띄우지 않고
    /// 회차의 입력 대기가 열리며, `agent.task_answer` 의 답이 그 회차의 출력이 된다.
    HumanInput {
        /// 답하는 쪽에 보일 내용.
        prompt: String,
        /// 있으면 답은 이 중 하나이고 출력은 `{"choice", "comment"?}` 로 고정된다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choices: Option<Vec<input_wait::InputChoice>>,
        /// 답을 받는 기한(ms). 지나면 `input_timeout` 으로 실패한다. 없으면 기한이 없다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
}

/// dispatch 후 state_field가 terminal_states에 도달할 때까지 poll_method를 호출한다.
/// 플러그인 완료 전략과의 필드 대응은 호스트 completion_strategy_to_poll_spec이 담당한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PollSpec {
    /// 폴링 시 호출할 IPC method (예: `"<plugin>.wait"`).
    pub poll_method: String,
    /// dispatch 응답 키 → poll params 키 매핑 (예: `{"child_index":"child_index"}`).
    /// 응답이 원 요청보다 우선해 poll params 를 채운다.
    #[serde(default)]
    pub map_from_response: HashMap<String, String>,
    /// 원 dispatch params 키 → poll params 키 매핑 (예: `{"surface_id":"surface_id"}`).
    #[serde(default)]
    pub map_from_request: HashMap<String, String>,
    /// 응답에서 상태를 읽을 필드명 (예: `"state"`).
    pub state_field: String,
    /// terminal 로 간주할 상태값 목록 (예: `["idle","needs_input"]`).
    /// 비-terminal 상태는 모두 계속 폴링(Active)으로 취급한다.
    pub terminal_states: Vec<String>,
    /// 실패로 종결할 상태. terminal_states와 겹치면 실패가 우선한다.
    /// 옛 DAG JSON도 읽을 수 있도록 생략 시 빈 목록을 사용한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failure_states: Vec<String>,
    /// task별 조회 완료 뒤 다음 조회까지 최소 대기(ms). 생략 시 500ms.
    /// 최초·복원 조회는 즉시 하며 0은 runner tick마다 한 번을 허용한다.
    #[serde(default = "default_poll_interval_ms")]
    pub interval_ms: u64,
    /// 전체 폴링 timeout (ms). `None` 이면 무한 대기.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

fn default_poll_interval_ms() -> u64 {
    500
}

/// 완료 전략의 이름 참조 또는 인라인 PollSpec. 호스트가 이름을 해석한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PollSpecRef {
    /// 등록된 완료 판정 전략 이름(레지스트리 id, `<owner>/<short>`)을 참조.
    /// 해석은 host(`crates/tasty-task-runtime/src/runner_host.rs`)가 완료 판정 전략 레지스트리로
    /// 수행한다 — 이 크레이트는 레지스트리를 모른다(코어가 특정 에이전트를 모르는
    /// 것과 같은 층위 분리, `docs/dev-guide/agent-runner.md`).
    Named { strategy: String },
    /// 기존 인라인 형태. 하위호환 — 기존 DAG JSON 은 그대로 동작한다.
    Inline(PollSpec),
}

/// Reducer 합성 전략.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReducerStrategy {
    FirstSuccess,
    All,
    MergeJson,
    ConcatText,
    /// shell 명령으로 결과 배열 stdin 전달, stdout이 최종.
    Custom {
        command: String,
    },
}

/// Task 실행 결과. `Succeeded`/`Failed` 상태에서만 채워진다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskResult {
    /// 종료 코드 (Run의 exit_code 등).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// 실행 산출물 (Custom의 IPC 응답, 폴링 종료 시 마지막 응답 등). `Run`(성공 시)은
    /// `{"pid", "stdout": {"text","truncated","dropped_bytes"}, "stderr": {..}}` 형태 —
    /// 각 스트림은 마지막 64KiB(tail)만 보관하고, 상한을 넘긴 만큼만 `truncated`/
    /// `dropped_bytes` 로 알린다. `Run` 실패 시엔 이 필드가 아니라 `error` 에 캡처
    /// 결과가 실린다(`TaskExecutor::poll` 계약상 `Failed` 는 문자열 하나만 나른다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<serde_json::Value>,
    /// 에러 사유 (Failed 상태에서만).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 영속되는 Task 한 레코드.
/// 역직렬화는 [`record::TaskWire`] 를 거친다. v2 결과의 typed 값은 계약의 출력 스키마가
/// 있어야 읽을 수 있기 때문이다. 직렬화는 필드 그대로다(typed 값이 스스로 wire 형식을 쓴다).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "record::TaskWire")]
pub struct Task {
    pub id: TaskId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub command: TaskCommand,
    #[serde(default)]
    pub depends_on: Vec<TaskId>,
    pub state: TaskState,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskResult>,
    #[serde(default)]
    pub on_failure: OnFailure,
    #[serde(default)]
    pub metadata: serde_json::Value,
    /// fallback 예약 상태. 참조할 main을 만들기 전에는 readiness 평가를 보류한다.
    /// main 생성 시 예약을 해제하고 일반 fallback 대기 규칙을 적용한다.
    /// 필드가 없는 옛 작업은 false로 읽는다.
    #[serde(default)]
    pub reserved_for_fallback: bool,
    /// v2 계약. 없으면 v1 task 다. v2 task 는 v1 과 다른 저장 namespace 에 둔다
    /// ([`TYPED_TASK_KEY_PREFIX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<TaskContract>,
    /// v2 결과. `result` 에는 같은 결과의 v1 형식 투영을 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed_result: Option<TypedResult>,
    /// 그래프로 함께 제출된 task 의 그래프 id. 그 그래프의 활성화 레코드가 저장되기
    /// 전에는 실행 대상이 되지 않는다([`TASK_GRAPH_KEY_PREFIX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_id: Option<String>,
    /// 마지막 실행 직전에 해석한 v2 입력. 원본 정의(계약·command)와 따로 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_snapshot: Option<InputSnapshot>,
    /// 마지막 dispatch 에서 custom 비동기 task 가 받은 접수 응답. 결과를 확정하면 `raw.accepted` 로
    /// 옮기고 여기서는 비운다(한 벌만 남는다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<contract::AcceptedResponse>,
    /// 마지막 dispatch 가 발급한 report 토큰. 이 회차가 열려 있는 동안 custom 기록을 받는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_token: Option<report::ReportToken>,
    /// v2 task 의 마지막 실행 회차. Running 전이마다 새 회차를 만든다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<TaskAttempt>,
    /// v2 task 가 전이로 고른 경로. 성공한 회차의 결과와 같은 쓰기로 저장한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteDecision>,
    /// v2 task 가 실행 없이 Skipped 로 끝난 이유.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<SkipReason>,
    /// 이 task 를 만든 surface. 생성 요청의 `caller_surface_id` 이며 인증된 신원이 아니다.
    /// 값이 없던 요청과 필드가 생기기 전의 레코드는 `None` 이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_surface: Option<u32>,
    /// 저장된 정의의 판 하나를 요청받아 도는 실행이면 그 요청. 이 값이 있는 task 는 다른 저장
    /// namespace 에 있고 task 목록과 그래프에 들지 않는다([`task_run`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Box<task_run::RunOrigin>>,
}

impl Task {
    /// wait_barrier 가 기다릴 barrier. 정적 `name` 이 없으면 입력 snapshot 에서 받은 이름이다.
    /// 입력을 아직 해석하지 않았거나 wait_barrier 가 아니면 없다.
    pub fn barrier_name(&self) -> Option<&str> {
        let TaskCommand::WaitBarrier { name } = &self.command else {
            return None;
        };
        name.as_deref().or_else(|| {
            self.input_snapshot
                .as_ref()
                .and_then(|s| s.execution.barrier.as_deref())
        })
    }

    /// v2 계약이 있는 task 인가.
    pub fn is_typed(&self) -> bool {
        self.contract.is_some()
    }

    /// Running 인 v2 task 의 세부 단계. 후처리(`postprocessing`·`retry_wait`), 입력 대기
    /// (`awaiting_input`: 열린 대기 필드 또는 agent 세션의 입력 대기), 그 밖의 실행(`executing`)이다. v1 task 와 Running 이 아닌 task 는 없다.
    pub fn phase(&self) -> Option<&'static str> {
        if !self.is_typed() || !matches!(self.state, TaskState::Running) {
            return None;
        }
        let waiting = self
            .attempt
            .as_ref()
            .is_some_and(|a| a.input_wait.is_some());
        Some(
            self.postprocess_phase()
                .or(waiting.then_some("awaiting_input"))
                .or_else(|| agent::phase(self))
                .unwrap_or("executing"),
        )
    }
}

/// v1 task 레코드의 memory 키 접두사.
pub(super) const TASK_KEY_PREFIX: &str = "tasty.agent.task.";

/// v2 task 레코드의 memory 키 접두사. v1 접두사로 시작하지 않으므로 v1 목록 조회
/// (구버전 앱 포함)는 이 레코드를 읽지 않는다. 구버전의 목록 조회는 해석하지 못한
/// 레코드 하나로 전체가 실패하므로 같은 접두사에 두면 v1 task 까지 조회할 수 없게 된다.
pub(super) const TYPED_TASK_KEY_PREFIX: &str = "tasty.agent.typed_task.";

/// v2 레코드 envelope 의 형식 표지. 레코드를 v1 namespace 로 옮겨도 v1 `Task` 의
/// 필수 필드가 없어 실행 레코드로 읽히지 않는다.
pub const TYPED_TASK_RECORD_FORMAT: &str = "tasty.task/v2";

/// 그래프 활성화 레코드의 memory 키 접두사. 레코드가 있으면 그 그래프의 task 가 실행
/// 대상이 된다. 레코드 하나를 쓰는 것으로 그래프 전체가 한 번에 활성화된다.
pub(super) const TASK_GRAPH_KEY_PREFIX: &str = "tasty.agent.task_graph.";

/// 그래프 활성화 레코드의 형식 표지.
pub const TASK_GRAPH_RECORD_FORMAT: &str = "tasty.task_graph/v1";

pub(super) fn task_key(id: &TaskId) -> crate::Result<String> {
    crate::component_key(TASK_KEY_PREFIX, "task id", id)
}

pub(super) fn typed_task_key(id: &TaskId) -> crate::Result<String> {
    crate::component_key(TYPED_TASK_KEY_PREFIX, "task id", id)
}

/// `MemoryStore` 위에 얹은 Task 영속 + state 머신.
///
/// 본 store는 빌려 쓰는 형태. 호스트가 `MemoryStore`의 lock을 잡은 상태에서
/// 임시로 wrap해 호출한다.
pub(super) fn is_valid_transition(from: &TaskState, to: &TaskState) -> bool {
    use TaskState::*;
    match (from, to) {
        (Waiting, Ready)
        | (Waiting, Skipped)
        | (Waiting, Cancelled)
        | (Ready, Running)
        | (Ready, Cancelled)
        | (Running, Succeeded)
        | (Running, Failed { .. })
        | (Running, Cancelled)
        | (Running, Unknown { .. })
        | (Unknown { .. }, Ready)
        | (Unknown { .. }, Cancelled)
        | (Unknown { .. }, Waiting) => true,
        // retry 경로는 별도 메서드에서 처리. 직접 set_state로는 거부.
        _ => false,
    }
}

/// on_failure 정책에 따라 downstream task의 목표 상태를 결정.
/// 호출 시점 `task`는 dep 중 하나가 실패해 `evaluate_readiness`가 `Skipped`를
/// 반환한 상태로 가정한다.
pub(super) fn apply_on_failure(task: &Task, _all: &[Task]) -> Option<TaskState> {
    match &task.on_failure {
        OnFailure::Abort => Some(TaskState::Skipped),
        OnFailure::ContinueDownstream => Some(TaskState::Ready),
        // v2 의 fallback 은 자기 실행 실패에만 적용한다. 선행이 실패해 실행하지 못하는
        // task 는 영구 대기로 남기지 않고 skip 한다.
        OnFailure::Fallback { .. } if task.is_typed() => Some(TaskState::Skipped),
        // Fallback은 호스트가 fallback task를 별도 트리거해야 함. 본 task는 일단
        // Waiting을 유지하고, fallback이 Succeed하면 그때 호스트가 다시 평가.
        OnFailure::Fallback { .. } => None,
    }
}

pub mod agent;
pub mod attempt;
pub mod binding;
pub mod contract;
mod graph;
pub mod input_wait;
pub mod postprocess;
pub mod preprocess;
mod record;
pub mod record_limit;
pub mod report;
pub mod route;
mod store;
pub mod task_run;
pub mod terminal;
pub mod timing;
pub mod workflow;

/// task 계약의 값 타입. 정의는 `tasty-contract` 에 있다.
pub use tasty_contract::types;

pub use agent::{AgentLink, AgentSession};
pub use attempt::{Completion, CompletionOutcome, CompletionReceipt, TaskAttempt};
pub use binding::{InputBinding, InputMapping, InputSnapshot};
pub use contract::{FailureCode, TaskContract, TypedResult};
pub use graph::*;
pub use route::{RouteDecision, SkipReason, Transitions};
pub use store::*;
pub use workflow::{
    WorkflowStateCounts, WorkflowSummary, group_tasks_into_workflows,
    group_tasks_into_workflows_named, workflows_created_by,
};

#[cfg(test)]
#[path = "task/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "task/tests/typed_store_tests.rs"]
mod typed_store_tests;

#[cfg(test)]
#[path = "task/tests/graph_submit_tests.rs"]
mod graph_submit_tests;

#[cfg(test)]
#[path = "task/tests/element_graph_tests.rs"]
mod element_graph_tests;

#[cfg(test)]
#[path = "task/tests/completion_tests.rs"]
mod completion_tests;

#[cfg(test)]
#[path = "task/tests/postprocess_store_tests.rs"]
mod postprocess_store_tests;

#[cfg(test)]
#[path = "task/tests/postprocess_too_large_tests.rs"]
mod postprocess_too_large_tests;

#[cfg(test)]
#[path = "task/tests/route_tests.rs"]
mod route_tests;

#[cfg(test)]
#[path = "task/tests/workflow_store_tests.rs"]
mod workflow_store_tests;

#[cfg(test)]
#[path = "task/tests/agent_tests.rs"]
mod agent_tests;

#[cfg(test)]
#[path = "task/tests/input_wait_tests.rs"]
mod input_wait_tests;

#[cfg(test)]
#[path = "task/tests/creator_tests.rs"]
mod creator_tests;

#[cfg(test)]
#[path = "task/tests/workflow_run_tests.rs"]
mod workflow_run_tests;

#[cfg(test)]
#[path = "task/tests/workflow_judge_tests.rs"]
mod workflow_judge_tests;

#[cfg(test)]
#[path = "task/tests/workflow_own_tests.rs"]
mod workflow_own_tests;

#[cfg(test)]
#[path = "task/tests/workflow_result_tests.rs"]
mod workflow_result_tests;

#[cfg(test)]
#[path = "task/tests/host_scope_tests.rs"]
mod host_scope_tests;
