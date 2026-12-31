//! 머신 네트워크에 배치를 맡긴 task(`machines.run`).
//!
//! 머신을 고르고, 맡기고, 끝나기를 기다리는 일은 task 마다 스레드 하나가 한다. 요청이 블로킹이라 runner
//! tick 에서 하지 않는다. runner 는 그 스레드가 적어 둔 상태만 읽는다.
//!
//! 맡기는 것은 네트워크의 마스터뿐이다. 후보와 고르는 순서는 네트워크 노드가 정한다([`nodes`]). 맡은 머신은
//! 자기 예산 장부로 다시 판정해 받을 수 없으면 거절하고, 그러면 다음 머신으로 넘어간다. 받을 머신이 지금
//! 없으면 기다렸다 다시 고른다.
//!
//! 맡긴 뒤의 상태(머신의 이름과 기기 ID, 요청 키)는 task 의 접수 응답과 실행 handle 에 저장한다. 호스트가 다시
//! 뜨면 handle 의 기록으로 같은 실행을 이어 기다린다. 접수 응답은 조회에 보이는 사본이다. 맡긴 실행이
//! 끝나면 그 결과가 올라온다([`keyed`]).
//!
//! 한 task 는 한 머신에서 한 번만 돈다. 그래서 제출을 보내기 전에 보낼 머신을 먼저 저장하고, 답을 받지
//! 못했으면(접속 끊김, 이 호스트의 재시작) 다른 머신으로 넘어가지 않는다. 그 머신에서 멱등 키로 접수한
//! 실행을 찾고, 없을 때만 같은 키로 다시 맡긴다. 앞의 제출이 뒤늦게 닿아도 그 머신은 같은
//! 키의 같은 요청을 한 번만 실행한다. 실행을 확인할 길이 없으면 그 회차를 실패로 적고 새 키로 다시
//! 맡긴다([`Status::Unconfirmed`]).
//!
//! 이 머신의 task 가 먼저 끝나면(취소 등) 맡은 머신의 실행을 회수한다([`withdraw`]).

mod keyed;
mod machine;
pub(crate) mod nodes;
mod questions;
mod runner_watch;
pub(crate) mod withdraw;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::contract::{AcceptedResponse, FailureCode};
use tasty_agent::task::{UnconfirmedCause, UnconfirmedRun, placed};
use tasty_agent::{Task, TaskId, TaskResult, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};
use tasty_network_nodes::results::shrink_slots;
use tasty_network_nodes::upward::REPORT_BYTES;

use super::attempt_record::{HANDLE_ATTEMPT_FIELD, handle_value};
use super::holdings::put_handle;
use super::{
    DISPATCH_OUTCOME_UNKNOWN, HostExecutor, Network, RunnerContext, dispatch_attempt, handle_key,
};
use crate::task_waker::PlacementWork;
use keyed::{Waiting, let_go};
use machine::{Handed, Lookup, Node, find_run, instance, start_runner, submit};
use nodes::place;
use runner_watch::RunnerWatch;

/// 받을 머신이 없거나 머신에 닿지 못했을 때 다시 해 보기까지의 간격.
const RETRY_EVERY: Duration = Duration::from_secs(3);
/// 저장한 handle 레코드에서 맡긴 곳을 담는 키. handle 의 `kind`·`data` 옆에 둔다.
const PLACED_FIELD: &str = "placed";
/// 저장소의 기록 하나에서 자리마다의 상태 말고 쓰는 크기.
const SLOTS_ENTRY_ROOM: u64 = 4096;
/// 진행 상태에서 러너를 켠 호스트의 instance id 를 담는 키.
const RUNNER_INSTANCE_FIELD: &str = "runner_instance";
static STATUS_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 맡긴 실행이 있는 곳. 그 머신에서는 제출의 멱등 키로 가리킨다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Placed {
    /// 사람에게 보이는 이름.
    machine: String,
    device_id: String,
    key: String,
    /// 러너를 켠 때의 그 머신 호스트.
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
        let status = json!({"state": state, "machine": self.machine,
            "device_id": self.device_id, "request_key": self.key, "accepted": true});
        with_runner_on(status, self.runner_on.as_deref())
    }

    /// 저장해 둔 상태에서 읽는다. 접수를 확인하지 않은 상태면 없다.
    fn from_status(status: &Value) -> Option<Self> {
        let text = |field: &str| Some(status.get(field)?.as_str()?.to_string());
        if status["accepted"] != true {
            return None;
        }
        Some(Self {
            machine: text("machine")?,
            device_id: text("device_id")?,
            key: text("request_key")?,
            runner_on: runner_on(status),
        })
    }
}

