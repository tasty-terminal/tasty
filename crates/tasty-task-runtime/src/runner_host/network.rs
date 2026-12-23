//! 머신 네트워크에 배치를 맡긴 task(`machines.run`).
//!
//! 머신을 고르고, 맡기고, 끝나기를 기다리는 일은 task 마다 스레드 하나가 한다. 접속(SSH)과 요청이
//! 블로킹이라 runner tick 에서 하지 않는다. runner 는 그 스레드가 적어 둔 상태만 읽는다.
//!
//! 이 Tasty 가 네트워크의 마스터면 후보와 고르는 순서를 네트워크 노드가 정한다([`nodes`]). 그 밖의
//! Tasty 는 아래와 같이 자기 머신 목록에서 고른다. 맡긴 뒤의 판정은 두 길이 같다.
//!
//! 후보는 머신 목록에 있는 것뿐이다. 이 머신 자신도 목록에 올려 두었을 때만 후보가 된다.
//!
//! 고르는 규칙: 등록된 머신 가운데 task 의 라벨을 모두 가진 것만 후보다. 후보마다 한도와 지금 쓰는
//! 양을 물어, 요청을 더 받고도 한도 안인 머신을 남는 비율이 큰 순서로 시도한다. 맡은 머신은 자기
//! 예산 장부로 다시 판정해 받을 수 없으면 거절하고, 그러면 다음 머신으로 넘어간다. 받을 머신이 지금
//! 없으면 기다렸다 다시 고른다.
//!
//! 맡긴 뒤의 상태(머신·workspace·실행 id)는 task 의 접수 응답과 실행 handle 에 저장한다. 호스트가 다시
//! 뜨면 handle 의 기록으로 같은 실행을 이어 기다린다. 접수 응답은 조회에 보이는 사본이다. 직접 맡긴 실행은
//! 끝날 때까지 상태를 묻고([`Pilot::watch`]), 네트워크의 머신에 맡긴 실행은 올라오는 결과를 기다린다([`keyed`]).
//!
//! 한 task 는 한 머신에서 한 번만 돈다. 그래서 제출을 보내기 전에 보낼 머신을 먼저 저장하고, 답을 받지
//! 못했으면(접속 끊김, 이 호스트의 재시작) 다른 머신으로 넘어가지 않는다. 그 머신에서 멱등 키로 접수한
//! 실행을 찾고, 없을 때만 같은 workspace 에 같은 키로 다시 맡긴다. 앞의 제출이 뒤늦게 닿아도 그 머신은 같은
//! 키의 같은 요청을 한 번만 실행한다. 직접 맡긴 실행은 확인할 길이 없으면 결과 불명으로 끝낸다. 네트워크의
//! 머신에 맡긴 실행은 그 회차를 실패로 적고 새 키로 다시 맡긴다([`Status::Unconfirmed`]).
//!
//! 이 머신의 task 가 먼저 끝나면(취소 등) 맡은 머신의 실행을 회수한다([`withdraw`]).

mod keyed;
mod machine;
mod nodes;
mod runner_watch;
pub(crate) mod withdraw;

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::contract::{AcceptedResponse, FailureCode};
use tasty_agent::task::{UnconfirmedCause, UnconfirmedRun, placed};
use tasty_agent::{Task, TaskId, TaskResult, TaskStore};
use tasty_ipc::host_call::HostIpcInjector;
use tasty_machines::Machines;
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use super::attempt_record::{HANDLE_ATTEMPT_FIELD, handle_value};
use super::holdings::put_handle;
use super::{
    DISPATCH_OUTCOME_UNKNOWN, HostExecutor, Network, RunnerContext, dispatch_attempt, handle_key,
};
use crate::task_waker::PlacementWork;
use keyed::{Awaited, Waiting, let_go};
use machine::{
    Handed, Lookup, Meaning, Reach, find_run, instance, meaning, open, read_run, settled,
    start_runner, submit,
};
use nodes::{Run, bound_here, demands, labels, place_on_nodes};
use runner_watch::RunnerWatch;

/// 맡긴 실행의 상태를 묻는 간격.
const POLL_EVERY: Duration = Duration::from_millis(500);
/// 받을 머신이 없거나 머신에 닿지 못했을 때 다시 해 보기까지의 간격.
const RETRY_EVERY: Duration = Duration::from_secs(3);
/// 저장한 handle 레코드에서 맡긴 곳을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const PLACED_FIELD: &str = "placed";
/// 진행 상태에서 러너를 켠 호스트의 instance id 를 담는 키.
const RUNNER_INSTANCE_FIELD: &str = "runner_instance";
static STATUS_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 맡긴 실행이 있는 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Placed {
    machine: String,
    run: Run,
    /// 러너를 켠 때의 그 머신 호스트. 모르면 없다(옛 기록, id 를 주지 않는 호스트).
    runner_on: Option<String>,
}

/// 상태에 러너를 켠 호스트를 적는다. 모르면 적지 않는다.
fn with_runner_on(mut status: Value, runner_on: Option<&str>) -> Value {
    if let Some(instance) = runner_on {
        status[RUNNER_INSTANCE_FIELD] = json!(instance);
    }
    status
}

fn runner_on(status: &Value) -> Option<String> {
    status[RUNNER_INSTANCE_FIELD].as_str().map(str::to_string)
}

impl Placed {
    fn status(&self, state: &str) -> Value {
        let status = match &self.run {
            Run::Listed { run_id } => {
                json!({"state": state, "machine": self.machine, "run_id": run_id})
            }
            Run::Keyed { device_id, key } => json!({"state": state, "machine": self.machine,
                "device_id": device_id, "request_key": key, "accepted": true}),
        };
        with_runner_on(status, self.runner_on.as_deref())
    }

    /// 저장해 둔 상태에서 읽는다. 아직 맡기지 않은 상태(`waiting`)면 없다.
    fn from_status(status: &Value) -> Option<Self> {
        let text = |field: &str| Some(status.get(field)?.as_str()?.to_string());
        let run = if status["accepted"] == true {
            Run::Keyed {
                device_id: text("device_id")?,
                key: text("request_key")?,
            }
        } else {
            Run::Listed {
                run_id: text("run_id")?,
            }
        };
        Some(Self {
            machine: text("machine")?,
            run,
            runner_on: runner_on(status),
        })
    }
}

