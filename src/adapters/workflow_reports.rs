//! 네트워크로 맡은 workflow의 상태와 결과를 위로 올린다. 엔진의 알림을 [`WorkflowReports`]에 옮기고, 켠 뒤 한
//! 번 앞 프로세스가 올리지 못한 끝을 채운다. 부르는 순서는 `tasty_network_nodes::results`에 있다.
//!
//! 엔진의 알림은 저장소가 잠깐 답하지 못하면 사라질 수 있다. 그래서 켠 뒤의 확인을 마친 다음에도
//! [`CHECK_EVERY`]마다 아직 끝났다고 올리지 않은 키의 실행을 읽는다. 키의 실행 id를 기억해 그 실행의 기록만
//! 읽으므로 드는 일은 그런 키의 수에만 비례한다. 자리가 둘 이상인 실행은 자리의 상태도 견줘 올리지 못한 것이 있으면
//! 올린다. 맡긴 쪽이 그 자리의 결과로 다른 자리를 돌리고, 이 실행이 다시 그것을 기다릴 수 있다.
//!
//! 바로 받을 수 있을 때만 받는 제출은 실행을 만든 뒤에 접수를 정한다. 정할 때까지 그 실행의 변화는 올리지 않고
//! 들고 있으며, 받지 않기로 하면 버리고 맡은 키를 지운다([`ReportUp::undecided`]). 정하는 중에 꺼졌다 켜지면 그
//! 실행은 자원을 받지 못해 실패로 끝날 수 있다. 실패로 끝난 실행은 올리기 전에 그런 것인지 보고([`NotAdmitted`]),
//! 그러면 받지 않은 것으로 다룬다.
//!
//! 올리는 일은 디스크에 쓰므로 엔진 스레드가 아니라 전용 스레드 하나가 받은 순서대로 한다.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_memory::MemoryStorage;
use tasty_memory::writer::MemoryAccess;
use tasty_network_nodes::results::STREAMS;
use tasty_network_nodes::upward::REPORT_BYTES;
use tasty_network_nodes::{Report, WorkflowReports};
use tasty_task_runtime::reason::{failed_streams, without_streams};
use tasty_workflow::{RunState, SlotReport};
use tasty_workflow_runtime::{RunChange, RunObserver, read};

/// 간격.
#[derive(Clone, Copy)]
struct Every {
    /// 올리지 못한 것과 켠 뒤의 확인에서 읽지 못한 것을 다시 해 본다.
    retry: Duration,
    /// 놓친 끝이 있는지 본다.
    check: Duration,
}

const EVERY: Every = Every {
    retry: Duration::from_secs(5),
    check: CHECK_EVERY,
};
const CHECK_EVERY: Duration = Duration::from_secs(60);

type Checked = Box<dyn FnOnce() + Send>;
/// 그 실행이 자원을 받지 못해 시작하지 않고 끝났는가. 저장소를 기다린다.
pub type NotAdmitted = Arc<dyn Fn(&str) -> Result<bool, String> + Send + Sync>;

enum Message {
    Changed(RunChange),
    /// 접수를 정했다.
    Decided {
        run_id: String,
        key: Option<String>,
        verdict: Verdict,
    },
    /// 켠 뒤의 확인을 한다. 모든 키를 처리한 뒤 함수를 부른다.
    Check(Checked),
}

enum Verdict {
    Taken,
    /// 받지 않았고 실행이 남지 않았다.
    Removed,
    /// 받지 않았는데 실행이 남았다. 이 프로세스가 도는 동안 올리지 않는다.
    Left,
}

/// 접수를 정하지 않은 실행의 id.
type Undecided = Arc<Mutex<BTreeSet<String>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 엔진의 알림을 받는 자리. 복제본은 같은 줄에 넣는다.
#[derive(Clone)]
pub struct ReportUp {
    messages: Sender<Message>,
    /// 넣는 것은 제출하는 스레드가, 빼는 것은 올리는 스레드가 한다. 그래서 올리는 스레드가 실행을 읽고 나서
    /// 보면 읽을 때 정하지 않았던 실행은 아직 여기에 있다.
    undecided: Undecided,
    /// 스레드를 띄우기 전에만 있다.
    waiting: Arc<Mutex<Option<Worker>>>,
}

/// 접수를 정하는 중인 실행. 버려지면 받은 것이다.
pub struct Deciding {
    up: ReportUp,
    run_id: String,
    key: Option<String>,
    verdict: Verdict,
}

impl Deciding {
    /// 받지 않는다. `removed`는 남은 실행이 없는가다.
    pub fn refused(mut self, removed: bool) {
        self.verdict = if removed {
            Verdict::Removed
        } else {
            Verdict::Left
        };
    }
}

