//! workflow와 barrier·semaphore·lease·reducer·rate limit, 장비 예산 장부를 제공한다.
//!
//! 상태와 영속 처리는 tasty-memory를 사용하며 GUI·IPC 실행은 호스트가 담당한다.
//! custom reducer에는 셸 실행 함수를 주입할 수 있고, run_custom_shell을 기본값으로 제공한다.
#![allow(clippy::result_large_err)]

pub mod barrier;
pub mod budget;
pub mod child_env;
pub mod lease;
pub mod platform;
pub mod rate_limit;
pub mod reducer;
pub mod runner;
pub mod semaphore;
pub mod task;

use thiserror::Error;

pub use barrier::{Barrier, BarrierState, BarrierStore};
pub use lease::{AcquireAnyOutcome, ElasticSpec, Lease, LeaseMode, LeaseStore};
pub use rate_limit::{ConsumeOutcome, RateLimit, RateLimitStore};
pub use reducer::{
    ReducerInput, TypedReducerInput, extract_paths, reduce_in_process, reduce_typed,
    reduce_with_custom, run_custom_shell, run_custom_shell_with_env,
};
pub use runner::{DispatchHandle, DispatchOutcome, PollOutcome, RunnerLoop, TaskExecutor};
pub use semaphore::{AcquireOutcome, ReleaseOutcome, Semaphore, SemaphoreHolder, SemaphoreStore};
pub use task::{
    InlineFallbackSpec, OnFailure, PollSpec, PollSpecRef, ReducerStrategy, RouteDecision,
    SkipReason, Task, TaskCommand, TaskGraph, TaskId, TaskResult, TaskState, TaskStore,
    WorkflowStateCounts, WorkflowSummary, group_tasks_into_workflows,
    group_tasks_into_workflows_named, workflows_created_by,
};

