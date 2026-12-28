//! 엔진의 오류와 자리의 실패 기록.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ports::Unavailable;

/// 정의가 틀렸다. `location` 은 정의 안의 JSON Pointer 다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionError {
    pub message: String,
    pub location: String,
}

impl DefinitionError {
    pub fn new(message: impl Into<String>, location: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            location: location.into(),
        }
    }

    /// 안쪽 정의의 오류를 바깥 정의의 위치로 옮긴다.
    pub(crate) fn under(mut self, prefix: &str) -> Self {
        self.location = format!("{prefix}{}", self.location);
        self
    }
}

/// 명령을 거절한 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// 앞 job 을 기다리는 job 의 자리다.
    JobNotOpen,
    /// 결과를 굳힌 job 의 자리다.
    JobResultFrozen,
    /// 그 상태의 자리나 실행에는 할 수 없는 명령이다. 다시 돌릴 자리의 뒤 자리가 아직 돌고 있을 때도 이것이다.
    SlotState,
    /// 대신할 자리가 이미 돌았거나 돌고 있다.
    FallbackRan,
    /// 경로가 선택되지 않은 자리다.
    NotSelected,
    /// 앞 회차의 하위 실행이 아직 끝나지 않았다.
    ChildRunOpen,
    /// 실행이 아직 끝나지 않았다.
    RunOpen,
    /// 다른 실행이 부른 하위 실행이다. 부른 실행과 함께만 지우고, 부른 자리로만 취소한다.
    ChildRun,
    /// 자리의 task 실행 기록이 지워져 새 회차를 열 수 없다.
    TaskRunGone,
    /// 같은 머신에 함께 맡긴 자리들이 아직 돌고 있거나, 아직 도는 다른 묶음이 이 자리의 결과를 받았다.
    BundleOpen,
    /// 제출한 쪽이 쥐고 준 요소는 앞 실행이 끝나며 풀로 돌아가 다시 쓸 수 없다.
    ElementReturned,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Definition(DefinitionError),
    /// 저장소를 읽거나 쓰지 못했다.
    Store(String),
    /// task 쪽이 답하지 못했다.
    Tasks(String),
    /// 저장된 기록을 해석하지 못했다.
    Unreadable(String),
    RunNotFound(String),
    SlotNotFound {
        run_id: String,
        slot_id: String,
    },
    Refused {
        reason: Refusal,
        detail: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.location.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{} (at {})", self.message, self.location)
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Definition(e) => e.fmt(f),
            Error::Store(m) => write!(f, "workflow store: {m}"),
            Error::Tasks(m) => write!(f, "task runs: {m}"),
            Error::Unreadable(m) => f.write_str(m),
            Error::RunNotFound(id) => write!(f, "workflow run not found: {id}"),
            Error::SlotNotFound { run_id, slot_id } => {
                write!(f, "workflow run {run_id} has no slot {slot_id}")
            }
            Error::Refused { detail, .. } => f.write_str(detail),
        }
    }
}

impl std::error::Error for DefinitionError {}
impl std::error::Error for Error {}

impl From<DefinitionError> for Error {
    fn from(e: DefinitionError) -> Self {
        Error::Definition(e)
    }
}

impl From<Unavailable> for Error {
    fn from(e: Unavailable) -> Self {
        Error::Tasks(e.0)
    }
}

/// 엔진이 자리를 실패로 끝낸 단계. 그 밖의 단계 이름은 task 실행이 보고한 그대로다.
pub(crate) const STAGE_INPUT: &str = "input";
pub(crate) const STAGE_ROUTE: &str = "route";
pub(crate) const STAGE_CALL: &str = "call";
/// task 실행의 기록을 읽을 수 없다. task 쪽이 기록 문제에 쓰는 이름과 같다.
pub(crate) const STAGE_PERSISTENCE: &str = "persistence";

/// 바로 받을 수 있을 때만 받는 실행을 지금 받지 못했다는 실패 코드.
const ADMISSION_BUSY: &str = "admission_busy";

/// 자리가 실패한 까닭. task 실행이 실패했으면 그 보고를 그대로 베낀다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub stage: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl Failure {
    pub fn new(stage: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            stage: stage.into(),
            message: message.into(),
            location: None,
            code: None,
            exit_code: None,
        }
    }

    /// 바로 받을 수 있을 때만 받는 실행을 받지 못해 시작하지 않았는가.
    pub(crate) fn is_admission_busy(&self) -> bool {
        self.code.as_ref().and_then(Value::as_str) == Some(ADMISSION_BUSY)
    }

    pub(crate) fn input(message: impl Into<String>, location: impl Into<String>) -> Self {
        Self {
            location: Some(location.into()),
            ..Self::new(STAGE_INPUT, message)
        }
    }
}