/// 제출을 보낸 곳과 그 제출의 멱등 키.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    machine: String,
    /// 네트워크의 머신이면 그 기기 ID.
    device: Option<String>,
    key: String,
    /// 같은 제출을 다시 보내도 되는가.
    resend: Resend,
    /// 러너를 켠 때의 그 머신 호스트([`Placed::runner_on`]).
    runner_on: Option<String>,
}

/// 그 머신의 답이 말해 준, 같은 제출을 다시 보내도 되는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resend {
    Allowed,
    /// 이미 실행됐고 답은 남지 않았다(`-32064`). 조회로만 확인한다.
    Ran,
    /// 다른 요청이 이 키를 쓴다(`-32063`). 다시 보내도 같은 거절이다.
    KeyTaken,
}

impl Resend {
    /// 상태에 적는 이름. 다시 보내도 되면 적지 않는다.
    fn name(self) -> Option<&'static str> {
        match self {
            Self::Allowed => None,
            Self::Ran => Some("ran"),
            Self::KeyTaken => Some("key_taken"),
        }
    }
}

impl Target {
    fn status(&self, state: &str) -> Value {
        let mut status = json!({"state": state, "machine": self.machine, "request_key": self.key});
        if let Some(device_id) = &self.device {
            status["device_id"] = json!(device_id);
        }
        if let Some(name) = self.resend.name() {
            status["submission"] = json!(name);
        }
        with_runner_on(status, self.runner_on.as_deref())
    }

    fn from_status(status: &Value) -> Option<Self> {
        Some(Self {
            machine: status.get("machine")?.as_str()?.to_string(),
            device: status["device_id"].as_str().map(str::to_string),
            key: status.get("request_key")?.as_str()?.to_string(),
            resend: [Resend::Ran, Resend::KeyTaken]
                .into_iter()
                .find(|known| known.name() == status["submission"].as_str())
                .unwrap_or(Resend::Allowed),
            runner_on: runner_on(status),
        })
    }

    fn accepted_as(&self, run_id: &str) -> Placed {
        Placed {
            machine: self.machine.clone(),
            run: Run::Listed {
                run_id: run_id.to_string(),
            },
            runner_on: self.runner_on.clone(),
        }
    }
}

/// 저장한 기록이 말하는 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stand {
    /// 어느 머신에도 보내지 않았다.
    Nowhere,
    /// 이 머신의 이 workspace 에 제출을 보냈거나 보내려 했다. 접수했는지는 모른다.
    Maybe(Target),
    At(Placed),
}

impl Stand {
    fn of(status: &Value) -> Self {
        if let Some(placed) = Placed::from_status(status) {
            return Self::At(placed);
        }
        Target::from_status(status).map_or(Self::Nowhere, Self::Maybe)
    }

    /// 저장된 handle 에서 읽는다.
    fn recorded(handle: &Value) -> Self {
        if handle.pointer("/data/poll_method") != Some(&json!(placed::RUN_METHOD)) {
            return Self::Nowhere;
        }
        handle.get(PLACED_FIELD).map_or(Self::Nowhere, Self::of)
    }

    /// 맡긴 머신의 이름과, 네트워크의 머신이면 기기 ID.
    fn site(&self) -> Option<(&str, Option<&str>)> {
        match self {
            Self::Nowhere => None,
            Self::Maybe(sent) => Some((&sent.machine, sent.device.as_deref())),
            Self::At(placed) => Some(placed.site()),
        }
    }

    fn status(&self, state: &str) -> Value {
        match self {
            Self::Nowhere => json!({"state": state}),
            Self::Maybe(sent) => sent.status(state),
            Self::At(placed) => placed.status(state),
        }
    }

    /// 기다리는 동안 조회에 보일 상태.
    fn working(&self) -> Value {
        self.status(match self {
            Self::At(_) => "running",
            Self::Nowhere | Self::Maybe(_) => "placing",
        })
    }
}

/// 맡긴 곳을 아는 기록(`stored`)을 모르는 기록으로 바꾸려는가. 맡긴 곳을 비우는 것은 남은 실행이 없음을
/// 확인한 뒤의 `waiting` 뿐이다.
fn forgets_the_machine(stored: &Stand, status: &Value) -> bool {
    !matches!(stored, Stand::Nowhere)
        && matches!(Stand::of(status), Stand::Nowhere)
        && status["state"] != "waiting"
}

#[derive(Debug, Clone, PartialEq)]
enum Status {
    /// 진행 중. 값은 조회에 보일 상태다.
    Working(Value),
    Done(Value, Remote),
    Failed(String, Remote),
    /// 실행했을 수 있는데 확인할 수 없다.
    Lost(String),
    /// 네트워크의 머신에 맡긴 실행을 확인할 수 없다. 이 회차를 실패로 적고 다음 회차를 연다.
    Unconfirmed(UnconfirmedRun),
}

/// 이 task 를 끝낼 때 맡은 머신에 남은 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Remote {
    /// 실행이 없거나, 그 프로세스까지 끝난 것을 확인했다.
    Gone,
    MayRemain,
}

/// 맡기는 스레드와 runner 가 함께 보는 칸.
#[derive(Clone)]
struct Board {
    status: Arc<Mutex<Status>>,
    /// 저장소에 마지막으로 적은 상태.
    recorded: Arc<Mutex<Option<Value>>>,
    stop: Arc<AtomicBool>,
}

impl Board {
    /// 첫 상태는 복원한 자리다. runner 가 첫 조회에서 이것을 저장하므로 아는 자리를 비우면 안 된다.
    fn new(stand: &Stand) -> Self {
        Self::showing(stand.working())
    }

    fn showing(status: Value) -> Self {
        Self {
            status: Arc::new(Mutex::new(Status::Working(status))),
            recorded: Arc::default(),
            stop: Arc::default(),
        }
    }

    fn read(&self) -> Status {
        recover(&self.status).clone()
    }

    fn set(&self, status: Status) {
        *recover(&self.status) = status;
    }

