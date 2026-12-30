//! 엔진 스레드와 그 스레드에 넣는 명령.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tasty_memory::writer::MemoryAccess;
use tasty_utils::poison::recover_mutex;
use tasty_workflow::{
    Cancel, CancelCause, Engine, Error, FinishedRun, Host, KeepOptions, Prepared, RanOn, Report,
    RunState, RunView, Runners, SlotReport, SlotState, StartOptions, Submitted, TaskRuns,
};

use crate::store::MemoryRuns;

/// 저장된 기록을 task 쪽과 다시 맞춰 보는 간격.
const RECONCILE_EVERY: Duration = Duration::from_secs(5);
/// Commands run between two runs of one reconcile pass. A pass visits every open run and each
/// visit waits on the store several times, so a pass over many runs takes seconds. Without the
/// break a submission waits for the whole pass. The limit keeps a steady stream of commands from
/// holding the pass back.
const COMMANDS_BETWEEN_RUNS: usize = 64;
/// 오래된 실행을 찾아 지우는 간격.
const CLEANUP_EVERY: Duration = Duration::from_secs(60 * 60);
/// 끝난 최상위 실행을 남겨 두는 시간.
const KEEP_FINISHED: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// task 쪽. 엔진 스레드에서 부른다. [`TaskRuns::cancel_slot`] 만은 다른 스레드에서 부른다.
pub type SharedTaskRuns = Arc<dyn TaskRuns + Send + Sync>;

/// 명령의 답을 받는 함수. 엔진 스레드에서 한 번 부르므로 오래 걸리는 일을 하지 않는다. 엔진 스레드가
/// 멈춰 명령을 처리하지 못하면 부르지 않고 버린다.
pub type Done<T> = Box<dyn FnOnce(Result<T, Error>) + Send>;

/// 기록을 아직 지우면 안 되는 실행의 요청 키. 지금 답하지 못하면 `Err` 다. 엔진 스레드에서 부르므로 오래 걸리는
/// 일을 하지 않는다.
pub type KeptKeys = Box<dyn Fn() -> Result<BTreeSet<String>, String> + Send>;

/// 제출 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    /// 만들 실행의 id. 제출하기 전에 그 id 의 이름으로 풀 요소를 확보해 둘 수 있게 부르는 쪽이 정한다
    /// ([`WorkflowService::new_run_id`]).
    pub run_id: String,
    /// 부르는 쪽이 자기 스레드에서 검증해 둔다. 거절할 정의가 엔진 스레드까지 오지 않는다.
    pub prepared: Prepared,
    pub request_key: Option<String>,
    /// 요청 키와 함께 남기는, 정의와 입력의 해시.
    pub request_digest: Option<String>,
    /// 제출한 surface. 목록을 거르는 데만 쓴다.
    pub created_by_surface: Option<u32>,
    /// 정의가 `local` 이 아니어도 모든 task 를 이 머신에서 돌린다.
    pub local: bool,
    pub answering: tasty_workflow::Answering,
}

/// 다른 머신에서 끝난 실행의 기록.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrived {
    pub run_id: String,
    pub request_key: String,
    /// 요청의 해시([`Submission::request_digest`]).
    pub request_digest: String,
    /// 이 머신에서 검증한 정의와 입력.
    pub prepared: Prepared,
    pub finished: FinishedRun,
    /// 돈 머신의 기기 ID.
    pub ran_on: String,
    /// 돈 머신에서 기록을 넣은 시각.
    pub recorded_at: u64,
}

/// 실행의 상태가 바뀌었다.
#[derive(Debug, Clone, PartialEq)]
pub struct RunChange {
    pub run_id: String,
    /// 제출의 요청 키.
    pub request_key: Option<String>,
    pub state: RunState,
    /// 끝났으면 job id 마다 굳힌 결과 문서 `{state, outputs, output_missing}`. 끝나지 않았으면 비어 있다.
    pub jobs: BTreeMap<String, Value>,
    /// 이 실행이 돌리는 자리마다의 지금 상태. 그런 자리가 하나뿐이면 끝났을 때만 있고, 출력은 [`Self::jobs`] 에
    /// 있으므로 싣지 않는다. 끝난 모양만 받는 자리는 없다.
    pub slots: BTreeMap<String, SlotReport>,
    /// [`Self::slots`] 가운데 맡긴 쪽이 출력을 읽는 자리.
    pub read_outside: BTreeSet<String>,
    /// [`Self::slots`] 가운데 실패한 자리의 task 실행 id. 실행을 요청하지 않고 실패한 자리는 없다.
    pub failed_runs: BTreeMap<String, String>,
}