/// 제출을 보낸 곳과 그 제출의 멱등 키.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    machine: String,
    device_id: String,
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
        let mut status = json!({"state": state, "machine": self.machine,
            "device_id": self.device_id, "request_key": self.key});
        if let Some(name) = self.resend.name() {
            status["submission"] = json!(name);
        }
        with_runner_on(status, self.runner_on.as_deref())
    }

    fn from_status(status: &Value) -> Option<Self> {
        Some(Self {
            machine: status.get("machine")?.as_str()?.to_string(),
            device_id: status.get("device_id")?.as_str()?.to_string(),
            key: status.get("request_key")?.as_str()?.to_string(),
            resend: [Resend::Ran, Resend::KeyTaken]
                .into_iter()
                .find(|known| known.name() == status["submission"].as_str())
                .unwrap_or(Resend::Allowed),
            runner_on: runner_on(status),
        })
    }

    /// 그 머신이 이 제출을 접수했다.
    fn accepted(&self) -> Placed {
        Placed {
            machine: self.machine.clone(),
            device_id: self.device_id.clone(),
            key: self.key.clone(),
            runner_on: self.runner_on.clone(),
        }
    }
}

/// 저장한 기록이 말하는 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stand {
    /// 어느 머신에도 보내지 않았다.
    Nowhere,
    /// 이 머신에 제출을 보냈거나 보내려 했다. 접수했는지는 모른다.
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
    /// 출력과 종료 코드.
    Done(Value, Option<i32>, Remote),
    /// 까닭과, 맡은 머신의 task 가 실패한 것이면 그 끝난 모양.
    Failed(String, Option<Exit>, Remote),
    /// 실행했을 수 있는데 확인할 수 없고, 다시 맡길 수도 없다.
    Lost(String),
    /// 맡긴 실행을 확인할 수 없다. 이 회차를 실패로 적고 다음 회차를 연다.
    Unconfirmed(UnconfirmedRun),
}