    fn is_recorded(&self, status: &Value) -> bool {
        recover(&self.recorded).as_ref() == Some(status)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// 멈춤 요청을 보며 쉰다.
    fn pause(&self, total: Duration) {
        let step = Duration::from_millis(100);
        let mut left = total;
        while !left.is_zero() && !self.stopped() {
            let nap = left.min(step);
            tasty_utils::time::sleep(nap);
            left -= nap;
        }
    }
}

fn recover<T>(cell: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    tasty_utils::poison::recover_mutex(cell.lock(), "machine task status", &STATUS_POISON_REPORTED)
}

/// 배치를 맡긴 task 하나의 진행. 버리면 스레드가 그만둔다. 맡은 머신의 실행은 그대로 두며, 그것을
/// 멈추는 일은 [`withdraw`] 가 한다.
pub(super) struct Flight(Board);

impl Drop for Flight {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

impl Flight {
    /// `waiting` 은 저장된 기록이 다시 고르기를 기다리던 상태(`waiting`)면 그 값이다. ticket 의 키로 이미
    /// 거절을 받았다는 뜻이라 새 키로 시작하고, 또 꺼져도 잊지 않도록 첫 상태로 그대로 둔다.
    fn start(
        id: &TaskId,
        ticket: &Value,
        stand: Stand,
        waiting: Option<Value>,
        (here, nodes): (Option<HostIpcInjector>, Option<Network>),
        hub: Arc<crate::task_waker::TaskWakerHub>,
        ws: u32,
    ) -> Result<Self, String> {
        let key_used = waiting.is_some();
        let board = waiting.map_or_else(|| Board::new(&stand), Board::showing);
        let (shared, ticket, task) = (board.clone(), ticket.clone(), id.clone());
        thread::Builder::new()
            .name(format!("machine-task-{id}"))
            .spawn(move || {
                // 멈춘 러너의 스레드가 같은 task 를 아직 맡기는 중이면 끝나기를 기다린다.
                let _placing = loop {
                    if shared.stopped() {
                        return;
                    }
                    match hub.begin_placement(ws, &task, PlacementWork::Place) {
                        Some(hold) => break hold,
                        None => shared.pause(Duration::from_millis(100)),
                    }
                };
                let wake = || hub.wake_runner(ws);
                Pilot {
                    ticket_key: ticket["key"].as_str().unwrap_or_default(),
                    key_used: Cell::new(key_used),
                    runner: RunnerWatch::default(),
                    waiting: Waiting::default(),
                    params: &ticket["params"],
                    board: &shared,
                    here: here.as_ref(),
                    nodes: nodes.as_ref(),
                    wake: &wake,
                }
                .fly(stand);
                wake();
            })
            .map_err(|e| format!("machine task thread: {e}"))?;
        Ok(Self(board))
    }
}

/// 머신을 고른 결과.
enum Choice {
    /// 이 머신에 맡겼거나, 맡겼는지 모른다.
    Stand(Stand, Option<Reach>),
    /// 지금 받을 머신이 없다.
    Wait(String),
    /// 그만두라는 요청을 받았다.
    Stopped,
}

/// 머신을 골라 맡긴다. `Err` 는 기다려도 풀리지 않는 실패다.
fn place(
    key: &str,
    params: &Value,
    here: Option<&HostIpcInjector>,
    nodes: Option<&Network>,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    if let Some(nodes) = nodes.filter(|network| network.nodes.is_master()) {
        return place_on_nodes(nodes, key, params, announce);
    }
    let list = Machines::path()
        .and_then(|path| Machines::load_from(&path))
        .map_err(|e| e.to_string())?;
    place_among(&list, key, params, here, announce)
}

fn place_among(
    list: &Machines,
    key: &str,
    params: &Value,
    here: Option<&HostIpcInjector>,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    let labels = labels(params);
    let (demand, needs) = demands(params)?;
    let bound_here = bound_here(params);
    let candidates: Vec<_> = list
        .iter()
        .filter(|(_, machine)| {
            labels
                .iter()
                .all(|want| machine.labels.iter().any(|has| has == want))
        })
        .filter(|(_, machine)| bound_here.is_none() || machine.this_machine)
        .collect();
    if let (Some(field), true) = (bound_here, candidates.is_empty()) {
        return Err(format!(
            "input '{field}' holds an element that stays on this machine, and this machine is \
             not a registered machine with the labels {labels:?} (tasty tool machine add --this)"
        ));
    }
    if candidates.is_empty() {
        return Err(if list.is_empty() {
            "no machine is registered (tasty tool machine add)".to_string()
        } else {
            format!("no registered machine has the labels {labels:?}")
        });
    }
    let mut notes = Vec::new();
    let mut ranked = Vec::new();
    let (total, mut lacking) = (candidates.len(), 0);
    for (name, machine) in candidates {
        match Reach::to(machine, here).and_then(|link| link.capacity().map(|c| (link, c))) {
            Ok((link, (capacity, budget))) => match link.offers(&budget, &needs) {
                machine::Offer::Never(why) => {
                    lacking += 1;
                    notes.push(format!("{name}: {why}"));
                }
                machine::Offer::Busy(why) => notes.push(format!("{name}: {why}")),
                machine::Offer::Now => match capacity.headroom_after(demand) {
                    Some(headroom) => ranked.push((headroom, name, link)),
                    None => notes.push(format!("{name}: over its limit")),
                },
            },
            Err(error) => notes.push(format!("{name}: {error}")),
        }
    }
    // 어느 후보에도 정의가 없으면 기다려도 받을 머신이 생기지 않는다.
    if lacking == total {
        return Err(format!(
            "no machine with the labels {labels:?} defines what the task needs: {}",
            notes.join("; ")
        ));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let ranked = ranked.into_iter().map(|(_, name, link)| (name, link));
    hand_over(ranked, notes, key, params, announce)
}

/// 고른 순서대로 맡긴다. 받지 않은 머신은 까닭을 적고 다음 머신을 본다.
fn hand_over<'a>(
    ranked: impl Iterator<Item = (&'a str, Reach)>,
    mut notes: Vec<String>,
    key: &str,
    params: &Value,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    for (name, link) in ranked {
        // 제출 전의 실패는 남긴 것이 없으므로 다른 머신을 본다.
        // 호스트를 먼저 읽는다. 그 뒤에 다시 시작하면 적어 둔 것과 달라 러너를 다시 켠다.
        let ready = instance(&link).and_then(|on| start_runner(&link).map(|()| on));
        let runner_on = match ready {
            Ok(ready) => ready,
            Err(error) => {
                notes.push(format!("{name}: {error}"));
                continue;
            }
        };
        let sent = Target {
            machine: name.to_string(),
            device: match &link {
                Reach::Node(node) => Some(node.device_id.clone()),
                Reach::Link(_) | Reach::Here(_) => None,
            },
            key: key.to_string(),
            resend: Resend::Allowed,
            runner_on,
        };
        if !announce(&sent) {
            return Ok(Choice::Stopped);
        }
        // 결과는 맡긴 곳을 저장한 뒤, 제출하기 전부터 기다린다. 그래야 기다리는 키는 언제나 handle 에 적혀 있다.
        if let Reach::Node(node) = &link
            && let Err(why) = node.network.results.expect(&node.device_id, key)
        {
            notes.push(format!("{name}: {why}"));
            continue;
        }
        match submit(&link, &sent, params) {
            Handed::Accepted(at) => return Ok(Choice::Stand(Stand::At(at), Some(link))),
            // 받았을 수 있는 머신을 두고 다른 머신에 맡기면 두 번 실행된다.
            Handed::Unknown(why) | Handed::Unreadable(why) => {
                tracing::warn!("machine {name} may have taken the task: {why}");
                return Ok(Choice::Stand(Stand::Maybe(sent), None));
            }
            Handed::LookUp(resend, why) => {
                tracing::warn!("machine {name} must not be sent the task again: {why}");
                // 키를 다른 요청이 쓰고 있을 뿐이면, 이 자리를 새로 고르는 중이라 앞서 맡긴 실행은 없다.
                // 다만 버전이 바뀌어 모양이 달라진 앞의 제출일 수 있으므로 조회한 뒤에만 넘어간다.
                if resend == Resend::KeyTaken {
                    match find_run(&link, &sent) {
                        Ok(Lookup::Found(at)) => {
                            return Ok(Choice::Stand(Stand::At(at), Some(link)));
                        }
                        Ok(Lookup::Absent) => {
                            notes.push(format!("{name}: {why}"));
                            continue;
                        }
                        Ok(Lookup::Unreadable(_)) | Err(_) => {}
                    }
                }
                return Ok(Choice::Stand(Stand::Maybe(Target { resend, ..sent }), None));
            }
            Handed::Busy(why) | Handed::NotTaken(why) => notes.push(format!("{name}: {why}")),
            Handed::Refused(why) => return Err(format!("machine {name} refused the task: {why}")),
        }
    }
    Ok(Choice::Wait(notes.join("; ")))
}

/// 맡긴 실행의 조회 응답에서 끝났는지 읽는다. 끝나지 않았으면 `None` 이다.
fn outcome(view: &Value) -> Option<Result<Value, String>> {
    let run = view.get("workflow")?;
    if run.get("state")? != "finished" {
        return None;
    }
    let job = &run["jobs"][0];
    let state = job["state"].as_str().unwrap_or("unknown");
    if state != "succeeded" {
        return Some(Err(format!("{state}: {}", detail_of(&job["result"]))));
    }
    Some(
        job["result"]["outputs"]
            .get(placed::REMOTE_TASK_OUTPUT)
            .cloned()
            .ok_or_else(|| "the run finished without an output".to_string()),
    )
}

/// 맡은 머신이 자원을 받지 못해 시작하지 않고 끝낸 실행이면 그 까닭. 접수를 정하는 중에 그 머신이 꺼졌다
/// 켜지면, 접수한 것으로 조회된 실행이 이렇게 끝날 수 있다. 명령은 실행되지 않았다.
fn not_admitted(view: &Value) -> Option<String> {
    let runs = view["task_runs"].as_object()?;
    runs.values().find_map(|run| {
        let error = run["state"]["error"].as_str()?;
        (FailureCode::parse_message(error) == Some(FailureCode::AdmissionBusy))
            .then(|| error.to_string())
    })
}

/// 실패한 결과 문서에서 사유로 보일 앞부분.
fn detail_of(result: &Value) -> String {
    let mut detail = result.to_string();
    if detail.len() > 600 {
        let mut cut = 600;
        while !detail.is_char_boundary(cut) {
            cut -= 1;
        }
        detail.truncate(cut);
    }
    detail
}

/// 맡은 머신의 task 가 결과 불명으로 끝난 사유. 사람이 그 머신에서 손대기 전에는 실행이 끝나지 않는다.
fn unknown_reason(view: &Value) -> Option<&str> {
    let unknown = task_states(view).find(|state| state["kind"] == "unknown")?;
    Some(unknown["reason"].as_str().unwrap_or_default())
}

/// 맡은 머신의 runner 가 있어야 나아가는 실행인가. 시작하기 전에 그 머신이 다시 시작했으면 task 는 `ready` 로
/// 남는다. 시작했는지 모르는 task 는 그 머신이 결과 불명으로 끝내므로 `ready` 면 실행한 적이 없다.
fn needs_a_runner(view: &Value) -> bool {
    task_states(view).any(|state| state["kind"] == "running" || state["kind"] == "ready")
}

/// 맡은 머신에 있는 task 실행의 상태.
fn task_states(view: &Value) -> impl Iterator<Item = &Value> {
    let runs = view["task_runs"].as_object();
    runs.into_iter()
        .flat_map(|runs| runs.values())
        .map(|run| &run["state"])
}

/// 맡기는 스레드가 하는 일.
struct Pilot<'a> {
    ticket_key: &'a str,
    /// ticket 의 키로 이미 제출했는가.
    key_used: Cell<bool>,
    runner: RunnerWatch,
    waiting: Waiting,
    params: &'a Value,
    board: &'a Board,
    here: Option<&'a HostIpcInjector>,
    nodes: Option<&'a Network>,
    /// runner 를 깨워 상태를 바로 저장하게 한다.
    wake: &'a dyn Fn(),
}

impl Pilot<'_> {
    /// 제출을 보낼 곳을 알리고 저장되기를 기다린다. 저장하지 못한 채 그만두면 거짓이다.
    fn announce(&self, sent: &Target) -> bool {
        let status = sent.status("placing");
        self.board.set(Status::Working(status.clone()));
        (self.wake)();
        while !self.board.stopped() {
            if self.board.is_recorded(&status) {
                return true;
            }
            tasty_utils::time::sleep(Duration::from_millis(10));
        }
        false
    }

