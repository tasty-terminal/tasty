//! 감독이 남긴 것으로 하는 판정. 실제 감독을 띄우는 시험과, 실행 폴더를 만들어 두고 판정만 보는 시험이 있다.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use tasty_agent::platform::process_start::start_time;
use tasty_agent::runner::{DispatchOutcome, PollOutcome, TaskExecutor};
use tasty_agent::task::RUN_START_UNKNOWN;
use tasty_agent::{TaskResult, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};
use tasty_run_supervisor::protocol::{Finish, Member, Status, StreamTail};
use tasty_utils::local_path::LocalPathExt as _;

use super::recover::Judged;
use super::*;
use crate::process_gone_tests_support::{gone, live_leader};
use crate::runner_host::tests::fresh_ctx;
use crate::runner_host::{RUN_RESULT_LOST, RunnerContext, read_handle};
use crate::runner_thread::purge_and_reload_on_restart;
use crate::test_runs::{RUN_NONCE, read_in, run_of, sh, started_in, stored_in};

const DEAD_PID: u32 = 0xFFFF_FFFE;
const WAIT: Duration = Duration::from_secs(20);

fn eventually(mut what: impl FnMut() -> bool) -> bool {
    tasty_utils::test_wait::holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
        what()
    })
}

/// 고장을 넣을 수 있는 저장소와 이 시험만 쓰는 실행 폴더 위의 문맥.
fn ctx(faults: &Arc<Faults>) -> (tempfile::TempDir, RunnerContext) {
    let (dir, ctx) = fresh_ctx();
    let store: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let ctx = RunnerContext {
        memory: tasty_memory::writer::MemoryAccess::inline(store),
        run_root: Arc::new(dir.path().join_local("runs")),
        ..ctx
    };
    (dir, ctx)
}

fn store_op<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
    ctx.with_store(|mem| f(&mut TaskStore::new(mem, HOST_OWNER)))
}

/// 남은 실행 폴더의 수.
fn folders(ctx: &RunnerContext) -> usize {
    std::fs::read_dir(&*ctx.run_root).map_or(0, |found| found.count())
}

fn status(kind: Finish) -> Status {
    let ran = kind != Finish::SpawnFailed;
    Status {
        version: VERSION,
        nonce: RunId::parse(RUN_NONCE).unwrap(),
        attempt_id: "tr-left#1".into(),
        supervisor_pid: DEAD_PID,
        supervisor_started_at: 1,
        kind,
        command_pid: ran.then_some(77),
        exit_code: (kind == Finish::Exited).then_some(0),
        signal: (kind == Finish::Signaled).then_some(9),
        error: (kind == Finish::SpawnFailed).then(|| "spawn: no such file".into()),
        started_ms: 10,
        ended_ms: 20,
        stdout: StreamTail::default(),
        stderr: StreamTail::default(),
        marker_last_seq: 0,
        marker_omitted: 0,
    }
}

/// 감독이 `proc` 이었던 실행을 되찾은 것과 그 폴더.
fn left_by(ctx: &RunnerContext, proc: RunProc, boot_id: Option<String>) -> (Task, Watched, RunDir) {
    let task = started_in(ctx, run_of("tr-left", sh("true")));
    let nonce = RunId::parse(RUN_NONCE).unwrap();
    let dir = RunDir::create(&ctx.run_root, &nonce).unwrap();
    let run = SupervisedRun {
        proc,
        nonce,
        boot_id,
    };
    let watched = Watched::restored(&task, run);
    (task, watched, dir)
}

fn dead() -> RunProc {
    RunProc {
        pid: DEAD_PID,
        started_at: Some(1),
    }
}

fn is_lost(judged: &Judged, why: &str) -> bool {
    matches!(judged, Judged::Ended(PollOutcome::Lost(reason)) if reason.starts_with(why))
}

