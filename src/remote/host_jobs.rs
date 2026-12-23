//! attach 호스트가 client 요청 때문에 하는 파일 일을 메인 루프 밖에서 실행한다. GUI와 헤드리스가 함께 쓴다.
//!
//! 메인 루프는 권한을 확인하고 대상 경로를 정한 뒤 작업을 줄에 넣고 바로 돌아온다. worker가 파일을 읽거나
//! 쓰고 허브로 직접 회신한다. 줄 하나는 한 번에 한 작업만 실행하므로 같은 줄의 작업과 회신은 접수 순서를
//! 지킨다. 조회는 연결마다 줄이 있어 응답 없는 마운트에 걸린 연결이 다른 연결의 조회를 막지 않는다.
//! 파일 전송은 모든 연결이 줄 하나를 쓴다. 뒤 전송의 용량 확인이 앞 전송이 저장한 파일을 세어야 한다.
//!
//! 연결이 끊기면 시작하지 않은 조회를 버린다. 접수한 전송은 연결이 끊겨도 저장을 마친다.

use std::collections::{HashMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard};

use tasty_ipc::stream_hub::{StreamClientId, StreamHub};

/// 동시에 도는 worker 상한. 남은 줄은 자리가 날 때까지 기다린다.
const WORKER_CAP: usize = 8;
/// 줄 하나에 기다릴 수 있는 작업 수. 넘으면 접수하지 않는다. 전송 줄은 등록할 수 있는 전송(256건)마다
/// 용량 확인과 저장을 하나씩 담을 수 있어야 한다.
const QUEUE_CAP: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Queue {
    Queries(StreamClientId),
    Transfers,
}

/// 작업을 받지 못한 이유. client에 사유로 보낸다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejected {
    Busy,
    ShuttingDown,
    NoWorker,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Busy => "server is busy with earlier requests",
            Self::ShuttingDown => "server is shutting down",
            Self::NoWorker => "server could not start a worker",
        })
    }
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    queues: HashMap<Queue, VecDeque<Job>>,
    /// 작업이 있고 실행 중이 아닌 줄. 기다린 순서다.
    ready: VecDeque<Queue>,
    running: Vec<Queue>,
    workers: usize,
    stopping: bool,
}

impl State {
    /// 다음 줄의 맨 앞 작업을 꺼내고 그 줄을 실행 중으로 표시한다.
    fn take(&mut self) -> Option<(Queue, Job)> {
        let queue = self.ready.pop_front()?;
        let job = self.queues.get_mut(&queue)?.pop_front()?;
        self.running.push(queue);
        Some((queue, job))
    }

    fn finish(&mut self, queue: Queue) {
        self.running.retain(|running| *running != queue);
        match self.queues.get(&queue) {
            Some(jobs) if !jobs.is_empty() => self.ready.push_back(queue),
            _ => {
                self.queues.remove(&queue);
            }
        }
    }
}

/// App이 하나 가진다. 사본은 같은 줄을 가리킨다.
#[derive(Clone, Default)]
pub(crate) struct HostJobs(Arc<Mutex<State>>);

