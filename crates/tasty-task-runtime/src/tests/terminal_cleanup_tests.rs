//! A delayed unrelated continuation must not consume a cancellation's cleanup obligation.
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
#[cfg(target_os = "linux")]
use tasty_utils::local_path::LocalPathExt as _;

use tasty_agent::{AgentError, Task, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::{MemoryAccess, MemoryRequest, MemoryWriter, WriterStore, settle};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, Scope};

use crate::event_feed::AgentEvent;
use crate::pool::fixture as pool_fixture;
use crate::runner_host::handle_key;
#[cfg(target_os = "linux")]
use crate::test_runs::read;
use crate::test_runs::{custom, run_of, started, stored};
use crate::{TaskEffects, TaskScope, TaskService};

const WAIT: Duration = Duration::from_secs(3);
const RUN: &str = "tr-run";
const OTHER: &str = "tr-other";
const UNRELATED: &str = "tr-unrelated";
struct Fixture {
    writer: Option<MemoryWriter<WriterStore>>,
    memory: Arc<Mutex<dyn MemoryStorage>>,
    faults: Arc<Faults>,
    service: TaskService,
    scope: TaskScope,
    /// 풀 정의를 둔 폴더.
    _pool_defs: tempfile::TempDir,
}

impl Fixture {
    fn new(queued: bool) -> Self {
        let faults = Arc::new(Faults::default().writing("tasty.task_run.tr-"));
        let memory: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
        let changes = Arc::new(tasty_memory::writer::ChangeFeed::default());
        let writer = queued.then(|| {
            tasty_memory::writer::spawn(
                WriterStore::shared(memory.clone()),
                changes.clone(),
                tasty_utils::batch_writer::Limits::default(),
                Arc::new(tasty_utils::batch_writer::SystemClock),
                Arc::new(|| {}),
            )
            .unwrap()
        });
        let access = writer.as_ref().map_or_else(
            || MemoryAccess::inline(memory.clone()),
            |writer| MemoryAccess::writer(writer.handle(), changes),
        );
        let service = TaskService::new(
            access,
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        );
        let scope = TaskScope::new(service.runner_registry().clone());
        // 도는 실행 하나와 실행이 아닌 요청 하나가 두 풀에서 요소를 하나씩 쥔다.
        let pool_defs = tempfile::tempdir().unwrap();
        for pool in ["owned", "dirs"] {
            pool_fixture::define_slots(service.pools(), pool_defs.path(), pool, 3);
        }
        {
            let mut mem = memory.lock().unwrap();
            for (id, barrier) in [(RUN, "owned"), (OTHER, "other")] {
                started(&mut *mem, run_of(id, custom("system.ping")));
                mem.put(
                    HOST_OWNER,
                    &Scope::Global,
                    &handle_key(id),
                    &crate::runner_host::store_keys::with_workspace(
                        &MemoryValue::Json(serde_json::json!({
                            "kind":"barrier_poll","data":{"name":barrier}
                        })),
                        1,
                    ),
                    &Default::default(),
                )
                .unwrap();
            }
            for pool in ["owned", "dirs"] {
                pool_fixture::task_takes(service.pools(), pool, 1, RUN);
            }
            for (connection, pool) in [(1, "owned"), (2, "dirs")] {
                pool_fixture::outsider_takes(service.pools(), pool, connection)
                    .expect("an element for the request that is not a task");
            }
        }
        Self {
            writer,
            memory,
            faults,
            service,
            scope,
            _pool_defs: pool_defs,
        }
    }

    fn effects(&self, request: MemoryRequest) -> Option<TaskEffects> {
        let mut ticket = self.service.memory_access().submit(request).unwrap();
        let completion = settle(ticket.wait_timeout(WAIT).expect("owned writer receipt"));
        completion.ok().map(|out| {
            let (result, effects) = out
                .into_value::<(Result<Task, AgentError>, TaskEffects)>()
                .unwrap();
            result.unwrap();
            effects
        })
    }