impl RunChange {
    pub(crate) fn of(view: &RunView) -> Self {
        let results = view.jobs.iter();
        let own = view.run.jobs.iter().flat_map(|job| &job.slots);
        let mut own: Vec<_> = own.filter(|slot| !slot.is_given()).collect();
        let alone = own.len() < 2;
        if alone && view.run.state == RunState::Open {
            own.clear();
        }
        let read = own.iter().filter(|slot| slot.read_outside);
        let failed_run = |id: &String| {
            let slot = view.slots.get(id)?;
            let failed = slot.state == SlotState::Failed;
            Some((id.clone(), slot.task_run.clone().filter(|_| failed)?))
        };
        Self {
            failed_runs: own.iter().filter_map(|slot| failed_run(&slot.id)).collect(),
            read_outside: read.map(|slot| slot.id.clone()).collect(),
            slots: own
                .iter()
                .filter_map(|slot| {
                    let mut seen = SlotReport::of(view.slots.get(&slot.id)?);
                    if alone {
                        seen.output = None;
                    }
                    Some((slot.id.clone(), seen))
                })
                .collect(),
            run_id: view.run.run_id.clone(),
            request_key: view.run.request_key.clone(),
            state: view.run.state,
            jobs: match view.run.state {
                RunState::Finished => results
                    .filter_map(|(id, job)| Some((id.clone(), job.result.clone()?)))
                    .collect(),
                RunState::Open => BTreeMap::new(),
            },
        }
    }
}

/// 실행의 상태 변화를 듣는 자리. 최상위 실행만 알리고 하위 실행은 알리지 않는다.
///
/// 자리가 둘 이상인 실행은 자리의 상태가 바뀔 때마다, 자리가 하나인 실행은 만들었을 때와 끝났을 때 알린다. 자리의
/// 변화는 요청 키가 있는 실행만 알린다. 실행마다 바뀐 순서대로 부른다. 끝남은 기록에 적은 뒤에 알린다. 적고 나서 꺼지거나 적은 기록을 다시 읽지
/// 못하면, 또는 적는 쓰기가 결과를 모르는 채 실패하면 그 알림은 다시 오지 않는다. 끝을 놓치면 안 되는 쪽은 켠
/// 뒤와 그 뒤에도 주기마다 [`crate::read::change`] 나 [`crate::read::change_by_request_key`] 로 확인한다.
pub trait RunObserver: Send + Sync {
    fn changed(&self, change: RunChange);
}

type Command = Box<dyn FnOnce(&mut Worker) + Send>;
type CaughtUp = Box<dyn FnOnce() + Send>;

enum Message {
    Run(Command),
    /// 기다리던 스레드를 깨운다.
    Wake,
}

/// 스레드의 자리. 잠금은 상태를 바꾸거나 읽는 동안만 잡는다.
enum Thread {
    /// 띄우기 전. 명령은 이 줄에서 기다린다.
    Waiting(Receiver<Message>, Box<Worker>),
    Running(JoinHandle<()>),
    /// 띄우지 않고 멈췄다.
    Never,
}

static THREAD_POISONED: AtomicBool = AtomicBool::new(false);

/// 엔진 스레드의 손잡이. 복제본은 같은 스레드를 가리킨다.
#[derive(Clone)]
pub struct WorkflowService {
    commands: Sender<Message>,
    stopping: Arc<AtomicBool>,
    thread: Arc<Mutex<Thread>>,
}

