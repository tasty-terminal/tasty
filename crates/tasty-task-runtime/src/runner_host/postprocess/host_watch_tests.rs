//! 후처리 그룹의 호스트 종료 감시자(`super::super::host_watch`). 호스트가 SIGKILL 로 끝나는 경우는
//! 이 시험 바이너리를 호스트 역할로 다시 실행하고, 그 호스트를 SIGKILL 한다.

use super::*;
use std::path::{Path, PathBuf};

use super::super::host_watch::HostWatch;
use crate::process_gone_tests_support::{HostRole, Leftovers, OwnedChild};

/// 호스트 역할로 다시 실행할 시험의 전체 이름.
const GRANDCHILD: &str = "runner_host::postprocess::process::host_watch_tests::a_grandchild_ends_when_the_host_is_killed";
const IGNORING: &str = "runner_host::postprocess::process::host_watch_tests::a_leader_ignoring_sigterm_ends_after_the_grace";
const GATED: &str = "runner_host::postprocess::process::host_watch_tests::a_leader_at_the_gate_ends_without_exec_when_the_host_dies";

/// 호스트 역할로 실행할 때 PID 파일을 쓸 폴더.
const HOST_DIR_ENV: &str = "TASTY_POSTPROCESS_HOST_WATCH_DIR";
/// 호스트 역할이 띄울 후처리 스크립트.
const HOST_SCRIPT_ENV: &str = "TASTY_POSTPROCESS_HOST_WATCH_SCRIPT";
/// 있으면 호스트 역할이 문을 열지 않고 멈춘다([`hold_at_the_gate`]).
const HOST_GATE_ENV: &str = "TASTY_POSTPROCESS_HOST_WATCH_GATE";
/// 호스트 역할이 후처리 그룹 id 를 적는 파일. 부모의 [`HostRole`] 가 실패 정리에 쓴다.
const GROUP_FILE: &str = "group";

/// `dir/name` 에 PID 를 적는다. 임시 파일에 쓰고 이름을 바꿔 읽는 쪽이 반쯤 쓴 값을 보지 않게 한다.
fn publish(dir: &Path, name: &str, pid: u32) {
    std::fs::write(dir.join(format!("{name}.tmp")), pid.to_string()).unwrap();
    std::fs::rename(dir.join(format!("{name}.tmp")), dir.join(name)).unwrap();
}

fn alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => !tasty_test_support::proc_stat_reads_finished(&stat),
        Err(_) => false,
    }
}

/// 기한 안에 끝나는가. 거짓을 읽은 뒤 기한이 지났으면 한 번 더 읽고 판정한다.
fn gone_by(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| !alive(pid))
}

/// 지금 `pid` 가 `signal` 을 무시하는가(`/proc/<pid>/status` 의 SigIgn).
fn ignores_now(pid: u32, signal: i32) -> bool {
    let bit = 1u64 << (signal - 1);
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("SigIgn:"))
                .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        })
        .is_some_and(|mask| mask & bit != 0)
}

/// 기한 안에 `pid` 가 `signal` 을 무시하게 되는가.
fn ignores_by(pid: u32, signal: i32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        ignores_now(pid, signal)
    })
}

fn read_pid(path: &Path, within: Duration) -> Option<u32> {
    let deadline = Instant::now() + within;
    let mut pid = None;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        pid = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| s.trim().parse().ok());
        pid.is_some()
    });
    pid
}

fn request(script: &str) -> ProcessRequest {
    ProcessRequest {
        command: vec!["sh".into(), "-c".into(), script.into()],
        cwd: None,
        stdin: b"{}".to_vec(),
        stdout: StdoutSpec::default(),
        timeout: Duration::from_secs(600),
        run: 1,
        env: std::env::var_os("PATH")
            .map(|p| vec![("PATH".into(), p)])
            .unwrap_or_default(),
    }
}