/// 본 크레이트의 공용 에러.
#[derive(Debug, Error)]
pub enum AgentError {
    #[error("task not found: {0}")]
    TaskNotFound(TaskId),
    #[error("dependency cycle through tasks: {0:?}")]
    DependencyCycle(Vec<TaskId>),
    #[error("unknown dependency task: {0}")]
    UnknownDependency(TaskId),
    #[error("invalid state transition: {from} -> {to}")]
    InvalidTransition { from: String, to: String },
    #[error("task already in terminal state: {0}")]
    AlreadyTerminal(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("lease conflict: '{resource}' held by '{holder}'")]
    LeaseConflict { resource: String, holder: String },
    /// pool 모드(`LeaseStore::acquire_any`)에서 fixed candidates 가 전부
    /// 점유 중이거나(elastic 이면) `max_candidates` 상한까지 합성해도 빈
    /// 자리가 없을 때 `LeaseMode::Fail` 에서 반환.
    #[error("lease pool exhausted: none of {candidates:?} available for '{holder}'")]
    LeasePoolExhausted {
        candidates: Vec<String>,
        holder: String,
    },
    /// task 삭제 시 다른 task 가 여전히 참조 중(`depends_on`/`Fallback.task`/
    /// `Reduce.inputs`) — `--cascade`/`--force` 없이는 거부. `referenced_by` 를
    /// 응답 `error.data` 에 실어 호출자가 다음 행동을 정할 수 있게 한다.
    #[error("task {task} is referenced by: {referenced_by:?}")]
    TaskReferenced {
        task: TaskId,
        referenced_by: Vec<TaskId>,
    },
    /// task 삭제 금지 상태는 `Running` 하나뿐 — `cancel` 로 먼저 정리해야 한다.
    /// `--force` 도 이 제약은 뚫지 못한다.
    #[error("cannot delete task {0} while it is Running — cancel it first")]
    TaskRunning(TaskId),
    /// workflow 실행에 속한 task 나 실행 자체에 대한 요청을 거절했다. 사유는 `reason` 이다.
    #[error("workflow run {run_id} refused the request ({reason}): {detail}")]
    WorkflowRefused {
        run_id: String,
        job_id: Option<String>,
        task_id: Option<TaskId>,
        reason: WorkflowRefusal,
        detail: String,
    },
    /// v2 task 계약 위반. 실패 단계와 타입 오류(task·경로·기대·실제)를 싣는다.
    #[error("task contract: {0}")]
    TypeContract(Box<task::contract::TaskFailure>),
    /// 저장소가 영속이 아니라(memory 대체 모드) 재시작 복구를 요구한 그래프를 받지 않았다.
    #[error(
        "the task store is not durable ({cause}), so this graph would not survive a restart; \
         set \"durability\": \"best_effort\" to run it anyway"
    )]
    StoreNotDurable { cause: String },
    /// 완료 보고를 적용하지 않았다. 다른 회차의 보고이거나, 이미 끝난 회차에 다른 보고가
    /// 왔거나, 회차 지문 없이 이미 끝난 task 다.
    #[error(
        "completion for task {task_id} was rejected ({reason:?}): reported attempt {attempt_id:?}, current attempt {current_attempt_id:?}"
    )]
    CompletionRejected {
        task_id: TaskId,
        attempt_id: Option<String>,
        current_attempt_id: Option<String>,
        reason: CompletionRejection,
    },
    /// 그래프 레코드를 쓴 뒤 readiness 반영 중 실패했다. 그래프는 활성이고 일부 task 는
    /// 이미 Ready 이거나 실행됐을 수 있다. 같은 id 로 다시 제출하면 거절된다.
    #[error("task graph {graph_id} is active but readiness was not fully applied: {source}")]
    GraphPartiallyActivated {
        graph_id: String,
        source: Box<AgentError>,
    },
    /// agent task 회차에 낸 결과를 받지 않았다. 사유와 지금 회차로 호출자가 다시 낼지 정한다.
    #[error(
        "result submission for task {task_id} was rejected ({reason:?}): submitted attempt {attempt_id:?}, current attempt {current_attempt_id:?}"
    )]
    SubmissionRejected {
        task_id: TaskId,
        attempt_id: String,
        current_attempt_id: Option<String>,
        reason: SubmissionRejection,
    },
    /// report 블록에 쓰지 않았다. 토큰이 그 회차를 열지 않거나 회차가 이미 닫혔다.
    #[error("report append for task {task_id} attempt {attempt} was rejected ({reason:?})")]
    ReportRejected {
        task_id: TaskId,
        attempt: u32,
        reason: ReportRejection,
        /// 닫힌 회차면 지금 task 상태 이름.
        state: Option<&'static str>,
    },
    /// 저장된 레코드는 있지만 해석하지 못했다(모양이나 형식 표지가 다르다). 없는 것과 다르다.
    #[error("unreadable record: {0}")]
    UnreadableRecord(String),
    #[error("memory: {0}")]
    Memory(#[from] tasty_memory::MemoryError),
    #[error("serde: {0}")]
    Serde(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AgentError>;

/// [`AgentError::CompletionRejected`] 의 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionRejection {
    /// 보고의 회차가 지금 회차가 아니다.
    StaleAttempt,
    /// 이미 끝난 회차에 다른 내용의 보고가 왔다.
    DifferentReport,
    /// 회차 지문 없이 이미 종결된 task 다.
    AlreadyTerminal,
}

/// [`AgentError::WorkflowRefused`] 의 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRefusal {
    /// task 의 job 이 아직 열리지 않았다.
    JobNotOpen,
    /// task 의 job 이 종결되어 결과를 굳혔다.
    JobResultFrozen,
    /// 실행에 속한 task 는 하나씩 지우지 않는다. 실행 단위 삭제로만 지운다.
    WorkflowOwned,
    /// 실행이 아직 종결되지 않았다.
    WorkflowNotFinished,
    /// 그런 실행이 없다.
    RunNotFound,
}

impl WorkflowRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::JobNotOpen => "job_not_open",
            Self::JobResultFrozen => "job_result_frozen",
            Self::WorkflowOwned => "workflow_owned",
            Self::WorkflowNotFinished => "workflow_not_finished",
            Self::RunNotFound => "run_not_found",
        }
    }
}

impl std::fmt::Display for WorkflowRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// [`AgentError::ReportRejected`] 의 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportRejection {
    /// 토큰이 그 task 의 마지막 dispatch 회차와 맞지 않는다(다른 task·이전 회차의 토큰 포함).
    TokenMismatch,
    /// 회차가 끝나 블록이 닫혔다.
    Closed,
    /// 세션 토큰으로 부른 agent 세션이 그 회차가 지시를 보낸 세션이 아니다.
    NotTheSession,
}

/// [`AgentError::SubmissionRejected`] 의 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionRejection {
    /// task 가 Running 인 agent task 가 아니거나 아직 세션에 지시를 보내지 않았다.
    NotRunning,
    /// 제출의 회차가 지금 회차가 아니다.
    StaleAttempt,
    /// 같은 회차에 이미 다른 값이 제출됐다.
    Conflict,
    /// 턴이 이미 끝나 결과를 확정하는 중이다.
    TurnEnded,
    /// 제출한 세션이 그 회차가 지시를 보낸 세션이 아니다.
    NotTheSession,
    /// 제출 토큰이 그 회차가 지시에 실은 토큰이 아니다.
    WrongToken,
    /// 회차가 입력 대기를 열어 둔 동안의 제출이다. 답을 받은 뒤의 턴에서 제출한다.
    InputWaitOpen,
    /// 이미 결과를 제출한 회차가 입력 대기를 선언했다.
    AlreadySubmitted,
}

