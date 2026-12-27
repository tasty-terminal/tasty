//! App owns bounded workflow workers and publishes what they read of this host.
use crate::runtime::engine::engine_session::EngineId;
use crate::runtime::workflow_query::{HostWorkflows, LocalResult, PendingRead, ReadTicket};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::JoinHandle;
use std::time::Duration;
use tasty_memory::MemoryStorage;

const MAX_RUNNING: usize = 4;
struct Job {
    engine: EngineId,
    request: Option<PendingRead>,
    receiver: mpsc::Receiver<Option<LocalResult>>,
    handle: JoinHandle<()>,
}
impl Job {
    /// 결과가 나왔으면 전하고 참을 돌려준다. `runner` 는 전하는 때의 러너 상태다.
    fn publish(&mut self, runner: (bool, bool)) -> bool {
        if self.request.is_none() {
            return false;
        }
        let result = match self.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Workflow read worker disconnected".into()))
            }
        };
        let request = self.request.take().expect("unconsumed workflow result");
        if let Some(result) = result {
            request.complete(result.map(|host| HostWorkflows { runner, ..host }));
        }
        true
    }
}
pub(crate) struct WorkflowReads {
    jobs: Vec<Job>,
    stopping: Arc<AtomicBool>,
    wake: tasty_terminal::Waker,
    cursor: usize,
}
impl WorkflowReads {
    pub(crate) fn new(wake: tasty_terminal::Waker) -> Self {
        Self {
            jobs: Vec::new(),
            stopping: Arc::new(AtomicBool::new(false)),
            wake,
            cursor: 0,
        }
    }
    fn available(&self, engine: EngineId) -> bool {
        !self.stopping.load(Ordering::Acquire)
            && self.jobs.len() < MAX_RUNNING
            && !self.jobs.iter().any(|job| job.engine == engine)
    }
    fn start(
        &mut self,
        engine: EngineId,
        request: PendingRead,
        memory: tasty_memory::writer::MemoryAccess,
        read_host: impl FnMut(&mut dyn MemoryStorage) -> Result<HostWorkflows, String> + Send + 'static,
    ) {
        if !self.available(engine) {
            request.complete(Err("Workflow read capacity exhausted".into()));
            return;
        }
        let stopping = self.stopping.clone();
        let wake = self.wake.clone();
        let ticket = request.ticket();
        let (sender, receiver) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("workflow-read".into())
            .spawn(move || {
                let result = read(&ticket, &memory, read_host, stopping.as_ref());
                if sender.send(result).is_err() {
                    tracing::debug!("Workflow read owner closed before completion");
                }
                wake();
            }) {
            Ok(handle) => self.jobs.push(Job {
                engine,
                request: Some(request),
                receiver,
                handle,
            }),
            Err(error) => request.complete(Err(error.to_string().into())),
        }
    }
    fn reap(&mut self, runner: (bool, bool)) -> Vec<EngineId> {
        let mut completed = Vec::new();
        let mut i = 0;
        while i < self.jobs.len() {
            if self.jobs[i].publish(runner) {
                completed.push(self.jobs[i].engine);
            }
            // A result can race this first poll. Keep the join receipt until its result is consumed.
            if self.jobs[i].request.is_none() && self.jobs[i].handle.is_finished() {
                let job = self.jobs.swap_remove(i);
                if job.handle.join().is_err() {
                    tracing::warn!("Workflow read worker panicked");
                }
            } else {
                i += 1;
            }
        }
        completed
    }
    pub(crate) fn begin_shutdown(&mut self) {
        self.stopping.store(true, Ordering::Release);
    }
    pub(crate) fn poll_shutdown(&mut self) -> usize {
        self.begin_shutdown();
        self.reap((false, false));
        self.jobs.len()
    }
}
impl Drop for WorkflowReads {
    fn drop(&mut self) {
        let remaining = self.poll_shutdown();
        if remaining != 0 {
            tracing::warn!(remaining, "Workflow reads remain unjoined at App drop");
        }
    }
}

