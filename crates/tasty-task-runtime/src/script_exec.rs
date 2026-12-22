//! 러너 밖에서 스크립트 하나를 실행한다.
//!
//! 전처리·후처리와 같은 실행기([`crate::runner_host`] 의 `postprocess::process`)를 쓴다. 명령은 셸을
//! 거치지 않고 실행하고, stdin 에 문서 하나를 쓰고 닫으며, 시한은 종료와 출력 EOF 까지 포함한다. 시한이
//! 지나거나 중단되면 이 실행이 만든 프로세스 묶음만 끝낸다. 호출은 끝날 때까지 막히므로 메인 루프가 아닌
//! 스레드에서 부른다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use tasty_agent::task::postprocess::{
    PostprocessCause, PostprocessOutcome, StdoutFormat, StdoutSpec,
};

use crate::runner_host::script_process as process;

/// 실행 요청. 환경은 호스트 환경을 러너 자식 규칙으로 거른 값이다.
#[derive(Debug, Clone)]
pub struct ScriptRequest {
    pub command: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// stdin 에 쓰고 닫을 내용.
    pub stdin: Vec<u8>,
    pub timeout: Duration,
}

/// 실행 중단 신호. 여러 스레드가 함께 쥔다.
#[derive(Debug, Default)]
pub struct ScriptStop(AtomicU8);

impl ScriptStop {
    pub fn new() -> Self {
        Self(AtomicU8::new(process::STOP_NONE))
    }

    /// 실행 중인 스크립트를 끝내게 한다. 아직 시작하지 않은 실행도 시작하자마자 끝난다.
    pub fn cancel(&self) {
        self.0.store(process::STOP_CANCELLED, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) != process::STOP_NONE
    }
}

/// 실패의 갈래.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptFailureKind {
    /// 실행 파일을 시작하지 못했다.
    Spawn,
    /// 0 이 아닌 종료 코드.
    NonzeroExit,
    /// 숫자 종료 코드 없이 끝났다(신호 등).
    Signal,
    /// 시한 안에 종료·출력 수집이 끝나지 않았다.
    Timeout,
    /// 중단 신호로 끝냈다.
    Cancelled,
    /// stdout 이 수집 상한을 넘었거나 UTF-8 이 아니다.
    Output,
    /// 파이프를 읽거나 쓰지 못했다.
    Io,
}

/// 실패한 실행.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFailure {
    pub kind: ScriptFailureKind,
    pub message: String,
    pub exit_code: Option<i32>,
    /// stderr 의 마지막 부분.
    pub stderr: Option<String>,
}

impl std::fmt::Display for ScriptFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;
        match self.stderr.as_deref().map(str::trim) {
            Some(tail) if !tail.is_empty() => write!(f, " (stderr: {tail})"),
            _ => Ok(()),
        }
    }
}

/// 스크립트를 실행하고 종료 코드 0 으로 끝나면 stdout 전체를 돌려준다.
pub fn run(req: ScriptRequest, stop: &ScriptStop) -> Result<String, ScriptFailure> {
    let request = process::ProcessRequest {
        command: req.command,
        cwd: req.cwd,
        stdin: req.stdin,
        stdout: StdoutSpec {
            format: StdoutFormat::Text,
            pointer: None,
        },
        timeout: req.timeout,
        run: 1,
        env: tasty_agent::child_env::inherited(),
    };
    let report = match process::spawn(request) {
        Ok(started) => started.wait(&stop.0),
        Err(report) => report,
    };
    match report.outcome {
        PostprocessOutcome::Collected {
            stdout: serde_json::Value::String(text),
        } => Ok(text),
        PostprocessOutcome::Collected { stdout } => Ok(stdout.to_string()),
        PostprocessOutcome::Failed { cause, message } => Err(ScriptFailure {
            kind: match cause {
                PostprocessCause::Spawn => ScriptFailureKind::Spawn,
                PostprocessCause::NonzeroExit => ScriptFailureKind::NonzeroExit,
                PostprocessCause::Signal => ScriptFailureKind::Signal,
                PostprocessCause::Timeout => ScriptFailureKind::Timeout,
                PostprocessCause::Cancelled => ScriptFailureKind::Cancelled,
                PostprocessCause::StdoutTooLarge | PostprocessCause::InvalidUtf8 => {
                    ScriptFailureKind::Output
                }
                _ => ScriptFailureKind::Io,
            },
            message: if cause == PostprocessCause::Cancelled {
                "the script was stopped".to_string()
            } else {
                message
            },
            exit_code: report.exit_code,
            stderr: report.stderr,
        }),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str, stdin: &str, timeout_ms: u64) -> ScriptRequest {
        ScriptRequest {
            command: vec!["sh".into(), "-c".into(), script.into()],
            cwd: None,
            stdin: stdin.as_bytes().to_vec(),
            timeout: Duration::from_millis(timeout_ms),
        }
    }

    #[test]
    fn stdout_of_a_successful_script_is_returned_and_stdin_is_delivered() {
        let out = run(
            sh("cat; echo ' tail'", "{\"a\":1}", 10_000),
            &ScriptStop::new(),
        );
        assert_eq!(out.as_deref(), Ok("{\"a\":1} tail\n"));
    }

    #[test]
    fn a_nonzero_exit_fails_with_the_code_and_the_stderr_tail() {
        let failure = run(sh("echo why >&2; exit 3", "", 10_000), &ScriptStop::new())
            .expect_err("a nonzero exit");
        assert_eq!(failure.kind, ScriptFailureKind::NonzeroExit);
        assert_eq!(failure.exit_code, Some(3));
        assert_eq!(failure.stderr.as_deref(), Some("why\n"));
        assert!(failure.to_string().contains("why"), "{failure}");
    }

    #[test]
    fn a_script_past_its_timeout_is_ended() {
        let started = std::time::Instant::now();
        let failure = run(sh("sleep 30", "", 200), &ScriptStop::new()).expect_err("a timeout");
        assert_eq!(failure.kind, ScriptFailureKind::Timeout);
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_cancelled_stop_ends_the_script() {
        let stop = ScriptStop::new();
        stop.cancel();
        let failure = run(sh("sleep 30", "", 30_000), &stop).expect_err("a cancelled run");
        assert_eq!(failure.kind, ScriptFailureKind::Cancelled);
    }

    #[test]
    fn a_missing_program_fails_to_spawn() {
        let req = ScriptRequest {
            command: vec!["/nonexistent/tasty-script".into()],
            cwd: None,
            stdin: Vec::new(),
            timeout: Duration::from_secs(5),
        };
        let failure = run(req, &ScriptStop::new()).expect_err("a spawn failure");
        assert_eq!(failure.kind, ScriptFailureKind::Spawn);
    }
}
