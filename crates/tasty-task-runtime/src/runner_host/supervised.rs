//! `run` 명령을 감독 프로세스로 시작한다. 감독은 Tasty 가 꺼져도 남아 종료 코드와 출력을 실행 폴더에 적으므로,
//! 다시 켠 Tasty 가 같은 회차의 결과를 받는다. 감독이 하는 일은 [`tasty_run_supervisor`] 에 있다.
//!
//! 명령은 감독의 신원이 handle 로 저장된 뒤에만 시작한다. 저장을 확인하면 승인(`go`)을 쓰고, 그 사이 task 가
//! 끝났거나 다른 회차가 됐으면 승인하지 않고 감독을 끝낸다. 그래서 기록에 없는 명령은 돌지 않는다.

pub(crate) mod markers;
pub(crate) mod recover;

use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::runner::DispatchHandle;
use tasty_agent::task::report::{ReportAddress, ReportSource, STDERR_MARKER};
use tasty_agent::{Task, TaskCommand, TaskId};
use tasty_memory::MemoryValue;
use tasty_run_supervisor::files::RunDir;
use tasty_run_supervisor::protocol::{Ready, Request, RunId, VERSION};

use super::dispatch::DispatchFailure;
use super::starting::Opening;
use super::{
    HostExecutor, RunProc, Termination, child_env, dispatch_attempt, now_ms, report, run_group,
    typed_inputs,
};

/// 저장한 handle 레코드에서 감독의 nonce 와 부팅 식별자를 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const HANDLE_SUPERVISED_FIELD: &str = "supervised";
/// 감독이 신원을 적을 때까지 기다리는 상한. 그동안 러너의 tick 이 멈춘다.
const READY_WAIT: Duration = Duration::from_secs(5);
const READY_POLL: Duration = Duration::from_millis(20);

/// 감독 하나. 저장한 handle 만으로 되찾을 수 있는 값이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SupervisedRun {
    /// 감독 프로세스. Unix 에서는 명령이 속한 프로세스 그룹의 리더다.
    pub(crate) proc: RunProc,
    pub(crate) nonce: RunId,
    /// 감독을 띄운 부팅. Windows 는 없다.
    pub(crate) boot_id: Option<String>,
}

impl SupervisedRun {
    fn of_ready(ready: Ready) -> Self {
        Self {
            proc: RunProc {
                pid: ready.supervisor_pid,
                started_at: Some(ready.supervisor_started_at),
            },
            nonce: ready.nonce,
            boot_id: ready.boot_id,
        }
    }

    /// 저장된 handle 이 감독이 도는 본 작업의 것이면 그 감독.
    pub(crate) fn of_record(value: &Value) -> Option<Self> {
        let supervised = value.get(HANDLE_SUPERVISED_FIELD)?;
        Some(Self {
            proc: super::process_of_record(value)?,
            nonce: RunId::parse(supervised["nonce"].as_str()?).ok()?,
            boot_id: supervised["boot_id"].as_str().map(str::to_string),
        })
    }

    /// 저장할 handle 값에 감독을 되찾을 값을 붙인다. handle 을 읽는 쪽은 이 키를 무시한다.
    pub(crate) fn recorded_in(&self, mut value: MemoryValue) -> MemoryValue {
        if let MemoryValue::Json(Value::Object(obj)) = &mut value {
            let record = json!({"nonce": self.nonce, "boot_id": self.boot_id});
            obj.insert(HANDLE_SUPERVISED_FIELD.into(), record);
        }
        value
    }

    pub(crate) fn dir(&self, root: &Path) -> io::Result<RunDir> {
        use tasty_utils::local_path::LocalPathExt as _;
        RunDir::open(&root.join_local(self.nonce.as_str()), &self.nonce)
    }

    /// 실행 폴더를 지운다. 지우지 못해도 실행의 결과는 그대로다. 남은 폴더는 부팅 뒤의 정리가 지운다.
    pub(crate) fn remove_dir(&self, root: &Path) {
        let removed = match self.dir(root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            dir => dir.and_then(RunDir::remove),
        };
        if let Err(e) = removed {
            tracing::warn!(
                "run folder {} not deleted; a later start deletes it: {e}",
                self.nonce.as_str()
            );
        }
    }
}

