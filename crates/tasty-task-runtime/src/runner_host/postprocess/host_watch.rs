//! 호스트가 끝나면 후처리 프로세스 그룹 전체를 끝내는 감시자(Linux).
//!
//! 감시자는 `/bin/sh` 한 줄이며 리더의 그룹에 들어간다. stdin 은 호스트만 쓰기 끝을 쥔 파이프다.
//! 호스트가 어떻게 끝나든 쓰기 끝이 닫혀 EOF 가 오면 자기 그룹에 SIGTERM 을 보내고, 유예 뒤
//! SIGKILL 을 보낸다(자기도 끝난다). 호스트가 실행을 정리할 때는 줄 하나를 써서 신호 없이 끝나게
//! 한다. 신호 대상은 숫자 그룹 id 가 아니라 자기 그룹(`kill 0`)이고, 감시자가 그룹에 남아 있는
//! 동안 그 id 는 다른 프로세스에 쓰이지 않는다.
//!
//! 셸을 쓰는 이유: 호스트 산출물(GUI·headless·시험 바이너리)마다 진입점이 달라 숨은 서브커맨드를
//! 둘 수 없고, exec 하지 않는 fork 는 호스트의 모든 fd 를 쥔 채 남는다. exec 한 셸은 CLOEXEC 로
//! 호스트 fd 를 갖지 않는다.

use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};

/// 감시자를 실행하는 셸. 없으면 호출자가 리더만 호스트 수명에 묶는다.
const SHELL: &str = "/bin/sh";

/// SIGTERM 뒤 SIGKILL 까지 기다리는 시간(초). 같은 뜻(그룹 SIGTERM 뒤 SIGKILL 까지)으로 쓰는
/// 공식 플러그인 codex helper 의 `STOP_GRACE`(`tasty_reaper::terminate_process_group` 에 넘기는
/// 5초)와 맞췄다. 그룹 종료 뒤 파이프 EOF 를 기다리는 `KILL_DRAIN_GRACE` 와는 뜻이 다르다.
const GRACE_SECS: u64 = 5;

/// 종료 요청 신호는 무시한다(그룹 신호에 자기도 들어 있다). 줄을 읽으면 해제, EOF 면 호스트가 끝났다.
const SCRIPT: &str = "trap '' HUP INT QUIT TERM; if read -r _; then exit 0; fi; kill -s TERM 0; sleep \"$1\"; kill -s KILL 0";

/// 감시자를 띄울 셸이 있는가.
pub(super) fn available() -> bool {
    std::path::Path::new(SHELL).is_file()
}

/// 그룹 하나의 감시자. 버리면 신호 없이 끝내고 회수한다.
pub(super) struct HostWatch {
    child: Child,
    release: Option<ChildStdin>,
}

impl HostWatch {
    /// `pgid` 그룹에 감시자를 넣는다. 그룹의 리더를 아직 회수하지 않았어야 한다.
    pub(super) fn start(pgid: i32) -> io::Result<Self> {
        let mut cmd = Command::new(SHELL);
        cmd.args(["-c", SCRIPT, "tasty-postprocess-watch"])
            .arg(GRACE_SECS.to_string())
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(pgid);
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        let mut child = cmd.spawn()?;
        let release = child.stdin.take();
        Ok(Self { child, release })
    }

    #[cfg(test)]
    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for HostWatch {
    fn drop(&mut self) {
        // 이미 그룹 신호로 끝났으면 쓰기가 실패할 뿐이다. 줄이 EOF 보다 먼저 읽힌다.
        if let Some(mut pipe) = self.release.take()
            && let Err(e) = pipe.write_all(b"\n")
            && e.kind() != io::ErrorKind::BrokenPipe
        {
            tracing::debug!("postprocess host watch release: {e}");
        }
        if let Err(e) = self.child.wait() {
            tracing::warn!("postprocess host watch reap pid {}: {e}", self.child.id());
        }
    }
}
