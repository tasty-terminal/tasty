//! 실행 중인 자식이 자기 report 블록에 쓰는 통로: 회차 토큰 발급, 자식 환경 변수, run stderr 의
//! 표지 줄. 규칙은 [`tasty_agent::task::report`] 에 있다.

use std::ffi::OsString;
use std::sync::{Arc, Mutex};

use tasty_agent::task::report::{
    AppendOutcome, REPORT_ENV, ReportAddress, ReportLimits, ReportSource, ReportToken,
    STDERR_MARKER,
};
use tasty_agent::{AgentError, Task, TaskStore};
use tasty_memory::writer::MemoryAccess;
use tasty_memory::{HOST_OWNER, MemoryStorage};
#[cfg(test)]
use tasty_run_supervisor::markers::MARKER_LINE_CAP;
use tasty_run_supervisor::markers::MarkerScanner;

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

/// 회차 토큰. 회차 번호와 달리 예측할 수 없다.
fn new_report_token() -> String {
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
            token: new_report_token(),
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

/// custom 기록 한 줄을 저장한다. 러너의 stderr 표지 줄과 IPC 가 같이 쓴다. `writer_may` 는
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

/// run stderr 에서 [`STDERR_MARKER`] 로 시작하는 줄을 찾는 scanner.
fn stderr_scanner() -> MarkerScanner {
    MarkerScanner::new(STDERR_MARKER.as_bytes())
}

/// 저장소를 거치지 않고 건너뛴 append 수를 블록에 한 번에 더한다.
pub(crate) fn count_omitted(
    memory: &MemoryAccess,
    addr: &ReportAddress,
    count: u64,
) -> Result<(), AgentError> {
    let addr = addr.clone();
    crate::store_call::blocking(memory, move |mem| {
        TaskStore::new(mem, HOST_OWNER).count_report_omissions(&addr, count)
    })
}

/// run stderr 를 읽는 스레드가 표지 줄을 이 회차 블록에 append 한다. 실패해도 실행은 그대로다.
/// 블록에 남은 자리가 0 이 되면 그 뒤 줄은 잠금과 저장 없이 세기만 하고, stderr 를 다 읽은 뒤
/// (회차가 닫히기 전) 그 수를 `omitted_appends` 에 한 번에 더한다. 그 사이 설정에서 블록 상한을
/// 올려도 이 회차의 나머지 줄은 세기만 한다.
pub(crate) struct MarkerSink {
    scanner: MarkerScanner,
    store: MarkerStore,
}

/// 찾은 표지 줄의 저장 상태. scanner 가 줄을 넘기는 동안 바뀌므로 따로 빌린다.
struct MarkerStore {
    memory: MemoryAccess,
    limits: Arc<SharedReportLimits>,
    addr: ReportAddress,
    full: bool,
    skipped: u64,
}

impl MarkerSink {
    pub(crate) fn new(
        memory: MemoryAccess,
        limits: Arc<SharedReportLimits>,
        addr: ReportAddress,
    ) -> Self {
        Self {
            scanner: stderr_scanner(),
            store: MarkerStore {
                memory,
                limits,
                addr,
                full: false,
                skipped: 0,
            },
        }
    }

    pub(crate) fn observe(&mut self, chunk: &[u8]) {
        self.scanner
            .feed(chunk, |text, cut| self.store.append(text, cut));
    }

    pub(crate) fn finish(&mut self) {
        self.scanner
            .finish(|text, cut| self.store.append(text, cut));
        self.store.count_skipped();
    }
}

impl MarkerStore {
    fn count_skipped(&self) {
        if self.skipped > 0
            && let Err(e) = count_omitted(&self.memory, &self.addr, self.skipped)
        {
            tracing::warn!(
                "agent task {}: {} skipped stderr report lines not counted: {e}",
                self.addr.task_id,
                self.skipped
            );
        }
    }

    fn append(&mut self, text: &str, cut_before: u64) {
        if self.full {
            self.skipped += 1;
            return;
        }
        let limits = self.limits.get();
        let (addr, text) = (self.addr.clone(), text.to_string());
        let stored = crate::store_call::blocking(&self.memory, move |mem| {
            append(mem, limits, &addr, &text, cut_before, || true)
        });
        match stored {
            Ok((_, room)) => self.full = room == 0,
            Err(e) => tracing::warn!(
                "agent task {}: stderr report line not stored: {e}",
                self.addr.task_id
            ),
        }
    }
}

#[cfg(test)]
#[path = "tests/report_tests.rs"]
mod tests;
