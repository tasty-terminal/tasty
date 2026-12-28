//! 실행 중인 자식이 자기 report 블록에 쓰는 통로: 회차 토큰 발급, 자식 환경 변수. run stderr 의 표지 줄은
//! [`super::supervised::markers`] 가 옮긴다. 규칙은 [`tasty_agent::task::report`] 에 있다.

use std::ffi::OsString;
use std::sync::Mutex;

use tasty_agent::task::report::{
    AppendOutcome, REPORT_ENV, ReportAddress, ReportLimits, ReportSource, ReportToken,
};
use tasty_agent::{AgentError, Task, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::{HostExecutor, now_ms};

/// 설정이 바꾸는 report 상한. 러너 스레드와 IPC 처리가 같은 값을 읽는다.
#[derive(Debug, Default)]
pub struct SharedReportLimits(Mutex<ReportLimits>);

impl SharedReportLimits {
    pub fn get(&self) -> ReportLimits {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn set(&self, limits: ReportLimits) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = limits;
    }
}

/// 예측할 수 없는 32자리 소문자 hex. 회차 토큰과 감독의 nonce 에 쓴다.
pub(super) fn random_hex() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl HostExecutor {
    /// 이 dispatch 가 만들 회차의 토큰을 저장하고 `task` 에 붙인다. 저장하지 못하면 이 회차는
    /// custom 기록을 받지 않을 뿐 실행은 계속한다.
    pub(super) fn issue_report_token(&mut self, task: &mut Task) {
        let next = tasty_agent::task::attempt::next_attempt(task, 0);
        let token = ReportToken {
            attempt: next.number,
            token: random_hex(),
        };
        let (ws, id, issued) = (task.workspace_id, task.id.clone(), token.clone());
        let res = self.ctx.with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER).issue_report_token(ws, &id, issued.clone())
        });
        match res {
            Ok(_) => task.report_token = Some(token),
            Err(e) => tracing::warn!("agent task {}: report token not stored: {e}", task.id),
        }
    }
}

/// `source` 경로로 이 회차 블록을 가리키는 주소. 토큰이 없으면(v1 task 등) 없다.
pub(crate) fn report_address(task: &Task, source: ReportSource) -> Option<ReportAddress> {
    let t = task.report_token.as_ref()?;
    Some(ReportAddress {
        task_id: task.id.clone(),
        attempt: t.attempt,
        source,
        token: t.token.clone(),
    })
}

/// 자식 환경에 더할 [`REPORT_ENV`]. 토큰이 없으면 비어 있다.
pub(crate) fn report_env(task: &Task, source: ReportSource) -> Vec<(OsString, OsString)> {
    report_address(task, source)
        .map(|a| vec![(OsString::from(REPORT_ENV), OsString::from(a.to_env_value()))])
        .unwrap_or_default()
}

/// run task 의 자식 환경에 더할 입력 대기 주소([`INPUT_ENV`]). report 와 같은 회차 토큰을 쓰지만
/// 주소 형식이 달라 서로의 자리에 쓸 수 없다. 토큰이 없으면 비어 있다.
pub(crate) fn input_env(task: &Task) -> Vec<(OsString, OsString)> {
    task.report_token
        .as_ref()
        .map(|t| {
            let address = tasty_agent::task::input_wait::InputAddress {
                task_id: task.id.clone(),
                attempt: t.attempt,
                token: t.token.clone(),
            };
            vec![(
                OsString::from(tasty_agent::task::input_wait::INPUT_ENV),
                OsString::from(address.to_env_value()),
            )]
        })
        .unwrap_or_default()
}

/// IPC 로 온 custom 기록 한 줄을 저장한다. `writer_may` 는
/// 같은 writer 요청 안에서 토큰·닫힘 검사 뒤에 부른다.
pub(crate) fn append(
    mem: &mut dyn MemoryStorage,
    limits: ReportLimits,
    addr: &ReportAddress,
    text: &str,
    cut_before: u64,
    writer_may: impl FnOnce() -> bool,
) -> Result<(AppendOutcome, u64), AgentError> {
    TaskStore::new(mem, HOST_OWNER).append_report_by(
        addr,
        text,
        cut_before,
        limits,
        now_ms(),
        writer_may,
    )
}

#[cfg(test)]
#[path = "tests/report_tests.rs"]
mod tests;
