//! 같은 홈으로 다시 시작할 수 있는 호스트. 꺼졌다 켜진 뒤에도 남아야 하는 것을 볼 때 쓴다.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

use super::Node;
use crate::common::spawn_diag::{self, ChildReaper, StderrCapture};
use crate::common::{self, SharedHome};

const WAIT: Duration = Duration::from_secs(60);

pub struct Restartable {
    home: SharedHome,
    running: Option<(ChildReaper, StderrCapture)>,
    port: u16,
}

impl Restartable {
    /// `extra_config`는 설정 파일 끝에 붙인다.
    pub fn start(extra_config: &str) -> Self {
        Self::start_with(|text| text + extra_config)
    }

    /// 다시 시작하면 workspace 를 복원하는 호스트. 그 workspace 의 실행을 이어서 조회하고 다룰 때 쓴다.
    pub fn start_restoring(extra_config: &str) -> Self {
        Self::start_with(|text| {
            text.replace("restore_layout = false", "restore_layout = true") + extra_config
        })
    }

    fn start_with(config_of: impl FnOnce(String) -> String) -> Self {
        let home = SharedHome::new();
        let config = home.tasty_home().join_local("config.toml");
        let text = config_of(std::fs::read_to_string(&config).expect("config"));
        std::fs::write(&config, text).expect("config");
        let mut host = Self {
            home,
            running: None,
            port: 0,
        };
        host.boot();
        host
    }

    fn port_file(&self) -> PathBuf {
        self.home.tasty_home().join_local("tasty.port")
    }

    pub fn boot(&mut self) {
        let port_file = self.port_file();
        if port_file.exists() {
            std::fs::remove_file(&port_file).expect("old port file");
        }
        let child = spawn_diag::spawn_child(self.home.host_command()).expect("host");
        let mut child = ChildReaper::new(child);
        let stderr = StderrCapture::start(child.child().stderr.take(), 80);
        self.running = Some((child, stderr));
        let mut port = None;
        let answers = tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(100),
            |_| {
                port = self.home.published_port();
                port.is_some_and(|port| {
                    common::exchange(port, "system.info", &json!({}), WAIT).is_ok()
                })
            },
        );
        assert!(answers, "the host did not answer");
        self.port = port.expect("port");
    }

    /// 스스로 끝날 때까지 기다린다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    pub fn exited(&mut self) -> std::process::ExitStatus {
        let (mut child, mut stderr) = self.running.take().expect("a running host");
        let mut status = None;
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(50),
            |_| {
                status = child.child().try_wait().expect("the host process");
                status.is_some()
            },
        );
        let status = status.expect("the host did not exit");
        drop(child);
        stderr.join();
        status
    }

    /// 종료 순서를 밟아 끝낸다. GUI에서는 종료 메뉴와 같은 이벤트다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    pub fn quit(&mut self) {
        self.call("system.shutdown", json!({}));
        assert!(self.exited().success());
    }

    /// SIGTERM으로 끝낸다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    #[cfg(unix)]
    pub fn terminate(&mut self) {
        let (child, _) = self.running.as_mut().expect("a running host");
        let pid = i32::try_from(child.child().id()).expect("a pid");
        // SAFETY: 아직 회수하지 않은 자식의 PID라 다른 프로세스를 가리키지 않는다.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
        self.exited();
    }

    /// 정리할 틈을 주지 않고 끝낸다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    pub fn crash(&mut self) {
        if let Some((child, mut stderr)) = self.running.take() {
            drop(child);
            stderr.join();
        }
    }
}

impl Drop for Restartable {
    fn drop(&mut self) {
        self.crash();
    }
}

impl Node for Restartable {
    fn call(&self, method: &str, params: Value) -> Value {
        let answer = common::exchange(self.port, method, &params, WAIT).expect(method);
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn data_home(&self) -> PathBuf {
        self.home.tasty_home()
    }

    fn home(&self) -> PathBuf {
        self.home.tasty_home().parent().expect("root").to_path_buf()
    }

    fn ipc_port(&self) -> u16 {
        self.port
    }

    fn record(&self) -> PathBuf {
        tasty_ipc::connection_record::record_path_for(&self.port_file())
    }
}