/// 러너가 멈춘 사이 끝난 실행도 다음 시작이 종료 코드·출력·표지 줄을 처음 회차의 것으로 받는다. 다시 읽어도 표지
/// 줄은 겹치지 않고, 끝난 실행의 폴더는 남지 않는다.
#[test]
fn a_run_that_ended_while_no_one_watched_hands_over_its_result_and_markers() {
    let (dir, ctx) = ctx(&Arc::new(Faults::default()));
    let go = dir.path().join_local("go");
    let script = format!(
        "echo '::tasty-report::first' >&2; until [ -e '{}' ]; do sleep 0.01; done; \
         echo out; echo '::tasty-report::second' >&2; exit 7",
        go.display()
    );
    let task = stored_in(&ctx, run_of("tr-over", sh(&script)));
    let mut exec = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
        panic!("dispatch");
    };
    store_op(&ctx, |s| s.set_state(1, &task.id, TaskState::Running, 2)).unwrap();
    let markers = || {
        let task = read_in(&ctx, &task.id);
        let blocks = store_op(&ctx, |s| s.report_blocks(&task)).unwrap();
        let entries = blocks.iter().flat_map(|b| &b.entries);
        entries.map(|e| e.text.clone()).collect::<Vec<_>>()
    };
    assert!(eventually(|| {
        assert!(matches!(exec.poll(&handle), PollOutcome::Active));
        markers() == ["first"]
    }));
    let supervisor = exec.supervised[&task.id].run.proc.pid;
    drop(exec);
    std::fs::write(&go, "").unwrap();
    assert!(eventually(|| start_time(supervisor).is_none()));

    assert!(purge_and_reload_on_restart(&ctx, 1).is_empty());
    let ended = read_in(&ctx, &task.id);
    assert!(
        matches!(&ended.state, TaskState::Failed { error } if error.contains("code 7")),
        "{:?}",
        ended.state
    );
    let raw = &ended.typed_result.as_ref().unwrap().raw;
    assert_eq!(raw.exit_code, Some(7));
    let output = raw.execution.as_ref().unwrap();
    assert_eq!(output["stdout"]["text"], json!("out\n"));
    assert_eq!(markers(), ["first", "second"]);
    assert_eq!(folders(&ctx), 0);
}

/// 저장한 PID 를 다른 프로세스가 쓰거나 다른 부팅의 것이면 감독은 끝났다. 남긴 결과가 있으면 그것을 쓰고, 없으면 결과
/// 불명이다. 그 PID 의 프로세스에는 신호를 보내지 않는다.
#[test]
fn a_supervisor_of_another_boot_or_with_a_reused_pid_has_ended() {
    let (other, _left) = live_leader();
    let now = start_time(other).unwrap();
    let rebooted = Some("another boot".to_string());
    for (started_at, boot_id) in [(now + 1, None), (now, rebooted)] {
        for has_status in [true, false] {
            let (_dir, ctx) = ctx(&Arc::new(Faults::default()));
            let proc = RunProc {
                pid: other,
                started_at: Some(started_at),
            };
            let (task, mut watched, dir) = left_by(&ctx, proc, boot_id.clone());
            dir.publish_go().unwrap();
            if has_status {
                dir.publish_status(&status(Finish::Exited)).unwrap();
            }
            let root = &ctx.run_root;
            assert_eq!(watched.run.terminate(root), Termination::NothingToEnd);
            assert!(watched.run.has_ended(root));
            let judged = watched.judge(&ctx, &task.id);
            if has_status {
                assert!(matches!(judged, Judged::Ended(PollOutcome::Done(_))));
            } else {
                assert!(is_lost(&judged, RUN_RESULT_LOST));
            }
        }
    }
    assert!(!gone(other));
}

/// 종료 코드가 없는 끝도 결과다.
#[test]
fn a_signal_and_a_failed_start_are_results() {
    for kind in [Finish::Signaled, Finish::SpawnFailed] {
        let (_dir, ctx) = ctx(&Arc::new(Faults::default()));
        let (task, mut watched, dir) = left_by(&ctx, dead(), None);
        dir.publish_go().unwrap();
        dir.publish_status(&status(kind)).unwrap();
        match (kind, watched.judge(&ctx, &task.id)) {
            (
                Finish::Signaled,
                Judged::Ended(PollOutcome::Exited(TaskResult { exit_code, .. })),
            ) => {
                assert_eq!(exit_code, None);
            }
            (Finish::SpawnFailed, Judged::Ended(PollOutcome::Failed(error))) => {
                assert_eq!(error, "Run spawn 'sh': no such file");
            }
            _ => panic!("{kind:?}"),
        }
    }
}