    fn unreachable(&self, stand: &Stand, why: String) {
        self.show_unreachable(stand, why);
        self.board.pause(RETRY_EVERY);
    }

    fn show_unreachable(&self, stand: &Stand, why: String) {
        let mut status = stand.status("unreachable");
        status["reason"] = json!(why);
        self.board.set(Status::Working(status));
    }

    /// 이번에 고른 머신들에 쓸 멱등 키. 맡은 머신은 거절도 키와 함께 보관하므로, 접수하지 않은 것을
    /// 확인한 뒤 다시 고를 때는 새 키를 쓴다. 같은 키로는 보관한 거절만 돌아온다.
    fn next_key(&self) -> String {
        if !self.key_used.replace(true) {
            return self.ticket_key.to_string();
        }
        let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap_or(0);
        format!("{}:{now}", self.ticket_key)
    }

    fn fly(&self, mut stand: Stand) {
        let mut link: Option<Reach> = None;
        while !self.board.stopped() {
            let next = match &stand {
                Stand::Nowhere => self.choose(&mut link),
                Stand::Maybe(sent) => self.claim(sent, &stand, &mut link),
                Stand::At(at) => self.watch(at, &stand, &mut link),
            };
            match next {
                Ok(Some(next)) => stand = next,
                Ok(None) => {}
                Err(last) => return self.board.set(last),
            }
        }
    }