impl Drop for Deciding {
    fn drop(&mut self) {
        self.up.push(Message::Decided {
            run_id: std::mem::take(&mut self.run_id),
            key: self.key.take(),
            verdict: std::mem::replace(&mut self.verdict, Verdict::Taken),
        });
    }
}

/// 실패한 자리마다 그 명령이 남긴 출력의 끝부분. 실행 기록을 해석하지 못한 자리는 없다. 상태와 종료 코드는 출력 없이도
/// 올려야 한다.
pub fn streams(mem: &dyn MemoryStorage, change: &RunChange) -> Streams {
    let failed = change.failed_runs.iter();
    failed
        .filter_map(|(slot, run)| {
            let attempt = change.slots.get(slot)?.attempt_id.as_deref();
            let found = failed_streams(mem, run, attempt).unwrap_or_else(|why| {
                tracing::warn!(%run, %why, "the output of a failed task is not reported");
                None
            });
            Some((slot.clone(), found?))
        })
        .collect()
}

/// 자리 id마다의 [`STREAMS`].
type Streams = BTreeMap<String, Value>;

/// 위로 올리는 모양. 실패한 까닭에 붙은 표준 출력과 표준 오류는 떼고 `streams`로 따로 싣는다. 자리의 상태를 글로 바꾸지 못하는 일은 없지만, 그러면 그 자리는 없는 것으로 올린다.
fn report(key: String, change: RunChange, mut streams: Streams) -> Report {
    let slots = change.slots.into_iter();
    let ended = change.state == RunState::Finished;
    Report {
        key,
        state: if ended { "finished" } else { "open" }.to_string(),
        ended,
        jobs: change.jobs,
        too_large: None,
        slots: slots
            .filter_map(|(id, mut slot)| {
                if let Some(error) = &mut slot.error {
                    error.message = without_streams(&error.message);
                }
                let mut slot = serde_json::to_value(slot).ok()?;
                if let Some(streams) = streams.remove(&id) {
                    slot[STREAMS] = streams;
                }
                Some((id, slot))
            })
            .collect(),
    }
}

/// 맡긴 쪽이 직접 물었을 때의 답. 위로 올리는 것과 같은 모양이고 같은 크기 안에 든다.
pub fn asked(change: RunChange, streams: Streams) -> Report {
    let read = change.read_outside.clone();
    let mut report = report(
        change.request_key.clone().unwrap_or_default(),
        change,
        streams,
    );
    report.shrink(REPORT_BYTES, &read);
    report
}

impl ReportUp {
    /// 스레드는 [`Self::start`]가 띄운다. 그 전에 온 알림은 차례를 기다린다. `durable`은 이 호스트의 저장소가
    /// 다시 시작한 뒤에도 남는가다. 아니면 거기에 실행이 없어도 없는 것으로 보지 않는다.
    pub fn new(
        memory: MemoryAccess,
        reports: Arc<dyn WorkflowReports>,
        durable: bool,
        not_admitted: NotAdmitted,
    ) -> Self {
        Self::with(memory, reports, durable, not_admitted, EVERY)
    }

    fn with(
        memory: MemoryAccess,
        reports: Arc<dyn WorkflowReports>,
        durable: bool,
        not_admitted: NotAdmitted,
        every: Every,
    ) -> Self {
        let (messages, queue) = channel();
        let undecided = Undecided::default();
        let worker = Worker {
            queue,
            memory,
            reports,
            durable,
            not_admitted,
            every,
            undecided: undecided.clone(),
            held: BTreeMap::new(),
            places: BTreeMap::new(),
            changes: VecDeque::new(),
            told: RefCell::default(),
        };
        Self {
            messages,
            undecided,
            waiting: Arc::new(Mutex::new(Some(worker))),
        }
    }

    /// 스레드를 띄운다. 두 번째 호출은 아무 일도 하지 않는다.
    pub fn start(&self) -> std::io::Result<()> {
        let Some(worker) = lock(&self.waiting).take() else {
            return Ok(());
        };
        std::thread::Builder::new()
            .name("workflow-reports".into())
            .spawn(move || worker.run())
            .map(drop)
    }

    /// 앞 프로세스가 올리지 못한 끝을 채우고 `checked`를 부른다. 엔진이 꺼진 동안 끝난 실행을 다 읽은 뒤에
    /// 부른다. 기다리지 않는다.
    pub fn check(&self, checked: Checked) {
        self.push(Message::Check(checked));
    }