/// 결과를 저장하지 못했으면 끝난 것으로 보고하지 않고 파일을 둔다. 저장되면 그때 끝난다. 저장된 결과는 파일이 없어도
/// 같은 실행의 것이다.
#[test]
fn a_result_that_could_not_be_saved_is_taken_again() {
    let faults = Arc::new(Faults::default());
    let (_dir, ctx) = ctx(&faults);
    let (task, mut watched, dir) = left_by(&ctx, dead(), None);
    dir.publish_go().unwrap();
    dir.publish_status(&status(Finish::Exited)).unwrap();
    Faults::arm(&faults.units_before_body, u32::MAX);
    assert!(matches!(watched.judge(&ctx, &task.id), Judged::Unread(_)));
    Faults::arm(&faults.units_before_body, 0);
    assert!(dir.read_status().unwrap().is_some());

    let done = |judged| matches!(judged, Judged::Ended(PollOutcome::Done(_)));
    assert!(done(watched.judge(&ctx, &task.id)));
    dir.remove().unwrap();
    assert!(done(watched.judge(&ctx, &task.id)));
}

/// 결과를 끝까지 쓰지 못한 실행은 결과 불명이다. 승인이 없으면 명령을 시작하지 않은 것이다.
#[test]
fn an_ended_supervisor_without_a_usable_result_is_lost_or_never_started() {
    for (go, file, why) in [
        (true, None, RUN_RESULT_LOST),
        (true, Some("status.json.tmp"), RUN_RESULT_LOST),
        (true, Some("status.json"), RUN_RESULT_LOST),
        (false, None, RUN_START_UNKNOWN),
    ] {
        let (_dir, ctx) = ctx(&Arc::new(Faults::default()));
        let (task, mut watched, dir) = left_by(&ctx, dead(), None);
        if go {
            dir.publish_go().unwrap();
        }
        if let Some(file) = file {
            std::fs::write(dir.path().join_local(file), "{\"version\":").unwrap();
        }
        assert!(is_lost(&watched.judge(&ctx, &task.id), why), "{file:?}");
    }
}

/// 도는 실행 하나와 그 명령의 PID.
fn running(ctx: &RunnerContext) -> (Task, HostExecutor, DispatchHandle, u32) {
    let task = stored_in(ctx, run_of("tr-alone", sh("exec sleep 60")));
    let mut exec = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = exec.dispatch(&task) else {
        panic!("dispatch");
    };
    store_op(ctx, |s| s.set_state(1, &task.id, TaskState::Running, 2)).unwrap();
    let dir = exec.supervised[&task.id].run.dir(&ctx.run_root).unwrap();
    let mut member: Option<Member> = None;
    assert!(eventually(|| {
        member = dir.read_member().unwrap();
        member.is_some()
    }));
    (task, exec, handle, member.unwrap().command_pid)
}

fn kill(pid: u32) {
    // SAFETY: 이 시험이 띄운 프로세스다. 정수 인자만 넘긴다.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
}

/// 감독만 사라지면 남은 명령이 끝날 때까지 기다린 뒤 결과 불명으로 끝낸다. 그 사이 취소하면 남은 명령을 끝낸다.
#[test]
fn a_command_that_outlives_its_supervisor_is_waited_for_and_can_be_cancelled() {
    for cancels in [false, true] {
        let (_dir, ctx) = ctx(&Arc::new(Faults::default()));
        let (task, mut exec, handle, command) = running(&ctx);
        let supervisor = exec.supervised[&task.id].run.proc.pid;
        kill(supervisor);
        assert!(eventually(|| start_time(supervisor).is_none()));
        for _ in 0..3 {
            assert!(matches!(exec.poll(&handle), PollOutcome::Active));
        }
        assert!(!gone(command));
        if cancels {
            store_op(&ctx, |s| s.cancel(1, &task.id, 3)).unwrap();
            exec.release_permit(&task.id);
            assert!(eventually(|| {
                exec.maintain();
                folders(&ctx) == 0
            }));
            assert!(gone(command));
        } else {
            kill(command);
            let mut lost = false;
            assert!(eventually(|| {
                let polled = exec.poll(&handle);
                lost =
                    matches!(&polled, PollOutcome::Lost(why) if why.starts_with(RUN_RESULT_LOST));
                !matches!(polled, PollOutcome::Active)
            }));
            assert!(lost);
        }
    }
}