    fn pending(&self) -> usize {
        tasty_agent::task::terminal::pending(&*self.memory.lock().unwrap(), 1)
            .unwrap()
            .len()
    }

    fn wait_for(&self, mut check: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + WAIT;
        // reap_detached 는 끝난 ticket 만 거둔다. 마지막 읽기 앞에서도 그대로 돈다.
        tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(2), |_| {
            self.service.memory_access().reap_detached();
            check()
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(writer) = &mut self.writer {
            writer.begin_shutdown();
            let until = Instant::now() + WAIT;
            // poll 은 끝난 worker 를 join 하기만 한다(종료는 앞에서 시작했다). 마지막 읽기로 쓴다.
            assert!(
                tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(2), |_| writer
                    .poll_shutdown()
                    == 0),
                "owned writer did not join"
            );
        }
    }
}

fn apply_delayed_continuations(f: &Fixture, stolen: bool, unknown: bool) {
    assert!(!f.service.runner_registry().has_live_runner(1));
    f.service.with_memory(|mem| {
        stored(mem, run_of(UNRELATED, custom("system.ping")));
    });
    // Commit A and B before applying either continuation, as the actual queued IPC path can do.
    let scope = f.scope.clone();
    let earlier = f
        .effects(f.service.unit_request(0, move |tx| {
            tx.task_set_state(&scope, &UNRELATED.into(), TaskState::Running, 2)
        }))
        .unwrap();
    let scope = f.scope.clone();
    let (request, recovery) = f
        .service
        .unit_request_with_recovery(0, move |tx| tx.task_cancel(&scope, &RUN.into(), 3));
    if unknown {
        Faults::arm(&f.faults.units_after_writing, 1);
    }
    let cancel = f.effects(request);
    assert_eq!(
        cancel.is_none(),
        unknown,
        "Unknown response must stay unknown"
    );
    assert_eq!(f.pending(), 1, "committed before continuations");
    if stolen {
        earlier.apply();
        assert!(
            f.wait_for(|| f.pending() == 0),
            "A must ack B's notices first"
        );
    }
    if let Some(cancel) = cancel {
        cancel.apply();
    } else {
        recovery.schedule(f.service.memory_access());
    }
    recovery.schedule(f.service.memory_access());
}