/// 명령을 시작해도 된다는 승인의 단계.
#[derive(Debug)]
enum Approval {
    /// handle 을 저장하기 전이다. 저장할 때 task 가 아직 이 회차를 시작하는지 다시 본다.
    Unsaved(Opening),
    /// 저장했지만 승인을 쓰지 못했다. 다음 tick 에 다시 쓴다.
    Due,
    Given,
    /// 시작하지 않는다.
    Withheld,
}

/// executor 가 지켜보는 감독 하나.
#[derive(Debug)]
pub(crate) struct Watched {
    pub(super) run: SupervisedRun,
    /// 이 회차 report 의 표지 줄 주소. 더 받지 않으면 없다.
    markers: Option<ReportAddress>,
    /// 마지막으로 다 읽은 표지 줄 파일의 길이와 반영한 순번.
    markers_len: u64,
    marker_seq: u64,
    /// 계약의 허용 종료 코드.
    allowed_exit: Vec<i32>,
    /// 실패 문구에 적는 프로그램 이름.
    program: String,
    approval: Approval,
    /// 결과를 얻었다. 끝낼 것이 없다.
    pub(super) finished: bool,
    /// 쓸 수 없는 결과 파일을 이미 경고했다.
    warned: bool,
}

impl Watched {
    fn new(task: &Task, run: SupervisedRun, approval: Approval) -> Self {
        let program = match &task.command {
            TaskCommand::Run { command, .. } => command.first().cloned().unwrap_or_default(),
            _ => String::new(),
        };
        Self {
            run,
            markers: report::report_address(task, ReportSource::StderrMarker),
            markers_len: 0,
            marker_seq: 0,
            allowed_exit: task.contract.allowed_exit_codes(),
            program,
            approval,
            finished: false,
            warned: false,
        }
    }

    /// 저장된 handle 로 되찾은 감독. 승인은 앞 러너의 일이라 다시 쓰지 않는다.
    pub(crate) fn restored(task: &Task, run: SupervisedRun) -> Self {
        Self::new(task, run, Approval::Given)
    }

    /// 명령을 시작하지 않기로 했는가.
    pub(super) fn is_withheld(&self) -> bool {
        matches!(self.approval, Approval::Withheld)
    }
}

impl HostExecutor {
    /// 감독을 띄워 신원을 받는다. 명령은 [`Self::handle_saved`] 가 승인할 때까지 시작하지 않는다.
    pub(super) fn start_supervised(
        &mut self,
        task: &Task,
        command: &[String],
        cwd: Option<&Path>,
    ) -> Result<DispatchHandle, DispatchFailure> {
        let argv = typed_inputs::run_argv(task, command);
        let (program, args) = argv.split_first().expect("a non-empty command");
        let cwd = cwd
            .map(tasty_utils::path_resolve::resolve_native_path)
            .transpose()
            .map_err(|e| format!("Run cwd: {e}"))?;
        let failed = |e: io::Error| format!("Run spawn '{program}': {e}");
        let id = RunId::parse(&report::random_hex()).map_err(failed)?;
        let dir = RunDir::create(&self.ctx.run_root, &id)
            .map_err(|e| format!("Run spawn '{program}': the run folder was not created: {e}"))?;
        let mut launch = supervisor_command(&dir, program, args);
        tasty_utils::process::hide_console(&mut launch);
        launch
            .env_clear()
            .envs(child_env::inherited())
            .envs(report::report_env(task, ReportSource::Run))
            .envs(report::input_env(task))
            // 입력을 매핑하지 않은 명령은 감독의 stdin 을 물려받는다. Tasty 의 표준 입력을 넘기면 그것을 읽는 명령이 끝나지 않을 수 있다.
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(cwd) = cwd {
            launch.current_dir(cwd);
        }
        run_group::configure(&mut launch);
        let stdin = typed_inputs::run_stdin(task);
        let started = write_files(&dir, task, stdin.as_deref())
            .and_then(|()| self.spawn_supervisor(task, &dir, launch));
        let run = match started {
            Ok(ready) => SupervisedRun::of_ready(ready),
            Err(e) => {
                if let Err(e) = dir.remove() {
                    tracing::warn!("run folder of a run that did not start not deleted: {e}");
                }
                return Err(failed(e).into());
            }
        };
        let pid = run.proc.pid;
        self.adopt_process(&task.id, run.proc);
        let watched = Watched::new(task, run, Approval::Unsaved(Opening::of(task)));
        self.supervised.insert(task.id.clone(), watched);
        Ok(DispatchHandle::ShellProcess { pid })
    }