/// 명령이 만드는 파일과, 그 명령을 도는 시작하지 않은 실행.
fn touching(ctx: &RunnerContext, dir: &Path) -> (PathBuf, Task) {
    let made = dir.join_local("made");
    let task = stored_in(
        ctx,
        run_of("tr-touch", sh(&format!("echo x >> '{}'", made.display()))),
    );
    (made, task)
}

/// handle 을 저장하기 전에는 명령을 시작하지 않는다. 저장되면 그 tick 에 시작한다.
#[test]
fn the_command_starts_only_after_its_handle_is_saved() {
    let faults = Arc::new(Faults::default());
    let (dir, ctx) = ctx(&faults);
    let (made, task) = touching(&ctx, dir.path());
    let mut exec = HostExecutor::new(ctx.clone());
    let handle = exec
        .start_supervised(&task, &argv(&task), None)
        .unwrap_or_else(|_| panic!("start"));
    let attempt = dispatch_attempt(&task);
    Faults::arm(&faults.units_before_body, u32::MAX);
    exec.persist_handle(1, &task.id, &handle, Some(&attempt));
    exec.maintain();
    let run = exec.supervised[&task.id].run.clone();
    assert!(!run.dir(&ctx.run_root).unwrap().read_go().unwrap());
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert!(!made.exists());

    Faults::arm(&faults.units_before_body, 0);
    exec.maintain();
    assert!(run.dir(&ctx.run_root).unwrap().read_go().unwrap());
    let stored = ctx.with_store(|mem| read_handle(&*mem, 1, &task.id));
    assert_eq!(
        SupervisedRun::of_record(&stored.unwrap().unwrap()),
        Some(run)
    );
    assert!(eventually(|| !matches!(
        exec.poll(&handle),
        PollOutcome::Active
    )));
    assert_eq!(std::fs::read_to_string(&made).unwrap(), "x\n");
}

/// handle 을 저장할 때 task 가 이미 취소됐거나, 저장하지 못한 채 러너가 끝나면 명령을 시작하지 않고 감독을 끝낸다.
#[test]
fn a_run_that_may_not_start_ends_its_supervisor_without_running_the_command() {
    for cancelled in [true, false] {
        let faults = Arc::new(Faults::default());
        let (dir, ctx) = ctx(&faults);
        let (made, task) = touching(&ctx, dir.path());
        let mut exec = HostExecutor::new(ctx.clone());
        let handle = exec
            .start_supervised(&task, &argv(&task), None)
            .unwrap_or_else(|_| panic!("start"));
        let supervisor = exec.supervised[&task.id].run.proc.pid;
        let attempt = dispatch_attempt(&task);
        if cancelled {
            store_op(&ctx, |s| s.cancel(1, &task.id, 3)).unwrap();
            exec.persist_handle(1, &task.id, &handle, Some(&attempt));
        } else {
            Faults::arm(&faults.units_before_body, u32::MAX);
            exec.persist_handle(1, &task.id, &handle, Some(&attempt));
            exec.settle_unsaved_handles();
            Faults::arm(&faults.units_before_body, 0);
        }
        assert!(
            eventually(|| start_time(supervisor).is_none()),
            "{cancelled}"
        );
        assert!(!made.exists(), "{cancelled}");
        assert!(exec.is_withheld(&task.id));
    }
}

fn argv(task: &Task) -> Vec<String> {
    match &task.command {
        TaskCommand::Run { command, .. } => command.clone(),
        other => panic!("{other:?}"),
    }
}