/// 호출자 값으로 memory 키를 만들고 입력 오류를 InvalidArgument로 반환한다.
/// 접두사가 붙은 내부 키 대신 호출자 값의 문자 위치를 오류에 표시한다.
/// 허용 문자 검사는 tasty_memory를 사용한다. 빈 값도 접두사만으로 키가 유효하면 허용한다.
pub(crate) fn component_key(prefix: &str, label: &str, value: &str) -> Result<String> {
    let key = format!("{prefix}{value}");
    if let Err(full) = tasty_memory::validate_key(&key) {
        let budget = tasty_memory::MAX_KEY_LEN.saturating_sub(prefix.len());
        // validate_key의 바이트 위치 대신 입력 문자의 위치를 보고한다.
        let mut buf = [0u8; 4];
        let bad = value
            .chars()
            .enumerate()
            .find(|(_, c)| tasty_memory::validate_key(c.encode_utf8(&mut buf)).is_err());
        let reason = match bad {
            Some((i, c)) => format!("invalid char at {i}: {c:?}"),
            None if !value.is_empty() => format!("too long: {} bytes > {budget}", value.len()),
            None => full,
        };
        return Err(AgentError::InvalidArgument(format!(
            "{label} {value:?}: {reason} (allowed: {}; at most {budget} bytes)",
            tasty_memory::KEY_ALLOWED_CHARS
        )));
    }
    Ok(key)
}

#[cfg(test)]
mod component_key_tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use tasty_memory::MemoryStore;

    fn mem() -> MemoryStore {
        MemoryStore::open_in_memory().unwrap()
    }

    fn assert_caller_error(err: AgentError, label: &str) {
        let AgentError::InvalidArgument(msg) = &err else {
            panic!("expected InvalidArgument, got {err:?}");
        };
        assert!(msg.starts_with(label), "{msg}");
        assert!(msg.contains("\"v6S\""), "{msg}");
        assert!(msg.contains("invalid char at 2: 'S'"), "{msg}");
    }

    #[test]
    fn semaphore_name_is_judged_in_caller_coordinates() {
        let mut m = mem();
        let mut store = SemaphoreStore::new(&mut m, "_host");
        assert_caller_error(store.create(1, "v6S", 1, 0).unwrap_err(), "semaphore name");
        assert_caller_error(
            store.acquire(1, "v6S", "h", None, 0).unwrap_err(),
            "semaphore name",
        );
        assert_caller_error(store.delete(1, "v6S").unwrap_err(), "semaphore name");
    }

    #[test]
    fn barrier_rate_limit_and_task_ids_are_judged_the_same_way() {
        let mut m = mem();
        assert_caller_error(
            BarrierStore::new(&mut m, "_host")
                .create(1, "v6S", 1, None, 0)
                .unwrap_err(),
            "barrier name",
        );
        assert_caller_error(
            RateLimitStore::new(&mut m, "_host")
                .remove("v6S")
                .unwrap_err(),
            "rate_limit id",
        );
        let seq = AtomicU64::new(0);
        assert_caller_error(
            TaskStore::new(&mut m, "_host", &seq)
                .get(1, &"v6S".to_string())
                .unwrap_err(),
            "task id",
        );
    }

    #[test]
    fn a_multibyte_char_is_named_as_typed_and_counted_in_chars() {
        let mut m = mem();
        let mut store = SemaphoreStore::new(&mut m, "_host");
        for (name, want) in [
            ("aé", "invalid char at 1: 'é'"),
            ("ab한글", "invalid char at 2: '한'"),
        ] {
            let err = store.create(1, name, 1, 0).unwrap_err();
            let AgentError::InvalidArgument(msg) = &err else {
                panic!("expected InvalidArgument, got {err:?}");
            };
            assert!(msg.contains(want), "{name}: {msg}");
        }
    }

    #[test]
    fn too_long_name_reports_the_budget_left_after_the_prefix() {
        let mut m = mem();
        let mut store = SemaphoreStore::new(&mut m, "_host");
        let budget = tasty_memory::MAX_KEY_LEN - semaphore::SEMAPHORE_KEY_PREFIX.len();
        store.create(1, "a".repeat(budget), 1, 0).unwrap();
        let err = store.create(1, "a".repeat(budget + 1), 1, 0).unwrap_err();
        let AgentError::InvalidArgument(msg) = &err else {
            panic!("expected InvalidArgument, got {err:?}");
        };
        assert!(
            msg.contains(&format!("too long: {} bytes > {budget}", budget + 1)),
            "{msg}"
        );
    }
}