    /// 감독을 띄우고 신원을 적을 때까지 기다린다. 자식의 회수는 별도 스레드가 맡아 러너가 멈춰도 계속한다.
    fn spawn_supervisor(
        &self,
        task: &Task,
        dir: &RunDir,
        mut launch: Command,
    ) -> io::Result<Ready> {
        let (hub, ws) = (self.ctx.task_waker_hub.clone(), task.workspace_id);
        let (hand_over, handed) = mpsc::channel::<Child>();
        // 띄운 뒤에는 실패할 일이 없도록 스레드를 먼저 만든다. 감독을 띄우지 못하면 그대로 끝난다.
        thread::Builder::new()
            .name("agent-run-supervisor-wait".to_string())
            .spawn(move || {
                let Ok(mut child) = handed.recv() else {
                    return;
                };
                if let Err(e) = child.wait() {
                    tracing::warn!("run supervisor pid {} not reaped: {e}", child.id());
                }
                hub.wake_runner(ws);
            })?;
        let mut child = launch.spawn()?;
        match wait_ready(dir, &mut child) {
            Ok(ready) => {
                if let Err(mpsc::SendError(mut child)) = hand_over.send(child) {
                    end_child(&mut child);
                    return Err(io::Error::other("the thread that waits for it ended"));
                }
                Ok(ready)
            }
            Err(e) => {
                end_child(&mut child);
                Err(e)
            }
        }
    }

    /// 아직 승인하지 않은 감독의 handle 을 저장하려 할 때, 같은 저장 단위에서 다시 볼 조건.
    pub(super) fn opening(&self, task_id: &TaskId, handle: &MemoryValue) -> Option<Opening> {
        let watched = self.supervised.get(task_id)?;
        let MemoryValue::Json(handle) = handle else {
            return None;
        };
        match &watched.approval {
            Approval::Unsaved(opening)
                if SupervisedRun::of_record(handle).as_ref() == Some(&watched.run) =>
            {
                Some(opening.clone())
            }
            _ => None,
        }
    }

    /// 감독의 handle 을 저장했다. 저장할 때 task 가 이 회차를 시작하는 중이었으면(`open`) 명령을 승인한다.
    /// 아니면 감독을 끝낸다. 점유는 끝난 task 를 놓는 tick 이 돌려준다.
    pub(super) fn handle_saved(&mut self, task_id: &TaskId, open: bool) {
        let Some(watched) = self.supervised.get_mut(task_id) else {
            return;
        };
        if !matches!(watched.approval, Approval::Unsaved(_)) {
            return;
        }
        if open {
            watched.approval = Approval::Due;
            approve(task_id, watched, &self.ctx.run_root, false);
        } else {
            tracing::info!(
                "agent task {task_id}: ended while it was started; its command is not run"
            );
            withhold(task_id, watched, &self.ctx.run_root);
        }
    }

    /// 이 task 의 명령을 시작하지 않기로 했는가.
    pub(super) fn is_withheld(&self, task_id: &TaskId) -> bool {
        self.supervised
            .get(task_id)
            .is_some_and(Watched::is_withheld)
    }

    /// 시험 전용. 지켜보는 감독의 PID.
    #[cfg(all(test, unix))]
    pub(crate) fn supervisor_of(&self, task_id: &TaskId) -> Option<u32> {
        self.supervised.get(task_id).map(|w| w.run.proc.pid)
    }

    /// 쓰지 못한 승인을 다시 쓴다.
    pub(super) fn retry_approvals(&mut self) {
        for (task_id, watched) in &mut self.supervised {
            approve(task_id, watched, &self.ctx.run_root, true);
        }
    }

    /// 러너가 끝날 때까지 승인하지 못한 감독을 끝낸다. 명령은 시작하지 않았고, 이 뒤로는 승인할 곳이 없다.
    pub(super) fn end_unapproved(&mut self) {
        for (task_id, watched) in &mut self.supervised {
            if matches!(watched.approval, Approval::Unsaved(_) | Approval::Due) {
                withhold(task_id, watched, &self.ctx.run_root);
            }
        }
    }

    /// 놓은 회차의 감독을 잊고 실행 폴더를 지운다. handle 을 지운 뒤에 부른다.
    pub(super) fn forget_supervised(&mut self, task_id: &TaskId) {
        if let Some(watched) = self.supervised.remove(task_id) {
            watched.run.remove_dir(&self.ctx.run_root);
        }
    }