/// 스크립트는 PID 를 임시 파일에 쓰고 이름을 바꿔, 읽는 쪽이 반쯤 쓴 값을 보지 않게 한다.
fn write_pid(var: &str, file: &Path) -> String {
    format!("echo {var} > '{0}.tmp'; mv '{0}.tmp' '{0}'", file.display())
}

/// 호스트 역할: 후처리를 띄우고 감시자 PID 를 알린 뒤 SIGKILL 을 기다린다. 후처리 그룹 id 는 문을
/// 열기 전(명령이 실행되기 전)에 알린다.
fn act_as_host(dir: &Path, script: &str) {
    let group_dir = dir.to_path_buf();
    super::super::host_watch::GATE_HOLD.set(Some(Box::new(move |leader, _gate_w| {
        publish(&group_dir, GROUP_FILE, leader as u32);
    })));
    let started = spawn(request(script)).unwrap_or_else(|r| panic!("spawn: {r:?}"));
    let watch = started
        .group
        .host_watch
        .as_ref()
        .expect("the host exit watch started")
        .pid();
    publish(dir, "watch", watch);
    // 보통은 여기까지 오기 전에 SIGKILL 을 받는다. 받지 못하면 Started 를 버려 그룹을 정리한다.
    thread::sleep(Duration::from_secs(120));
    drop(started);
}

/// 호스트 역할로 이 시험을 다시 실행한다. 호스트 출력은 파일로 모아 부모 출력에 섞지 않는다.
fn run_host(test: &str, dir: &Path, script: &str) -> HostRole {
    HostRole::spawn(host_command(test, dir, script), dir.join(GROUP_FILE))
}

fn host_command(test: &str, dir: &Path, script: &str) -> Command {
    let log = std::fs::File::create(dir.join("host.out")).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--nocapture"])
        .env(HOST_DIR_ENV, dir)
        .env(HOST_SCRIPT_ENV, script)
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    cmd
}

/// 호스트 역할: 리더가 PID 를 알리면 문을 열지 않고, 문의 쓰기 끝을 CLOEXEC 없이 복제해 다른
/// 프로세스(`sleep`)에 넘긴 채 SIGKILL 을 기다린다. 동시에 시작한 다른 리더가 exec 전이라 문을 쥔
/// 경우와 같아서, 호스트가 죽어도 리더에게 EOF 가 오지 않는다.
fn hold_at_the_gate(dir: &Path, script: &str) {
    use std::os::unix::process::CommandExt;
    let dir = dir.to_path_buf();
    super::super::host_watch::GATE_HOLD.set(Some(Box::new(move |leader, gate_w| {
        publish(&dir, GROUP_FILE, leader as u32);
        // SAFETY: gate_w 는 spawn_watched 가 쥔 유효한 fd 다. dup 은 CLOEXEC 없는 사본을 만든다.
        let leaked = unsafe { libc::dup(gate_w) };
        assert!(leaked >= 0, "dup: {}", io::Error::last_os_error());
        // 만들자마자 가드에 넣는다. 이 호스트 역할이 실패로 풀리면 holder 를 끝낸다. 부모가 먼저
        // 실패하면 부모의 HostRole 이 이 호스트의 그룹(holder 포함)을 끝낸다.
        let holder = OwnedChild::new(Command::new("sleep").arg("60").spawn().unwrap());
        publish(&dir, "leader", leader as u32);
        publish(&dir, "holder", holder.id());
        // 보통은 이 동안 SIGKILL 을 받는다. 받지 못하면 holder 를 버려 끝내고 회수한다.
        thread::sleep(Duration::from_secs(120));
        drop(holder);
    })));
    let mut cmd = Command::new("sh");
    cmd.args(["-c", script]).process_group(0);
    // 보통은 훅이 기다리는 동안 SIGKILL 을 받아 여기 오지 않는다. 왔는데 실패했으면 부모가
    // host.out 에서 읽도록 stderr 에 적고, 호스트 역할 프로세스를 실패로 끝낸다.
    if let Err(e) = super::super::host_watch::spawn_watched(cmd) {
        use std::io::Write as _;
        writeln!(io::stderr(), "spawn_watched in the host role: {e}").expect("write stderr");
        std::process::exit(1);
    }
}