    /// 요청 키 `key`로 만들 실행의 접수를 아직 정하지 않았다. 실행을 만들기 전에 부른다.
    pub fn undecided(&self, run_id: &str, key: Option<&str>) -> Deciding {
        lock(&self.undecided).insert(run_id.to_string());
        Deciding {
            up: self.clone(),
            run_id: run_id.to_string(),
            key: key.map(str::to_string),
            verdict: Verdict::Taken,
        }
    }

    fn push(&self, message: Message) {
        if self.messages.send(message).is_err() {
            tracing::warn!("the state of a workflow is not reported: the reporting thread ended");
        }
    }
}

impl RunObserver for ReportUp {
    fn changed(&self, change: RunChange) {
        self.push(Message::Changed(change));
    }
}

/// 켠 뒤의 확인.
struct Check {
    /// 아직 처리하지 못한 키. 목록을 읽지 못했으면 없다.
    left: Option<Vec<String>>,
    next_at: Instant,
    checked: Checked,
}

/// 맡은 키의 실행이 있는 곳.
#[derive(Clone)]
enum Place {
    Run(String),
    /// 찾아봤고 없었다. 같은 키로 실행이 생기면 엔진의 알림이 알려 준다.
    Nowhere,
}

/// 올릴 차례를 기다리는 것.
enum Due {
    Change { key: String, change: RunChange },
    NotTaken { key: String, run_id: String },
}

struct Worker {
    queue: Receiver<Message>,
    memory: MemoryAccess,
    reports: Arc<dyn WorkflowReports>,
    durable: bool,
    not_admitted: NotAdmitted,
    every: Every,
    undecided: Undecided,
    /// 접수를 정하지 않은 실행의 변화.
    held: BTreeMap<String, Vec<RunChange>>,
    places: BTreeMap<String, Place>,
    /// 올릴 차례를 기다리는 것. 뒤의 것은 앞의 것을 올린 뒤에 올린다. 앞의 것이 막히면 함께 기다린다.
    changes: VecDeque<Due>,
    /// 요청 키마다 마지막으로 올린, 끝나지 않은 실행의 자리의 상태.
    told: RefCell<BTreeMap<String, BTreeMap<String, SlotReport>>>,
}