fn cleanup_after_delayed_continuations(queued: bool, stolen: bool, unknown: bool) {
    let f = Fixture::new(queued);
    apply_delayed_continuations(&f, stolen, unknown);
    let cleared = f.wait_for(|| {
        let mem = f.memory.lock().unwrap();
        mem.get(&Scope::Global, &handle_key(RUN)).unwrap().is_none()
    });
    assert!(
        cleared,
        "cleanup lost: queued={queued}, earlier_recovery={stolen}, unknown={unknown}"
    );
    assert!(f.wait_for(|| f.pending() == 0));
    // 요소는 저장소 본문이 끝난 뒤에 돌려준다. handle 이 지워진 직후에는 아직일 수 있다.
    assert!(f.wait_for(|| {
        ["owned", "dirs"]
            .iter()
            .all(|pool| pool_fixture::holders(f.service.pools(), pool) == ["other"])
    }));
    let mem = f.memory.lock().unwrap();
    assert!(
        mem.get(&Scope::Global, &handle_key(OTHER))
            .unwrap()
            .is_some()
    );
    for pool in ["owned", "dirs"] {
        assert_eq!(
            pool_fixture::holders(f.service.pools(), pool),
            ["other"],
            "only task-owned holdings of pool {pool} may be returned"
        );
    }
    let ended = TaskStore::read_record(&*mem, 1, &RUN.into());
    assert!(ended.unwrap().unwrap().0.state.is_terminal());
    drop(mem);
    let events = f.scope.event_queue().take_pending().0;
    let finished: Vec<_> = events
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::TaskFinished {
                run_id,
                terminal_id,
                ..
            } => Some((run_id, terminal_id.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(finished, [(RUN.to_string(), true)]);
}

#[test]
fn inline_cleanup_is_independent_of_terminal_notice_consumption() {
    for stolen in [false, true] {
        for unknown in [false, true] {
            cleanup_after_delayed_continuations(false, stolen, unknown);
        }
    }
}

#[test]
fn queued_cleanup_is_independent_of_terminal_notice_consumption() {
    for stolen in [false, true] {
        for unknown in [false, true] {
            cleanup_after_delayed_continuations(true, stolen, unknown);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn queued_cancel_after_an_earlier_ack_reaps_its_owned_shell_once() {
    use std::os::unix::process::CommandExt;
    struct Owned(std::process::Child);
    impl Drop for Owned {
        fn drop(&mut self) {
            if self.0.try_wait().unwrap().is_none() {
                self.0.kill().unwrap();
                self.0.wait().unwrap();
            }
        }
    }
    let f = Fixture::new(true);
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join_local("executions");
    let home = dir.path().join_local("home");
    let argv = ["-c", "printf 'once\\n' >> \"$1\"; exec sleep 60", "owned"];
    let mut command = std::process::Command::new("sh");
    command
        .args(argv)
        .arg(&marker)
        .env("TASTY_HOME", &home)
        .process_group(0);
    let mut child = Owned(command.spawn().unwrap());
    let pid = child.0.id();
    let started_at = tasty_agent::platform::process_start::start_time(pid).unwrap();
    // The shell writes the marker before exec, and the environment of the new program is filled in
    // after its executable changes. Wait until the final process shows the value.
    let expected = format!("TASTY_HOME={}", home.display());
    assert!(f.wait_for(|| {
        marker.exists()
            && std::fs::read_link(format!("/proc/{pid}/exe"))
                .is_ok_and(|exe| exe.file_name() == Some(std::ffi::OsStr::new("sleep")))
            && std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|environment| {
                environment
                    .split(|b| *b == 0)
                    .any(|entry| entry == expected.as_bytes())
            })
    }));
    {
        let mut mem = f.memory.lock().unwrap();
        let mut task = read(&mut *mem, RUN);
        task.command = tasty_agent::TaskCommand::Run {
            command: std::iter::once("sh".into())
                .chain(argv.map(String::from))
                .chain([marker.to_string_lossy().into_owned()])
                .collect(),
            cwd: None,
        };
        TaskStore::new(&mut *mem, HOST_OWNER).put(&task).unwrap();
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &handle_key(RUN),
            &crate::runner_host::store_keys::with_workspace(
                &MemoryValue::Json(serde_json::json!({
                    "kind":"shell_process","data":{"pid":pid},"started_at":started_at
                })),
                1,
            ),
            &Default::default(),
        )
        .unwrap();
    }
    apply_delayed_continuations(&f, true, false);
    assert!(f.wait_for(|| child.0.try_wait().unwrap().is_some()));
    assert!(f.wait_for(|| {
        let mem = f.memory.lock().unwrap();
        mem.get(&Scope::Global, &handle_key(RUN)).unwrap().is_none()
    }));
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "once\n");
    assert!(f.wait_for(|| pool_fixture::holders(f.service.pools(), "owned") == ["other"]));
    if let Some(path) = std::env::var_os("TASTY_TASK_CLEANUP_EVIDENCE_DIR") {
        std::fs::write(
            std::path::Path::new(&path).join_local("owned-shell.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "pid":pid,"started_at":started_at,"TASTY_HOME":home,
                "owned_environment_confirmed":true,"process_reaped":true,
                "process_absent":true,"execution_count":1,"handle_removed":true,
                "foreign_holder_preserved":true,"app_process_spawned":false
            }))
            .unwrap(),
        )
        .unwrap();
    }
}
