//! Actual queued reads retain their delivery identity beyond confirmed acknowledgement.
use super::*;
use crate::test_runs::{custom, run_of, started, stored};
use crate::{TaskScope, TaskService};
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tasty_agent::task::Completion;
use tasty_agent::{Task, TaskResult, TaskState, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::{MemoryWriter, WriterStore, settle};

const WAIT: Duration = Duration::from_secs(3);
struct Fixture {
    writer: MemoryWriter<WriterStore>,
    memory: Arc<Mutex<dyn MemoryStorage>>,
    faults: Arc<Faults>,
    service: TaskService,
    scope: TaskScope,
}
impl Fixture {
    fn new() -> Self {
        let faults = Arc::new(Faults::default().writing(terminal::PREFIX));
        let memory: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
        let changes = Arc::new(tasty_memory::writer::ChangeFeed::default());
        let writer = tasty_memory::writer::spawn(
            WriterStore::shared(memory.clone()),
            changes.clone(),
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            Arc::new(|| {}),
        )
        .unwrap();
        let service = TaskService::new(
            MemoryAccess::writer(writer.handle(), changes),
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        );
        let scope = TaskScope::new(service.runner_registry().clone());
        Self {
            writer,
            memory,
            faults,
            service,
            scope,
        }
    }
    fn read(&self) -> Confirmed {
        self.read_result().unwrap()
    }
    fn read_result(&self) -> tasty_agent::Result<Confirmed> {
        let target = Target {
            hub: self.scope.waker_hub().clone(),
            workspace: 1,
            settle: None,
        };
        let mut ticket = self
            .service
            .memory_access()
            .submit(MemoryRequest::read(0, move |mem| {
                Ok(load(mem, vec![target.clone()]))
            }))
            .unwrap();
        settle(ticket.wait_timeout(WAIT).unwrap())
            .unwrap()
            .into_value::<tasty_agent::Result<Confirmed>>()
            .unwrap()
    }
    fn drain(&self) {
        let until = Instant::now() + WAIT;
        // reap_detached 는 끝난 ticket 만 거둔다. 마지막 읽기 앞에서도 그대로 돈다.
        assert!(
            tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(1), |_| {
                let access = self.service.memory_access();
                access.reap_detached();
                access.detached_len() == 0
            }),
            "owned acknowledgement did not settle"
        );
    }
    fn pending(&self) -> usize {
        terminal::pending(&*self.memory.lock().unwrap(), 1)
            .unwrap()
            .len()
    }
    fn events(&self) -> usize {
        self.scope
            .event_queue()
            .take_pending()
            .0
            .into_iter()
            .filter(|e| matches!(e, crate::event_feed::AgentEvent::TaskFinished { .. }))
            .count()
    }
    fn seed(&self) {
        let mut mem = self.memory.lock().unwrap();
        let task = started(&mut *mem, run_of("tr-p", custom("system.ping")));
        TaskStore::new(&mut *mem, HOST_OWNER)
            .set_state(1, &task.id, TaskState::Succeeded, 1200)
            .unwrap();
        assert_eq!(terminal::pending(&*mem, 1).unwrap().len(), 1);
    }
    fn retained(&self) -> usize {
        self.scope.waker_hub().retained_delivery_count()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.writer.begin_shutdown();
        let until = Instant::now() + WAIT;
        // poll 은 끝난 worker 를 join 하기만 한다. 마지막 읽기로 쓴다.
        assert!(tasty_utils::test_wait::holds_by_every(
            until,
            Duration::from_millis(1),
            |_| self.writer.poll_shutdown() == 0
        ));
    }
}

#[test]
fn two_queued_read_outputs_share_claim_after_confirmed_ack() {
    let f = Fixture::new();
    f.seed();
    let earlier = f.read();
    let delayed = f.read();
    deliver(earlier, f.service.memory_access());
    f.drain();
    assert_eq!(f.pending(), 0);
    assert_eq!(f.events(), 1);
    // Ack confirmation must free the registry even while the delayed output lives.
    assert_eq!(f.retained(), 0);
    deliver(delayed, f.service.memory_access());
    f.drain();
    assert_eq!(
        f.events(),
        0,
        "old read must retain its already-delivered claim"
    );
    assert_eq!(f.retained(), 0);
}

