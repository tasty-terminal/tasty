//! Bounded read requests and receipts. No store, worker or mutable engine escapes to a View.
#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod summary;

use super::journaling::journal_product::EngineBinding;
pub(crate) use crate::remote::graph_hop::host_workflows::{HostWorkflows, TaskDefs, def_key};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Weak, mpsc};
pub(crate) use tasty_ipc::graph_hop::WorkflowScope;

const MAX_QUEUED: usize = 16;

/// 읽을 호스트.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HostRef {
    /// 이 호스트.
    Local,
    /// 이 mirror workspace 가 보여 주는 원격 호스트.
    Mirror(u32),
}

/// 읽은 호스트마다 하나. 같은 원격 호스트를 여러 mirror 가 보여 주면 실행은 먼저 읽은 쪽에만 남는다.
pub(crate) type Snapshot = Vec<(HostRef, HostWorkflows)>;

#[derive(Debug)]
pub(crate) enum ReadError {
    Retired,
    Remote(tasty_ipc::graph_hop::Gap),
    Failed(String),
}
impl ReadError {
    /// 마지막으로 읽은 화면을 지울 실패인가. 일시적인 실패에는 화면을 남긴다.
    pub(crate) fn clears_last_result(&self) -> bool {
        match self {
            Self::Retired => true,
            Self::Remote(reason) => !is_transient(*reason),
            Self::Failed(_) => false,
        }
    }
}
/// 연결과 대상은 그대로이고 이번 조회만 답을 받지 못한 원격 실패. 끊김·거절·미지원·사라짐은 다음 조회도
/// 같은 대상을 읽지 못하므로 들지 않는다.
pub(crate) fn is_transient(reason: tasty_ipc::graph_hop::Gap) -> bool {
    use tasty_ipc::graph_hop::Gap;
    matches!(reason, Gap::Timeout | Gap::Pending)
}
impl From<String> for ReadError {
    fn from(value: String) -> Self {
        Self::Failed(value)
    }
}
impl From<&str> for ReadError {
    fn from(value: &str) -> Self {
        Self::Failed(value.into())
    }
}
impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Retired => f.write_str("Workflow query target retired"),
            Self::Remote(reason) => write!(f, "remote workflow unavailable: {reason:?}"),
            Self::Failed(error) => f.write_str(error),
        }
    }
}
pub(crate) type ReadResult = Result<Snapshot, ReadError>;
/// 이 호스트를 읽은 답.
pub(crate) type LocalResult = Result<HostWorkflows, ReadError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindingKey(Option<(String, String, u64, u64)>);
impl BindingKey {
    pub(crate) fn capture(binding: Option<&EngineBinding>) -> Self {
        Self(binding.map(|b| {
            (
                b.journal_id.clone(),
                b.stream.clone(),
                b.incarnation,
                b.runtime_epoch,
            )
        }))
    }
}