impl Worker {
    fn run(mut self) {
        let mut report_at = Instant::now();
        let mut check: Option<Check> = None;
        // 켠 뒤의 확인을 마치면 정해진다.
        let mut look_at: Option<Instant> = None;
        loop {
            let due = [
                (!self.changes.is_empty()).then_some(report_at),
                check.as_ref().map(|check| check.next_at),
                look_at,
            ]
            .into_iter()
            .flatten()
            .min();
            let message = match due {
                None => self
                    .queue
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
                Some(due) => self
                    .queue
                    .recv_timeout(due.saturating_duration_since(Instant::now())),
            };
            match message {
                Ok(Message::Changed(change)) => {
                    if self.is_undecided(&change.run_id) {
                        let held = self.held.entry(change.run_id.clone()).or_default();
                        held.push(change);
                    } else {
                        self.line_up(change);
                    }
                }
                Ok(Message::Decided {
                    run_id,
                    key,
                    verdict,
                }) => self.decided(&run_id, key, &verdict),
                Ok(Message::Check(checked)) => {
                    check = Some(Check {
                        left: None,
                        next_at: Instant::now(),
                        checked,
                    });
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while Instant::now() >= report_at
                && let Some(due) = self.changes.front()
            {
                let (key, sent) = match due {
                    Due::Change { key, change } => (key, self.send(key, change)),
                    Due::NotTaken { key, run_id } => (key, self.reports.not_taken(key, run_id)),
                };
                match sent {
                    Ok(()) => {
                        self.changes.pop_front();
                    }
                    Err(why) => {
                        tracing::warn!(%key, %why, "the state of a workflow is not reported yet");
                        report_at = Instant::now() + self.every.retry;
                    }
                }
            }
            if let Some(mut due) = check.take_if(|check| Instant::now() >= check.next_at) {
                if self.check(&mut due.left) {
                    self.reports.checked();
                    (due.checked)();
                    look_at = Some(Instant::now() + self.every.check);
                } else {
                    due.next_at = Instant::now() + self.every.retry;
                    check = Some(due);
                }
            }
            if look_at.is_some_and(|at| Instant::now() >= at) {
                self.look();
                look_at = Some(Instant::now() + self.every.check);
            }
        }
    }

    fn is_undecided(&self, run_id: &str) -> bool {
        lock(&self.undecided).contains(run_id)
    }

    fn decided(&mut self, run_id: &str, key: Option<String>, verdict: &Verdict) {
        let held = self.held.remove(run_id).unwrap_or_default();
        if matches!(verdict, Verdict::Left) {
            return;
        }
        lock(&self.undecided).remove(run_id);
        match verdict {
            Verdict::Taken => held.into_iter().for_each(|change| self.line_up(change)),
            // 제출한 쪽이 이미 떠났으면 키를 지울 곳이 여기뿐이다.
            _ => self.changes.extend(key.map(|key| Due::NotTaken {
                key,
                run_id: run_id.to_string(),
            })),
        }
    }

    /// 상태 하나를 올린다. 자원을 받지 못해 시작하지 않은 실행이면 올리지 않고 키를 지운다.
    fn send(&self, key: &str, change: &RunChange) -> Result<(), String> {
        let failed = change.jobs.values().any(|job| job["state"] != "succeeded");
        if change.state == RunState::Finished && failed && (self.not_admitted)(&change.run_id)? {
            return self.reports.not_taken(key, &change.run_id);
        }
        let mut found = Streams::new();
        if !change.failed_runs.is_empty() {
            let change = change.clone();
            let read = self
                .memory
                .run_blocking(0, move |mem| streams(&*mem, &change));
            found = read.map_err(|error| error.to_string())?;
        }
        let report = report(key.to_string(), change.clone(), found);
        self.reports.report(report, &change.read_outside)?;
        if change.state == RunState::Open && !change.slots.is_empty() {
            let mut told = self.told.borrow_mut();
            told.insert(key.to_string(), change.slots.clone());
        }
        Ok(())
    }

    fn line_up(&mut self, change: RunChange) {
        let Some(key) = change.request_key.clone() else {
            return;
        };
        let place = Place::Run(change.run_id.clone());
        self.places.insert(key.clone(), place);
        self.changes.push_back(Due::Change { key, change });
    }

    /// 남은 키를 한 번씩 본다. 모두 처리했으면 참이다.
    fn check(&mut self, left: &mut Option<Vec<String>>) -> bool {
        let keys = match left.take().map_or_else(|| self.reports.entrusted(), Ok) {
            Ok(keys) => keys,
            Err(why) => {
                tracing::warn!(%why, "the entrusted workflows could not be listed");
                return false;
            }
        };
        let unread: Vec<String> = keys
            .into_iter()
            .filter(|key| match self.settle(key, true) {
                Ok(()) => false,
                Err(why) => {
                    tracing::warn!(%key, %why, "an entrusted workflow could not be checked");
                    true
                }
            })
            .collect();
        let done = unread.is_empty();
        *left = Some(unread);
        done
    }

    /// 끝났다고 올리지 않은 키를 한 번씩 본다. 처리하지 못한 것은 다음 차례에 다시 본다.
    fn look(&mut self) {
        let keys = match self.reports.entrusted() {
            Ok(keys) => BTreeSet::from_iter(keys),
            Err(why) => {
                tracing::warn!(%why, "the entrusted workflows could not be listed");
                return;
            }
        };
        self.places.retain(|key, _| keys.contains(key));
        self.told.borrow_mut().retain(|key, _| keys.contains(key));
        for key in &keys {
            if let Err(why) = self.settle(key, false) {
                tracing::warn!(%key, %why, "an entrusted workflow could not be checked");
            }
        }
    }

    /// 맡은 키 하나의 실행을 읽는다. 끝났거나 자리의 상태가 마지막으로 올린 것과 다르면 올리고, 아니면
    /// 그대로 둔다. 없으면 켠 뒤의 확인(`starting`)에서만
    /// 잊는다. 그 뒤에는 제출이 아직 실행을 만들지 않은 것일 수 있다.
    fn settle(&mut self, key: &str, starting: bool) -> Result<(), String> {
        let place = self.places.get(key).cloned();
        if matches!(place, Some(Place::Nowhere)) {
            return Ok(());
        }
        let asked = key.to_string();
        let found = self
            .memory
            .run_blocking(0, move |mem| match &place {
                Some(Place::Run(run_id)) => read::change(&*mem, run_id),
                _ => read::change_by_request_key(&*mem, &asked),
            })
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let Some(change) = found else {
            if starting && self.durable {
                self.reports.forget(key)?;
            }
            self.places.insert(key.to_string(), Place::Nowhere);
            return Ok(());
        };
        if self.is_undecided(&change.run_id) {
            return Ok(());
        }
        let place = Place::Run(change.run_id.clone());
        self.places.insert(key.to_string(), place);
        let untold = !change.slots.is_empty() && self.told.borrow().get(key) != Some(&change.slots);
        if change.state == RunState::Finished || untold {
            self.send(key, &change)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "workflow_reports/tests.rs"]
mod tests;