fn host_output(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("host.out")).unwrap_or_default()
}

fn kill_host(host: &mut HostRole) {
    // SAFETY: 이 시험이 띄운 호스트 역할 프로세스다.
    assert_eq!(unsafe { libc::kill(host.id() as i32, libc::SIGKILL) }, 0);
    host.wait();
}

/// 호스트 역할이면 그 역할만 하고 `true`.
fn hosted() -> bool {
    match (
        std::env::var_os(HOST_DIR_ENV),
        std::env::var(HOST_SCRIPT_ENV),
    ) {
        (Some(dir), Ok(script)) => {
            if std::env::var_os(HOST_GATE_ENV).is_some() {
                hold_at_the_gate(&PathBuf::from(dir), &script);
            } else {
                act_as_host(&PathBuf::from(dir), &script);
            }
            true
        }
        _ => false,
    }
}

/// 리더가 SIGTERM 으로 끝나도 리더가 띄운 프로세스까지 끝난다. 감시자도 남지 않는다.
#[test]
fn a_grandchild_ends_when_the_host_is_killed() {
    if hosted() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (leader_f, member_f) = (dir.path().join("leader"), dir.path().join("member"));
    let script = format!(
        "{}; sleep 297 & {}; wait; echo x",
        write_pid("$$", &leader_f),
        write_pid("$!", &member_f)
    );
    let mut host = run_host(GRANDCHILD, dir.path(), &script);
    let mut leftovers = Leftovers::default();
    let wait = Duration::from_secs(10);
    let pids: Vec<u32> = [&leader_f, &member_f, &dir.path().join("watch")]
        .iter()
        .map(|f| {
            let pid = read_pid(f, wait).unwrap_or_else(|| {
                panic!(
                    "{} never appeared\nhost output:\n{}",
                    f.display(),
                    host_output(dir.path())
                )
            });
            leftovers.push(pid);
            pid
        })
        .collect();
    assert!(pids.iter().all(|p| alive(*p)), "{pids:?}");
    kill_host(&mut host);
    // 리더와 손자는 SIGTERM 을 처리하므로 유예(5초)가 끝나기 전에 끝나야 한다.
    let after_term: Vec<u32> = pids[..2]
        .iter()
        .copied()
        .filter(|p| !gone_by(*p, Duration::from_secs(3)))
        .collect();
    let left: Vec<u32> = pids
        .iter()
        .copied()
        .filter(|p| !gone_by(*p, Duration::from_secs(15)))
        .collect();
    drop(leftovers);
    assert!(
        left.is_empty(),
        "left after the host was killed: {left:?} (leader, member, watch = {pids:?})"
    );
    assert!(
        after_term.is_empty(),
        "SIGTERM 이 유예 전에 닿지 않았다: {after_term:?}"
    );
}

/// SIGTERM 을 무시하는 리더는 유예 동안 남았다가 SIGKILL 로 끝난다.
#[test]
fn a_leader_ignoring_sigterm_ends_after_the_grace() {
    if hosted() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let leader_f = dir.path().join("leader");
    let script = format!(
        "trap '' TERM; {}; while :; do sleep 0.2; done",
        write_pid("$$", &leader_f)
    );
    let mut host = run_host(IGNORING, dir.path(), &script);
    let mut leftovers = Leftovers::default();
    let wait = Duration::from_secs(10);
    let leader = read_pid(&leader_f, wait)
        .unwrap_or_else(|| panic!("no leader\nhost output:\n{}", host_output(dir.path())));
    leftovers.push(leader);
    let watch = read_pid(&dir.path().join("watch"), wait).expect("watch pid");
    leftovers.push(watch);
    let killed = Instant::now();
    kill_host(&mut host);
    // 유예는 5초(GRACE_SECS)다. 그보다 조금 앞에는 살아 있고, 조금 뒤에는 끝나 있어야 한다.
    thread::sleep((killed + Duration::from_millis(4500)).saturating_duration_since(Instant::now()));
    let during_grace = alive(leader);
    let ended = gone_by(
        leader,
        (killed + Duration::from_secs(7)).saturating_duration_since(Instant::now()),
    );
    let watch_ended = gone_by(watch, Duration::from_secs(2));
    drop(leftovers);
    assert!(
        during_grace,
        "SIGTERM 을 무시한 리더가 호스트 종료 4.5초 안에 끝났다"
    );
    assert!(ended, "리더 {leader} 가 호스트 종료 7초 뒤에도 남았다");
    assert!(watch_ended, "감시자 {watch} 가 남았다");
}

