//! Exercise real shell dispatch of two runs with a lost completion response.
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::runner::RunnerLoop;
use tasty_agent::{TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::MemoryAccess;
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::event_feed::AgentEvent;
use crate::runner_host::HostExecutor;
use crate::test_runs::{run_of, stored_in};
use crate::{TaskScope, TaskService};

/// Append `word` as one line to `executions-<word>` in the task's working directory with the platform shell.
/// Each run has its own file because two Windows `cmd` processes appending to one file at once fail with a
/// sharing violation.
fn append_line(word: &str) -> serde_json::Value {
    #[cfg(windows)]
    let argv = serde_json::json!(["cmd", "/C", "echo", format!("{word}>>executions-{word}")]);
    #[cfg(not(windows))]
    let argv = serde_json::json!(["sh", "-c", format!("echo {word} >> executions-{word}")]);
    argv
}

#[test]
fn unknown_completion_does_not_execute_either_shell_twice() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default().writing("tasty.task_run.tr-"));
    let memory: Arc<Mutex<dyn MemoryStorage>> =
        Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
    let service = TaskService::new(
        MemoryAccess::inline(memory),
        Arc::new(OnceLock::new()),
        Arc::new(crate::completion::fixture::Resolver::default()),
    );
    let scope = TaskScope::new(service.runner_registry().clone());
    let ctx = service.runner_context(&scope);
    for word in ["first", "second"] {
        let command = serde_json::json!({"kind": "run", "cwd": dir.path(),
            "command": append_line(word)});
        let content = serde_json::json!({"command": command, "output_schema": {"type": "int64"}});
        stored_in(&ctx, run_of(&format!("tr-{word}"), content));
    }
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    let mut reports = super::CompletionReports::default();
    let mut injected = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    for tick in 1..1000 {
        let tasks = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).list_in(1).unwrap());
        if Instant::now() >= deadline {
            // 기한 뒤에는 러너를 전진시키지 않고 저장된 상태를 한 번 더 읽어 판정한다.
            let tasks = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).list_in(1).unwrap());
            assert!(
                tasks
                    .iter()
                    .all(|task| matches!(task.state, TaskState::Succeeded)),
                "fixture did not finish: {tasks:?}"
            );
            break;
        }
        let for_set = ctx.clone();
        runner.tick(
            1,
            tick * 100,
            &tasks,
            move |ws, id, state, now| {
                let id = id.clone();
                for_set.with_memory(move |mem| {
                    TaskStore::new(mem, HOST_OWNER)
                        .set_state(ws, &id, state.clone(), now)
                        .map(|_| ())
                })
            },
            |ws, id, completion, now| {
                if !injected {
                    Faults::arm(&faults.units_after_writing, 1);
                    injected = true;
                    let unknown = reports.report(&ctx, ws, id, completion, now);
                    assert!(
                        unknown.is_err(),
                        "the first completion must keep its unknown response"
                    );
                    unknown
                } else {
                    reports.report(&ctx, ws, id, completion, now)
                }
            },
        );
        if tasks
            .iter()
            .all(|task| matches!(task.state, TaskState::Succeeded))
        {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
    assert!(injected);
    assert_eq!(faults.units_after_writing.load(Ordering::SeqCst), 0);
    let tasks = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).list_in(1).unwrap());
    assert!(
        tasks.iter().all(|t| t.state == TaskState::Succeeded),
        "{tasks:?}"
    );
    for word in ["first", "second"] {
        let marker = dir.path().join_local(format!("executions-{word}"));
        let text = std::fs::read_to_string(marker).unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>(), [word]);
    }
    let events = scope.event_queue().take_pending().0;
    let mut finished = events
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::TaskFinished {
                run_id,
                terminal_id: Some(_),
                ..
            } => Some(run_id),
            _ => None,
        })
        .collect::<Vec<_>>();
    finished.sort();
    assert_eq!(finished, vec!["tr-first", "tr-second"]);
}