#[test]
fn a_confirmed_ack_does_not_retain_history() {
    let f = Fixture::new();
    for n in 0..64 {
        let run = run_of(&format!("tr-{n}"), custom("system.ping"));
        let run = started(&mut *f.memory.lock().unwrap(), run).id;
        let result = TaskResult {
            exit_code: Some(0),
            output: None,
            error: None,
        };
        let completed = Completion::succeeded(None, result);
        f.service
            .task_complete(&f.scope, &run, completed, 1200)
            .unwrap();
        f.drain();
        assert_eq!(f.pending(), 0);
        assert_eq!(f.events(), 1);
    }
    assert_eq!(
        f.retained(),
        0,
        "acknowledged UUID history must be released"
    );
}

#[test]
fn failed_and_unknown_ack_keep_claim_until_ordered_confirmation() {
    for after_commit in [false, true] {
        let f = Fixture::new();
        f.seed();
        let earlier = f.read();
        let original = earlier.deliveries[0].notice.clone();
        let delayed = f.read();
        let fault = if after_commit {
            &f.faults.units_after_writing
        } else {
            &f.faults.units_before_body
        };
        Faults::arm(fault, 1);
        deliver(earlier, f.service.memory_access());
        f.drain();
        assert_eq!(fault.load(Ordering::SeqCst), 0);
        assert_eq!(f.events(), 1);
        assert_eq!(f.pending(), usize::from(!after_commit));
        assert_eq!(f.retained(), 1, "unconfirmed ack must retain claim");
        // A malformed pending row must not be interpreted as confirmed absence.
        let key = format!("{}{}", terminal::PREFIX, original.id);
        {
            let mut mem = f.memory.lock().unwrap();
            let mut unknown = original.clone();
            unknown.schema = 999;
            mem.put(
                HOST_OWNER,
                &tasty_memory::Scope::Global,
                &key,
                &tasty_memory::MemoryValue::Json(serde_json::to_value(unknown).unwrap()),
                &Default::default(),
            )
            .unwrap();
        }
        assert!(f.read_result().is_err());
        assert_eq!(f.retained(), 1);
        {
            let mut mem = f.memory.lock().unwrap();
            if after_commit {
                mem.delete(HOST_OWNER, &tasty_memory::Scope::Global, &key, None)
                    .unwrap();
            } else {
                mem.put(
                    HOST_OWNER,
                    &tasty_memory::Scope::Global,
                    &key,
                    &tasty_memory::MemoryValue::Json(serde_json::to_value(original).unwrap()),
                    &Default::default(),
                )
                .unwrap();
            }
        }
        // A strong read confirms absence after an unanswered committed ack, or shares the
        // pending identity before an idempotent ack. Neither may publish another event.
        let retry = f.read();
        deliver(retry, f.service.memory_access());
        f.drain();
        assert_eq!(f.pending(), 0);
        assert_eq!(f.retained(), 0);
        deliver(delayed, f.service.memory_access());
        f.drain();
        assert_eq!(f.events(), 0);
        assert_eq!(f.retained(), 0);
    }
}