    /// 종결된 task 의 감독을 끝낸다. 결과를 이미 얻었으면 끝낼 것이 없다.
    pub(super) fn stop_supervised(&mut self, task_id: &TaskId) -> Option<Termination> {
        let watched = self.supervised.get_mut(task_id)?;
        if watched.finished {
            return Some(Termination::NothingToEnd);
        }
        if !matches!(watched.approval, Approval::Given) {
            watched.approval = Approval::Withheld;
        }
        Some(watched.run.terminate(&self.ctx.run_root))
    }
}

/// 승인을 쓴다. 이미 승인했거나 시작하지 않을 것은 그대로 둔다.
fn approve(task_id: &TaskId, watched: &mut Watched, root: &Path, again: bool) {
    if !matches!(watched.approval, Approval::Due) {
        return;
    }
    let given = watched.run.dir(root).and_then(|dir| dir.publish_go());
    match given {
        Ok(()) => watched.approval = Approval::Given,
        Err(e) if again => tracing::debug!("agent task {task_id}: run still not approved: {e}"),
        Err(e) => tracing::warn!(
            "agent task {task_id}: run not approved, retried every tick until it is: {e}"
        ),
    }
}

fn withhold(task_id: &TaskId, watched: &mut Watched, root: &Path) {
    watched.approval = Approval::Withheld;
    if watched.run.terminate(root) == Termination::Undecided {
        tracing::warn!(
            "agent task {task_id}: the supervisor of a run that is not started could not be ended yet"
        );
    }
}

fn write_files(dir: &RunDir, task: &Task, stdin: Option<&[u8]>) -> io::Result<()> {
    let parent_pid = std::process::id();
    dir.write_request(&Request {
        version: VERSION,
        nonce: dir.id().clone(),
        attempt_id: dispatch_attempt(task),
        workspace_id: task.workspace_id,
        task_id: task.id.clone(),
        started_ms: now_ms(),
        has_input: stdin.is_some(),
        marker_prefix: report::report_address(task, ReportSource::StderrMarker)
            .map(|_| STDERR_MARKER.to_string()),
        parent_pid,
        parent_started_at: tasty_agent::platform::process_start::start_time(parent_pid)
            .ok_or_else(|| io::Error::other("the start time of this process could not be read"))?,
    })?;
    stdin.map_or(Ok(()), |bytes| dir.write_input(bytes))
}

fn wait_ready(dir: &RunDir, child: &mut Child) -> io::Result<Ready> {
    let deadline = Instant::now() + READY_WAIT;
    loop {
        if let Some(ready) = dir.read_ready()? {
            if ready.supervisor_pid != child.id() {
                return Err(io::Error::other(
                    "another process answered as its supervisor",
                ));
            }
            return Ok(ready);
        }
        if let Some(status) = child.try_wait()? {
            let what = format!("its supervisor ended before it was ready ({status})");
            return Err(io::Error::other(what));
        }
        if Instant::now() >= deadline {
            let what = "its supervisor was not ready in time";
            return Err(io::Error::new(io::ErrorKind::TimedOut, what));
        }
        tasty_utils::time::sleep(READY_POLL);
    }
}

/// 승인하지 않은 감독을 끝내고 회수한다. 명령은 아직 없다.
fn end_child(child: &mut Child) {
    if let Err(e) = child.kill().and_then(|()| child.wait().map(drop)) {
        tracing::warn!("run supervisor pid {} not ended: {e}", child.id());
    }
}

/// 감독을 띄우는 명령. 제품은 자기 실행 파일을 다시 띄운다.
fn supervisor_command(dir: &RunDir, program: &str, args: &[String]) -> Command {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(command) = test_child::command(dir, program, args) {
        return command;
    }
    // 실행 파일의 경로를 모르면 띄울 때 실패한다. 그 오류가 실행의 실패 사유가 된다.
    let mut command = Command::new(std::env::current_exe().unwrap_or_default());
    command
        .arg(tasty_run_supervisor::SUPERVISE_ARG)
        .arg("--dir")
        .arg(dir.path())
        .arg("--nonce")
        .arg(dir.id().as_str())
        .arg("--")
        .arg(program)
        .args(args);
    command
}

#[cfg(any(test, feature = "test-support"))]
#[path = "supervised/test_child.rs"]
pub mod test_child;

#[cfg(all(test, unix))]
#[path = "supervised/tests/recover.rs"]
mod recover_tests;