impl WorkflowService {
    /// 스레드는 [`Self::start`] 가 띄운다. 그 전에 넣은 명령은 차례를 기다린다.
    pub fn new(
        memory: MemoryAccess,
        tasks: SharedTaskRuns,
        observers: Vec<Arc<dyn RunObserver>>,
    ) -> Self {
        let (commands, queue) = channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            kept_keys: None,
            store: MemoryRuns::new(memory),
            tasks,
            observers,
            stopping: stopping.clone(),
            caught_up: None,
            behind: true,
            keys_indexed: false,
        };
        Self {
            commands,
            stopping,
            thread: Arc::new(Mutex::new(Thread::Waiting(queue, Box::new(worker)))),
        }
    }

    fn with_thread<T>(&self, body: impl FnOnce(&mut Thread) -> T) -> T {
        let guard = self.thread.lock();
        body(&mut recover_mutex(
            guard,
            "workflow engine thread",
            &THREAD_POISONED,
        ))
    }

    /// 엔진 스레드를 띄운다. 꺼진 동안 끝난 task 실행을 먼저 읽는다. 저장소와 task 쪽이 모두 답해 다 읽은
    /// 뒤에 `caught_up` 을 한 번 부른다. 답하지 않은 쪽이 있으면 다시 맞춰 볼 때 다시 읽고, 그동안에도 명령은
    /// 처리한다. 두 번째 호출은 아무 일도 하지 않는다.
    pub fn start(&self, caught_up: CaughtUp) -> std::io::Result<()> {
        self.with_thread(|thread| {
            let (queue, mut worker) = match std::mem::replace(thread, Thread::Never) {
                Thread::Waiting(queue, worker) => (queue, worker),
                other => {
                    *thread = other;
                    return Ok(());
                }
            };
            if self.stopping.load(Ordering::Acquire) {
                return Ok(());
            }
            worker.caught_up = Some(caught_up);
            let handle = std::thread::Builder::new()
                .name("workflow-engine".into())
                .spawn(move || worker.run(&queue))?;
            *thread = Thread::Running(handle);
            Ok(())
        })
    }

    /// 오래된 실행을 지워도 된다. 꺼지기 전에 알리지 못한 끝을 모두 옮긴 뒤에 부른다. 그 전에는 지우지 않는다.
    /// 지울 때마다 `kept_keys` 를 불러 그 키의 실행은 남긴다. 답하지 못하면 그때는 아무것도 지우지 않는다.
    pub fn allow_run_cleanup(&self, kept_keys: KeptKeys) {
        self.push(move |worker| worker.kept_keys = Some(kept_keys));
    }

    /// 새 명령을 받지 않고, 하던 명령을 마치면 스레드를 끝낸다. 기다리지 않는다.
    pub fn request_stop(&self) {
        self.stopping.store(true, Ordering::Release);
        // 이미 끝난 스레드는 깨울 것이 없다.
        let _gone = self.commands.send(Message::Wake).is_err();
    }

    /// 스레드가 끝났거나 띄운 적이 없다.
    pub fn stopped(&self) -> bool {
        self.with_thread(|thread| match thread {
            Thread::Running(handle) => handle.is_finished(),
            Thread::Waiting(..) | Thread::Never => true,
        })
    }

    /// 겹치지 않는 실행 id.
    pub fn new_run_id() -> String {
        format!("w-{}", uuid::Uuid::new_v4().simple())
    }

    fn push(&self, command: impl FnOnce(&mut Worker) + Send + 'static) {
        if self.stopping.load(Ordering::Acquire) {
            return;
        }
        // 스레드가 끝났으면 명령을 버린다. 답을 기다리는 쪽은 `Done` 이 버려진 것으로 안다.
        let _gone = self.commands.send(Message::Run(Box::new(command))).is_err();
    }

    pub fn submit(&self, submission: Submission, done: Done<Submitted>) {
        self.push(move |worker| done(worker.submit(submission)));
    }

    /// 다른 머신에서 끝난 실행을 끝난 채로 저장한다. task 를 돌리지 않고 상태 변화도 알리지 않는다.
    pub fn keep_finished(&self, arrived: Arrived, done: Done<()>) {
        self.push(move |worker| done(worker.keep_finished(arrived)));
    }

    /// 자리를 취소한다. 다른 머신에 함께 맡긴 자리면 따로 띄운 스레드에서 그 머신에 묻고, 취소를 시작한 뒤에 답한다.
    /// 그 자리는 맡은 머신의 보고가 오면 바뀐다. 닿지 않으면 오류로 답한다. 그 머신에는 `cause` 를 전하지 않으며 그
    /// 자리를 가리킨 취소로 적힌다.
    pub fn cancel_slot(&self, run_id: String, slot_id: String, cause: CancelCause, done: Done<()>) {
        let own = self.clone();
        self.push(move |worker| {
            let asked = worker.with_engine(|engine| engine.cancel_slot(&run_id, &slot_id, cause));
            let task_run = match asked {
                Ok(Cancel::Done(report)) => {
                    worker.tell(&report);
                    return done(Ok(()));
                }
                Ok(Cancel::There(task_run)) => task_run,
                Err(error) => return done(Err(error)),
            };
            let tasks = worker.tasks.clone();
            let spawned = std::thread::Builder::new()
                .name("workflow-cancel".into())
                .spawn(move || match tasks.cancel_slot(&task_run, &slot_id) {
                    Ok(()) => own.push(move |worker| {
                        done(worker.reported(|engine| engine.run_finished(&task_run)));
                    }),
                    Err(why) => done(Err(Error::Tasks(why.0))),
                });
            // `done` 이 버려져 기다리던 쪽은 답이 없는 것으로 안다.
            if let Err(error) = spawned {
                tracing::error!(%error, "the thread that cancels a task elsewhere did not start");
            }
        });
    }

    /// 실행 전체를 취소한다([`Engine::cancel_run`]). 취소가 저장되고 한 번 전한 뒤에 답한다.
    pub fn cancel_run(&self, run_id: String, cause: CancelCause, done: Done<()>) {
        self.push(move |worker| {
            done(worker.reported(|engine| engine.cancel_run(&run_id, cause)));
        });
    }

    /// 자리와 그 뒤의 자리를 다시 돌린다. `outputs` 는 앞 자리의 출력 대신 읽을 값이다([`Engine::retry_slot`]).
    pub fn retry_slot(
        &self,
        run_id: String,
        slot_id: String,
        outputs: Map<String, Value>,
        done: Done<()>,
    ) {
        self.push(move |worker| {
            let mut report = Report::default();
            let retried = worker
                .with_engine(|engine| engine.retry_slot(&run_id, &slot_id, &outputs, &mut report));
            // 거절해도 그 앞에 끝난 실행이 있으면 알린다.
            worker.tell(&report);
            done(retried);
        });
    }

    /// 여기서 돌지 않는 자리에 끝난 모양을 채운다([`Engine::fill`]).
    pub fn fill(&self, run_id: String, inputs: Value, done: Done<()>) {
        self.push(move |worker| {
            done(worker.reported(|engine| engine.fill(&run_id, &inputs)));
        });
    }

    /// 끝난 실행과 그 하위 실행의 기록을 지운다. 반환: 지운 실행 id. `dry_run` 이면 지울 것만 센다.
    pub fn delete_run(&self, run_id: String, dry_run: bool, done: Done<Vec<String>>) {
        self.push(move |worker| {
            done(worker.with_engine(|engine| {
                if dry_run {
                    let views = engine.deletable(&run_id)?;
                    Ok(views.into_iter().map(|v| v.run.run_id).collect())
                } else {
                    engine.delete_run(&run_id)
                }
            }));
        });
    }

    /// 다른 머신에 맡긴 task 실행의 자리가 바뀌었거나 채운 값이 그 머신에 닿았다. 알림을 놓쳐도 다시 맞춰 볼 때 읽는다.
    pub fn task_run_progressed(&self, task_run: String) {
        self.push(move |worker| {
            if let Err(error) = worker.reported(|engine| engine.run_finished(&task_run)) {
                tracing::debug!(%task_run, %error, "the progress of a task run is read later");
            }
        });
    }

    /// task 실행이 끝났다. `done(true)` 는 엔진이 결과를 기록에 옮겼거나 그 실행이 어느 자리의 것도 아니라는
    /// 뜻이다. 거짓이거나 부르지 않았으면 다시 알려야 한다.
    pub fn task_run_finished(&self, task_run: String, done: Box<dyn FnOnce(bool) + Send>) {
        self.push(move |worker| {
            let taken = worker.reported(|engine| engine.run_finished(&task_run));
            if let Err(error) = &taken {
                tracing::warn!(%task_run, %error, "the end of a task run is not recorded yet");
            }
            done(taken.is_ok());
        });
    }
}