/// 이 호스트의 실행을 writer 요청 하나로 읽는다. 결과는 짧게 나눠 기다리며, 종료하거나 요청이 버려지면
/// 기다림을 그만둔다. 요청은 읽기만 하므로 결과를 버려도 남는 것이 없다. writer 가 멈춰 있어도
/// worker 는 종료 요청을 보고 끝난다.
fn read(
    ticket: &ReadTicket,
    memory: &tasty_memory::writer::MemoryAccess,
    mut read_host: impl FnMut(&mut dyn MemoryStorage) -> Result<HostWorkflows, String> + Send + 'static,
    stopping: &AtomicBool,
) -> Option<LocalResult> {
    let live = || !stopping.load(Ordering::Acquire) && ticket.is_live();
    if !live() {
        return None;
    }
    let request = tasty_memory::writer::MemoryRequest::unit(0, move |mem| Ok(read_host(mem)));
    let mut pending = match memory.submit(request) {
        Ok(pending) => pending,
        Err(error) => return Some(Err(error.to_string().into())),
    };
    let completion = loop {
        if let Some(completion) = pending.wait_timeout(Duration::from_millis(10)) {
            break completion;
        }
        #[cfg(test)]
        ticket.waiting.store(true, Ordering::Release);
        if !live() {
            return None;
        }
    };
    let host = match tasty_memory::writer::settle(completion) {
        Ok(output) => output
            .into_value::<Result<HostWorkflows, String>>()
            .unwrap_or_else(|| Err("unexpected memory output".into())),
        Err(failure) => Err(format!("{failure:?}")),
    };
    // 정의는 파일이라 writer 요청이 끝난 뒤 이 worker 가 읽는다.
    let definitions = tasty_agent::task_def::files::tasks_dir();
    let now_ms = crate::remote::graph_hop::host_workflows::now_ms();
    let host = host.map(|host| {
        host.with_task_defs(definitions.as_deref())
            .with_rows(now_ms)
    });
    live().then_some(host.map_err(Into::into))
}
impl super::App {
    pub(crate) fn poll_workflow_reads(&mut self) {
        let runner = self
            .engines
            .all_sessions()
            .next()
            .map_or((false, false), |session| {
                session.task_scope.host_runner_liveness()
            });
        for engine in self.workflow_reads.reap(runner) {
            if let Some(window) = self.engines.window_of(engine)
                && let Some(view) = self.view.views.get_mut(&window)
            {
                view.mark_dirty();
            }
        }
        let mut sessions: Vec<_> = self.engines.all_sessions().collect();
        if !sessions.is_empty() {
            let offset = self.workflow_reads.cursor % sessions.len();
            sessions.rotate_left(offset);
            self.workflow_reads.cursor = offset + 1;
        }
        for session in sessions {
            if self.workflow_reads.available(session.id)
                && let Some(request) = session
                    .runtime
                    .workflow_reads
                    .take(session.journal_binding.as_ref())
            {
                let cards = self.services.tasks.cards();
                let now_ms = crate::remote::graph_hop::host_workflows::now_ms();
                self.workflow_reads.start(
                    session.id,
                    request,
                    self.services.memory_access().clone(),
                    move |mem| HostWorkflows::read(mem, &cards, now_ms),
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::workflow_query::{HostRef, WorkflowReadQueue, WorkflowScope};
    use std::sync::Mutex;
    use tasty_utils::test_wait::{holds_by, holds_by_every};
    type Store = Arc<Mutex<dyn tasty_memory::MemoryStorage>>;
    fn memory() -> Store {
        Arc::new(Mutex::new(
            tasty_memory::MemoryStore::open_in_memory().unwrap(),
        ))
    }
    /// 저장소 잠금을 잡으면 묶음을 실행하지 못하는 writer. 시험이 잠금을 잡아 writer 를 멈춘다.
    fn queued(
        store: &Store,
    ) -> (
        crate::app::services::HostMemoryWriter,
        tasty_memory::writer::MemoryAccess,
    ) {
        let changes = Arc::new(tasty_memory::writer::ChangeFeed::default());
        let writer = tasty_memory::writer::spawn(
            tasty_memory::writer::WriterStore::shared(store.clone()),
            changes.clone(),
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            Arc::new(|| {}),
        )
        .expect("memory writer");
        let access = tasty_memory::writer::MemoryAccess::writer(writer.handle(), changes);
        (writer, access)
    }
    fn await_busy(waiting: &AtomicBool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        assert!(
            holds_by(deadline, || waiting.load(Ordering::Acquire)),
            "worker never observed the held store lock"
        );
    }
    fn join(owner: &mut WorkflowReads) {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        // poll_shutdown 은 끝난 결과를 게시하고 끝난 worker 를 join 할 뿐 새 작업을 만들지 않는다.
        assert!(
            holds_by(deadline, || owner.poll_shutdown() == 0),
            "Workflow workers did not join"
        );
    }
    #[test]
    fn a_locked_store_leaves_display_polling_free_and_shutdown_joins_without_unlocking_it() {
        let (_, engine) = crate::state::tests::test_state();
        let store = memory();
        let (writer, memory) = queued(&store);
        let held = store.lock().unwrap();
        let queue = WorkflowReadQueue::default();
        let source = queue.source(None);
        let mut query = source.request(true, Vec::new(), WorkflowScope::Rows);
        let mut owner = WorkflowReads::new(Arc::new(|| {}));
        let request = queue.take(None).unwrap();
        let waiting = request.waiting.clone();
        owner.start(engine.id, request, memory.clone(), |_| {
            Ok(HostWorkflows::default())
        });
        await_busy(&waiting);
        assert!(query.poll(source).is_none());
        assert_eq!(owner.jobs.len(), 1);
        join(&mut owner);
        assert!(query.poll(source).unwrap().is_err());
        drop(held);
        drop(writer);
    }
    #[test]
    fn dropping_the_receipt_cancels_a_waiting_read_without_stopping_the_service() {
        let (_, engine) = crate::state::tests::test_state();
        let store = memory();
        let (writer, memory) = queued(&store);
        let held = store.lock().unwrap();
        let queue = WorkflowReadQueue::default();
        let query = queue
            .source(None)
            .request(true, Vec::new(), WorkflowScope::Rows);
        let mut owner = WorkflowReads::new(Arc::new(|| {}));
        let request = queue.take(None).unwrap();
        let waiting = request.waiting.clone();
        owner.start(engine.id, request, memory.clone(), |_| {
            Ok(HostWorkflows::default())
        });
        await_busy(&waiting);
        drop(query);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        // reap 은 끝난 결과 게시와 join 만 하므로 기한 뒤 관측에서도 거둔 뒤 읽는다.
        assert!(holds_by_every(deadline, Duration::ZERO, |last| {
            if last {
                owner.reap((false, false));
            }
            owner.jobs.is_empty() || {
                if !last {
                    owner.reap((false, false));
                }
                false
            }
        }));
        assert!(!owner.stopping.load(Ordering::Acquire));
        drop(held);
        let mut next = queue
            .source(None)
            .request(true, Vec::new(), WorkflowScope::Rows);
        owner.start(engine.id, queue.take(None).unwrap(), memory, |_| {
            Ok(HostWorkflows::default())
        });
        // reap 은 게시·join, next.poll 은 수신 채널 읽기다(대기 요청이 없어 다시 넣지 않는다).
        let mut result = None;
        assert!(holds_by_every(deadline, Duration::ZERO, |_| {
            owner.reap((false, false));
            result = next.poll(queue.source(None));
            result.is_some()
        }));
        assert!(result.unwrap().is_ok());
        join(&mut owner);
        drop(writer);
    }
    #[test]
    fn admission_never_spawns_more_than_four_workers() {
        let store = memory();
        let (writer, memory) = queued(&store);
        let held = store.lock().unwrap();
        let mut owner = WorkflowReads::new(Arc::new(|| {}));
        let queue = WorkflowReadQueue::default();
        let mut queries = Vec::new();
        for _ in 0..MAX_RUNNING + 1 {
            let (_, engine) = crate::state::tests::test_state();
            queries.push(
                queue
                    .source(None)
                    .request(true, Vec::new(), WorkflowScope::Rows),
            );
            owner.start(engine.id, queue.take(None).unwrap(), memory.clone(), |_| {
                Ok(HostWorkflows::default())
            });
        }
        assert_eq!(owner.jobs.len(), MAX_RUNNING);
        assert!(
            queries
                .last_mut()
                .unwrap()
                .poll(queue.source(None))
                .unwrap()
                .is_err()
        );
        join(&mut owner);
        drop(held);
        drop(writer);
    }
    /// 러너 상태는 읽은 때가 아니라 답을 전하는 때의 것이다.
    #[test]
    fn the_answer_carries_the_runner_state_at_delivery() {
        let (_, engine) = crate::state::tests::test_state();
        let queue = WorkflowReadQueue::default();
        let mut owner = WorkflowReads::new(Arc::new(|| {}));
        let mut query = queue
            .source(None)
            .request(true, Vec::new(), WorkflowScope::Rows);
        owner.start(
            engine.id,
            queue.take(None).unwrap(),
            tasty_memory::writer::MemoryAccess::inline(memory()),
            |_| Ok(HostWorkflows::default()),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        assert!(holds_by(deadline, || owner.jobs[0].handle.is_finished()));
        assert_eq!(owner.reap((true, false)), [engine.id]);
        let hosts = query.poll(queue.source(None)).unwrap().unwrap();
        assert_eq!(hosts[0].0, HostRef::Local);
        assert_eq!(hosts[0].1.runner, (true, false));
        assert!(owner.jobs.is_empty());
        join(&mut owner);
    }
}