#[derive(Default)]
pub(crate) struct WorkflowReadQueue {
    identity: Arc<()>,
    pending: RefCell<VecDeque<PendingRead>>,
}
impl WorkflowReadQueue {
    pub(crate) fn source<'a>(&'a self, binding: Option<&'a EngineBinding>) -> WorkflowSource<'a> {
        WorkflowSource {
            queue: self,
            binding,
        }
    }
    fn enqueue(&self, request: PendingRead) -> Option<PendingRead> {
        let mut pending = self.pending.borrow_mut();
        pending.retain(PendingRead::is_live);
        if pending.len() == MAX_QUEUED {
            Some(request)
        } else {
            pending.push_back(request);
            None
        }
    }
    pub(crate) fn take(&self, binding: Option<&EngineBinding>) -> Option<PendingRead> {
        let mut pending = self.pending.borrow_mut();
        while let Some(request) = pending.pop_front() {
            if request.is_live() && request.binding == BindingKey::capture(binding) {
                return Some(request);
            }
        }
        None
    }
    pub(crate) fn clear(&self) {
        self.pending.borrow_mut().clear();
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkflowSource<'a> {
    queue: &'a WorkflowReadQueue,
    binding: Option<&'a EngineBinding>,
}
impl WorkflowSource<'_> {
    pub(crate) fn matches(&self, query: &WorkflowQuery) -> bool {
        query.source.ptr_eq(&Arc::downgrade(&self.queue.identity))
            && query.binding == BindingKey::capture(self.binding)
    }
    /// 이 호스트(`local`)와 `mirrors` 가 보여 주는 원격 호스트의 실행을 읽는다. `scope` 는 원격 호스트에만 적용한다.
    /// 이 호스트의 답에는 늘 행과 실행이 모두 있다.
    pub(crate) fn request(
        &self,
        local: bool,
        mirrors: Vec<u32>,
        scope: WorkflowScope,
    ) -> WorkflowQuery {
        let (reply, receiver) = mpsc::sync_channel(1);
        let lifetime = Arc::new(());
        let source = Arc::downgrade(&self.queue.identity);
        let binding = BindingKey::capture(self.binding);
        let pending = local.then(|| PendingRead {
            reply,
            lifetime: Arc::downgrade(&lifetime),
            source: source.clone(),
            binding: binding.clone(),
            #[cfg(test)]
            waiting: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        WorkflowQuery {
            source,
            binding,
            lifetime: Some(lifetime),
            receiver: local.then_some(receiver),
            mirrors,
            scope,
            collected: Vec::new(),
            remote_failures: Vec::new(),
            local_requested: local,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(6),
            pending: pending.and_then(|request| self.queue.enqueue(request)),
            finished: false,
        }
    }
}

pub(crate) struct WorkflowQuery {
    source: Weak<()>,
    binding: BindingKey,
    lifetime: Option<Arc<()>>,
    /// 이 호스트의 답을 기다리는 동안만 있다.
    receiver: Option<mpsc::Receiver<LocalResult>>,
    mirrors: Vec<u32>,
    scope: WorkflowScope,
    collected: Snapshot,
    remote_failures: Vec<(u32, tasty_ipc::graph_hop::Gap)>,
    local_requested: bool,
    deadline: std::time::Instant,
    pending: Option<PendingRead>,
    finished: bool,
}
impl WorkflowQuery {
    pub(crate) fn is_pending(&self) -> bool {
        !self.finished
    }
    /// 읽지 못한 mirror workspace 와 이유. 다른 workspace 를 읽어 결과가 `Ok` 여도 남는다.
    pub(crate) fn remote_failures(&self) -> &[(u32, tasty_ipc::graph_hop::Gap)] {
        &self.remote_failures
    }
    /// 시험: mirror 하나가 이 이유로 읽히지 않은 조회로 만든다.
    #[cfg(test)]
    pub(crate) fn fail_mirror(&mut self, workspace: u32, reason: tasty_ipc::graph_hop::Gap) {
        self.remote_failures.push((workspace, reason));
    }
    /// 시험: mirror 하나를 이 답으로 읽은 조회로 만든다.
    #[cfg(test)]
    pub(crate) fn answer_mirror(&mut self, workspace: u32, host: HostWorkflows) {
        self.collected.push((HostRef::Mirror(workspace), host));
    }
    pub(crate) fn poll(&mut self, source: WorkflowSource<'_>) -> Option<ReadResult> {
        if self.finished {
            return None;
        }
        if !source.matches(self) {
            self.finished = true;
            self.lifetime = None;
            self.pending = None;
            return Some(Err(ReadError::Retired));
        }
        if let Some(request) = self.pending.take() {
            self.pending = source.queue.enqueue(request);
        }
        if let Some(receiver) = &self.receiver {
            let failed = match receiver.try_recv() {
                Ok(Ok(host)) => {
                    self.collected.push((HostRef::Local, host));
                    None
                }
                Ok(Err(e)) => Some(e),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some("Workflow query worker disconnected".into())
                }
            };
            self.receiver = None;
            if let Some(error) = failed {
                self.finished = true;
                self.lifetime = None;
                return Some(Err(error));
            }
        }
        let hosts = &mut self.collected;
        use tasty_ipc::graph_hop::Gap;
        self.mirrors.retain(|ws| {
            match crate::remote::graph_hop::workflows::host(*ws, &self.scope) {
                Some(Ok(host)) => {
                    hosts.push((HostRef::Mirror(*ws), host));
                    false
                }
                Some(Err(Gap::Pending)) if std::time::Instant::now() < self.deadline => true,
                status => {
                    let reason = match status {
                        Some(Err(Gap::Pending)) => Gap::Timeout,
                        Some(Err(reason)) => reason,
                        _ => Gap::Disconnected,
                    };
                    self.remote_failures.push((*ws, reason));
                    false
                }
            }
        });
        if !self.mirrors.is_empty() {
            return None;
        }
        self.finished = true;
        self.lifetime = None;
        if !self.local_requested
            && hosts.is_empty()
            && let Some(&(_, error)) = self.remote_failures.first()
        {
            return Some(Err(ReadError::Remote(error)));
        }
        let (mut runs, mut rows) = (HashSet::new(), HashSet::new());
        for (_, host) in hosts.iter_mut() {
            host.runs.retain(|run| runs.insert(run.run_id.clone()));
            host.rows.retain(|row| rows.insert(row.run_id.clone()));
        }
        Some(Ok(std::mem::take(hosts)))
    }
}

pub(crate) struct PendingRead {
    #[cfg(test)]
    pub(crate) waiting: Arc<std::sync::atomic::AtomicBool>,
    reply: mpsc::SyncSender<LocalResult>,
    lifetime: Weak<()>,
    source: Weak<()>,
    binding: BindingKey,
}

#[derive(Clone)]
pub(crate) struct ReadTicket {
    lifetime: Weak<()>,
    source: Weak<()>,
    #[cfg(test)]
    pub(crate) waiting: Arc<std::sync::atomic::AtomicBool>,
}
impl ReadTicket {
    pub(crate) fn is_live(&self) -> bool {
        self.lifetime.strong_count() != 0 && self.source.strong_count() != 0
    }
}
impl PendingRead {
    pub(crate) fn ticket(&self) -> ReadTicket {
        ReadTicket {
            lifetime: self.lifetime.clone(),
            source: self.source.clone(),
            #[cfg(test)]
            waiting: self.waiting.clone(),
        }
    }

