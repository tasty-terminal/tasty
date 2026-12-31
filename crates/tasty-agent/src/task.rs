//! task 실행 기록과 상태 머신, memory 영속.
//!
//! IPC/GUI 와 독립적이다. 호스트는 이 모듈의 API 로 실행 기록을 만들고, 러너가 `Ready` 인 실행을 돌린다
//! (`Run` 은 Surface 없는 bare subprocess spawn + stdout/stderr 캡처, `Custom` 은 임의 IPC dispatch —
//! 옵션 폴링 포함, `Reduce` 는 본 크레이트 내부 reducer 로). 끝났다는 보고는 [`TaskStore::complete`] 가
//! 결과와 상태를 한 번에 확정한다. 실행끼리는 서로를 기다리거나 가리키지 않는다.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tasty_utils::id::WorkspaceId;

/// task 실행의 id([`task_run::new_run_id`]).
pub type TaskId = String;

/// 실행의 상태.
///
/// 변환 규칙:
/// - `Ready → Running` (러너가 실행 시작)
/// - `Ready → Cancelled`
/// - `Running → Succeeded`·`Failed`·`Cancelled`
/// - `Running → Unknown` (실행 결과를 회수할 수 없게 됨. 재시작 뒤 감시하던 프로세스를 잃은 경우 등)
/// - `Unknown → Ready` (사용자 명시 retry)
/// - `Unknown → Cancelled`
///
/// 재시작 후 핸들 복원과 상태 정리는 호스트가 담당한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskState {
    Ready,
    Running,
    Succeeded,
    Failed {
        error: String,
    },
    Cancelled,
    /// 실행이 끝났을 수 있지만 결과를 회수할 수 없다. 종결이 아니며 사람이 retry·cancel 한다.
    Unknown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl TaskState {
    pub fn name(&self) -> &'static str {
        match self {
            TaskState::Ready => "ready",
            TaskState::Running => "running",
            TaskState::Succeeded => "succeeded",
            TaskState::Failed { .. } => "failed",
            TaskState::Cancelled => "cancelled",
            TaskState::Unknown { .. } => "unknown",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            TaskState::Succeeded | TaskState::Failed { .. } | TaskState::Cancelled
        )
    }

    /// [`Self::name`] 만 있을 때의 [`Self::is_terminal`]. 모르는 이름은 종결이 아니다.
    pub fn name_is_terminal(name: &str) -> bool {
        matches!(name, "succeeded" | "failed" | "cancelled")
    }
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
    /// 입력으로 받은 레코드([`task_run::REDUCE_RECORDS`])를 합친다.
    Reduce { strategy: ReducerStrategy },
    /// 명시적 barrier 대기. barrier 가 Closed 되면 Succeeded, TimedOut 이면 Failed.
    /// timeout 은 barrier 자체의 `timeout_ms` 가 단일 출처.
    WaitBarrier {
        /// 기다릴 barrier. 비우면 계약의 `input_mapping.barrier` 가 입력에서 정한다.
        /// 둘 중 정확히 하나가 있어야 한다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// agent 세션 한 턴. 턴이 끝나고 결과를 수집·검증해야 성공한다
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
    /// 사람(또는 다른 agent)의 답을 기다린다. 프로세스를 띄우지 않고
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
    /// 폴링 사양을 그대로 적은 형태.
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

/// 저장되는 실행 하나.
/// 역직렬화는 [`record::TaskWire`] 를 거친다. 결과의 typed 값은 계약의 출력 스키마가
/// 있어야 읽을 수 있기 때문이다. 직렬화는 필드 그대로다(typed 값이 스스로 wire 형식을 쓴다).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "record::TaskWire")]
pub struct Task {
    pub id: TaskId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub command: TaskCommand,
    pub state: TaskState,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// `typed_result` 를 무타입 JSON 으로 옮긴 것. 실패 사유와 종료 코드를 타입 없이 읽는 쪽이 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskResult>,
    #[serde(default)]
    pub metadata: serde_json::Value,
    /// 입력·출력 규칙.
    pub contract: TaskContract,
    /// 확정된 결과.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed_result: Option<TypedResult>,
    /// 마지막 실행 직전에 해석한 입력. 요청받은 값([`Self::run`])과 따로 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_snapshot: Option<InputSnapshot>,
    /// 마지막 dispatch 에서 custom 비동기 task 가 받은 접수 응답. 결과를 확정하면 `raw.accepted` 로
    /// 옮기고 여기서는 비운다(한 벌만 남는다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<contract::AcceptedResponse>,
    /// 마지막 dispatch 가 발급한 report 토큰. 이 회차가 열려 있는 동안 custom 기록을 받는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_token: Option<report::ReportToken>,
    /// 마지막 실행 회차. Running 전이마다 새 회차를 만든다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<TaskAttempt>,
    /// 맡은 머신에서 확인하지 못해 실패로 적은 앞 회차. 오래된 것부터다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed: Vec<UnconfirmedAttempt>,
    /// 이 실행을 만든 요청. 저장된 정의의 어느 판을 어떤 값으로 도는지다.
    pub run: Box<task_run::RunOrigin>,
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

    /// Running 인 실행의 세부 단계. 후처리(`postprocessing`·`retry_wait`), 입력 대기
    /// (`awaiting_input`: 열린 대기 필드 또는 agent 세션의 입력 대기), 그 밖의 실행(`executing`)이다. Running 이 아니면 없다.
    pub fn phase(&self) -> Option<&'static str> {
        if !matches!(self.state, TaskState::Running) {
            return None;
        }
        let waiting = self
            .attempt
            .as_ref()
            .is_some_and(|a| a.input_wait.is_some() || !a.remote_waits.is_empty());
        Some(
            self.postprocess_phase()
                .or(waiting.then_some("awaiting_input"))
                .or_else(|| agent::phase(self))
                .unwrap_or("executing"),
        )
    }
}