/// 맡은 머신에서 실패한 명령이 끝난 모양.
#[derive(Debug, Clone, PartialEq)]
struct Exit {
    /// 신호로 끝났으면 없다.
    code: Option<i32>,
    /// 표준 출력과 표준 오류의 끝부분 `{stdout?, stderr?}` 에 실패한 단계([`placed::FAILURE`])를 더한 것.
    report: Value,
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
    /// 맡은 머신이 마지막으로 올린 자리마다의 상태.
    slots: Arc<Mutex<Slots>>,
    questions: Arc<Mutex<questions::Snapshot>>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct Slots {
    latest: BTreeMap<String, Value>,
    /// 저장소에 적었는가.
    kept: bool,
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
            slots: Arc::default(),
            questions: Arc::default(),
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

    /// 맡은 머신이 올린 자리마다의 상태를 적어 둔다. 새것이면 참이다.
    fn hear(&self, slots: &BTreeMap<String, Value>) -> bool {
        let mut heard = recover(&self.slots);
        let new = !slots.is_empty() && heard.latest != *slots;
        if new {
            *heard = Slots {
                latest: slots.clone(),
                kept: false,
            };
        }
        new
    }

    /// 맡은 머신에서 조회한 자리마다의 상태가 마지막으로 들은 것과 다른가.
    fn differs(&self, states: &BTreeMap<&str, &Value>) -> bool {
        let heard = recover(&self.slots);
        let told = |id: &str| heard.latest.get(id).map(|slot| &slot["state"]);
        states.iter().any(|(id, state)| told(id) != Some(*state))
    }

    /// 아직 저장하지 않은 자리마다의 상태.
    fn unkept_slots(&self) -> Option<BTreeMap<String, Value>> {
        let heard = recover(&self.slots);
        (!heard.kept && !heard.latest.is_empty()).then(|| heard.latest.clone())
    }

    /// `slots` 를 저장했다. 그 사이 새것이 왔으면 그것은 아직 저장하지 않은 것이다.
    fn keep(&self, slots: &BTreeMap<String, Value>) {
        let mut heard = recover(&self.slots);
        heard.kept = heard.latest == *slots;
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
        nodes: Option<Network>,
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
    Stand(Stand),
    /// 지금 받을 머신이 없다.
    Wait(String),
    /// 그만두라는 요청을 받았다.
    Stopped,
}

/// 고른 순서대로 맡긴다. 받지 않은 머신은 까닭을 적고 다음 머신을 본다.
fn hand_over(
    ready: impl Iterator<Item = (String, Node)>,
    mut notes: Vec<String>,
    key: &str,
    params: &Value,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    for (name, node) in ready {
        // 제출 전의 실패는 남긴 것이 없으므로 다른 머신을 본다.
        // 호스트를 먼저 읽는다. 그 뒤에 다시 시작하면 적어 둔 것과 달라 러너를 다시 켠다.
        let runner_on = match instance(&node).and_then(|on| start_runner(&node).map(|()| on)) {
            Ok(runner_on) => runner_on,
            Err(error) => {
                notes.push(format!("{name}: {error}"));
                continue;
            }
        };
        let sent = Target {
            machine: name.clone(),
            device_id: node.device_id.clone(),
            key: key.to_string(),
            resend: Resend::Allowed,
            runner_on,
        };
        if !announce(&sent) {
            return Ok(Choice::Stopped);
        }
        // 결과는 맡긴 곳을 저장한 뒤, 제출하기 전부터 기다린다. 그래야 기다리는 키는 언제나 handle 에 적혀 있다.
        if let Err(why) = node.network.results.expect(&node.device_id, key) {
            notes.push(format!("{name}: {why}"));
            continue;
        }
        match submit(&node, &sent, params) {
            Handed::Accepted(at) => return Ok(Choice::Stand(Stand::At(at))),
            // 받았을 수 있는 머신을 두고 다른 머신에 맡기면 두 번 실행된다.
            Handed::Unknown(why) | Handed::Unreadable(why) => {
                tracing::warn!("machine {name} may have taken the task: {why}");
                return Ok(Choice::Stand(Stand::Maybe(sent)));
            }
            Handed::LookUp(resend, why) => {
                tracing::warn!("machine {name} must not be sent the task again: {why}");
                // 키를 다른 요청이 쓰고 있을 뿐이면, 이 자리를 새로 고르는 중이라 앞서 맡긴 실행은 없다.
                // 다만 버전이 바뀌어 모양이 달라진 앞의 제출일 수 있으므로 조회한 뒤에만 넘어간다.
                if resend == Resend::KeyTaken {
                    match find_run(&node, &sent) {
                        Ok(Lookup::Found(at)) => return Ok(Choice::Stand(Stand::At(at))),
                        Ok(Lookup::Absent) => {
                            notes.push(format!("{name}: {why}"));
                            continue;
                        }
                        Ok(Lookup::Unreadable(_)) | Err(_) => {}
                    }
                }
                return Ok(Choice::Stand(Stand::Maybe(Target { resend, ..sent })));
            }
            Handed::Busy(why) | Handed::NotTaken(why) => notes.push(format!("{name}: {why}")),
            Handed::Refused(why) => return Err(format!("machine {name} refused the task: {why}")),
        }
    }
    Ok(Choice::Wait(notes.join("; ")))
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
        while !self.board.stopped() {
            if let Some(next) = self.stop_first(&stand) {
                match next {
                    Ok(Some(next)) => stand = next,
                    Ok(None) => {}
                    Err(last) => return self.board.set(last),
                }
                continue;
            }
            let next = match &stand {
                Stand::Nowhere => self.choose(),
                Stand::Maybe(sent) => self.claim(sent, &stand),
                Stand::At(at) => self.wait_for_result(at, &stand),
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

    fn choose(&self) -> Result<Option<Stand>, Status> {
        let key = self.next_key();
        let choice = place(&key, self.params, self.nodes, &|sent| self.announce(sent));
        match choice.map_err(|why| Status::Failed(why, None, Remote::Gone))? {
            Choice::Stand(stand) => Ok(Some(self.settle_at(stand))),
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
    /// 말라는 답을 받은 제출이면 다시 맡기지 않고, 확인할 수 없는 실행으로 끝낸다. 결과가 이미 왔거나 올라오는
    /// 중인지도 본다. 끝난 실행의 기록이 지워졌으면 조회에는 없다.
    fn claim(&self, sent: &Target, stand: &Stand) -> Result<Option<Stand>, Status> {
        self.key_used.set(true);
        let machine = sent.machine.as_str();
        let awaited = sent.awaited();
        let unreachable = |why: String| {
            self.unreachable(stand, why);
            Ok(None)
        };
        match self.has_arrived(awaited) {
            Ok(true) => return Ok(Some(Stand::At(sent.accepted()))),
            Ok(false) => {}
            Err(why) => return unreachable(why),
        }
        let node = match Node::open(&sent.device_id, self.nodes) {
            Ok(node) => node,
            Err(why) => return unreachable(why),
        };
        match find_run(&node, sent) {
            // 찾은 실행은 결과를 기다리는 쪽([`Self::wait_for_result`])이 상태를 읽고 러너를 켤지 정한다.
            Ok(Lookup::Found(at)) => return Ok(Some(self.settle_at(Stand::At(at)))),
            Ok(Lookup::Absent) => {}
            // 읽지 못한 기록이 이 제출의 실행일 수 있다.
            Ok(Lookup::Unreadable(why)) => return unreachable(why),
            Err(error) => return unreachable(error.to_string()),
        }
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
            Ok(false) => return Ok(Some(self.settle_at(Stand::At(sent.accepted())))),
            Err(why) => return unreachable(why),
        }
        // 러너를 켠 뒤로 그 머신이 다시 시작했으면 러너가 꺼져 있다.
        let on = instance(&node).and_then(|now| {
            if now != sent.runner_on {
                start_runner(&node)?;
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
        match submit(&node, sent, self.params) {
            Handed::Accepted(at) => Ok(Some(self.settle_at(Stand::At(at)))),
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
                None,
                Remote::Gone,
            )),
        }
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
            self.ctx.network.get().cloned(),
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
            // 취소한 실행은 머신에 보내지 않는다. 제출은 이 저장이 확정된 뒤에만 나간다.
            if TaskStore::locate(&*mem, &id)?.is_some_and(|(task, _)| task.state.is_terminal()) {
                return Err(tasty_agent::AgentError::AlreadyTerminal(id.clone()));
            }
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

    /// 맡은 머신이 올린 자리마다의 상태를 저장한다. 크면 출력을 빼는데, 이 머신이 읽는 것은 나중에 뺀다. handle 이
    /// 이 회차의 것이 아니면 적지 않는다. 참이면 새로 저장했다.
    fn record_slots(
        &self,
        id: &TaskId,
        ticket: &Value,
        board: &Board,
    ) -> Result<bool, SlotsNotKept> {
        let Some(slots) = board.unkept_slots() else {
            return Ok(false);
        };
        let (id, heard) = (id.clone(), slots.clone());
        let attempt = ticket["attempt"].as_str().map(str::to_string);
        let read = placed::read_outside(&ticket["params"]);
        let kept = self
            .ctx
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                let of = attempt.as_deref();
                let handle = super::store_keys::read_handle(&*mem, 0, &id)?;
                if handle.is_none_or(|handle| handle[HANDLE_ATTEMPT_FIELD].as_str() != of) {
                    return Ok(true);
                }
                let entry = mem.config().entry_max_bytes;
                let limit = REPORT_BYTES.min(entry.saturating_sub(SLOTS_ENTRY_ROOM));
                let mut slots = heard.clone();
                if !shrink_slots(&mut slots, &read, limit) {
                    return Ok(false);
                }
                super::store_keys::write_slots(mem, &id, of, &slots)?;
                Ok(true)
            })
            .map_err(SlotsNotKept::Unanswered)?;
        if !kept {
            return Err(SlotsNotKept::TooLarge);
        }
        board.keep(&slots);
        Ok(true)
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
                self.ctx.network.get().cloned(),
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
        let status = board.read();
        if let Status::Working(status) = &status
            && !board.is_recorded(status)
        {
            match self.record_placement(ws, id, ticket, status) {
                Ok(()) => *recover(&board.recorded) = Some(status.clone()),
                Err(e) => tracing::warn!("placement of task {id} not recorded: {e}"),
            }
        }
        if matches!(status, Status::Working(_)) {
            board.record_questions(&self.ctx, id, ticket);
        }
        let kept = self.record_slots(id, ticket, board);
        let (outcome, remote) = match status {
            Status::Working(_) => {
                match kept {
                    Ok(true) => self.ctx.task_waker_hub.progressed(id),
                    Ok(false) => {}
                    Err(e) => tracing::debug!("the states of the tasks of {id} not recorded: {e}"),
                }
                return PollOutcome::Active;
            }
            // 끝을 적으면 결과를 기다리던 것을 놓으므로, 자리마다의 상태를 먼저 저장한다.
            Status::Done(..) if matches!(kept, Err(SlotsNotKept::Unanswered(_))) => {
                tracing::warn!(
                    "the end of task {id} waits until the states of its tasks are recorded"
                );
                return PollOutcome::Active;
            }
            Status::Done(_, _, remote) if kept.is_err() => {
                let why = format!("{}", SlotsNotKept::TooLarge);
                (PollOutcome::Failed(why), remote)
            }
            Status::Done(output, exit_code, remote) => {
                let result = TaskResult {
                    exit_code,
                    output: Some(output),
                    error: None,
                };
                (PollOutcome::Done(result), remote)
            }
            Status::Failed(why, None, remote) => (PollOutcome::Failed(why), remote),
            Status::Failed(why, Some(exit), remote) => {
                let result = TaskResult {
                    exit_code: exit.code,
                    output: Some(exit.report),
                    error: Some(why),
                };
                (PollOutcome::Exited(result), remote)
            }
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
    /// 회차를 적는 것과 handle 을 지우는 것은 한 번에 쓴다. 앞 실행을 멈추는 일은 여기서 하지 않는다. 멈춰야 하는
    /// 실행은 멈춘 것을 확인했거나 더 기다리지 않기로 한 뒤에 여기에 온다([`keyed`]).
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

/// 자리마다의 상태를 저장하지 못한 까닭.
#[derive(Debug)]
enum SlotsNotKept {
    /// 다시 하면 된다.
    Unanswered(tasty_agent::AgentError),
    /// 출력을 다 빼도 기록 하나에 들지 않는다.
    TooLarge,
}

impl std::fmt::Display for SlotsNotKept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unanswered(error) => error.fmt(f),
            Self::TooLarge => f.write_str("the states of its tasks are too large to be stored"),
        }
    }
}

/// 저장된 handle 이 말하는, 맡긴 실행이 있는 곳.
pub(crate) enum Whereabouts {
    /// 어느 머신에도 보내지 않았다.
    Nowhere,
    /// 이 머신에 보냈고, 접수했는지는 모른다.
    Unsure { machine: String },
    /// 접수한 머신의 기기 ID 와 요청 키.
    At { node: String, key: String },
}

pub(crate) fn whereabouts(handle: &Value) -> Whereabouts {
    match Stand::recorded(handle) {
        Stand::Nowhere => Whereabouts::Nowhere,
        Stand::Maybe(sent) => Whereabouts::Unsure {
            machine: sent.machine,
        },
        Stand::At(at) => Whereabouts::At {
            node: at.device_id,
            key: at.key,
        },
    }
}

/// 이 회차의 제출에 쓸 멱등 키. workspace·task·회차의 id 는 같은 머신에 맡기는 다른 Tasty 에서도 같을 수
/// 있으므로 무작위 값을 붙인다. 키는 제출보다 먼저 handle 에 저장되고, 다시 시작하면 저장된 것을 쓴다.
fn ticket_key(attempt: &str) -> String {
    placed::submission_key(attempt, rand::random())
}

/// [`ticket_key`] 로 만든 키에서, 맡긴 task 실행의 id. 다시 고르며 뒤에 붙인 것([`Pilot::next_key`])이 있어도 읽는다.
fn task_run_of(key: &str) -> Option<&str> {
    let (id, rest) = key.strip_prefix("placed:")?.split_once('#')?;
    let (round, random) = rest.split_once(':')?;
    let round_reads = round.parse::<u32>().is_ok();
    (!id.is_empty() && round_reads && !random.is_empty()).then_some(id)
}

/// 네트워크로 맡긴 실행의 요청 키를 이 저장소의 task 실행이 기다리는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacedKey {
    /// 저장된 handle 이 그 키의 결과를 기다린다. 멈추는 중인 것도 든다.
    Awaited,
    /// 기다리는 task 실행이 없다. 기록이 지워졌거나, 그 회차가 끝났거나, 새 회차가 다른 키로 맡겼다.
    Abandoned,
    /// 이 호스트가 만드는 모양의 키가 아니라 알 수 없다.
    Foreign,
}

/// 제출은 키를 handle 에 저장한 뒤에만 나가므로, 그 키의 실행을 본 뒤에 부르면 아직 저장되지 않은 것과 섞이지 않는다.
pub(crate) fn placed_key(
    mem: &dyn tasty_memory::MemoryStorage,
    key: &str,
) -> tasty_agent::Result<PlacedKey> {
    let Some(id) = task_run_of(key) else {
        return Ok(PlacedKey::Foreign);
    };
    let handle = super::store_keys::read_handle(mem, 0, id)?;
    let awaited = handle.is_some_and(|handle| Stand::recorded(&handle).awaited_key() == Some(key));
    Ok(if awaited {
        PlacedKey::Awaited
    } else {
        PlacedKey::Abandoned
    })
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
#[path = "network/tests/fake.rs"]
mod fake;

#[cfg(test)]
#[path = "network/tests/placement_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "network/tests/node_tests.rs"]
mod node_tests;

#[cfg(test)]
#[path = "network/tests/stop_tests.rs"]
mod stop_tests;