struct Clock;

impl Host for Clock {
    fn now_ms(&self) -> u64 {
        let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system());
        now.map_or(0, |ms| u64::try_from(ms).unwrap_or(u64::MAX))
    }

    fn new_key(&self) -> String {
        uuid::Uuid::new_v4().simple().to_string()
    }
}

/// 엔진 스레드가 가진 것.
struct Worker {
    store: MemoryRuns,
    tasks: SharedTaskRuns,
    observers: Vec<Arc<dyn RunObserver>>,
    stopping: Arc<AtomicBool>,
    /// 오래된 실행을 지울 때 남길 키. 지워도 된다고 하기 전에는 없다.
    kept_keys: Option<KeptKeys>,
    caught_up: Option<CaughtUp>,
    /// 꺼진 동안 끝난 실행을 아직 다 읽지 못했다.
    behind: bool,
    /// The request key index covers every run ([`tasty_workflow::index_request_keys`]).
    keys_indexed: bool,
}

impl Worker {
    fn run(mut self: Box<Self>, queue: &Receiver<Message>) {
        let (mut reconcile_at, mut cleanup_at) = (Instant::now(), Instant::now());
        while !self.stopping.load(Ordering::Acquire) {
            if Instant::now() >= reconcile_at {
                if !self.reconcile(queue) {
                    return;
                }
                reconcile_at = Instant::now() + RECONCILE_EVERY;
                // 다 읽고 허락을 받기 전에는 지우지 않는다.
                let may_clean_up = !self.behind && self.kept_keys.is_some();
                if may_clean_up && Instant::now() >= cleanup_at {
                    self.clean_up();
                    cleanup_at = Instant::now() + CLEANUP_EVERY;
                }
                continue;
            }
            match queue.recv_timeout(reconcile_at.saturating_duration_since(Instant::now())) {
                Ok(Message::Run(command)) => command(&mut self),
                Ok(Message::Wake) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn with_engine<T>(&mut self, body: impl FnOnce(&mut Engine<'_>) -> T) -> T {
        let runners = Runners::this_machine(&*self.tasks);
        body(&mut Engine::new(&mut self.store, runners, &Clock))
    }

    /// 명령을 돌리고 바뀐 실행을 알린다.
    fn reported(
        &mut self,
        command: impl FnOnce(&mut Engine<'_>) -> Result<Report, Error>,
    ) -> Result<(), Error> {
        let report = self.with_engine(command)?;
        self.tell(&report);
        Ok(())
    }

    fn submit(&mut self, submission: Submission) -> Result<Submitted, Error> {
        let request_key = submission.request_key.clone();
        let options = StartOptions {
            run_id: Some(submission.run_id),
            request_key: submission.request_key,
            request_digest: submission.request_digest,
            created_by_surface: submission.created_by_surface,
            local: submission.local,
            answering: submission.answering,
        };
        let submitted = self.with_engine(|e| e.start(submission.prepared, options))?;
        self.changed(&RunChange {
            run_id: submitted.run_id.clone(),
            request_key,
            state: RunState::Open,
            jobs: BTreeMap::new(),
            slots: BTreeMap::new(),
            read_outside: BTreeSet::new(),
            failed_runs: BTreeMap::new(),
        });
        self.tell(&submitted.report);
        Ok(submitted)
    }

    fn keep_finished(&mut self, arrived: Arrived) -> Result<(), Error> {
        let options = KeepOptions {
            run_id: arrived.run_id,
            request_key: arrived.request_key,
            request_digest: arrived.request_digest,
            ran_on: RanOn {
                device_id: arrived.ran_on,
                recorded_at: arrived.recorded_at,
                received_at: Clock.now_ms(),
            },
        };
        tasty_workflow::keep_finished(&mut self.store, arrived.prepared, arrived.finished, options)
    }

    /// Runs the commands that are waiting, at most [`COMMANDS_BETWEEN_RUNS`]. False when the
    /// queue is gone and the thread should end.
    fn run_waiting_commands(&mut self, queue: &Receiver<Message>) -> bool {
        for _ in 0..COMMANDS_BETWEEN_RUNS {
            if self.stopping.load(Ordering::Acquire) {
                break;
            }
            match queue.try_recv() {
                Ok(Message::Run(command)) => command(self),
                Ok(Message::Wake) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        true
    }

    /// One reconcile pass. False when the queue is gone and the thread should end.
    fn reconcile(&mut self, queue: &Receiver<Message>) -> bool {
        if !self.keys_indexed {
            match tasty_workflow::index_request_keys(&mut self.store) {
                Ok(()) => self.keys_indexed = true,
                Err(error) => {
                    tracing::warn!(%error, "workflow request keys not indexed; lookups read every run")
                }
            }
        }
        // 해석하지 못하는 기록은 다시 읽어도 같으므로 기다리지 않는다.
        let unanswered = |e: &Error| matches!(e, Error::Store(_) | Error::Tasks(_));
        let mut answered = true;
        let mut alive = true;
        match self.store.open_runs().cloned() {
            // The open runs are known: check them one at a time and let commands in between.
            Some(open) => {
                for run_id in open {
                    let one = BTreeSet::from([run_id]);
                    match self.with_engine(|e| e.reconcile_runs(&one)) {
                        Ok(report) => {
                            self.tell(&report);
                            answered &= !report.errors.iter().any(|e| unanswered(&e.error));
                        }
                        Err(error) => {
                            tracing::warn!(%error, "workflow runs could not be checked");
                            answered = false;
                        }
                    }
                    alive = self.run_waiting_commands(queue);
                    if !alive || self.stopping.load(Ordering::Acquire) {
                        return alive;
                    }
                }
            }
            None => match self.find_and_check_open_runs() {
                Ok(report) => {
                    self.tell(&report);
                    answered = !report.errors.iter().any(|e| unanswered(&e.error));
                }
                Err(error) => {
                    tracing::warn!(%error, "workflow runs could not be checked");
                    return alive;
                }
            },
        }
        if self.behind && answered {
            self.behind = false;
            if let Some(caught_up) = self.caught_up.take() {
                caught_up();
            }
        }
        alive
    }

    /// 저장소를 훑어 열린 실행을 찾고 task 쪽과 맞춘다. 처음과 쓰기가 실패한 뒤에만 부른다. 훑는 동안 다른
    /// memory 요청이 기다리기 때문이다.
    fn find_and_check_open_runs(&mut self) -> Result<Report, Error> {
        let found = tasty_workflow::open_runs(&self.store)?;
        self.store.follow_open_runs(found.ids.clone());
        self.with_engine(|e| e.reconcile_found(found))
    }

    fn clean_up(&mut self) {
        let mut kept = match self.kept_keys.as_ref().map(|kept| kept()) {
            Some(Ok(kept)) => kept,
            Some(Err(why)) => {
                tracing::warn!(%why, "old workflow runs stay: which of them are still needed is not known");
                return;
            }
            None => return,
        };
        let keep = u64::try_from(KEEP_FINISHED.as_millis()).unwrap_or(u64::MAX);
        let cutoff = Clock.now_ms().saturating_sub(keep);
        // 끝난 지 오래된 뒤에 옮겨 온 실행도 받은 때부터 같은 기간 남긴다.
        match tasty_workflow::received_since(&self.store, cutoff) {
            Ok(received) => kept.extend(received),
            Err(error) => {
                tracing::warn!(%error, "old workflow runs could not be deleted");
                return;
            }
        }
        match self.with_engine(|e| e.delete_finished_before(cutoff, &kept)) {
            Ok(deleted) if deleted.is_empty() => {}
            Ok(deleted) => tracing::info!(count = deleted.len(), "old workflow runs deleted"),
            Err(error) => tracing::warn!(%error, "old workflow runs could not be deleted"),
        }
    }

    fn tell(&mut self, report: &Report) {
        for failed in &report.errors {
            tracing::debug!(
                run = %failed.run_id,
                slot = failed.slot_id.as_deref(),
                error = %failed.error,
                "a step of a workflow run is left for the next check"
            );
        }
        let ended = BTreeSet::from_iter(&report.finished_runs);
        let moved = BTreeSet::from_iter(&report.moved_runs);
        for run_id in moved.union(&ended) {
            let over = ended.contains(run_id);
            match self.with_engine(|e| e.load(run_id)) {
                Ok(Some(view)) if view.run.parent.is_none() => {
                    let change = RunChange::of(&view);
                    if over || !change.slots.is_empty() {
                        self.changed(&change);
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%run_id, %error, "a changed workflow run could not be read");
                }
            }
        }
    }

    fn changed(&self, change: &RunChange) {
        for observer in &self.observers {
            observer.changed(change.clone());
        }
    }
}
