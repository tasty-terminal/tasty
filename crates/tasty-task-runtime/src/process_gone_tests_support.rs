//! 시험이 프로세스 종료를 확인하는 판정과, 시험이 실패해도 띄운 프로세스를 남기지 않는 가드.
//! 판정은 PID 만 본다. 끝난 프로세스의 PID 가 다른 프로세스에 다시 쓰이면 true 가 false 로 돌아갈
//! 수 있다.

use std::process::{Child, ExitStatus};
#[cfg(target_os = "linux")]
use std::process::{ChildStdin, Command};
use tasty_utils::local_path::LocalPathExt as _;

/// 끝났거나 회수를 기다리거나 회수되는 중이다. `/proc`가 없는 macOS는 `kill(pid, 0)`으로 보므로
/// 좀비를 남았다고 본다.
pub(crate) fn gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => tasty_test_support::proc_stat_reads_finished(&stat),
        Err(_) => !tasty_agent::platform::process_alive::is_alive(pid),
    }
}

/// 시험이 띄운 자식. 회수하기 전에 버려지면(단언이 실패해 풀릴 때 포함) 끝내고 회수한다.
/// [`OwnedChild::leading_group`] 이면 자식이 리더인 프로세스 그룹 전체를 끝낸다. 아직 회수하지
/// 않았으므로 그룹 id 가 다른 그룹에 쓰이지 않는다.
pub(crate) struct OwnedChild {
    child: Option<Child>,
    group: bool,
}

/// stdin 을 넘기거나 기다려 회수하는 메서드는 Linux 전용 시험(`/proc` 를 읽는 시험)에서만 쓴다.
impl OwnedChild {
    pub(crate) fn new(child: Child) -> Self {
        Self {
            child: Some(child),
            group: false,
        }
    }

    /// 자식이 새 프로세스 그룹의 리더다.
    pub(crate) fn leading_group(child: Child) -> Self {
        Self {
            child: Some(child),
            group: true,
        }
    }

    pub(crate) fn id(&self) -> u32 {
        self.child
            .as_ref()
            .expect("the child is not reaped yet")
            .id()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.as_mut()?.stdin.take()
    }

    /// 끝나기를 기다려 회수한다. 그 뒤로는 버려도 아무것도 하지 않는다.
    #[cfg(target_os = "linux")]
    pub(crate) fn wait(&mut self) -> ExitStatus {
        let mut child = self.child.take().expect("the child is not reaped yet");
        child.wait().expect("reap the child")
    }

    /// 끝났으면 회수하고 상태를 돌려준다.
    pub(crate) fn try_wait(&mut self) -> Option<ExitStatus> {
        let child = self.child.as_mut()?;
        let status = child.try_wait().expect("poll the child")?;
        self.child = None;
        Some(status)
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if self.group {
            // SAFETY: 이 시험이 띄워 아직 회수하지 않은 리더의 그룹이다. 정수 인자만 넘긴다.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
        } else if let Err(e) = child.kill() {
            tracing::warn!("kill test child {}: {e}", child.id());
        }
        if let Err(e) = child.wait() {
            tracing::warn!("reap test child {}: {e}", child.id());
        }
    }
}

/// 시험이 다시 실행한 호스트 역할 프로세스. 자기 그룹의 리더로 띄운다. 회수하기 전에 버려지면
/// (단언이 실패해 풀릴 때 포함) 호스트를 SIGSTOP 으로 멈춘 뒤, 호스트가 `group_file` 에 적은 후처리
/// 그룹의 리더가 아직 호스트의 회수되지 않은 자식이면 그 그룹을 끝낸다. 멈춘 호스트는 자식을
/// 회수하지 못하므로 그동안 그 그룹 id 는 다른 그룹에 쓰이지 않는다. 호스트가 이미 끝났거나 리더를
/// 회수했으면(그룹 id 가 다시 쓰였을 수 있다) 그룹에 보내지 않고 남긴다. 이어서 호스트 자기
/// 그룹(호스트와 호스트가 띄운 그룹 밖 자식)을 끝내고 회수한다. 호스트를 회수하기 전이라 그 그룹
/// id 도 다른 그룹에 쓰이지 않는다.
#[cfg(target_os = "linux")]
pub(crate) struct HostRole {
    child: Option<Child>,
    group_file: std::path::PathBuf,
}

#[cfg(target_os = "linux")]
impl HostRole {
    pub(crate) fn spawn(mut cmd: Command, group_file: std::path::PathBuf) -> Self {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        Self {
            child: Some(cmd.spawn().expect("spawn the host role")),
            group_file,
        }
    }

    pub(crate) fn id(&self) -> u32 {
        self.child
            .as_ref()
            .expect("the host role is not reaped yet")
            .id()
    }

