//! `tasty __run-supervise` 의 실제 진입점. 감독을 띄우는 쪽의 파일 절차를 그대로 밟고 `status.json` 을 읽는다.

use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tasty_run_supervisor::files::RunDir;
use tasty_run_supervisor::protocol::{Request, RunId, Status, VERSION};
use tasty_utils::process_start;

const LIMIT: Duration = Duration::from_secs(60);

/// 이 시험 프로세스에서 겹치지 않는 nonce. Windows 의 job 이름은 폴더가 달라도 겹칠 수 있다.
fn new_id() -> RunId {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    RunId::parse(&format!("{:016x}{next:016x}", std::process::id())).expect("nonce")
}

/// `read` 가 값을 줄 때까지 기다린다.
fn wait_for<T>(what: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what} did not happen in time");
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
}

/// 이 시험 프로세스가 부모인 요청.
fn request() -> Request {
    let parent_pid = std::process::id();
    Request {
        version: VERSION,
        nonce: new_id(),
        attempt_id: "task#1".into(),
        workspace_id: 1,
        task_id: "task".into(),
        started_ms: 1,
        has_input: false,
        marker_prefix: None,
        parent_pid,
        parent_started_at: process_start::start_time(parent_pid).expect("own start time"),
    }
}

/// 시험이 중간에 실패해도 감독과 명령을 남기지 않는다.
struct Supervisor {
    child: Child,
    #[cfg(windows)]
    id: RunId,
}

impl Supervisor {
    fn start(dir: &RunDir, command: &[&str]) -> Self {
        let mut supervisor = Command::new(env!("CARGO_BIN_EXE_tasty"));
        supervisor
            .arg(tasty_run_supervisor::SUPERVISE_ARG)
            .arg("--dir")
            .arg(dir.path())
            .args(["--nonce", dir.id().as_str(), "--"])
            .args(command)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut supervisor, 0);
        Self {
            child: supervisor.spawn().expect("start the supervisor"),
            #[cfg(windows)]
            id: dir.id().clone(),
        }
    }

    fn wait_ready(&mut self, dir: &RunDir) {
        let ready = wait_for("ready.json", || {
            let ended = self.child.try_wait().expect("supervisor state");
            assert!(ended.is_none(), "the supervisor ended early: {ended:?}");
            dir.read_ready().expect("ready.json")
        });
        assert_eq!(ready.supervisor_pid, self.child.id());
        assert_eq!(ready.boot_id.is_some(), cfg!(unix));
    }

    fn wait(&mut self) -> ExitStatus {
        wait_for("the supervisor exit", || {
            self.child.try_wait().expect("supervisor state")
        })
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        #[cfg(unix)]
        {
            let group = i32::try_from(self.child.id()).expect("pid");
            // SAFETY: 아직 회수하지 않은 자식이라 그 PID 의 그룹은 이 시험이 띄운 것이다.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        #[cfg(windows)]
        tasty_run_supervisor::windows::stop_job(&self.id).expect("stop the run job");
        self.child.wait().expect("reap the supervisor");
    }
}

/// 요청을 쓰고 감독을 띄워 승인한 뒤 끝날 때까지 기다린다.
fn supervise(root: &Path, request: &Request, input: &[u8], command: &[&str]) -> (RunDir, Status) {
    let dir = RunDir::create(root, &request.nonce).expect("run folder");
    dir.write_request(request).expect("request.json");
    if request.has_input {
        dir.write_input(input).expect("input");
    }
    let mut supervisor = Supervisor::start(&dir, command);
    supervisor.wait_ready(&dir);
    dir.publish_go().expect("go");
    assert_eq!(supervisor.wait().code(), Some(0), "{command:?}");
    let status = dir.read_status().expect("status.json").expect("a result");
    (dir, status)
}

#[cfg(unix)]
mod unix {
    use std::fs;

    use tasty_run_supervisor::capture::{CAPTURE_TAIL_CAP, DrainedStream};
    use tasty_run_supervisor::markers::read_after;
    use tasty_run_supervisor::protocol::Finish;
    use tasty_utils::local_path::LocalPathExt as _;

    use super::*;

    const HOST_ROOT: &str = "TASTY_TEST_RUN_SUPERVISOR_ROOT";
    const HOST_NONCE: &str = "TASTY_TEST_RUN_SUPERVISOR_NONCE";

    fn shell(request: &Request, input: &[u8], script: &str) -> (tempfile::TempDir, RunDir, Status) {
        let root = tempfile::tempdir().expect("root");
        let (dir, status) = supervise(root.path(), request, input, &["sh", "-c", script]);
        (root, dir, status)
    }

