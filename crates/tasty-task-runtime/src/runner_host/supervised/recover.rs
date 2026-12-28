//! 감독이 남긴 것으로 `run` 의 진행과 결과를 정한다. 이 호스트가 시작한 것과 재시작 뒤 넘겨받은 것을 같은 순서로
//! 본다.
//!
//! 결과 파일은 감독이 끝난 뒤에만 읽는다. 파일이 없거나 쓸 수 없으면 명령이 아직 돌고 있을 수 있으므로, 감독이
//! 이끌던 묶음이 빈 것을 확인한 뒤에 결과 불명으로 끝낸다. 읽지 못한 것은 끝난 것으로 보지 않는다.

use std::io;
use std::path::Path;

use serde_json::json;
use tasty_agent::TaskId;
use tasty_agent::platform::process_start::StartLookup;
use tasty_agent::runner::PollOutcome;
use tasty_agent::task::timing::RUN_SPAN;
use tasty_run_supervisor::files::RunDir;
use tasty_run_supervisor::protocol::{Finish, Status};

use super::{SupervisedRun, Watched};
use crate::runner_host::{
    RunnerContext, Termination, load_run_result, persist_run_result, run_group, run_stop,
    shell_outcome_from_status, start_unknown,
};

/// 감독을 한 번 본 결과.
pub(crate) enum Judged {
    Running,
    /// 판정에 필요한 것을 읽거나 저장하지 못했다. 다음 조회에 다시 본다.
    Unread(String),
    Ended(PollOutcome),
}

/// 감독 프로세스를 찾은 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Supervisor {
    /// 같은 프로세스가 있다. 회수 전 종료 상태(좀비)도 여기에 든다.
    Running,
    /// 없거나 그 PID 를 다른 프로세스가 쓴다.
    Ended,
    /// 읽지 못했거나 조회를 거절당했다.
    Unread,
}

/// 감독이 이끌던 묶음에 남은 프로세스.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Alive,
    Empty,
    Unknown,
}

/// 감독이 남긴 결과 파일.
enum Left {
    Status(Box<Status>),
    /// 없거나 쓸 수 없다. 까닭은 쓸 수 없을 때만 있다.
    Nothing(Option<io::Error>),
    Unread(io::Error),
}

impl SupervisedRun {
    fn supervisor(&self) -> Supervisor {
        if self.is_from_another_boot() {
            return Supervisor::Ended;
        }
        match run_group::lookup(self.proc.pid) {
            StartLookup::Started(now) if Some(now) == self.proc.started_at => Supervisor::Running,
            StartLookup::Started(_) | StartLookup::Gone => Supervisor::Ended,
            StartLookup::Denied | StartLookup::Unreadable => Supervisor::Unread,
        }
    }

    /// 다른 부팅에서 띄웠는가. 지금 부팅을 읽지 못하면 PID 와 시작 시각에 맡긴다.
    fn is_from_another_boot(&self) -> bool {
        match (&self.boot_id, current_boot()) {
            (Some(saved), Some(now)) => saved != now,
            _ => false,
        }
    }