/// 문을 기다리는 리더는 호스트가 죽으면 exec 하지 않고 끝난다. 다른 프로세스가 문의 쓰기 끝을
/// 쥐고 있어도(EOF 가 오지 않아도) 끝나야 한다.
#[test]
fn a_leader_at_the_gate_ends_without_exec_when_the_host_dies() {
    if hosted() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let script = format!("echo ran > '{}'", ran.display());
    let mut cmd = host_command(GATED, dir.path(), &script);
    cmd.env(HOST_GATE_ENV, "1");
    let mut host = HostRole::spawn(cmd, dir.path().join(GROUP_FILE));
    let mut leftovers = Leftovers::default();
    let wait = Duration::from_secs(10);
    let leader = read_pid(&dir.path().join("leader"), wait)
        .unwrap_or_else(|| panic!("no leader\nhost output:\n{}", host_output(dir.path())));
    leftovers.push(leader);
    let holder = read_pid(&dir.path().join("holder"), wait).expect("holder pid");
    leftovers.push(holder);
    let waiting = alive(leader);
    kill_host(&mut host);
    let ended = gone_by(leader, Duration::from_secs(3));
    drop(leftovers);
    assert!(waiting, "리더 {leader} 가 문 앞에서 기다리지 않았다");
    assert!(ended, "호스트가 죽은 뒤 문 앞의 리더 {leader} 가 남았다");
    assert!(!ran.exists(), "문이 열리지 않았는데 명령이 실행됐다");
}

/// 후처리가 정상 끝나면 감시자도 회수돼 남지 않는다.
#[test]
fn a_finished_postprocess_leaves_no_watch() {
    let started = spawn(request("printf '{}'")).unwrap_or_else(|r| panic!("spawn: {r:?}"));
    let watch = started.group.host_watch.as_ref().expect("watch").pid();
    let report = started.wait(&std::sync::atomic::AtomicU8::new(STOP_NONE));
    assert_eq!(report.exit_code, Some(0), "{report:?}");
    // 회수까지 끝났으면 /proc 항목이 없다(좀비면 stat 이 남는다).
    assert!(
        !Path::new(&format!("/proc/{watch}")).exists(),
        "감시자 {watch} 가 회수되지 않았다"
    );
}

/// 보고를 만들지 못하고 버린 실행은 리더가 이미 끝났어도(회수 전) 그룹에 남은 구성원까지 끝낸다.
#[test]
fn dropping_a_run_after_its_leader_ended_ends_the_rest_of_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let member_f = dir.path().join("member");
    let script = format!("sleep 297 & {}; exit 0", write_pid("$!", &member_f));
    let started = spawn(request(&script)).unwrap_or_else(|r| panic!("spawn: {r:?}"));
    let leader = started.pid;
    let member = read_pid(&member_f, Duration::from_secs(10)).expect("member pid");
    let mut leftovers = Leftovers::default();
    leftovers.push(member);
    let leader_ended = gone_by(leader, Duration::from_secs(10));
    drop(started);
    let member_ended = gone_by(member, Duration::from_secs(3));
    drop(leftovers);
    assert!(leader_ended, "리더 {leader} 가 끝나지 않았다");
    assert!(member_ended, "실행을 버린 뒤 구성원 {member} 가 남았다");
}