    fn tails(status: &Status) -> (DrainedStream, DrainedStream) {
        let decode = |tail: &tasty_run_supervisor::protocol::StreamTail| tail.decode();
        (
            decode(&status.stdout).expect("stdout"),
            decode(&status.stderr).expect("stderr"),
        )
    }

    #[test]
    fn a_missing_program_is_a_recorded_result() {
        let root = tempfile::tempdir().expect("root");
        let missing = root.path().join_local("no-such-program");
        let command = [missing.to_str().expect("utf-8")];
        let (_, status) = supervise(root.path(), &request(), b"", &command);
        assert_eq!(status.kind, Finish::SpawnFailed);
        assert!(status.error.expect("cause").starts_with("spawn: "));
    }

    #[test]
    fn the_exit_code_and_both_outputs_are_recorded() {
        let (_root, _, status) = shell(
            &request(),
            b"",
            r"printf 'a\377\376b'; printf err >&2; exit 7",
        );
        assert_eq!((status.kind, status.exit_code), (Finish::Exited, Some(7)));
        let (stdout, stderr) = tails(&status);
        assert_eq!(stdout.data, b"a\xff\xfeb");
        assert_eq!(stderr.data, b"err");
    }

    /// 감독이 무시하는 신호를 명령은 무시하지 않는다.
    #[test]
    fn a_signal_ends_the_command_and_is_recorded() {
        let (_root, _, status) = shell(&request(), b"", "kill -TERM $$; exit 3");
        assert_eq!(
            (status.kind, status.exit_code, status.signal),
            (Finish::Signaled, None, Some(libc::SIGTERM))
        );
    }

    #[test]
    fn each_output_keeps_its_tail_and_counts_what_it_dropped() {
        let (_root, _, status) = shell(
            &request(),
            b"",
            "head -c 100000 /dev/zero | tr '\\0' a; head -c 70000 /dev/zero | tr '\\0' b >&2",
        );
        let (stdout, stderr) = tails(&status);
        for (tail, byte, wrote) in [(stdout, b'a', 100_000), (stderr, b'b', 70_000)] {
            assert_eq!(tail.data, vec![byte; CAPTURE_TAIL_CAP]);
            assert_eq!(tail.dropped_bytes, wrote - CAPTURE_TAIL_CAP as u64);
            assert!(tail.truncated);
        }
    }

    #[test]
    fn mapped_input_reaches_the_command_and_is_deleted() {
        let mut request = request();
        request.has_input = true;
        let (_root, dir, status) = shell(&request, b"in\0put", "cat");
        assert_eq!(tails(&status).0.data, b"in\0put");
        assert!(!dir.path().join_local("input").exists());
    }

    #[test]
    fn marker_lines_are_spooled_with_their_order() {
        let mut request = request();
        request.marker_prefix = Some("::mark::".into());
        let (_root, dir, status) = shell(
            &request,
            b"",
            "printf '::mark::one\\nplain\\n::mark::two' >&2",
        );
        let found = read_after(&dir.markers_path(), 0).expect("markers.jsonl");
        let found: Vec<_> = found.iter().map(|m| (m.seq, m.text.as_str())).collect();
        assert_eq!(found, [(1, "one"), (2, "two")]);
        assert_eq!((status.marker_last_seq, status.marker_omitted), (2, 0));
    }

    #[test]
    fn a_run_that_was_never_approved_does_not_start() {
        let root = tempfile::tempdir().expect("root");
        let witness = root.path().join_local("started");
        let mut parent = Command::new("cat")
            .stdin(Stdio::piped())
            .spawn()
            .expect("parent");
        let mut request = request();
        request.parent_pid = parent.id();
        request.parent_started_at = process_start::start_time(parent.id()).expect("start time");
        drop(parent.stdin.take());
        parent.wait().expect("reap the parent");

        let dir = RunDir::create(root.path(), &request.nonce).expect("run folder");
        dir.write_request(&request).expect("request.json");
        let command = ["touch", witness.to_str().expect("utf-8")];
        let code = Supervisor::start(&dir, &command).wait().code();
        assert_eq!(code, Some(1));
        assert!(dir.read_ready().expect("ready.json").is_some());
        assert!(!witness.exists());
        assert_eq!(dir.read_status().expect("status.json"), None);
    }

