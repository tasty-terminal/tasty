//! 같은 홈으로 다시 시작할 수 있는 호스트와 그것을 다루는 도우미.

use super::*;
use common::SharedHome;
use common::spawn_diag::{self, ChildReaper, StderrCapture};
use std::path::PathBuf;
use std::time::Instant;
use tasty_utils::local_path::LocalPathExt as _;

const WAIT: Duration = Duration::from_secs(60);

pub(crate) fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(100),
            |_| holds()
        ),
        "not within {WAIT:?}: {what}"
    );
}

/// 같은 홈으로 다시 시작할 수 있는 호스트. GUI 빌드와 headless 빌드 모두 다시 시작하면 workspace 를
/// 복원하므로, 그 workspace 의 실행을 이어서 조회하고 다룰 수 있다.
pub(crate) struct Host {
    home: SharedHome,
    running: Option<(ChildReaper, StderrCapture)>,
    port: u16,
}

impl Host {
    pub(crate) fn start() -> Self {
        let home = SharedHome::new();
        let config = home.tasty_home().join_local("config.toml");
        let text = std::fs::read_to_string(&config).expect("config");
        std::fs::write(
            &config,
            text.replace("restore_layout = false", "restore_layout = true"),
        )
        .expect("config");
        let mut host = Self {
            home,
            running: None,
            port: 0,
        };
        host.boot();
        host
    }

    pub(crate) fn boot(&mut self) {
        let port_file = self.home.tasty_home().join_local("tasty.port");
        if port_file.exists() {
            std::fs::remove_file(&port_file).expect("old port file");
        }
        let child = spawn_diag::spawn_child(self.home.host_command()).expect("host");
        let mut child = ChildReaper::new(child);
        // panic 메시지는 backtrace 앞에 나온다. 80줄이면 backtrace 만 남으므로 보관한 줄을 모두 보인다.
        let stderr = StderrCapture::start(child.child().stderr.take(), 256);
        self.running = Some((child, stderr));
        let mut port = None;
        eventually("the host answers", || {
            port = self.home.published_port();
            // task 제출은 호스트가 workflow workspace 를 준비한 뒤에 받는다.
            port.is_some_and(|port| {
                common::exchange(port, "workspace.list", &json!({}), WAIT).is_ok_and(|answer| {
                    answer["result"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["workflow"] == true))
                })
            })
        });
        self.port = port.expect("port");
    }

    /// 정리할 틈을 주지 않고 끝낸다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    pub(crate) fn crash(&mut self) {
        if let Some((child, mut stderr)) = self.running.take() {
            drop(child);
            stderr.join();
        }
    }

    pub(crate) fn call(&self, method: &str, params: Value) -> Value {
        let answer = common::exchange(self.port, method, &params, WAIT)
            .unwrap_or_else(|error| panic!("{method}: {error}\n{}", self.stderr_tail()));
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].clone()
    }

    /// 거절될 요청을 보내고 그 거절 문구를 돌려준다.
    pub(crate) fn refusal(&self, method: &str, params: Value) -> String {
        let answer = common::exchange(self.port, method, &params, WAIT).expect(method);
        answer["error"]["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{method} was not refused: {answer}"))
            .to_string()
    }

    /// 응답을 받지 못했을 때 호스트가 끝났는지 가릴 수 있게 보이는 stderr 의 끝.
    fn stderr_tail(&self) -> String {
        self.running
            .as_ref()
            .map_or_else(String::new, |(_, stderr)| {
                format!("--- host stderr ---\n{}", stderr.tail())
            })
    }

    /// 호스트의 데이터 홈.
    pub(crate) fn tasty_home(&self) -> PathBuf {
        self.home.tasty_home()
    }

    /// 이 홈으로 호스트를 띄우는 명령. 시작에 실패하는 경우를 볼 때 쓴다.
    #[cfg(not(feature = "gui"))]
    pub(crate) fn command(&self) -> std::process::Command {
        self.home.host_command()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.crash();
    }
}

pub(crate) type Call<'a> = &'a dyn Fn(&str, Value) -> Value;

pub(crate) fn start_runner(call: Call<'_>) {
    call("agent.task_run", json!({"action":"start"}));
}

pub(crate) fn task_state(call: Call<'_>, task: &str) -> Value {
    let found = call("agent.task_get", json!({"id":task}));
    found["task"]["state"]["kind"].clone()
}

pub(crate) fn restart(host: &mut Host) {
    host.crash();
    host.boot();
}