    fn left(&self, root: &Path) -> Left {
        let read = self.dir(root).and_then(|dir| dir.read_status());
        match read {
            Ok(Some(status)) => Left::Status(Box::new(status)),
            Ok(None) => Left::Nothing(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Left::Nothing(None),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Left::Nothing(Some(e)),
            Err(e) => Left::Unread(e),
        }
    }

    /// 감독이 끝난 뒤 묶음에 남은 것. 그룹 id 는 감독의 PID 이고, 구성원이 남은 동안 그 PID 는 새 프로세스에
    /// 쓰이지 않는다. 그래서 다른 프로세스가 그 PID 를 쓰면 묶음은 비었다.
    #[cfg(unix)]
    pub(super) fn group(&self, _root: &Path) -> Group {
        if self.is_from_another_boot() {
            return Group::Empty;
        }
        match run_group::lookup(self.proc.pid) {
            StartLookup::Started(now) if Some(now) == self.proc.started_at => Group::Alive,
            StartLookup::Started(_) => Group::Empty,
            StartLookup::Gone => match run_group::group_has_members(self.proc.pid) {
                Some(true) => Group::Alive,
                Some(false) => Group::Empty,
                None => Group::Unknown,
            },
            StartLookup::Denied | StartLookup::Unreadable => Group::Unknown,
        }
    }

    /// 감독이 끝난 뒤 묶음에 남은 것. job 은 이름으로 찾는다. job 을 찾지 못한 것만으로는 비었다고 보지 않고,
    /// 감독이 적은 명령이 살아 있는지 함께 본다.
    #[cfg(windows)]
    pub(super) fn group(&self, root: &Path) -> Group {
        use tasty_run_supervisor::windows::{GroupState, probe_job};
        match probe_job(&self.nonce) {
            Ok(GroupState::Active(0)) => Group::Empty,
            Ok(GroupState::Active(_)) => Group::Alive,
            Ok(GroupState::Missing) => match self.command_runs(root) {
                Some(false) => Group::Empty,
                _ => Group::Unknown,
            },
            Err(e) => {
                tracing::debug!("run job of pid {} not queried: {e}", self.proc.pid);
                Group::Unknown
            }
        }
    }

    #[cfg(not(any(unix, windows)))]
    pub(super) fn group(&self, _root: &Path) -> Group {
        Group::Unknown
    }

    /// 감독이 적은 명령이 아직 있는가. 읽지 못하면 없다(`None`).
    fn command_runs(&self, root: &Path) -> Option<bool> {
        let read = self.dir(root).and_then(|dir| dir.read_member());
        let member = match read {
            Ok(Some(member)) => member,
            Ok(None) => return Some(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(false),
            Err(_) => return None,
        };
        match (
            run_group::lookup(member.command_pid),
            member.command_started_at,
        ) {
            (StartLookup::Gone, _) => Some(false),
            (StartLookup::Started(now), Some(saved)) => Some(now == saved),
            _ => None,
        }
    }

    /// 실행을 끝낸다. 감독이 살아 있으면 묶음 전체를 끝낸다. 감독이 결과를 남기고 끝났으면 끝낼 것이 없다.
    /// 출력을 닫고 남은 프로세스는 실행이 아니다.
    pub(crate) fn terminate(&self, root: &Path) -> Termination {
        match self.supervisor() {
            Supervisor::Running => self.end_group(),
            Supervisor::Unread => Termination::Undecided,
            Supervisor::Ended if matches!(self.left(root), Left::Status(_)) => {
                Termination::NothingToEnd
            }
            Supervisor::Ended => match self.group(root) {
                Group::Empty => Termination::NothingToEnd,
                Group::Alive if self.owns_group(root) => self.end_group(),
                // 묶음의 주인인지 확인할 수 없으면 신호를 보내지 않고 스스로 끝나기를 기다린다.
                Group::Alive | Group::Unknown => Termination::Undecided,
            },
        }
    }

    /// 감독이 없어진 묶음이 이 실행의 것인가. 감독이 적은 명령이 그 묶음에 살아 있어야 한다.
    #[cfg(unix)]
    fn owns_group(&self, root: &Path) -> bool {
        let member = self.dir(root).and_then(|dir| dir.read_member());
        self.command_runs(root) == Some(true)
            && matches!(member, Ok(Some(m)) if run_group::leads(self.proc.pid, m.command_pid))
    }

    /// job 의 이름은 이 실행만 쓴다.
    #[cfg(not(unix))]
    fn owns_group(&self, _root: &Path) -> bool {
        true
    }

    #[cfg(not(windows))]
    fn end_group(&self) -> Termination {
        if run_group::end_group(self.proc.pid) {
            Termination::Signalled
        } else {
            Termination::Undecided
        }
    }

    #[cfg(windows)]
    fn end_group(&self) -> Termination {
        use tasty_run_supervisor::windows::{GroupState, stop_job};
        match stop_job(&self.nonce) {
            Ok(GroupState::Active(_)) => Termination::Signalled,
            Ok(GroupState::Missing) => Termination::Undecided,
            Err(e) => {
                tracing::warn!("run job of pid {} not ended: {e}", self.proc.pid);
                Termination::Undecided
            }
        }
    }

    /// 이 폴더의 감독도 그 묶음도 남지 않았는가. 신원이 없는 폴더는 명령을 시작한 적이 없고, 쓸 수 없는 신원은
    /// 적는 중에 전원이 꺼진 것이다.
    pub(crate) fn has_left(dir: &RunDir, root: &Path) -> io::Result<bool> {
        let run = match dir.read_ready() {
            Ok(Some(ready)) => Self::of_ready(ready),
            Ok(None) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(true),
            Err(e) => return Err(e),
        };
        Ok(run.supervisor() == Supervisor::Ended && run.group(root) == Group::Empty)
    }

    /// 실행이 끝났는가. 감독이 끝났고, 결과를 남겼거나 묶음이 비었을 때다.
    pub(crate) fn has_ended(&self, root: &Path) -> bool {
        self.supervisor() == Supervisor::Ended
            && (matches!(self.left(root), Left::Status(_)) || self.group(root) == Group::Empty)
    }
}

/// 지금 부팅의 식별자. 읽지 못했거나 그런 값이 없는 OS 면 없다.
fn current_boot() -> Option<&'static str> {
    #[cfg(unix)]
    {
        static BOOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        if let Some(boot) = BOOT.get() {
            return Some(boot);
        }
        match tasty_run_supervisor::unix::boot_identity() {
            Ok(boot) => Some(BOOT.get_or_init(|| boot)),
            Err(e) => {
                tracing::debug!("the boot identity could not be read: {e}");
                None
            }
        }
    }
    #[cfg(not(unix))]
    None
}

impl Watched {
    /// 진행을 본다. 끝났으면 결과를 저장소에 적은 뒤에 돌려준다.
    pub(crate) fn judge(&mut self, ctx: &RunnerContext, task_id: &TaskId) -> Judged {
        // 시작하지 않기로 한 회차는 보고할 것이 없다. 끝난 task 를 놓는 tick 이 정리한다.
        if self.is_withheld() {
            return Judged::Running;
        }
        match self.run.supervisor() {
            Supervisor::Running => {
                if let Err(e) = self.take_markers(ctx, None) {
                    tracing::debug!("agent task {task_id}: {e}");
                }
                return Judged::Running;
            }
            Supervisor::Unread => {
                let pid = self.run.proc.pid;
                return Judged::Unread(format!("the start time of pid {pid} could not be read"));
            }
            Supervisor::Ended => {}
        }
        let judged = match load_run_result(ctx, task_id, &self.run.nonce) {
            Ok(Some(outcome)) => Judged::Ended(outcome),
            Ok(None) => self.judge_left(ctx, task_id),
            Err(e) => Judged::Unread(format!("the run result could not be read: {e}")),
        };
        self.finished = matches!(judged, Judged::Ended(_));
        judged
    }

