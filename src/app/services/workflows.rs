//! workflow 엔진과 task 러너를 잇고, 켜고 끄는 순서를 지킨다.

pub(crate) mod submission;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tasty_memory::writer::MemoryAccess;
use tasty_task_runtime::{RunnerStopObservation, TaskService};
use tasty_utils::poison::recover_mutex;
use tasty_workflow::{Error, RunState};
use tasty_workflow_runtime::{Done, WorkflowService, read};

use crate::adapters::workflow_task_runs::{EndHolds, EngineTasks, ToEngine};

static UNDECIDED_POISONED: AtomicBool = AtomicBool::new(false);

/// 엔진의 답을 기다린다. 메인 루프에서 부르지 않는다.
pub(crate) fn wait_engine<T: Send + 'static>(command: impl FnOnce(Done<T>)) -> Result<T, Error> {
    tasty_utils::loop_thread::assert_may_wait("the workflow engine");
    let (tx, rx) = std::sync::mpsc::channel();
    command(Box::new(move |result| {
        // 기다리는 쪽은 답을 받을 때까지 떠나지 않는다.
        let _left = tx.send(result).is_err();
    }));
    rx.recv()
        .unwrap_or_else(|_| Err(Error::Tasks("the workflow engine is stopping".into())))
}

/// 이 프로세스가 접수할지 아직 정하지 않은 실행 id. 그동안 확보한 요소는 제출하는 쪽이 맡는다. 실행이 끝나도,
/// 켤 때의 회수도 건드리지 않는다. 요청 키로 찾는 쪽에는 아직 모르는 실행이다.
#[derive(Clone, Default)]
pub(crate) struct Undecided(Arc<Mutex<BTreeSet<String>>>);

impl Undecided {
    fn with<T>(&self, body: impl FnOnce(&mut BTreeSet<String>) -> T) -> T {
        let guard = self.0.lock();
        body(&mut recover_mutex(
            guard,
            "undecided workflow submissions",
            &UNDECIDED_POISONED,
        ))
    }

    pub(crate) fn begin(&self, run_id: &str) {
        self.with(|ids| ids.insert(run_id.to_string()));
    }

    pub(crate) fn end(&self, run_id: &str) {
        self.with(|ids| ids.remove(run_id));
    }

    pub(crate) fn contains(&self, run_id: &str) -> bool {
        self.with(|ids| ids.contains(run_id))
    }

    pub(crate) fn ids(&self) -> BTreeSet<String> {
        self.with(|ids| ids.clone())
    }

    fn is_empty(&self) -> bool {
        self.with(|ids| ids.is_empty())
    }
}

/// workflow 엔진과 그것이 쓰는 task 쪽.
#[derive(Clone)]
pub(crate) struct Workflows {
    pub(crate) engine: WorkflowService,
    pub(crate) tasks: EngineTasks,
    pub(crate) undecided: Undecided,
    /// 호스트가 끝나는 중이다. 접수를 정하던 제출은 기다리기를 멈춘다.
    pub(crate) stopping: Arc<AtomicBool>,
    memory: MemoryAccess,
}

impl Workflows {
    /// 러너를 켤 수 있기 전에 만든다. 끝난 실행을 놓치지 않게 감시를 먼저 잇는다. 엔진 스레드는
    /// [`Self::start`] 가 띄운다.
    pub(crate) fn new(memory: MemoryAccess, tasks: &TaskService, definitions: PathBuf) -> Self {
        let runs = EngineTasks::new(tasks.clone(), definitions);
        let undecided = Undecided::default();
        let engine = WorkflowService::new(
            memory.clone(),
            Arc::new(runs.clone()),
            vec![Arc::new(EndHolds {
                desk: runs.desk().clone(),
                undecided: undecided.clone(),
            })],
        );
        tasks.set_run_watcher(Arc::new(ToEngine(engine.clone())));
        Self {
            engine,
            tasks: runs,
            undecided,
            stopping: Arc::default(),
            memory,
        }
    }

    /// 앞 실행의 점유와 중단된 실행을 정리한 뒤에 부른다. 엔진이 꺼진 동안 끝난 실행을 모두 읽은 다음에야
    /// 오래된 task 실행의 삭제를 허락한다. 먼저 지우면 읽지 못한 결과가 사라진다.
    pub(crate) fn start(&self, tasks: &TaskService) {
        let (own, tasks) = (self.clone(), tasks.clone());
        let caught_up = Box::new(move || {
            own.return_left_holds();
            tasks.allow_run_cleanup();
        });
        if let Err(error) = self.engine.start(caught_up) {
            tracing::error!(%error, "the workflow engine thread did not start");
        }
    }

    /// 앞 프로세스가 확보했지만 실행이 되지 못했거나 끝난 실행의 요소를 풀에 돌려준다.
    fn return_left_holds(&self) {
        let desk = self.tasks.desk();
        let holders = match desk.holders() {
            Ok(holders) => holders,
            Err(error) => {
                tracing::warn!(%error, "held pool elements could not be listed");
                return;
            }
        };
        for holder in holders {
            // 정하지 않은 이름을 먼저 보고 실행을 읽는다. 실행을 만든 뒤에야 그 이름이 빠진다.
            if self.undecided.contains(&holder) || self.may_be_open(&holder) {
                continue;
            }
            if let Err(error) = desk.end_hold(&holder) {
                tracing::warn!(%holder, %error, "held pool elements were not returned");
            }
        }
    }

    /// 열린 실행인가. 읽지 못하면 그렇다고 본다.
    pub(crate) fn may_be_open(&self, run_id: &str) -> bool {
        let id = run_id.to_string();
        let read = self
            .memory
            .run_blocking(0, move |mem| read::run(&*mem, &id));
        match read {
            Ok(Ok(run)) => run.is_some_and(|r| r.state == RunState::Open),
            Ok(Err(_)) | Err(_) => true,
        }
    }
}

impl super::AppServices {
    /// 러너와 엔진 스레드의 정지를 요청하고 지금 모습을 본다. 기다리지 않는다. 두 스레드가 모두 끝나야
    /// memory writer 를 멈출 수 있다. 접수를 정하던 제출이 실행을 거두는 데 엔진을 쓰므로, 그것이 끝난 뒤에
    /// 엔진을 멈춘다.
    pub(crate) fn poll_task_shutdown(&self) -> RunnerStopObservation {
        self.workflows.stopping.store(true, Ordering::Release);
        let runners = self.tasks.poll_host_shutdown();
        if !self.workflows.undecided.is_empty() {
            return RunnerStopObservation::Waiting;
        }
        self.workflows.engine.request_stop();
        if self.workflows.engine.stopped() {
            runners
        } else {
            RunnerStopObservation::Waiting
        }
    }
}