    fn settle_at(&self, stand: Stand) -> Stand {
        match &stand {
            Stand::At(_) => self.board.set(Status::Working(stand.working())),
            // 다시 보내지 않기로 한 것도 저장한다. 이 호스트가 다시 시작해도 다시 보내지 않는다.
            Stand::Maybe(sent) if sent.resend != Resend::Allowed => {
                self.announce(sent);
            }
            Stand::Maybe(_) | Stand::Nowhere => {}
        }
        stand
    }

    fn choose(&self, link: &mut Option<Reach>) -> Result<Option<Stand>, Status> {
        let key = self.next_key();
        let choice = place(&key, self.params, self.here, self.nodes, &|sent| {
            self.announce(sent)
        });
        match choice.map_err(|why| Status::Failed(why, Remote::Gone))? {
            Choice::Stand(stand, opened) => {
                *link = opened;
                Ok(Some(self.settle_at(stand)))
            }
            Choice::Wait(reason) => {
                self.wait(&key, reason);
                Ok(None)
            }
            Choice::Stopped => Ok(None),
        }
    }

    /// `key` 로는 맡기지 못했다. 다시 고르기 전까지 기다린다. 이 상태가 저장되면 `key` 를 아는 기록이 없어지므로
    /// 그 전에 결과를 기다리던 것부터 놓는다.
    fn wait(&self, key: &str, reason: String) {
        while let Some(Err(why)) = self.nodes.map(|network| let_go(network, key)) {
            if self.board.stopped() {
                return;
            }
            tracing::warn!("the result of {key} is still expected: {why}");
            self.board.pause(RETRY_EVERY);
        }
        self.board.set(Status::Working(
            json!({"state": "waiting", "reason": reason}),
        ));
        self.board.pause(RETRY_EVERY);
    }

    /// 접수했는지 모르는 머신에서 실행을 찾는다. 없으면 같은 자리에 같은 키로 다시 맡긴다. 다시 보내지
    /// 말라는 답을 받은 제출이면 다시 맡기지 않고, 확인할 수 없는 실행으로 끝낸다. 네트워크의 머신이면 결과가
    /// 이미 왔거나 올라오는 중인지부터 본다. 끝난 실행의 기록이 지워졌으면 조회에는 없다.
    fn claim(
        &self,
        sent: &Target,
        stand: &Stand,
        link: &mut Option<Reach>,
    ) -> Result<Option<Stand>, Status> {
        self.key_used.set(true);
        let machine = sent.machine.as_str();
        let site = (machine, sent.device.as_deref());
        let awaited = sent.device.as_deref().map(|device_id| Awaited {
            machine,
            device_id,
            key: &sent.key,
        });
        if let Some(awaited) = awaited {
            match self.has_arrived(awaited) {
                Ok(true) => return Ok(Some(Stand::At(sent.accepted_by(awaited.device_id)))),
                Ok(false) => {}
                Err(why) => {
                    self.unreachable(stand, why);
                    return Ok(None);
                }
            }
        }
        let opened = match open(site, self.here, self.nodes) {
            Ok(opened) => opened,
            Err(why) => {
                self.unreachable(stand, why);
                return Ok(None);
            }
        };
        match find_run(&opened, sent) {
            // 찾은 실행은 지켜보는 쪽([`Self::watch`])이 상태를 읽고 러너를 켤지 정한다.
            Ok(Lookup::Found(at)) => {
                self.runner.reconnected();
                *link = Some(opened);
                return Ok(Some(self.settle_at(Stand::At(at))));
            }
            Ok(Lookup::Absent) => {}
            // 읽지 못한 기록이 이 제출의 실행일 수 있다.
            Ok(Lookup::Unreadable(why)) => {
                self.unreachable(stand, why);
                return Ok(None);
            }
            // 맡은 머신이 다시 시작해 그 workspace 를 잃은 경우 등이다. 또 맡기면 두 번 실행될 수 있다.
            Err(error) if meaning(&error) == Meaning::Absent => {
                return Err(Status::Lost(format!(
                    "machine {machine} may have run the task, and its run cannot be read: {error}"
                )));
            }
            Err(error) => {
                self.unreachable(stand, error.to_string());
                return Ok(None);
            }
        }
        if let Some(awaited) = awaited {
            match self.is_lost(awaited) {
                Ok(true) if sent.resend == Resend::Allowed => {}
                Ok(true) => {
                    return Err(self.unconfirmed(
                        awaited,
                        UnconfirmedCause::NoRecord,
                        "it already took this submission or its key, and has no run for it",
                    ));
                }
                // 결과가 올라오는 중이면 그 머신이 접수한 것이다.
                Ok(false) => {
                    let at = Stand::At(sent.accepted_by(awaited.device_id));
                    return Ok(Some(self.settle_at(at)));
                }
                Err(why) => {
                    self.unreachable(stand, why);
                    return Ok(None);
                }
            }
        }
        if sent.resend != Resend::Allowed {
            return Err(Status::Lost(format!(
                "machine {machine} already took this submission or its key, and lists no run for it"
            )));
        }
        // 러너를 켠 뒤로 그 머신이 다시 시작했으면 러너가 꺼져 있다.
        let on = instance(&opened).and_then(|now| {
            if now.is_none() || now != sent.runner_on {
                start_runner(&opened)?;
            }
            Ok(now)
        });
        let sent = &match on {
            Ok(runner_on) => Target {
                runner_on,
                ..sent.clone()
            },
            Err(error) => {
                self.unreachable(stand, error.to_string());
                return Ok(None);
            }
        };
        let stand = &Stand::Maybe(sent.clone());
        match submit(&opened, sent, self.params) {
            Handed::Accepted(at) => {
                *link = Some(opened);
                Ok(Some(self.settle_at(Stand::At(at))))
            }
            Handed::Busy(why) => {
                self.wait(&sent.key, format!("{machine}: {why}"));
                Ok(Some(Stand::Nowhere))
            }
            // 앞의 제출은 아직 닿지 않았을 수 있으므로 이 자리를 지킨다.
            Handed::NotTaken(why) | Handed::Unknown(why) | Handed::Unreadable(why) => {
                self.unreachable(stand, why);
                Ok(Some(stand.clone()))
            }
            Handed::LookUp(resend, why) => {
                tracing::warn!("machine {machine} must not be sent the task again: {why}");
                let sent = sent.clone();
                Ok(Some(
                    self.settle_at(Stand::Maybe(Target { resend, ..sent })),
                ))
            }
            Handed::Refused(why) => Err(Status::Failed(
                format!("machine {machine} refused the task: {why}"),
                Remote::Gone,
            )),
        }
    }