    /// 끝나기를 기다려 회수한다. 그 뒤로는 버려도 아무것도 하지 않는다.
    pub(crate) fn wait(&mut self) -> ExitStatus {
        let mut child = self.child.take().expect("the host role is not reaped yet");
        child.wait().expect("reap the host role")
    }

    /// 회수하지 않은 자식 `pid` 를 SIGSTOP 으로 멈추고 멈출 때까지 기다린다. 멈췄으면 `true`, 그 전에
    /// 끝났거나 기다리지 못했으면 `false`.
    fn stop(pid: u32) -> bool {
        // SAFETY: 이 시험이 띄워 아직 회수하지 않은 자식이다. 정수 인자만 넘긴다.
        unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
        // SAFETY: siginfo_t 는 POD 이며 0 으로 채운 값이 유효하다.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: info 는 유효한 포인터다. WNOWAIT 라 회수하지 않는다. 멈추거나 끝날 때 돌아온다.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WSTOPPED | libc::WEXITED | libc::WNOWAIT,
            )
        };
        rc == 0 && info.si_code == libc::CLD_STOPPED
    }

    /// `leader` 가 `host` 의 회수되지 않은 자식이고 그룹 `leader` 의 리더인가(`/proc` 의 부모·그룹).
    fn leads_unreaped(leader: i32, host: i32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{leader}/stat")) else {
            return false;
        };
        // comm 은 괄호 안에 공백을 담을 수 있어 마지막 ')' 뒤부터 센다: 상태, 부모, 그룹 순이다.
        let Some((_, rest)) = stat.rsplit_once(')') else {
            return false;
        };
        let mut fields = rest.split_whitespace().skip(1);
        let parent = fields.next().and_then(|f| f.parse::<i32>().ok());
        let group = fields.next().and_then(|f| f.parse::<i32>().ok());
        parent == Some(host) && group == Some(leader)
    }
}

#[cfg(target_os = "linux")]
impl Drop for HostRole {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let host = child.id() as i32;
        let group = std::fs::read_to_string(&self.group_file)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .filter(|g| *g > 0);
        if let Some(group) = group
            && Self::stop(child.id())
            && Self::leads_unreaped(group, host)
        {
            // SAFETY: 멈춘 호스트의 회수되지 않은 자식이 리더인 그룹이다. 정수 인자만 넘긴다.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        // SAFETY: 이 시험이 띄워 아직 회수하지 않은 호스트 역할의 그룹이다. 멈춘 프로세스도 끝난다.
        unsafe { libc::kill(-host, libc::SIGKILL) };
        if let Err(e) = child.wait() {
            tracing::warn!("reap the host role {host}: {e}");
        }
    }
}

/// 시험이 알게 된, 직접 자식이 아닌 프로세스와 그 시작 시각. 버려질 때 같은 프로세스(PID 와 시작
/// 시각이 같다)가 아직 끝나지 않았으면 SIGKILL 로 끝낸다. 넣을 때 시작 시각을 읽지 못한 PID 는
/// 남겨 둔다(다른 프로세스를 끝내는 것보다 남기는 편이 안전하다). 확인과 신호 사이에 대상이 끝나고
/// PID 가 다시 쓰이는 짧은 틈은 막지 않는다.
#[derive(Default)]
pub(crate) struct Leftovers(Vec<(u32, Option<u64>)>);

impl Leftovers {
    pub(crate) fn push(&mut self, pid: u32) {
        self.0
            .push((pid, tasty_agent::platform::process_start::start_time(pid)));
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        for &(pid, started_at) in &self.0 {
            let same = started_at.is_some()
                && tasty_agent::platform::process_start::start_time(pid) == started_at;
            if same && !gone(pid) {
                let pid = pid as i32;
                // SAFETY: 정수 인자만 넘기는 조회다.
                let leads = unsafe { libc::getpgid(pid) } == pid;
                let target = if leads { -pid } else { pid };
                // SAFETY: 이 시험이 띄운 프로세스가 만든, 시작 시각까지 같은 프로세스에만 보낸다. 그룹의
                // 리더면 그 그룹에 보낸다. 정수 인자만 넘긴다.
                unsafe { libc::kill(target, libc::SIGKILL) };
            }
        }
    }
}

/// 새 프로세스 그룹의 리더로 도는 프로세스. 끝나면 바로 회수한다.
pub(crate) fn live_leader() -> (u32, Leftovers) {
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .expect("spawn sleep");
    let mut left = Leftovers::default();
    left.push(child.id());
    let pid = child.id();
    std::thread::spawn(move || child.wait());
    (pid, left)
}

#[test]
fn a_running_process_is_not_gone_and_a_reaped_one_is() {
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .expect("spawn sleep");
    assert!(!gone(child.id()));
    child.kill().expect("kill sleep");
    child.wait().expect("reap sleep");
    assert!(gone(child.id()));
}