    fn judge_left(&mut self, ctx: &RunnerContext, task_id: &TaskId) -> Judged {
        match self.run.left(&ctx.run_root) {
            Left::Status(status) => self.take_result(ctx, task_id, &status),
            Left::Unread(e) => Judged::Unread(format!("the run result could not be read: {e}")),
            Left::Nothing(why) => {
                if let Some(e) = why
                    && !std::mem::replace(&mut self.warned, true)
                {
                    tracing::warn!("agent task {task_id}: its result file cannot be used: {e}");
                }
                self.judge_without_result(ctx)
            }
        }
    }

    /// 표지 줄을 마저 옮기고 결과를 저장한다. 저장하지 못하면 결과 파일을 그대로 두고 다음 조회에 다시 한다.
    fn take_result(&mut self, ctx: &RunnerContext, task_id: &TaskId, status: &Status) -> Judged {
        if let Err(e) = self.take_markers(ctx, Some(status.marker_last_seq)) {
            return Judged::Unread(e);
        }
        let outcome = match self.outcome(status) {
            Ok(outcome) => outcome,
            Err(e) => return Judged::Unread(format!("the run output could not be decoded: {e}")),
        };
        match persist_run_result(ctx, task_id, &self.run.nonce, &outcome) {
            Ok(()) => Judged::Ended(outcome),
            Err(e) => Judged::Unread(format!("the run result could not be stored: {e}")),
        }
    }

    fn judge_without_result(&self, ctx: &RunnerContext) -> Judged {
        match self.run.group(&ctx.run_root) {
            Group::Alive => return Judged::Running,
            Group::Unknown => {
                let pid = self.run.proc.pid;
                return Judged::Unread(format!(
                    "what is left of the group of pid {pid} is unknown"
                ));
            }
            Group::Empty => {}
        }
        let lost = || Judged::Ended(run_stop::run_result_lost(self.run.proc.pid));
        match self
            .run
            .dir(&ctx.run_root)
            .and_then(|dir: RunDir| dir.read_go())
        {
            // 승인이 없으면 명령은 시작하지 않았다.
            Ok(false) => Judged::Ended(PollOutcome::Lost(start_unknown())),
            Ok(true) => lost(),
            // 폴더가 없어졌거나 승인을 쓸 수 없으면 명령이 돌았는지 알 수 없다.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                lost()
            }
            Err(e) => Judged::Unread(format!("the run approval could not be read: {e}")),
        }
    }

    fn outcome(&self, status: &Status) -> io::Result<PollOutcome> {
        let error = status.error.as_deref().unwrap_or_default();
        let code = match status.kind {
            // Windows 의 종료 코드는 32비트 전체를 쓰고 저장 형식은 부호가 있다.
            Finish::Exited => status.exit_code.map(u32::cast_signed),
            Finish::Signaled => None,
            Finish::SpawnFailed => {
                let why = error.strip_prefix("spawn: ").unwrap_or(error);
                let program = &self.program;
                return Ok(PollOutcome::Failed(format!("Run spawn '{program}': {why}")));
            }
            Finish::WaitFailed => {
                let why = error.strip_prefix("wait: ").unwrap_or(error);
                return Ok(PollOutcome::Failed(format!("Run wait: {why}")));
            }
        };
        let mut outcome = shell_outcome_from_status(
            status.command_pid.unwrap_or_default(),
            code,
            code.is_some_and(|c| self.allowed_exit.contains(&c)),
            status.stdout.decode()?,
            status.stderr.decode()?,
        );
        // 명령과 출력 수집이 끝난 시각을 보존한다. 다음 조회까지는 대기다.
        if let PollOutcome::Done(result) | PollOutcome::Exited(result) = &mut outcome
            && let Some(output) = &mut result.output
        {
            output[RUN_SPAN] = json!([status.started_ms, status.ended_ms]);
        }
        Ok(outcome)
    }
}