    fn watch(
        &self,
        at: &Placed,
        stand: &Stand,
        link: &mut Option<Reach>,
    ) -> Result<Option<Stand>, Status> {
        if let Some(awaited) = at.awaited() {
            return self.wait_for_result(at, awaited, stand, link);
        }
        let reached = match link.take() {
            Some(link) => Ok(link),
            None => {
                self.runner.reconnected();
                open(at.site(), self.here, self.nodes)
            }
        };
        let opened = match reached {
            Ok(opened) => opened,
            Err(why) => {
                self.unreachable(stand, why);
                return Ok(None);
            }
        };
        let view = match read_run(&opened, at) {
            Ok(view) => view,
            Err(error) if meaning(&error) == Meaning::Absent => {
                return Err(Status::Lost(format!(
                    "the run on machine {} can no longer be read: {error}",
                    at.machine
                )));
            }
            Err(error) => {
                self.unreachable(stand, error.to_string());
                return Ok(None);
            }
        };
        let Some(outcome) = outcome(&view) else {
            if let Some(why) = unknown_reason(&view) {
                return Err(Status::Lost(format!(
                    "the run on machine {} does not end by itself: its task ended with an unknown outcome: {why}",
                    at.machine
                )));
            }
            let started = needs_a_runner(&view)
                .then(|| self.runner.keep(&opened, at))
                .flatten()
                .map(Stand::At);
            let status = started.as_ref().unwrap_or(stand).working();
            self.board.set(Status::Working(status));
            *link = Some(opened);
            self.board.pause(POLL_EVERY);
            return Ok(started);
        };
        if let (Err(_), Some(why)) = (&outcome, not_admitted(&view)) {
            self.key_used.set(true);
            self.wait(self.ticket_key, format!("{}: {why}", at.machine));
            return Ok(Some(Stand::Nowhere));
        }
        // 실행이 끝났다고 답해도 그 프로세스는 아직 살아 있을 수 있다(시한이 지난 task 등).
        let remote = match settled(&opened, at) {
            Ok(true) => Remote::Gone,
            Ok(false) | Err(_) => Remote::MayRemain,
        };
        Err(match outcome {
            Ok(output) => Status::Done(output, remote),
            Err(why) => Status::Failed(format!("task on {}: {why}", at.machine), remote),
        })
    }
}

fn polled(ws: u32, ticket: Value) -> DispatchHandle {
    DispatchHandle::PolledDispatch {
        workspace_id: ws,
        poll_method: placed::RUN_METHOD.into(),
        poll_params: ticket,
        state_field: "state".into(),
        terminal_states: vec!["succeeded".into()],
        failure_states: vec!["failed".into()],
        interval_ms: 250,
        deadline_ms: None,
    }
}

/// 이 executor 가 보는 배치 task 하나.
pub(super) enum Placement {
    Flying(Flight),
    /// 재시작 뒤 넘겨받았고 아직 조회하지 않았다. 맡긴 곳은 저장된 기록에 있다.
    Restored,
    /// 이 task 는 끝났지만 맡은 머신의 실행은 남았을 수 있다.
    Leaving,
    /// 맡은 머신의 실행이 끝났거나 맡기지 못했다. 회수할 것이 없다.
    Over,
}

/// 러너가 종결을 기다리는 회수. 스레드가 확인을 마치면 참이 된다.
pub(super) type Withdrawal = Arc<AtomicBool>;

impl HostExecutor {
    /// 배치를 맡기는 task 의 회차를 시작한다. 머신을 고르는 일은 스레드가 하고, 여기서는 그 스레드를
    /// 띄우고 조회 handle 을 돌려준다.
    pub(super) fn place_on_network(
        &mut self,
        task: &Task,
        params: Value,
    ) -> Result<DispatchHandle, String> {
        let attempt = dispatch_attempt(task);
        let ticket = json!({
            "key": ticket_key(&attempt),
            "params": params,
            "attempt": attempt,
        });
        let flight = Flight::start(
            &task.id,
            &ticket,
            Stand::Nowhere,
            None,
            self.ctx.ways(),
            self.ctx.task_waker_hub.clone(),
            task.workspace_id,
        )?;
        self.placements
            .insert(task.id.clone(), Placement::Flying(flight));
        Ok(polled(task.workspace_id, ticket))
    }