#[test]
fn dropping_an_unreaped_group_leader_ends_the_rest_of_its_group() {
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let member_f = dir.path().join_local("member");
    let script = format!(
        "sleep 297 & echo $! > '{0}.tmp'; mv '{0}.tmp' '{0}'; wait",
        member_f.display()
    );
    let leader = OwnedChild::leading_group(
        std::process::Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn leader"),
    );
    let mut member = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        member = std::fs::read_to_string(&member_f)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        member.is_some()
    });
    let member = member.expect("member pid");
    let mut leftovers = Leftovers::default();
    leftovers.push(member);
    drop(leader);
    let deadline = Instant::now() + Duration::from_secs(3);
    let ended = tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        gone(member)
    });
    drop(leftovers);
    assert!(ended, "그룹 리더를 버린 뒤 구성원 {member} 가 남았다");
}

/// 남은 프로세스는 시작 시각까지 같을 때만 끝낸다. 시작 시각이 다르면 PID 가 다시 쓰인 것으로 보고 둔다.
#[test]
fn leftovers_end_only_the_process_with_the_recorded_start_time() {
    use std::time::{Duration, Instant};
    // 만들자마자 가드에 넣는다. 준비 중(두 번째 spawn·시작 시각 읽기) 실패해도 둘 다 끝내고 회수한다.
    let spawn = || {
        OwnedChild::new(
            std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .expect("spawn sleep"),
        )
    };
    let (mut other, mut same) = (spawn(), spawn());
    let start = |pid| tasty_agent::platform::process_start::start_time(pid).expect("start time");
    let other_start = start(other.id());
    drop(Leftovers(vec![
        (other.id(), Some(other_start.wrapping_add(1))),
        (same.id(), Some(start(same.id()))),
    ]));
    let deadline = Instant::now() + Duration::from_secs(3);
    let same_ended =
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
            same.try_wait().is_some()
        });
    let other_alive = other.try_wait().is_none();
    drop((other, same));
    assert!(other_alive, "a pid whose start time changed was killed");
    assert!(same_ended, "the recorded process was left running");
}

/// `dir/name` 에 적힌 PID 를 기다려 읽는다.
#[cfg(target_os = "linux")]
fn read_pid_by(dir: &std::path::Path, name: &str) -> Option<u32> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut pid = None;
    tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        pid = std::fs::read_to_string(dir.join_local(name))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        pid.is_some()
    });
    pid
}

/// 호스트 역할 `sh -c script` 를 `dir` 에서 띄운다. 그룹 파일은 `dir/group` 이다.
#[cfg(target_os = "linux")]
fn host_role_sh(dir: &std::path::Path, script: &str) -> HostRole {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", script])
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    HostRole::spawn(cmd, dir.join_local("group"))
}

/// 호스트 역할을 버리면, 호스트가 아직 회수하지 않은 리더의 후처리 그룹을 끝낸다.
#[cfg(target_os = "linux")]
#[test]
fn dropping_a_host_role_ends_the_group_of_a_leader_it_has_not_reaped() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let host = host_role_sh(
        dir.path(),
        "setsid sleep 60 & echo $! > group.tmp; mv group.tmp group; wait",
    );
    let leader = read_pid_by(dir.path(), "group").expect("leader pid");
    let mut leftovers = Leftovers::default();
    leftovers.push(leader);
    drop(host);
    let deadline = Instant::now() + Duration::from_secs(3);
    let ended = tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
        gone(leader)
    });
    drop(leftovers);
    assert!(ended, "the group of the unreaped leader {leader} was left");
}

/// 호스트가 리더를 이미 회수했으면, 적힌 그룹 id 에 남은 구성원이 있어도 그 그룹에 보내지 않는다.
#[cfg(target_os = "linux")]
#[test]
fn dropping_a_host_role_leaves_the_group_of_a_leader_it_reaped() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let host = host_role_sh(
        dir.path(),
        "setsid sh -c 'sleep 60 & echo $! > member.tmp; mv member.tmp member' & \
         echo $! > group.tmp; mv group.tmp group; wait; touch reaped; sleep 60",
    );
    let member = read_pid_by(dir.path(), "member").expect("member pid");
    let mut leftovers = Leftovers::default();
    leftovers.push(member);
    let deadline = Instant::now() + Duration::from_secs(10);
    let reaped =
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(20), |_| {
            dir.path().join_local("reaped").exists()
        });
    drop(host);
    // 신호는 비동기로 처리되므로 끝났다면 드러날 시간을 둔다.
    tasty_utils::time::sleep(Duration::from_millis(300));
    let member_alive = !gone(member);
    drop(leftovers);
    assert!(reaped, "the host never reaped the leader");
    assert!(
        member_alive,
        "the group of a leader the host had reaped was signalled (member {member})"
    );
}
