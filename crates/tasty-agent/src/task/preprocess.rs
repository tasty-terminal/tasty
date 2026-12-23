//! task 의 전처리 슬롯 — 본 작업을 시작하기 전에 CLI 하나를 실행한다.
//!
//! 전처리는 본 작업이 돌 자리를 준비하는 스크립트다(파일 받기, 작업 폴더 만들기 등). 무엇을
//! 준비하는지는 스크립트가 정하고 Tasty 는 명령 실행·입력 전달·시간 제한·실패 처리만 한다.
//! stdin 으로 이 회차의 입력 값을 JSON 으로 받고, 출력은 쓰지 않는다. 0 이 아닌 종료나 시간
//! 초과면 본 작업을 시작하지 않고 회차가 실패한다.
//!
//! 이 모듈은 선언과 검증만 다룬다. 프로세스 실행은 호스트 실행기가 맡는다.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Task;
use super::contract::{FailureStage, TaskFailure};

/// `timeout_ms` 상한(24시간). 유한한 제한만 받는다.
pub const MAX_PREPROCESS_TIMEOUT_MS: u64 = 86_400_000;
/// 실패 사유의 머리말. 본 작업의 실패와 구분한다.
pub const PREPROCESS_FAILED: &str = "preprocess";

/// 전처리 선언.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreprocessSpec {
    /// 실행 파일과 인자. 직접 실행하며 셸을 거치지 않는다. 셸이 필요하면 셸 실행 파일을 명시한다.
    pub command: Vec<String>,
    /// 작업 디렉터리. 생략하면 호스트 프로세스의 디렉터리다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// 실행 제한. 넘기면 프로세스 묶음을 끝내고 실패한다.
    pub timeout_ms: u64,
}

/// 생성 시 선언을 검사한다. 오류 위치는 task 기준 상대 위치(`/preprocess/...`)다.
pub fn check_spec(spec: &PreprocessSpec) -> Result<(), TaskFailure> {
    let err = |loc: &str, message: String| {
        let mut f = TaskFailure::new(FailureStage::Input, message);
        f.location = Some(format!("/preprocess{loc}"));
        f
    };
    if spec.command.is_empty() || spec.command[0].is_empty() {
        return Err(err(
            "/command",
            "preprocess command needs an executable".into(),
        ));
    }
    if spec.timeout_ms == 0 || spec.timeout_ms > MAX_PREPROCESS_TIMEOUT_MS {
        return Err(err(
            "/timeout_ms",
            format!("preprocess timeout_ms must be 1..={MAX_PREPROCESS_TIMEOUT_MS}"),
        ));
    }
    Ok(())
}

/// stdin 에 쓸 JSON. 이 회차의 입력 값(wire 형식)이고, 입력이 없으면 null 이다.
pub fn stdin_document(task: &Task) -> Value {
    task.input_snapshot
        .as_ref()
        .map(|s| s.value.to_wire())
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(command: &[&str], timeout_ms: u64) -> PreprocessSpec {
        PreprocessSpec {
            command: command.iter().map(|s| s.to_string()).collect(),
            cwd: None,
            timeout_ms,
        }
    }

    #[test]
    fn a_spec_needs_an_executable_and_a_finite_limit() {
        assert!(check_spec(&spec(&["sh", "-c", "true"], 1000)).is_ok());
        let f = check_spec(&spec(&[], 1000)).unwrap_err();
        assert_eq!(f.location.as_deref(), Some("/preprocess/command"));
        let f = check_spec(&spec(&["sh"], 0)).unwrap_err();
        assert_eq!(f.location.as_deref(), Some("/preprocess/timeout_ms"));
        let f = check_spec(&spec(&["sh"], MAX_PREPROCESS_TIMEOUT_MS + 1)).unwrap_err();
        assert_eq!(f.location.as_deref(), Some("/preprocess/timeout_ms"));
    }

    #[test]
    fn unknown_fields_are_refused() {
        let r: Result<PreprocessSpec, _> = serde_json::from_value(
            serde_json::json!({"command": ["sh"], "timeout_ms": 10, "stdout": {}}),
        );
        assert!(r.is_err());
    }
}