/// 새 그룹의 리더로 띄운다. 회수하기 전에 버리면 그룹을 끝낸다.
fn spawn_group(script: &str) -> OwnedChild {
    use std::os::unix::process::CommandExt;
    OwnedChild::leading_group(
        Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

/// 감시자를 해제하면 그룹에 신호를 보내지 않는다.
#[test]
fn releasing_the_watch_sends_no_signal() {
    let mut leader = spawn_group("trap 'exit 3' TERM; while :; do sleep 0.05; done");
    let watch = HostWatch::start(leader.id() as i32).unwrap();
    let watch_pid = watch.pid();
    drop(watch);
    assert!(!Path::new(&format!("/proc/{watch_pid}")).exists());
    // 신호는 비동기로 처리되므로 보냈다면 드러날 시간을 둔다.
    thread::sleep(Duration::from_millis(500));
    let untouched = leader.try_wait().is_none();
    // 회수 전이면 그룹을 끝내고 회수한다.
    drop(leader);
    assert!(untouched, "해제한 감시자가 그룹에 신호를 보냈다");
}

/// 그룹에 보내는 신호: 공통 목록의 USR1, Linux 에만 있는 PWR·STKFLT, 실시간 신호의 처음과 끝.
fn group_signals() -> [i32; 5] {
    [
        libc::SIGUSR1,
        libc::SIGPWR,
        libc::SIGSTKFLT,
        libc::SIGRTMIN(),
        libc::SIGRTMAX(),
    ]
}

/// 후처리가 그룹에 보낸 신호에 감시자는 끝나지 않고, 그 뒤 호스트가 끝나면 그룹을 끝낸다.
#[test]
fn a_signal_sent_to_the_group_leaves_the_watch_watching() {
    let signals = group_signals();
    let numbers: Vec<String> = signals.iter().map(i32::to_string).collect();
    let leader = spawn_group(&format!(
        "trap '' {}; while :; do sleep 0.05; done",
        numbers.join(" ")
    ));
    let pgid = leader.id() as i32;
    let mut watch = HostWatch::start(pgid).unwrap();
    let watch_pid = watch.pid();
    // 감시자는 준비 표지를 보내기 전에 무시를 세운다. 그래서 start 가 돌아온 즉시 읽는다(기다리지
    // 않는다). 리더는 자기 trap 을 세울 때까지 기다린다. 단언은 그룹을 정리한 뒤에 한다(실패해도
    // 리더를 남기지 않는다).
    let watch_unready: Vec<i32> = signals
        .into_iter()
        .filter(|s| !ignores_now(watch_pid, *s))
        .collect();
    let watch_ready = watch_unready.is_empty();
    let mut not_ignoring: Vec<u32> = Vec::new();
    if !watch_ready {
        not_ignoring.push(watch_pid);
    }
    if !signals
        .iter()
        .all(|s| ignores_by(leader.id(), *s, Duration::from_secs(10)))
    {
        not_ignoring.push(leader.id());
    }
    let survived = not_ignoring.is_empty() && {
        for signal in signals {
            // SAFETY: 이 시험이 띄운 그룹이다. 정수 인자만 넘긴다.
            assert_eq!(unsafe { libc::kill(-pgid, signal) }, 0);
        }
        // 신호는 비동기로 처리되므로 감시자가 끝났다면 드러날 시간을 둔다.
        thread::sleep(Duration::from_millis(300));
        alive(watch_pid)
    };
    watch.abandon();
    let leader_ended = gone_by(leader.id(), Duration::from_secs(3));
    let watch_ended = gone_by(watch_pid, Duration::from_secs(15));
    // 회수 전이므로 그룹을 끝내고 회수한다.
    drop(leader);
    drop(watch);
    assert!(
        watch_ready,
        "감시자 {watch_pid} 가 준비를 알린 때에 신호 {watch_unready:?} 를 무시하지 않았다"
    );
    assert!(
        not_ignoring.is_empty(),
        "{not_ignoring:?} 가 신호 {signals:?} 를 무시하지 않는다"
    );
    assert!(
        survived,
        "그룹에 보낸 신호 {signals:?} 에 감시자 {watch_pid} 가 끝났다"
    );
    assert!(leader_ended, "감시자가 호스트 종료 뒤 그룹을 끝내지 않았다");
    assert!(watch_ended, "감시자 {watch_pid} 가 남았다");
}

/// 감시자가 신호 무시를 세우지 못하면(셸이 모르는 이름) 준비를 알리지 않고, 그 감시자는 쓰지 않는다.
#[test]
fn a_watch_that_cannot_set_its_traps_is_not_used() {
    let leader = spawn_group("read -r _");
    let result = HostWatch::start_ignoring(leader.id() as i32, "USR1 TASTYNOSUCHSIGNAL USR2");
    // 회수 전이므로 그룹을 끝내고 회수한다.
    drop(leader);
    assert!(
        result.is_err(),
        "무시를 세우지 못한 감시자를 준비됐다고 봤다"
    );
}

/// 리더가 끝나 회수돼도 감시자가 남은 동안 그룹 id 는 비지 않는다. 그래서 그 id 가 다른 프로세스
/// 그룹에 쓰이지 않고, 감시자의 신호(`kill 0`)는 자기 그룹에만 간다.
#[test]
fn the_watch_holds_the_group_id_after_the_leader_is_reaped() {
    let mut leader = spawn_group("read -r _");
    let pgid = leader.id() as i32;
    let watch = HostWatch::start(pgid).unwrap();
    drop(leader.take_stdin());
    leader.wait();
    // SAFETY: 신호 0 은 보내지 않고 그룹이 있는지만 본다.
    let held = unsafe { libc::kill(-pgid, 0) } == 0;
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", watch.pid())).unwrap();
    // stat 의 다섯째 칸이 프로세스 그룹이다(comm 뒤 상태·ppid 다음).
    let group: i32 = stat
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(2))
        .and_then(|g| g.parse().ok())
        .unwrap();
    drop(watch);
    assert!(held, "리더를 회수한 뒤 그룹 {pgid} 가 비었다");
    assert_eq!(group, pgid);
}

/// 명령이 시작할 때 감시자는 이미 그룹에 있다. 명령의 첫 동작으로 자기 그룹의 구성원을 적는다.
#[test]
fn the_watch_is_in_the_group_before_the_command_runs() {
    let dir = tempfile::tempdir().unwrap();
    let members = dir.path().join("members");
    let script = format!("pgrep -g $$ > '{}'; printf '{{}}'", members.display());
    let started = spawn(request(&script)).unwrap_or_else(|r| panic!("spawn: {r:?}"));
    let watch = started.group.host_watch.as_ref().expect("watch").pid();
    let report = started.wait(&std::sync::atomic::AtomicU8::new(STOP_NONE));
    assert_eq!(report.exit_code, Some(0), "{report:?}");
    let listed = std::fs::read_to_string(&members).unwrap();
    assert!(
        listed.lines().any(|l| l.trim() == watch.to_string()),
        "명령이 시작할 때 감시자 {watch} 가 그룹에 없었다: {listed:?}"
    );
}

/// 감시자를 그룹에 넣지 못하면 명령을 실행하지 않고 실패한다. 그룹 리더로 띄우지 않으면 감시자가
/// 들어갈 그룹이 없다. exec 여부는 spawn 이 자식을 돌려줬는지로 본다. 명령이 표지를 남기기 전에
/// SIGKILL 될 수 있어 파일 표지만으로는 경합에 기댄다.
#[test]
fn a_command_does_not_run_when_the_watch_cannot_join() {
    use super::super::host_watch::UNWATCHED_EXECS;
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &format!("echo ran > '{}'", ran.display())]);
    let before = UNWATCHED_EXECS.get();
    let result = super::super::host_watch::spawn_watched(cmd);
    let execs = UNWATCHED_EXECS.get() - before;
    assert!(result.is_err(), "감시자 없이 시작했다");
    assert_eq!(execs, 0, "감시자 없이 명령이 exec 됐다");
    assert!(!ran.exists(), "감시자 없이 명령이 실행됐다");
}