    /// 재시작 뒤 넘겨받은 task 가 배치를 맡긴 것이면 기억한다. 첫 조회 전에 끝나도 회수하기 위해서다.
    pub(super) fn adopt_placement(&mut self, task: &Task) {
        if super::holdings::is_placed(task) {
            self.placements.insert(task.id.clone(), Placement::Restored);
        }
    }

    /// 저장된 handle 과 맡긴 곳. handle 이 없으면 `None` 이고, 읽지 못하면 오류다.
    fn stored_placement(
        &self,
        _ws: u32,
        id: &TaskId,
    ) -> tasty_agent::Result<Option<(Value, Stand)>> {
        let id = id.clone();
        self.ctx.with_memory(move |mem| {
            let entry = mem.get(&Scope::Global, &handle_key(&id))?;
            let Some(MemoryValue::Json(handle)) = entry.map(|entry| entry.value) else {
                return Ok(None);
            };
            let stand = Stand::recorded(&handle);
            Ok(Some((handle, stand)))
        })
    }

    /// 진행 상태를 handle 과 접수 응답에 함께 저장한다. 제출은 이 저장이 확정된 뒤에 나간다.
    fn record_placement(
        &self,
        ws: u32,
        id: &TaskId,
        ticket: &Value,
        status: &Value,
    ) -> Result<(), tasty_agent::AgentError> {
        let fresh = serde_json::to_value(polled(ws, ticket.clone())).unwrap_or(Value::Null);
        let fresh = handle_value(fresh, ticket["attempt"].as_str());
        let (id, status) = (id.clone(), status.clone());
        self.ctx.with_memory(move |mem| {
            let (scope, key) = (Scope::Global, handle_key(&id));
            let current = match mem.get(&scope, &key)?.map(|entry| entry.value) {
                Some(MemoryValue::Json(value)) => MemoryValue::Json(value),
                _ => fresh.clone(),
            };
            let MemoryValue::Json(handle) = current else {
                return Err(tasty_agent::AgentError::InvalidArgument(
                    "the handle of a placed task is not JSON".into(),
                ));
            };
            let stored = Stand::recorded(&handle);
            if forgets_the_machine(&stored, &status) {
                return Err(tasty_agent::AgentError::InvalidArgument(format!(
                    "the record names {}, and {status} does not",
                    stored.working()
                )));
            }
            let handle = MemoryValue::Json(with_placed(handle, &status));
            put_handle(mem, ws, &id, &handle)?;
            TaskStore::new(mem, HOST_OWNER).set_accepted(
                ws,
                &id,
                AcceptedResponse::capture(&status),
            )?;
            Ok(())
        })
    }

    pub(super) fn poll_network(&mut self, id: &TaskId, ws: u32, ticket: &Value) -> PollOutcome {
        if !matches!(self.placements.get(id), Some(Placement::Flying(_))) {
            let (stand, waiting) = match self.stored_placement(ws, id) {
                Ok(Some((handle, stand))) => (stand, waiting_status(&handle)),
                Ok(None) => (Stand::Nowhere, None),
                // 맡긴 곳을 모르는 채 시작하면 또 맡긴다.
                Err(e) => return self.wait_unread(id, "placement", &e),
            };
            match Flight::start(
                id,
                ticket,
                stand,
                waiting,
                self.ctx.ways(),
                self.ctx.task_waker_hub.clone(),
                ws,
            ) {
                Ok(flight) => {
                    self.placements
                        .insert(id.clone(), Placement::Flying(flight));
                }
                Err(e) => {
                    tracing::warn!("placed task {id} is not watched yet: {e}");
                    return PollOutcome::Active;
                }
            }
        }
        let Some(Placement::Flying(Flight(board))) = self.placements.get(id) else {
            return PollOutcome::Active;
        };
        let (outcome, remote) = match board.read() {
            Status::Working(status) => {
                if !board.is_recorded(&status) {
                    match self.record_placement(ws, id, ticket, &status) {
                        Ok(()) => *recover(&board.recorded) = Some(status),
                        Err(e) => tracing::warn!("placement of task {id} not recorded: {e}"),
                    }
                }
                return PollOutcome::Active;
            }
            Status::Done(output, remote) => {
                let result = TaskResult {
                    exit_code: None,
                    output: Some(output),
                    error: None,
                };
                (PollOutcome::Done(result), remote)
            }
            Status::Failed(why, remote) => (PollOutcome::Failed(why), remote),
            Status::Lost(why) => {
                let reason = format!("{DISPATCH_OUTCOME_UNKNOWN}: {why}");
                (PollOutcome::Lost(reason), Remote::MayRemain)
            }
            // 다음 회차를 열 때까지([`Self::reopen_placement`]) 같은 답을 낸다.
            Status::Unconfirmed(run) => return PollOutcome::Unconfirmed(run),
        };
        let left = match remote {
            Remote::Gone => Placement::Over,
            Remote::MayRemain => Placement::Leaving,
        };
        self.placements.insert(id.clone(), left);
        outcome
    }

    /// 이 task 를 끝내면서 맡은 머신에 실행이 남았을 수 있으면 회수를 시작한다(`true`). 점유와 handle
    /// 은 회수를 확인한 tick 에 놓는다.
    pub(super) fn withdraw_placement(&mut self, id: &TaskId) -> bool {
        match self.placements.remove(id) {
            None => return false,
            Some(Placement::Over) => {
                self.results_due.insert(id.clone());
                return false;
            }
            Some(Placement::Flying(_) | Placement::Restored | Placement::Leaving) => {}
        }
        // 이 executor 가 쥔 handle 이 아니면 남은 handle 의 정리가 회수한다.
        if !self.held_handles.contains_key(id) {
            return false;
        }
        self.withdrawals.insert(id.clone(), Withdrawal::default());
        self.press_withdrawal(id)
    }