#[test]
fn cached_settlement_cannot_remove_a_retried_running_attempt() {
    use crate::TaskEffects;
    use crate::runner_host::handle_key;
    use tasty_memory::{MemoryValue, Scope};
    const RUN: &str = "tr-p";
    let f = Fixture::new();
    // 실행과 실행이 아닌 요청이 요소를 하나씩 쥐는 풀.
    let pool_defs = tempfile::tempdir().unwrap();
    let pools = f.service.pools();
    crate::pool::fixture::define_slots(pools, pool_defs.path(), "owned", 2);
    f.service.with_memory(|mem| {
        let run = run_of(RUN, custom("system.ping"));
        stored(mem, crate::pool::fixture::wants(run, "owned", "owned"));
    });
    let start = |now| {
        f.service
            .task_set_state(&f.scope, &RUN.into(), TaskState::Running, now)
            .unwrap()
    };
    let old = start(2);
    let old_id = old.attempt.map(|a| a.id);
    let record = |attempt: Option<&str>| {
        let mut value = serde_json::json!({"kind":"barrier_poll","data":{"name":"owned"}});
        if let Some(id) = attempt {
            value["attempt_id"] = id.into();
        }
        value
    };
    let install = |attempt: Option<&str>| {
        f.memory
            .lock()
            .unwrap()
            .put(
                HOST_OWNER,
                &Scope::Global,
                &handle_key(RUN),
                &crate::runner_host::store_keys::with_workspace(
                    &MemoryValue::Json(record(attempt)),
                    1,
                ),
                &Default::default(),
            )
            .unwrap();
    };
    install(old_id.as_deref());
    crate::pool::fixture::task_takes(pools, "owned", 1, RUN);
    crate::pool::fixture::outsider_takes(pools, "owned", 1)
        .expect("an element for the request that is not a task");
    let scope = f.scope.clone();
    let mut ticket = f
        .service
        .memory_access()
        .submit(
            f.service
                .unit_request(0, move |tx| tx.task_cancel(&scope, &RUN.into(), 3)),
        )
        .unwrap();
    let (result, _effects) = settle(ticket.wait_timeout(WAIT).unwrap())
        .unwrap()
        .into_value::<(tasty_agent::Result<Task>, TaskEffects)>()
        .unwrap();
    result.unwrap();
    let read = || {
        let target = Target {
            hub: f.scope.waker_hub().clone(),
            workspace: 1,
            settle: Some(f.service.runner_context(&f.scope)),
        };
        let mut ticket = f
            .service
            .memory_access()
            .submit(MemoryRequest::read(0, move |mem| {
                Ok(load(mem, vec![target.clone()]))
            }))
            .unwrap();
        settle(ticket.wait_timeout(WAIT).unwrap())
            .unwrap()
            .into_value::<tasty_agent::Result<Confirmed>>()
            .unwrap()
            .unwrap()
    };
    let independent = read();
    let delayed = read();
    deliver(independent, f.service.memory_access());
    let until = Instant::now() + WAIT;
    // reap_detached 는 끝난 ticket 만 거둔다. 마지막 읽기 앞에서도 그대로 돈다.
    assert!(tasty_utils::test_wait::holds_by_every(
        until,
        Duration::from_millis(1),
        |_| {
            f.service.memory_access().reap_detached();
            f.memory
                .lock()
                .unwrap()
                .get(&Scope::Global, &handle_key(RUN))
                .unwrap()
                .is_none()
        }
    ));
    f.drain();
    assert_eq!(f.events(), 1);
    f.service.task_retry(&f.scope, &RUN.into(), 4).unwrap();
    let new = start(5);
    let new_id = new.attempt.map(|a| a.id);
    assert_ne!(old_id, new_id);
    install(new_id.as_deref());
    // 취소한 회차의 요소는 handle 을 지운 뒤에 반납된다. 러너처럼 그 정리가 끝난 뒤에 새 회차가 다시 받는다.
    assert_eq!(
        crate::pool::fixture::holders_after_cleanup(pools, "owned", 1, RUN),
        ["other"]
    );
    crate::pool::fixture::task_takes(pools, "owned", 1, RUN);
    deliver(delayed, f.service.memory_access());
    f.drain();
    // The worker has its own bounded lifetime. Observe the same two-second interval as the
    // counterexample, checking continuously rather than ending before it can run.
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        let mem = f.memory.lock().unwrap();
        let entry = mem
            .get(&Scope::Global, &handle_key(RUN))
            .unwrap()
            .expect("cached old settlement deleted the new running handle");
        assert_eq!(
            entry.value,
            crate::runner_host::store_keys::with_workspace(
                &MemoryValue::Json(record(new_id.as_deref())),
                1
            )
        );
        drop(mem);
        let mut holders = crate::pool::fixture::holders(pools, "owned");
        holders.sort();
        assert_eq!(holders, ["other", RUN]);
        tasty_utils::time::sleep(Duration::from_millis(2));
    }
    let current = crate::test_runs::read(&mut *f.memory.lock().unwrap(), RUN);
    assert_eq!(current.state, TaskState::Running);
    assert_eq!(current.attempt.map(|a| a.id), new_id);
    assert_eq!(f.events(), 0);
}
