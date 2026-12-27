//! 명령 하나를 띄우고 출력과 종료를 끝까지 받는다.

use std::io;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::{Builder, JoinHandle};

use tasty_utils::process_start::{self, StartLookup};

use crate::capture::{DrainedStream, drain_capped, drain_capped_observed};
use crate::files::RunDir;
use crate::markers::{MarkerScanner, MarkerSpool};
use crate::note;
use crate::protocol::{
    Finish, Launch, Member, Ready, Request, Status, StreamTail, VERSION, capped_error,
};

/// 지금 시각(epoch ms).
pub(crate) fn now_ms() -> u64 {
    let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system());
    now.map_or(0, |ms| u64::try_from(ms).unwrap_or(u64::MAX))
}

/// 명령을 돌리고 게시할 결과를 만든다. 명령이 끝났는지, 출력을 다 받았는지 확인하지 못하면 결과 대신
/// 오류를 돌려준다. 빈 출력을 성공으로 적지 않는다.
pub(crate) fn run_one(
    launch: &Launch,
    request: &Request,
    ready: &Ready,
    dir: &RunDir,
) -> io::Result<Status> {
    let mut status = Status {
        version: VERSION,
        nonce: launch.id.clone(),
        attempt_id: request.attempt_id.clone(),
        supervisor_pid: ready.supervisor_pid,
        supervisor_started_at: ready.supervisor_started_at,
        kind: Finish::SpawnFailed,
        command_pid: None,
        exit_code: None,
        signal: None,
        error: None,
        started_ms: request.started_ms,
        ended_ms: 0,
        stdout: StreamTail::default(),
        stderr: StreamTail::default(),
        marker_last_seq: 0,
        marker_omitted: 0,
    };
    let result = run_command(launch, request, dir, &mut status);
    // 명령이 입력을 다 읽지 않고 끝났거나 뜨지 못했으면 아직 남아 있다.
    remove_input(dir);
    result?;
    status.ended_ms = now_ms();
    Ok(status)
}

fn run_command(
    launch: &Launch,
    request: &Request,
    dir: &RunDir,
    status: &mut Status,
) -> io::Result<()> {
    let input = request.has_input.then(|| dir.open_input()).transpose()?;
    let markers = request.marker_prefix.as_ref().map(|prefix| {
        (
            MarkerScanner::new(prefix.as_bytes()),
            MarkerSpool::new(dir.create_markers()),
        )
    });
    let mut command = Command::new(&launch.program);
    tasty_utils::process::hide_console(&mut command)
        .args(&launch.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    #[cfg(unix)]
    crate::unix::prepare_command(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            status.error = Some(capped_error(format!("spawn: {e}")));
            return Ok(());
        }
    };
    let pid = child.id();
    status.command_pid = Some(pid);
    // 아직 회수하지 않아 PID 가 다른 프로세스에 쓰이지 않는다.
    let started_at = process_start::start_time(pid);
    let member = Member {
        nonce: launch.id.clone(),
        command_pid: pid,
        command_started_at: started_at,
    };
    if let Err(e) = dir.publish_member(&member) {
        note(&format_args!("member.json: {e}"));
    }
    let readers = match start_io(&mut child, input, markers, dir) {
        Ok(readers) => readers,
        Err(e) => return Err(stop(child, e)),
    };
    let waited = child.wait();
    // 자손이 파이프를 쥐고 있으면 그것이 닫힐 때까지 기다린다.
    let stdout = readers.stdout.join();
    let stderr = readers.stderr.join();
    let (Ok(stdout), Ok((stderr, seen))) = (stdout, stderr) else {
        return Err(stop(child, io::Error::other("an output reader panicked")));
    };
    status.stdout = StreamTail::from(&stdout);
    status.stderr = StreamTail::from(&stderr);
    (status.marker_last_seq, status.marker_omitted) = seen;
    match waited {
        Ok(ended) => set_exit(status, ended),
        Err(e) if has_ended(pid, started_at) => {
            status.kind = Finish::WaitFailed;
            status.error = Some(capped_error(format!("wait: {e}")));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// stdout 은 꼬리를, stderr 는 꼬리와 표지 줄의 (마지막 seq, 빠진 수)를 돌려준다.
struct Readers {
    stdout: JoinHandle<DrainedStream>,
    stderr: JoinHandle<(DrainedStream, (u64, u64))>,
}

/// 명령이 파이프를 채운 채 멈추지 않도록 두 출력과 stdin 을 저마다의 스레드에서 다룬다.
fn start_io(
    child: &mut Child,
    input: Option<std::fs::File>,
    markers: Option<(MarkerScanner, MarkerSpool)>,
    dir: &RunDir,
) -> io::Result<Readers> {
    let missing = || io::Error::other("a command pipe is missing");
    let stdout = child.stdout.take().ok_or_else(missing)?;
    let stderr = child.stderr.take().ok_or_else(missing)?;
    let stdout = Builder::new()
        .name("run-stdout".to_string())
        .spawn(move || drain_capped(stdout))?;
    let stderr = Builder::new()
        .name("run-stderr".to_string())
        .spawn(move || {
            let Some((mut scanner, mut spool)) = markers else {
                return (drain_capped(stderr), (0, 0));
            };
            let drained = drain_capped_observed(stderr, |chunk| {
                scanner.feed(chunk, |text, cut| spool.push(text, cut));
            });
            scanner.finish(|text, cut| spool.push(text, cut));
            (drained, spool.finish())
        })?;
    if let Some(mut input) = input {
        let mut pipe = child.stdin.take().ok_or_else(missing)?;
        let dir = RunDir::open(dir.path(), dir.id())?;
        Builder::new()
            .name("run-stdin".to_string())
            .spawn(move || {
                // 읽지 않고 끝난 명령이면 파이프 끊김으로 끝난다. 정상 사용이다.
                if let Err(e) = io::copy(&mut input, &mut pipe)
                    && e.kind() != io::ErrorKind::BrokenPipe
                {
                    note(&format_args!("stdin: {e}"));
                }
                drop((pipe, input));
                remove_input(&dir);
            })?;
    }
    Ok(Readers { stdout, stderr })
}

fn remove_input(dir: &RunDir) {
    if let Err(e) = dir.remove_input() {
        note(&format_args!("input: {e}"));
    }
}

/// 출력을 받을 수 없게 된 명령을 끝내고 원래 오류를 돌려준다.
fn stop(mut child: Child, cause: io::Error) -> io::Error {
    if let Err(e) = child.kill().and_then(|()| child.wait()) {
        note(&format_args!("stop the command: {e}"));
    }
    cause
}

fn has_ended(pid: u32, started_at: Option<u64>) -> bool {
    let found = process_start::lookup(pid);
    match started_at {
        Some(t) => process_start::same_start(found, t) == Some(false),
        None => found == StartLookup::Gone,
    }
}

fn set_exit(status: &mut Status, ended: ExitStatus) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&ended) {
        status.kind = Finish::Signaled;
        status.signal = Some(signal);
        return Ok(());
    }
    // Windows 의 코드는 DWORD 이고 std 는 그 비트를 i32 로 준다. 비트를 그대로 되돌린다.
    let code = ended
        .code()
        .ok_or_else(|| io::Error::other("the command ended without an exit code"))?;
    status.kind = Finish::Exited;
    status.exit_code = Some(code.cast_unsigned());
    Ok(())
}