    /// 확인하지 못한 회차를 실패로 적고 다음 회차를 열 수 있게 한다. 앞 실행의 결과를 기다리던 것을 먼저 놓고,
    /// 회차를 적는 것과 handle 을 지우는 것은 한 번에 쓴다. 앞 실행에는 멈춤을 보내지 않는다.
    pub(super) fn reopen_placement(
        &mut self,
        task: &Task,
        run: &UnconfirmedRun,
        now_ms: u64,
    ) -> tasty_agent::Result<()> {
        let (ws, id) = (task.workspace_id, task.id.clone());
        self.let_go_of(ws, &id)?;
        let attempt = task.attempt.as_ref().map(|a| a.id.clone());
        let (of, run) = (attempt.unwrap_or_default(), run.clone());
        self.ctx
            .with_memory(move |mem| -> tasty_agent::Result<()> {
                TaskStore::new(mem, HOST_OWNER).reopen_unconfirmed(ws, &id, &of, &run, now_ms)?;
                mem.delete(HOST_OWNER, &Scope::Global, &handle_key(&id), None)?;
                Ok(())
            })?;
        self.placements.insert(task.id.clone(), Placement::Over);
        self.ctx.task_waker_hub.wake_runner(ws);
        Ok(())
    }

    /// 저장된 handle 이 가리키는 실행의 결과를 더 기다리지 않는다.
    fn let_go_of(&self, ws: u32, id: &TaskId) -> tasty_agent::Result<()> {
        let Some(network) = self.ctx.network.get() else {
            return Ok(());
        };
        let Some((_, stand)) = self.stored_placement(ws, id)? else {
            return Ok(());
        };
        stand
            .awaited_key()
            .map_or(Ok(()), |key| let_go(network, key))
            .map_err(tasty_agent::AgentError::InvalidArgument)
    }

    /// 회수할 것이 없는 배치 task 의 handle 을 지우기 전에 결과를 기다리던 것을 놓는다. 놓지 못했으면 거짓이고,
    /// 그때는 handle 을 남긴다.
    pub(super) fn results_let_go(&mut self, id: &TaskId, late: bool) -> bool {
        let Some(ws) = self
            .results_due
            .contains(id)
            .then(|| self.held_handles.get(id).copied())
            .flatten()
        else {
            self.results_due.remove(id);
            return true;
        };
        match self.let_go_of(ws, id) {
            Ok(()) => {
                self.results_due.remove(id);
                true
            }
            Err(error) => {
                self.owe(id, late, "the awaited result", &error);
                false
            }
        }
    }

    /// 회수가 돌고 있지 않으면 (다시) 시작한다. 회수할 것이 없으면 거짓이다.
    fn press_withdrawal(&mut self, id: &TaskId) -> bool {
        let (Some(ws), Some(over)) = (
            self.held_handles.get(id).copied(),
            self.withdrawals.get(id).cloned(),
        ) else {
            return false;
        };
        match self.stored_placement(ws, id) {
            Ok(Some((handle, stand))) if stand != Stand::Nowhere => {
                withdraw::start(
                    &self.ctx,
                    ws,
                    id,
                    &handle,
                    stand,
                    Some(Arc::downgrade(&over)),
                );
                true
            }
            Ok(_) => {
                self.withdrawals.remove(id);
                false
            }
            Err(e) => {
                tracing::warn!("placement of task {id} not read; trying again: {e}");
                true
            }
        }
    }

    /// 맡은 머신의 실행이 끝난 것을 확인한 task.
    pub(super) fn withdrawn(&mut self) -> Vec<TaskId> {
        let ids: Vec<_> = self.withdrawals.keys().cloned().collect();
        ids.into_iter()
            .filter(|id| {
                let over = self
                    .withdrawals
                    .get(id)
                    .is_none_or(|over| over.load(Ordering::Acquire));
                if over {
                    self.withdrawals.remove(id);
                }
                over || !self.press_withdrawal(id)
            })
            .collect()
    }
}

/// 이 회차의 제출에 쓸 멱등 키. workspace·task·회차의 id 는 같은 머신에 맡기는 다른 Tasty 에서도 같을 수
/// 있으므로 무작위 값을 붙인다. 키는 제출보다 먼저 handle 에 저장되고, 다시 시작하면 저장된 것을 쓴다.
fn ticket_key(attempt: &str) -> String {
    format!("placed:{attempt}:{:032x}", rand::random::<u128>())
}

/// 저장된 handle 이 `of` 와 같은 회차의 것일 때만 맡긴 곳을 적는다. 재시도한 새 회차의 기록을 덮지 않는다.
fn write_place(
    ctx: &RunnerContext,
    _ws: u32,
    id: &TaskId,
    of: &Value,
    status: &Value,
) -> tasty_agent::Result<()> {
    let attempt = of.get(HANDLE_ATTEMPT_FIELD).cloned();
    let (key, status) = (handle_key(id), status.clone());
    ctx.with_memory(move |mem| {
        let scope = Scope::Global;
        let Some(MemoryValue::Json(stored)) = mem.get(&scope, &key)?.map(|entry| entry.value)
        else {
            return Ok(());
        };
        if stored.get(HANDLE_ATTEMPT_FIELD) == attempt.as_ref() {
            let value = MemoryValue::Json(with_placed(stored, &status));
            mem.put(HOST_OWNER, &scope, &key, &value, &PutOpts::default())?;
        }
        Ok(())
    })
}

/// handle 의 기록이 다시 고르기를 기다리던 상태면 그 값.
fn waiting_status(handle: &Value) -> Option<Value> {
    handle
        .get(PLACED_FIELD)
        .filter(|status| status["state"] == "waiting")
        .cloned()
}

/// 맡긴 곳을 적은 handle 값인가.
pub(super) fn names_a_place(stored: &MemoryValue) -> bool {
    matches!(stored, MemoryValue::Json(handle) if handle.get(PLACED_FIELD).is_some())
}

/// 맡긴 곳을 적은 handle 값.
fn with_placed(mut handle: Value, status: &Value) -> Value {
    if let Some(fields) = handle.as_object_mut() {
        fields.insert(PLACED_FIELD.into(), status.clone());
    }
    handle
}

#[cfg(test)]
#[path = "network/tests/placement_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "network/tests/node_tests.rs"]
mod node_tests;