    pub(crate) fn is_live(&self) -> bool {
        self.lifetime.strong_count() != 0 && self.source.strong_count() != 0
    }
    pub(crate) fn complete(self, result: LocalResult) {
        if self.is_live() && self.reply.send(result).is_err() {
            tracing::debug!("Workflow result discarded after its receipt closed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn binding(incarnation: u64) -> EngineBinding {
        EngineBinding {
            journal_id: "journal".into(),
            stream: "slot".into(),
            incarnation,
            runtime_epoch: 1,
            published_cut: Some(1),
            revision: Some(1),
        }
    }
    #[test]
    fn an_incarnation_change_rejects_the_old_receipt_and_cancels_its_work() {
        let queue = WorkflowReadQueue::default();
        let old = binding(1);
        let current = binding(2);
        let mut query = queue
            .source(Some(&old))
            .request(true, Vec::new(), WorkflowScope::Rows);
        let work = queue.take(Some(&old)).unwrap();
        assert!(work.is_live());
        assert!(query.poll(queue.source(Some(&current))).unwrap().is_err());
        assert!(!work.is_live());
        work.complete(Ok(HostWorkflows::default()));
        assert!(query.poll(queue.source(Some(&current))).is_none());
    }
    #[test]
    fn a_replaced_engine_queue_cannot_deliver_even_with_the_same_binding() {
        let old = WorkflowReadQueue::default();
        let new = WorkflowReadQueue::default();
        let binding = binding(1);
        let mut query = old
            .source(Some(&binding))
            .request(true, Vec::new(), WorkflowScope::Rows);
        let work = old.take(Some(&binding)).unwrap();
        assert!(!new.source(Some(&binding)).matches(&query));
        drop(old);
        assert!(!work.is_live());
        assert!(query.poll(new.source(Some(&binding))).unwrap().is_err());
    }
    /// 로컬을 읽은 결과가 `Ok` 여도 읽지 못한 mirror 는 이유와 함께 남는다.
    #[test]
    fn a_mirror_that_was_not_read_is_reported_beside_the_local_result() {
        use tasty_ipc::graph_hop::Gap;
        let queue = WorkflowReadQueue::default();
        let source = queue.source(None);
        let unlinked = u32::MAX;
        let mut query = source.request(true, vec![unlinked], WorkflowScope::Rows);
        queue
            .take(None)
            .unwrap()
            .complete(Ok(HostWorkflows::default()));
        assert!(query.poll(source).unwrap().is_ok());
        assert_eq!(query.remote_failures(), [(unlinked, Gap::Disconnected)]);
        let mut remote_only = source.request(false, vec![unlinked], WorkflowScope::Rows);
        assert!(matches!(
            remote_only.poll(source),
            Some(Err(ReadError::Remote(Gap::Disconnected)))
        ));
    }
    #[test]
    fn full_queue_retries_without_losing_the_receipt_and_dropped_queries_free_capacity() {
        let queue = WorkflowReadQueue::default();
        let source = queue.source(None);
        let mut queries: Vec<_> = (0..MAX_QUEUED)
            .map(|_| source.request(true, Vec::new(), WorkflowScope::Rows))
            .collect();
        let mut extra = source.request(true, Vec::new(), WorkflowScope::Rows);
        assert!(extra.pending.is_some());
        assert_eq!(queue.pending.borrow().len(), MAX_QUEUED);
        queries.clear();
        assert!(extra.poll(source).is_none());
        assert!(extra.pending.is_none());
        let work = queue.take(None).unwrap();
        work.complete(Ok(HostWorkflows::default()));
        assert_eq!(
            extra.poll(source).unwrap().unwrap(),
            [(HostRef::Local, HostWorkflows::default())]
        );
        assert!(extra.poll(source).is_none());
    }
}
