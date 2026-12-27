//! workflow 엔진과 task 러너를 잇고, 켜고 끄는 순서를 지킨다.

pub(crate) mod entrusted;
pub(crate) mod orphans;
pub(crate) mod records;
pub(crate) mod restart;
pub(crate) mod submission;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tasty_memory::writer::MemoryAccess;
use tasty_network_nodes::WorkflowReports;
use tasty_task_runtime::task_runs::{Admission, TaskRunDesk};
use tasty_task_runtime::{RunnerStopObservation, TaskService};
use tasty_utils::poison::recover_mutex;
use tasty_workflow::{CancelCause, Error, Refusal, RunState};
use tasty_workflow_runtime::{Done, WorkflowService, read};

use crate::adapters::workflow_reports::ReportUp;
use crate::adapters::workflow_task_runs::{EndHolds, EngineTasks, ToEngine};

static UNDECIDED_POISONED: AtomicBool = AtomicBool::new(false);

/// Callers waiting in [`wait_engine`] at once. Each one holds a thread. When the engine falls
/// behind, callers that retry would otherwise add threads without bound, and their requests
/// lengthen the queue that made the engine late.
const MAX_ENGINE_WAITERS: usize = 256;
static ENGINE_WAITERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct EngineWaiter;

impl EngineWaiter {
    /// `None` when [`MAX_ENGINE_WAITERS`] callers are waiting already.
    fn enter() -> Option<Self> {
        let waiting = ENGINE_WAITERS.fetch_add(1, Ordering::AcqRel);
        let entered = Self;
        (waiting < MAX_ENGINE_WAITERS).then_some(entered)
    }
}

impl Drop for EngineWaiter {
    fn drop(&mut self) {
        ENGINE_WAITERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 엔진의 답을 기다린다. 메인 루프에서 부르지 않는다.
///
/// Refuses without queueing the command when too many callers are waiting, so a refused request
/// has changed nothing and can be sent again.
pub(crate) fn wait_engine<T: Send + 'static>(command: impl FnOnce(Done<T>)) -> Result<T, Error> {
    tasty_utils::loop_thread::assert_may_wait("the workflow engine");
    let Some(_waiting) = EngineWaiter::enter() else {
        return Err(Error::Tasks(
            "the workflow engine has too many requests waiting; send the request again".into(),
        ));
    };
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

    /// 이미 들어 있으면 거짓이다.
    pub(crate) fn begin(&self, run_id: &str) -> bool {
        self.with(|ids| ids.insert(run_id.to_string()))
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

/// 끝난 실행이 자원을 받지 못해 시작하지 않은 것인가. 바로 받을 수 있을 때만 받는 자리는 혼자 먼저 열리므로, 그
/// 자리가 받지 못했으면 다른 자리도 돈 적이 없다. 기록이 지워졌으면 아니다.
fn not_admitted(memory: &MemoryAccess, desk: &TaskRunDesk, run_id: &str) -> Result<bool, String> {
    let id = run_id.to_string();
    let view = memory
        .run_blocking(0, move |mem| read::run(&*mem, &id))
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
    for task_run in slots.filter_map(|slot| slot.task_run) {
        let admission = desk
            .recorded_admission(&task_run)
            .map_err(|error| error.0)?;
        if matches!(admission, Some(Admission::Busy { .. })) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// workflow 엔진과 그것이 쓰는 task 쪽.
#[derive(Clone)]
pub(crate) struct Workflows {
    pub(crate) engine: WorkflowService,
    pub(crate) tasks: EngineTasks,
    pub(crate) undecided: Undecided,
    /// 이 프로세스가 지금 제출을 처리하고 있는 요청 키. 실행이 저장되기 전에는 키로 찾아도 나오지 않는다.
    pub(crate) submitting: Undecided,
    /// 호스트가 끝나는 중이다. 접수를 정하던 제출은 기다리기를 멈춘다.
    pub(crate) stopping: Arc<AtomicBool>,
    memory: MemoryAccess,
    /// 네트워크로 맡은 실행의 상태를 위로 올린다.
    reports: ReportUp,
    /// 네트워크로 맡고 아직 끝났다고 올리지 않은 키를 아는 쪽.
    entrusted: Arc<dyn WorkflowReports>,
}

impl Workflows {
    /// 러너를 켤 수 있기 전에 만든다. 끝난 실행을 놓치지 않게 감시를 먼저 잇는다. 엔진 스레드는
    /// [`Self::start`] 가 띄운다.
    pub(crate) fn new(
        memory: MemoryAccess,
        tasks: &TaskService,
        definitions: PathBuf,
        reports: Arc<dyn WorkflowReports>,
    ) -> Self {
        let entrusted = reports.clone();
        let runs = EngineTasks::new(tasks.clone(), definitions);
        let ended = (memory.clone(), runs.desk().clone());
        let reports = ReportUp::new(
            memory.clone(),
            reports,
            tasks.store_durable(),
            Arc::new(move |run_id| not_admitted(&ended.0, &ended.1, run_id)),
        );
        let undecided = Undecided::default();
        let engine = WorkflowService::new(
            memory.clone(),
            Arc::new(runs.clone()),
            vec![
                Arc::new(EndHolds {
                    desk: runs.desk().clone(),
                    undecided: undecided.clone(),
                }),
                Arc::new(reports.clone()),
            ],
        );
        tasks.set_run_watcher(Arc::new(ToEngine(engine.clone())));
        tasks.set_question_place(Arc::new(crate::runtime::task_questions::WorkflowPlaces));
        Self {
            engine,
            tasks: runs,
            undecided,
            submitting: Undecided::default(),
            stopping: Arc::default(),
            memory,
            reports,
            entrusted,
        }
    }

    /// 앞 실행의 점유와 중단된 실행을 정리한 뒤에 부른다. 엔진이 꺼진 동안 끝난 실행을 모두 읽은 다음에야
    /// 오래된 task 실행의 삭제를 허락한다. 먼저 지우면 읽지 못한 결과가 사라진다. 오래된 workflow 실행의
    /// 삭제는 앞 프로세스가 위로 올리지 못한 결과를 올린 뒤에 허락하고, 그 뒤로도 아직 끝났다고 올리지 않은
    /// 실행은 남긴다.
    pub(crate) fn start(&self, tasks: &TaskService) {
        if let Err(error) = self.reports.start() {
            tracing::error!(%error, "the workflow reporting thread did not start");
        }
        let (own, tasks) = (self.clone(), tasks.clone());
        let caught_up = Box::new(move || {
            own.return_left_holds();
            tasks.allow_run_cleanup();
            let (engine, entrusted) = (own.engine.clone(), own.entrusted.clone());
            own.reports.check(Box::new(move || {
                engine.allow_run_cleanup(Box::new(move || {
                    let keys = entrusted.entrusted()?;
                    Ok(keys.into_iter().collect())
                }));
            }));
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

    /// 실행을 멈춘 것으로 취소한다. 취소가 저장된 뒤에 돌아온다. 이미 끝났으면 할 일이 없다. 메인 루프에서 부르지 않는다.
    fn stop_run(&self, run_id: &str) -> Result<(), Error> {
        let run = run_id.to_string();
        match wait_engine(|done| self.engine.cancel_run(run, CancelCause::Stopped, done)) {
            Err(Error::Refused {
                reason: Refusal::SlotState,
                ..
            }) => Ok(()),
            answer => answer,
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