/// 직접 옮길 수 있는 상태인가. 다시 돌리기는 [`TaskStore::retry`] 가 따로 한다.
pub(super) fn is_valid_transition(from: &TaskState, to: &TaskState) -> bool {
    use TaskState::*;
    matches!(
        (from, to),
        (Ready, Running)
            | (Ready, Cancelled)
            | (Running, Succeeded)
            | (Running, Failed { .. })
            | (Running, Cancelled)
            | (Running, Unknown { .. })
            | (Unknown { .. }, Ready)
            | (Unknown { .. }, Cancelled)
    )
}

pub mod agent;
pub mod attempt;
pub mod binding;
pub mod contract;
pub mod input_wait;
pub mod placed;
pub mod postprocess;
pub mod preprocess;
mod record;
pub mod record_limit;
pub mod report;
mod store;
pub mod task_run;
pub mod terminal;
pub mod timing;
pub mod unconfirmed;

/// task 계약의 값 타입. 정의는 `tasty-contract` 에 있다.
pub use tasty_contract::types;

pub use agent::{AgentLink, AgentSession};
pub use attempt::{Completion, CompletionOutcome, CompletionReceipt, TaskAttempt};
pub use binding::{InputMapping, InputSnapshot};
pub use contract::{FailureCode, TaskContract, TypedResult};
pub use store::*;
pub use unconfirmed::{RUN_START_UNKNOWN, UnconfirmedAttempt, UnconfirmedCause, UnconfirmedRun};
#[cfg(test)]
#[path = "task/tests/runs.rs"]
pub(crate) mod runs;

#[cfg(test)]
#[path = "task/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "task/tests/typed_store_tests.rs"]
mod typed_store_tests;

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
#[path = "task/tests/agent_tests.rs"]
mod agent_tests;

#[cfg(test)]
#[path = "task/tests/input_wait_tests.rs"]
mod input_wait_tests;