/// 줄 상태는 단순 값이고 작업은 잠금 밖에서 돈다. 처음 한 번만 보고한다.
static POISON_REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl HostJobs {
    fn lock(&self) -> MutexGuard<'_, State> {
        tasty_utils::poison::recover_mutex(self.0.lock(), "attach host jobs", &POISON_REPORTED)
    }

    /// client의 조회 하나를 그 연결의 줄에 넣는다. `work`는 worker에서, `reply`는 결과가 나온 스레드에서 부른다.
    /// 메인 루프에서 이미 거절하기로 한 조회도 여기에 넣어 앞 조회 뒤에 답한다.
    /// 접수하지 못하면 그 사유로 바로 회신한다. 연결이 이미 없으면 답할 곳이 없어 아무 일도 하지 않는다.
    pub(crate) fn query<T: 'static>(
        &self,
        hub: &StreamHub,
        client: StreamClientId,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        reply: impl Fn(&StreamHub, Result<T, String>) + Clone + Send + 'static,
    ) {
        let Some(binding) = hub.client_binding(client) else {
            return;
        };
        let (worker_hub, worker_reply) = (hub.clone(), reply.clone());
        let submitted = self.submit(
            Queue::Queries(client),
            Box::new(move || {
                if worker_hub.matches_client_binding(client, &binding) {
                    let result = work();
                    worker_reply(&worker_hub, result);
                }
            }),
        );
        if let Err(rejected) = submitted {
            tracing::warn!(client, %rejected, "attach query not accepted");
            reply(hub, Err(rejected.to_string()));
        }
    }

    /// 끊긴 연결의 시작하지 않은 조회를 버린다. 실행 중인 조회는 끝나면 그 줄이 사라진다.
    pub(crate) fn forget_client(&self, client: StreamClientId) {
        let queue = Queue::Queries(client);
        let dropped = {
            let mut state = self.lock();
            state.ready.retain(|ready| *ready != queue);
            state.queues.remove(&queue)
        };
        // 작업이 쥔 값은 잠금 밖에서 버린다.
        if let Some(jobs) = dropped.filter(|jobs| !jobs.is_empty()) {
            tracing::debug!(
                client,
                count = jobs.len(),
                "queries of a gone client dropped"
            );
        }
    }

    /// 파일 전송의 용량 확인이나 저장을 접수 순서대로 실행한다.
    pub(crate) fn transfer(&self, work: impl FnOnce() + Send + 'static) -> Result<(), Rejected> {
        self.submit(Queue::Transfers, Box::new(work))
    }

    fn submit(&self, queue: Queue, job: Job) -> Result<(), Rejected> {
        let mut state = self.lock();
        if state.stopping {
            return Err(Rejected::ShuttingDown);
        }
        let jobs = state.queues.entry(queue).or_default();
        if jobs.len() >= QUEUE_CAP {
            return Err(Rejected::Busy);
        }
        jobs.push_back(job);
        if jobs.len() == 1 && !state.running.contains(&queue) {
            state.ready.push_back(queue);
        }
        if state.workers >= WORKER_CAP || state.ready.is_empty() {
            return Ok(());
        }
        // worker는 이 잠금이 풀린 뒤에 첫 작업을 꺼낸다.
        let jobs = self.clone();
        match std::thread::Builder::new()
            .name("attach-host-job".into())
            .spawn(move || jobs.run())
        {
            Ok(_detached) => {
                // 이유: worker는 join하지 않는다. 걸린 마운트에서 끝나지 않을 수 있다. 종료는 남은 전송 수로 기다린다.
                state.workers += 1;
                Ok(())
            }
            Err(error) if state.workers == 0 => {
                tracing::warn!(%error, "attach host worker did not start");
                // 실행할 worker가 하나도 없으므로 방금 넣은 작업만 되돌린다. 앞 작업은 남아 있을 수 없다.
                state.queues.remove(&queue);
                state.ready.retain(|ready| *ready != queue);
                Err(Rejected::NoWorker)
            }
            // 이미 도는 worker가 이 줄도 처리한다.
            Err(error) => {
                tracing::warn!(%error, "attach host worker did not start; earlier workers continue");
                Ok(())
            }
        }
    }

    fn run(&self) {
        loop {
            let (queue, job) = {
                let mut state = self.lock();
                let Some(next) = state.take() else {
                    state.workers -= 1;
                    return;
                };
                next
            };
            if std::panic::catch_unwind(AssertUnwindSafe(job)).is_err() {
                tracing::error!(?queue, "attach host job panicked; its client gets no reply");
            }
            self.lock().finish(queue);
        }
    }

    /// 새 작업을 받지 않고 시작하지 않은 조회를 버린다. 아직 끝나지 않은 전송 작업 수를 돌려준다.
    /// 조회는 파일을 바꾸지 않으므로 세지 않는다.
    pub(crate) fn poll_shutdown(&self) -> usize {
        let mut state = self.lock();
        state.stopping = true;
        state.queues.retain(|queue, _| *queue == Queue::Transfers);
        state.ready.retain(|queue| *queue == Queue::Transfers);
        state.queues.get(&Queue::Transfers).map_or(0, VecDeque::len)
            + usize::from(state.running.contains(&Queue::Transfers))
    }

    /// 시험에서 `client`의 조회 줄을 막는다. 돌려준 값을 놓을 때까지 뒤 조회가 시작하지 않는다.
    #[cfg(test)]
    pub(crate) fn hold_queries(&self, client: StreamClientId) -> Hold {
        self.hold(Queue::Queries(client))
    }

    /// 시험에서 전송 줄을 막는다.
    #[cfg(test)]
    pub(crate) fn hold_transfers(&self) -> Hold {
        self.hold(Queue::Transfers)
    }

    #[cfg(test)]
    fn hold(&self, queue: Queue) -> Hold {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel();
        self.submit(
            queue,
            Box::new(move || {
                started.send(()).expect("the test waits for the hold");
                // 놓으면 송신 쪽이 사라져 끝난다.
                assert!(wait.recv().is_err());
            }),
        )
        .expect("hold accepted");
        running.recv().expect("the hold runs");
        Hold { _release: release }
    }
}

#[cfg(test)]
pub(crate) struct Hold {
    _release: std::sync::mpsc::Sender<()>,
}

#[cfg(test)]
#[path = "host_jobs/tests.rs"]
mod tests;