    #[test]
    fn a_command_outlives_the_process_that_started_its_supervisor() {
        let root = tempfile::tempdir().expect("root");
        let id = new_id();
        let mut host = Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "run_supervisor::unix::host_role",
                "--ignored",
                "--nocapture",
            ])
            .arg("--test-threads=1")
            .env(HOST_ROOT, root.path())
            .env(HOST_NONCE, id.as_str())
            .stdout(Stdio::null())
            .spawn()
            .expect("start the host role");
        wait_for("the command start", || {
            let ended = host.try_wait().expect("host state");
            assert!(ended.is_none(), "the host role ended early: {ended:?}");
            root.path().join_local("ready").exists().then_some(())
        });
        host.kill().expect("kill only the host role");
        host.wait().expect("reap the host role");
        fs::write(root.path().join_local("go"), b"").expect("release the command");

        let dir = RunDir::open(&root.path().join_local(id.as_str()), &id);
        let dir = dir.expect("run folder");
        let status = wait_for("status.json", || dir.read_status().expect("status.json"));
        assert_eq!((status.kind, status.exit_code), (Finish::Exited, Some(7)));
        assert_eq!(tails(&status).0.data, b"after-off\n");
        let starts = fs::read(root.path().join_local("starts")).expect("starts");
        assert_eq!(starts, b"x");
        let member = dir.read_member().expect("member.json").expect("a member");
        assert_eq!(Some(member.command_pid), status.command_pid);
    }

    /// 바깥 시험이 띄우는 Tasty 역할. 감독을 띄워 승인한 뒤 끝날 때까지 멈춰 있는다.
    #[test]
    #[ignore = "started by a_command_outlives_the_process_that_started_its_supervisor"]
    fn host_role() {
        let Some(root) = std::env::var_os(HOST_ROOT) else {
            return;
        };
        let root = Path::new(&root);
        // 바깥 시험이 실패해도 명령이 끝나도록 기다리는 횟수에 끝을 둔다.
        let script = r#"printf x >> "$0/starts"; : > "$0/ready"
n=0; while [ ! -e "$0/go" ] && [ $n -lt 3000 ]; do sleep 0.02; n=$((n+1)); done
echo after-off; exit 7"#;
        let mut request = request();
        let nonce = std::env::var(HOST_NONCE).expect("nonce");
        request.nonce = RunId::parse(&nonce).expect("nonce");
        let dir = RunDir::create(root, &request.nonce).expect("run folder");
        dir.write_request(&request).expect("request.json");
        let command = ["sh", "-c", script, root.to_str().expect("utf-8")];
        let mut supervisor = Supervisor::start(&dir, &command);
        supervisor.wait_ready(&dir);
        dir.publish_go().expect("go");
        tasty_utils::time::sleep(LIMIT);
    }
}

#[cfg(windows)]
mod windows {
    use std::fs;

    use tasty_run_supervisor::windows::{GroupState, probe_job};
    use tasty_utils::local_path::LocalPathExt as _;

    use super::*;

    #[test]
    fn exit_codes_keep_all_32_bits() {
        let high = [
            "powershell",
            "-NoProfile",
            "-Command",
            "[Environment]::Exit(-1)",
        ];
        for (command, code) in [(&["cmd", "/C", "exit 7"][..], 7), (&high, 0xFFFF_FFFF)] {
            let root = tempfile::tempdir().expect("root");
            let (_, status) = supervise(root.path(), &request(), b"", command);
            assert_eq!(status.exit_code, Some(code));
        }
    }

    #[test]
    fn the_run_job_is_found_after_the_supervisor_until_its_members_end() {
        let root = tempfile::tempdir().expect("root");
        let release = root.path().join_local("release");
        // Start-Process 의 새 창은 출력 파이프를 물려받지 않아 감독이 먼저 끝난다.
        let script = format!(
            "Start-Process -WindowStyle Hidden powershell -ArgumentList '-NoProfile','-Command',\
             'for ($i = 0; $i -lt 600 -and -not (Test-Path ''{}''); $i++) {{ Start-Sleep -Milliseconds 100 }}'",
            release.display()
        );
        let command = ["powershell", "-NoProfile", "-Command", &script];
        let request = request();
        supervise(root.path(), &request, b"", &command);
        let left = probe_job(&request.nonce).expect("probe");
        assert!(matches!(left, GroupState::Active(n) if n > 0), "{left:?}");
        fs::write(&release, b"").expect("release the member");
        wait_for("an empty run job", || {
            let state = probe_job(&request.nonce).expect("probe");
            (!matches!(state, GroupState::Active(n) if n > 0)).then_some(())
        });
    }
}
