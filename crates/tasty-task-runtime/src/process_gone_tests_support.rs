//! 시험이 프로세스 종료를 확인하는 판정과, 시험이 실패해도 띄운 프로세스를 남기지 않는 가드.
//! 판정은 한 번 true가 되면 false로 돌아가지 않는다.

use std::process::Child;
#[cfg(target_os = "linux")]
use std::process::{ChildStdin, Command, ExitStatus};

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

/// 그룹을 만들지 않는 자식과 회수·조회 메서드는 Linux 전용 시험(`/proc` 를 읽는 시험)에서만 쓴다.
impl OwnedChild {
    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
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
/// (단언이 실패해 풀릴 때 포함) 호스트가 `group_file` 에 적은 후처리 그룹을 먼저 끝내고, 이어
/// 호스트 자기 그룹(호스트와 호스트가 띄운 그룹 밖 자식)을 끝내고 회수한다. 후처리 그룹은 호스트가
/// 아직 끝나지 않았을 때만 끝낸다. 그때는 호스트가 그 리더를 회수하지 않아 그룹 id 가 다른 그룹에
/// 쓰이지 않는다. 호스트 자기 그룹은 호스트를 회수하기 전이라 같은 이유로 안전하다.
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

    /// 회수하지 않고 아직 끝나지 않았는지 본다.
    fn running(pid: u32) -> bool {
        // SAFETY: siginfo_t 는 POD 이며 0 으로 채운 값이 유효하다.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: info 는 유효한 포인터다. WNOWAIT 라 회수하지 않는다.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        // SAFETY: waitid 가 성공했으면 si_pid 를 읽을 수 있다. 끝나지 않았으면 0 이다.
        rc == 0 && unsafe { info.si_pid() } == 0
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
            && Self::running(child.id())
        {
            // SAFETY: 아직 끝나지 않은 호스트 역할이 띄워 회수하지 않은 리더의 그룹이다.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        // SAFETY: 이 시험이 띄워 아직 회수하지 않은 호스트 역할의 그룹이다.
        unsafe { libc::kill(-host, libc::SIGKILL) };
        if let Err(e) = child.wait() {
            tracing::warn!("reap the host role {host}: {e}");
        }
    }
}

/// 시험이 알게 된, 직접 자식이 아닌 프로세스. 버려질 때 남은 것을 SIGKILL 로 끝낸다.
#[derive(Default)]
pub(crate) struct Leftovers(Vec<u32>);

impl Leftovers {
    pub(crate) fn push(&mut self, pid: u32) {
        self.0.push(pid);
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        for &pid in &self.0 {
            if !gone(pid) {
                // SAFETY: 이 시험이 띄운 프로세스가 만든 프로세스에만 보낸다. 정수 인자만 넘긴다.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        }
    }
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
    let member_f = dir.path().join("member");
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
