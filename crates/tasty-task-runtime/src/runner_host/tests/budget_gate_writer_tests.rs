//! 예산 게이트가 writer 본문 안에서 예산·측정값을 읽는지, 저장하지 못한 반환을 다시 하는지 본다.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, mpsc};

use tasty_agent::budget::{self, Budget, EntryState, LedgerStore};
use tasty_agent::runner::TaskExecutor;
use tasty_agent::task::TaskCreateOpts;
use tasty_agent::{OnFailure, Task, TaskCommand, TaskStore};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::tests::fresh_ctx;
use super::{HostExecutor, RunnerContext};

const GI: u32 = 1024;

fn mem_budget(gib: u32) -> Budget {
    Budget {
        cpu_millis: None,
        memory_mib: Some(gib * GI),
    }
}

fn create(mem: &mut dyn MemoryStorage, memory: &str) -> Task {
    let seq = AtomicU64::new(0);
    TaskStore::new(mem, HOST_OWNER, &seq)
        .create(TaskCreateOpts {
            workspace_id: 1,
            name: "build".into(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
            depends_on: vec![],
            on_failure: OnFailure::Abort,
            metadata: serde_json::json!({"resources": {"memory": memory}}),
            now_ms: 1,
            created_by_surface: None,
        })
        .unwrap()
}

fn states(mem: &mut dyn MemoryStorage) -> Vec<EntryState> {
    LedgerStore::new(mem, HOST_OWNER)
        .load()
        .unwrap()
        .entries
        .into_iter()
        .map(|e| e.state)
        .collect()
}

/// 잴 때마다 신호를 보내는 측정기. 받는 쪽이 사라져도 측정은 계속한다.
struct SignalOnRead(Mutex<mpsc::Sender<()>>);

impl crate::budget::MemoryProbe for SignalOnRead {
    fn read(&self) -> budget::PressureReading {
        if let Err(mpsc::SendError(())) = self.0.lock().unwrap().send(()) {
            // 시험이 신호를 기다리지 않게 된 뒤(받는 쪽이 사라진 뒤)의 측정이다. 신호 없이 잰다.
            return budget::PressureReading::Unmeasured;
        }
        budget::PressureReading::Unmeasured
    }
}

#[test]
fn the_gate_judges_with_the_budget_set_while_it_waited_for_the_writer() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(32));
    let (read_tx, read_rx) = mpsc::channel();
    ctx.budget
        .set_probe(Arc::new(SignalOnRead(Mutex::new(read_tx))));
    let task = ctx.with_store(|mem| create(mem, "8Gi"));
    let (locked_tx, locked_rx) = mpsc::channel();
    let holder = {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            ctx.with_store(|_| {
                locked_tx.send(()).unwrap();
                // 게이트가 writer 밖에서 값을 잡는다면 여기서 측정 신호가 온다. writer 안에서
                // 잡으면 이 writer 가 끝날 때까지 재지 않으므로 기한이 지난다.
                assert_eq!(
                    read_rx.recv_timeout(std::time::Duration::from_secs(2)),
                    Err(mpsc::RecvTimeoutError::Timeout),
                    "the gate measured memory before it got the writer"
                );
                ctx.budget.set_budget(mem_budget(4));
            });
        })
    };
    locked_rx.recv().unwrap();
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(
        exec.try_acquire_budget(&task),
        Ok(false),
        "judged with the budget lowered before the writer ran"
    );
    holder.join().unwrap();
    ctx.with_store(|mem| assert_eq!(states(mem), vec![EntryState::Waiting]));
}

/// 고장을 넣을 수 있는 저장소 위의 runner 문맥.
fn faulty_ctx(faults: &Arc<Faults>) -> RunnerContext {
    let store = FaultyStore::new(faults.clone());
    let (_td, base) = fresh_ctx();
    RunnerContext {
        memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(store))),
        ..base
    }
}

#[test]
fn a_release_that_was_not_saved_is_retried_on_the_next_tick() {
    let faults = Arc::new(Faults::default().reading(budget::STATE_KEY));
    let ctx = faulty_ctx(&faults);
    ctx.budget.set_budget(mem_budget(8));
    let task = ctx.with_store(|mem| create(mem, "1Gi"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    // 반환 본문이 장부를 읽지 못하게 해 반환이 저장되지 않게 한다.
    Faults::arm(&faults.key_reads, 1);
    exec.release_budget(&task.id, false);
    ctx.with_store(|mem| assert_eq!(states(mem), vec![EntryState::Granted]));
    assert!(exec.held_budget.contains_key(&task.id), "kept for a retry");
    exec.maintain();
    ctx.with_store(|mem| assert!(states(mem).is_empty(), "released next tick"));
    assert!(exec.held_budget.is_empty());
}

#[test]
fn the_runner_tick_returns_the_granted_share_of_a_task_that_ended() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let task = ctx.with_store(|mem| create(mem, "1Gi"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert_eq!(states(mem), vec![EntryState::Granted]));
    ctx.with_store(|mem| {
        let seq = AtomicU64::new(0);
        TaskStore::new(mem, HOST_OWNER, &seq)
            .cancel(1, &task.id, 2)
            .unwrap();
    });
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert!(states(mem).is_empty()));
}

#[test]
fn a_cancelled_run_keeps_its_share_until_its_end_is_confirmed() {
    let (_td, ctx) = fresh_ctx();
    ctx.budget.set_budget(mem_budget(8));
    let task = ctx.with_store(|mem| create(mem, "1Gi"));
    let mut exec = HostExecutor::new(ctx.clone());
    assert_eq!(exec.try_acquire_budget(&task), Ok(true));
    let handle = serde_json::json!({"kind": "shell_process", "data": {"pid": std::process::id()}});
    ctx.with_store(|mem| {
        mem.put(
            HOST_OWNER,
            &tasty_memory::Scope::Global,
            &super::handle_key(&task.id),
            &crate::runner_host::store_keys::with_workspace(
                &tasty_memory::MemoryValue::Json(handle),
                1,
            ),
            &Default::default(),
        )
        .unwrap();
        let seq = AtomicU64::new(0);
        TaskStore::new(mem, HOST_OWNER, &seq)
            .cancel(1, &task.id, 2)
            .unwrap();
    });
    // 취소는 저장됐지만 Run 이 끝난 것은 확인하지 못했다. 이 runner 가 쥔 몫도, 다른 runner 가
    // 남긴 handle 의 몫도 tick 정리가 먼저 반환하지 않는다.
    crate::budget::prune_waiting(&ctx, 1, exec.owned_runs());
    ctx.with_store(|mem| assert_eq!(states(mem), vec![EntryState::Granted]));
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert_eq!(states(mem), vec![EntryState::Granted]));
    // 종료를 확인해 handle 을 지운 뒤에는 남은 몫을 반환한다.
    ctx.with_store(|mem| {
        mem.delete(
            HOST_OWNER,
            &tasty_memory::Scope::Global,
            &super::handle_key(&task.id),
            None,
        )
        .unwrap();
    });
    crate::budget::prune_waiting(&ctx, 1, Default::default());
    ctx.with_store(|mem| assert!(states(mem).is_empty()));
}
