use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tasty_agent::child_env::child_env;
use tasty_agent::task::postprocess::{PostprocessCause, StdoutSpec};
use tasty_utils::test_wait::holds_by_every;

use super::process::{ProcessRequest, STOP_CANCELLED, STOP_NONE, spawn};

const POLL: Duration = Duration::from_millis(20);

fn is_ping(process: &sysinfo::Process, parent: Pid) -> bool {
    process.parent() == Some(parent)
        && process
            .name()
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("ping")
}

fn find_ping(system: &mut System, parent: Pid) -> Option<Pid> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ping = None;
    holds_by_every(deadline, POLL, |_| {
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        ping = system
            .processes()
            .values()
            .find(|p| is_ping(p, parent))
            .map(|p| p.pid());
        ping.is_some()
    });
    ping
}

#[test]
fn a_descendant_started_right_away_does_not_outlive_cancellation() {
    // cmd가 끝난 뒤에도 ping이 stdout을 쥐고 있어 wait는 EOF를 기다린다.
    let started = spawn(ProcessRequest {
        command: [
            "cmd",
            "/c",
            "start",
            "/b",
            "ping",
            "-n",
            "60",
            "127.0.0.1",
            "&",
            "exit",
        ]
        .map(String::from)
        .into(),
        cwd: None,
        stdin: Vec::new(),
        stdout: StdoutSpec::default(),
        timeout: Duration::from_secs(30),
        run: 1,
        env: child_env(std::env::vars_os()),
    })
    .unwrap();
    let parent = Pid::from_u32(started.pid);
    let stop = Arc::new(AtomicU8::new(STOP_NONE));
    let waiter = std::thread::spawn({
        let stop = Arc::clone(&stop);
        move || started.wait(&stop)
    });

    // 자손을 만들기 전에 cmd를 끝낸 실행은 성공으로 보지 않는다.
    let mut system = System::new();
    let ping = find_ping(&mut system, parent);
    stop.store(STOP_CANCELLED, Ordering::Release);
    let report = waiter.join();

    let Some(pid) = ping else {
        panic!("cmd {parent} did not start ping: {:?}", report.unwrap());
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    // 목록 조회 자체가 실패해 빈 결과가 온 경우를 종료로 오인하지 않는다.
    let test_pid = Pid::from_u32(std::process::id());
    let gone = holds_by_every(deadline, POLL, |_| {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid, test_pid]),
            true,
            ProcessRefreshKind::nothing(),
        );
        system.process(test_pid).is_some() && system.process(pid).is_none()
    });
    // 수정 전 코드로 반복해도 남은 ping이 쌓이지 않도록 단정 전에 정리한다.
    if let Some(process) = system.process(pid).filter(|p| is_ping(p, parent)) {
        assert!(process.kill(), "could not clean up ping {pid}");
    }
    let report = report.unwrap();
    assert_eq!(
        report.cause(),
        Some(PostprocessCause::Cancelled),
        "{report:?}"
    );
    assert!(gone, "ping {pid} outlived cancellation of cmd {parent}");
}
