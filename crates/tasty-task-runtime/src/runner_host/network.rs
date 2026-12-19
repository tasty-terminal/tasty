//! 머신 네트워크에 배치를 맡긴 task(`machines.run`).
//!
//! 머신을 고르고, 맡기고, 끝나기를 기다리는 일은 task 마다 스레드 하나가 한다. 접속(SSH)과 요청이
//! 블로킹이라 runner tick 에서 하지 않는다. runner 는 그 스레드가 적어 둔 상태만 읽는다.
//!
//! 후보는 머신 목록에 있는 것뿐이다. 이 머신 자신도 목록에 올려 두었을 때만 후보가 된다.
//!
//! 고르는 규칙: 등록된 머신 가운데 task 의 라벨을 모두 가진 것만 후보다. 후보마다 한도와 지금 쓰는
//! 양을 물어, 요청을 더 받고도 한도 안인 머신을 남는 비율이 큰 순서로 시도한다. 맡은 머신은 자기
//! 예산 장부로 다시 판정해 받을 수 없으면 거절하고, 그러면 다음 머신으로 넘어간다. 받을 머신이 지금
//! 없으면 기다렸다 다시 고른다.
//!
//! 맡긴 뒤의 상태(머신·workspace·실행 id)는 task 의 접수 응답으로 저장한다. 호스트가 다시 뜨면 그
//! 기록으로 같은 실행을 이어 기다린다. 맡긴 직후 기록 전에 꺼졌다면 같은 멱등 키로 다시 맡긴다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::contract::AcceptedResponse;
use tasty_agent::task::workflow::placed;
use tasty_agent::{Task, TaskId, TaskResult, TaskStore};
use tasty_ipc::host_call::{HostIpcInjector, InjectError};
use tasty_machines::{CallError, Capacity, Link, Machine, Machines, Usage};
use tasty_memory::HOST_OWNER;

use super::{HostExecutor, dispatch_attempt};

/// 맡은 머신에서 task 를 돌리는 workspace 의 이름. 없으면 만든다.
pub(crate) const REMOTE_WORKSPACE: &str = "remote-tasks";
/// 맡긴 실행의 상태를 묻는 간격.
const POLL_EVERY: Duration = Duration::from_millis(500);
/// 받을 머신이 없거나 머신에 닿지 못했을 때 다시 해 보기까지의 간격.
const RETRY_EVERY: Duration = Duration::from_secs(3);
static STATUS_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 맡긴 실행이 있는 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Placed {
    machine: String,
    workspace_id: u32,
    /// 그 머신의 workflow id(`w:<실행 id>`).
    workflow: String,
    run_id: String,
}

impl Placed {
    fn status(&self, state: &str) -> Value {
        json!({"state": state, "machine": self.machine, "workspace_id": self.workspace_id,
               "workflow": self.workflow, "run_id": self.run_id})
    }

    /// 저장해 둔 상태에서 읽는다. 아직 맡기지 않은 상태(`waiting`)면 없다.
    fn from_status(status: &Value) -> Option<Self> {
        Some(Self {
            machine: status.get("machine")?.as_str()?.to_string(),
            workspace_id: u32::try_from(status.get("workspace_id")?.as_u64()?).ok()?,
            workflow: status.get("workflow")?.as_str()?.to_string(),
            run_id: status.get("run_id")?.as_str()?.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Status {
    /// 진행 중. 값은 조회에 보일 상태다.
    Working(Value),
    Done(Value),
    Failed(String),
}

/// 배치를 맡긴 task 하나의 진행.
pub(super) struct Flight {
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    /// 저장소에 마지막으로 적은 상태.
    recorded: Option<Value>,
}

impl Flight {
    fn start(
        id: &TaskId,
        ticket: &Value,
        resume: Option<Placed>,
        here: Option<HostIpcInjector>,
        hub: Arc<crate::task_waker::TaskWakerHub>,
        ws: u32,
    ) -> Result<Self, String> {
        let status = Arc::new(Mutex::new(Status::Working(json!({"state": "placing"}))));
        let stop = Arc::new(AtomicBool::new(false));
        let (cell, flag, ticket) = (status.clone(), stop.clone(), ticket.clone());
        thread::Builder::new()
            .name(format!("machine-task-{id}"))
            .spawn(move || {
                fly(&ticket, resume, &cell, &flag, here.as_ref());
                hub.wake_runner(ws);
            })
            .map_err(|e| format!("machine task thread: {e}"))?;
        Ok(Self {
            status,
            stop,
            recorded: None,
        })
    }

    fn read(&self) -> Status {
        tasty_utils::poison::recover_mutex(
            self.status.lock(),
            "machine task status",
            &STATUS_POISON_REPORTED,
        )
        .clone()
    }

    /// 그만둔다. 이미 맡긴 실행이 있으면 스레드가 그 머신에 취소를 보내고 끝난다.
    pub(super) fn cancel(self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn set(cell: &Mutex<Status>, status: Status) {
    *tasty_utils::poison::recover_mutex(
        cell.lock(),
        "machine task status",
        &STATUS_POISON_REPORTED,
    ) = status;
}

/// 멈춤 요청을 보며 쉰다.
fn pause(stop: &AtomicBool, total: Duration) {
    let step = Duration::from_millis(100);
    let mut left = total;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let nap = left.min(step);
        tasty_utils::time::sleep(nap);
        left -= nap;
    }
}

/// 이 머신 자신에게 보내는 요청 하나를 기다리는 상한.
const HERE_TIMEOUT: Duration = Duration::from_secs(30);

/// 머신 하나의 Tasty 에 닿는 길. 다른 머신은 프로필이 정한 통로로, 이 머신 자신은 이 프로세스의 IPC
/// 큐로 닿는다(자기 포트를 찾아 다시 접속하지 않는다).
enum Reach {
    Link(Box<Link>),
    Here(HostIpcInjector),
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(link) => link.fmt(f),
            Self::Here(_) => f.write_str("Here"),
        }
    }
}

impl Reach {
    fn to(machine: &Machine, here: Option<&HostIpcInjector>) -> Result<Self, String> {
        if machine.this_machine {
            here.cloned()
                .map(Self::Here)
                .ok_or_else(|| "this machine's IPC is not ready".to_string())
        } else {
            Link::open(&machine.profile)
                .map(|link| Self::Link(Box::new(link)))
                .map_err(|e| format!("{e:#}"))
        }
    }

    fn request(&self, method: &str, params: Value, key: Option<&str>) -> Result<Value, CallError> {
        match self {
            Self::Link(link) => link.request(method, params, key),
            Self::Here(host) => host
                .dispatch_keyed(method, params, HERE_TIMEOUT, key)
                .map_err(|error| match error {
                    InjectError::Rpc {
                        code,
                        message,
                        data,
                    } => CallError::Refused {
                        code: i64::from(code),
                        message,
                        data,
                    },
                    other => CallError::Unreachable(other.to_string()),
                }),
        }
    }

    fn capacity(&self) -> Result<Capacity, String> {
        let view = self
            .request("agent.budget_list", json!({}), None)
            .map_err(|e| e.to_string())?;
        serde_json::from_value(view).map_err(|e| format!("agent.budget_list: {e}"))
    }
}

fn open(machine: &str, here: Option<&HostIpcInjector>) -> Result<Reach, String> {
    let list = Machines::path()
        .and_then(|path| Machines::load_from(&path))
        .map_err(|e| e.to_string())?;
    let entry = list
        .get(machine)
        .ok_or_else(|| format!("machine {machine} is no longer registered"))?;
    Reach::to(entry, here)
}

/// task 를 돌릴 workspace 의 id. 그 이름의 workspace 가 없으면 만든다.
fn workspace(link: &Reach) -> Result<u32, CallError> {
    let list = link.request("workspace.list", json!({}), None)?;
    let found = list.as_array().into_iter().flatten().find_map(|row| {
        (row.get("name")?.as_str()? == REMOTE_WORKSPACE)
            .then(|| row.get("id")?.as_u64())
            .flatten()
    });
    let id = match found {
        Some(id) => id,
        None => link
            .request("workspace.create", json!({"name": REMOTE_WORKSPACE}), None)?
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| CallError::Unreachable("workspace.create answered no id".into()))?,
    };
    u32::try_from(id).map_err(|_| CallError::Unreachable("workspace id out of range".into()))
}

/// 머신 하나에 맡긴다. 그 머신이 지금 받을 수 없다고 답하면 `Ok(None)` 이다.
fn hand_over(link: &Reach, key: &str, params: &Value) -> Result<Option<Placed>, CallError> {
    let workspace_id = workspace(link)?;
    link.request(
        "agent.task_run",
        json!({"workspace_id": workspace_id, "action": "start"}),
        None,
    )?;
    let request =
        placed::submission(params, workspace_id).map_err(|message| CallError::Refused {
            code: 0,
            message,
            data: None,
        })?;
    let answer = link.request("agent.workflow_submit", request, Some(key))?;
    if answer.get("admission") == Some(&json!("busy")) {
        return Ok(None);
    }
    let field = |name: &str| {
        answer
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| CallError::Unreachable(format!("workflow_submit answered no {name}")))
    };
    Ok(Some(Placed {
        machine: String::new(),
        workspace_id,
        workflow: field("id")?,
        run_id: field("run_id")?,
    }))
}

/// 머신을 골라 맡긴다. 바깥 `Err` 는 기다려도 풀리지 않는 실패이고, 안쪽 `Err` 는 지금 받을 머신이
/// 없는 이유다.
fn place(
    key: &str,
    params: &Value,
    here: Option<&HostIpcInjector>,
) -> Result<Result<(Placed, Reach), String>, String> {
    let list = Machines::path()
        .and_then(|path| Machines::load_from(&path))
        .map_err(|e| e.to_string())?;
    place_among(&list, key, params, here)
}

fn place_among(
    list: &Machines,
    key: &str,
    params: &Value,
    here: Option<&HostIpcInjector>,
) -> Result<Result<(Placed, Reach), String>, String> {
    let labels: Vec<&str> = params
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let demand = match params.get("resources") {
        None | Some(Value::Null) => Usage::default(),
        Some(resources) => {
            let amount = tasty_agent::budget::units::parse_request(resources)?;
            Usage {
                cpu_millis: amount.cpu_millis,
                memory_mib: amount.memory_mib,
            }
        }
    };
    let candidates: Vec<_> = list
        .iter()
        .filter(|(_, machine)| {
            labels
                .iter()
                .all(|want| machine.labels.iter().any(|has| has == want))
        })
        .collect();
    if candidates.is_empty() {
        return Err(if list.is_empty() {
            "no machine is registered (tasty tool machine add)".to_string()
        } else {
            format!("no registered machine has the labels {labels:?}")
        });
    }
    let mut notes = Vec::new();
    let mut ranked = Vec::new();
    for (name, machine) in candidates {
        match Reach::to(machine, here).and_then(|link| link.capacity().map(|c| (link, c))) {
            Ok((link, capacity)) => match capacity.headroom_after(demand) {
                Some(headroom) => ranked.push((headroom, name, link)),
                None => notes.push(format!("{name}: over its limit")),
            },
            Err(error) => notes.push(format!("{name}: {error}")),
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    for (_, name, link) in ranked {
        match hand_over(&link, key, params) {
            Ok(Some(placed)) => {
                let placed = Placed {
                    machine: name.to_string(),
                    ..placed
                };
                return Ok(Ok((placed, link)));
            }
            Ok(None) => notes.push(format!("{name}: busy")),
            Err(CallError::Refused { message, .. }) => {
                return Err(format!("machine {name} refused the task: {message}"));
            }
            Err(CallError::Unreachable(why)) => notes.push(format!("{name}: {why}")),
        }
    }
    Ok(Err(notes.join("; ")))
}

/// 맡긴 실행의 조회 응답에서 끝났는지 읽는다. 끝나지 않았으면 `None` 이다.
fn outcome(view: &Value) -> Option<Result<Value, String>> {
    let run = view.get("run")?;
    if run.get("state")? != "finished" {
        return None;
    }
    let job = &run["jobs"][0];
    let state = job["state"].as_str().unwrap_or("unknown");
    if state != "succeeded" {
        let mut detail = job["result"].to_string();
        if detail.len() > 600 {
            let mut cut = 600;
            while !detail.is_char_boundary(cut) {
                cut -= 1;
            }
            detail.truncate(cut);
        }
        return Some(Err(format!("{state}: {detail}")));
    }
    Some(
        job["result"]["outputs"]
            .get(placed::REMOTE_TASK_OUTPUT)
            .cloned()
            .ok_or_else(|| "the run finished without an output".to_string()),
    )
}

/// 맡긴 실행을 그 머신에서 취소한다. 닿지 못하면 기록만 남긴다.
fn withdraw(placed: &Placed, link: Option<Reach>, here: Option<&HostIpcInjector>) {
    let link = match link.map_or_else(|| open(&placed.machine, here), Ok) {
        Ok(link) => link,
        Err(error) => {
            tracing::warn!("task on {} not cancelled: {error}", placed.machine);
            return;
        }
    };
    let id = format!("{}.{}", placed.run_id, placed::REMOTE_TASK);
    if let Err(error) = link.request(
        "agent.task_cancel",
        json!({"workspace_id": placed.workspace_id, "id": id}),
        None,
    ) {
        tracing::warn!("task on {} not cancelled: {error}", placed.machine);
    }
}

fn fly(
    ticket: &Value,
    mut placed: Option<Placed>,
    cell: &Mutex<Status>,
    stop: &AtomicBool,
    here: Option<&HostIpcInjector>,
) {
    let key = ticket["key"].as_str().unwrap_or_default();
    let params = &ticket["params"];
    let mut link: Option<Reach> = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            if let Some(placed) = &placed {
                withdraw(placed, link.take(), here);
            }
            return;
        }
        let Some(at) = &placed else {
            match place(key, params, here) {
                Ok(Ok((found, opened))) => {
                    set(cell, Status::Working(found.status("running")));
                    placed = Some(found);
                    link = Some(opened);
                }
                Ok(Err(reason)) => {
                    set(
                        cell,
                        Status::Working(json!({"state": "waiting", "reason": reason})),
                    );
                    pause(stop, RETRY_EVERY);
                }
                Err(fatal) => return set(cell, Status::Failed(fatal)),
            }
            continue;
        };
        let reached = match link.take() {
            Some(link) => Ok(link),
            None => open(&at.machine, here),
        };
        let asked = reached.and_then(|opened| {
            let answer = opened.request(
                "agent.workflow_get",
                json!({"workspace_id": at.workspace_id, "id": at.workflow, "format": "json"}),
                None,
            );
            match answer {
                Ok(view) => {
                    link = Some(opened);
                    Ok(Ok(view))
                }
                Err(CallError::Refused { message, .. }) => Ok(Err(message)),
                Err(CallError::Unreachable(why)) => Err(why),
            }
        });
        match asked {
            Ok(Ok(view)) => match outcome(&view) {
                None => pause(stop, POLL_EVERY),
                Some(Ok(output)) => return set(cell, Status::Done(output)),
                Some(Err(why)) => {
                    return set(
                        cell,
                        Status::Failed(format!("task on {}: {why}", at.machine)),
                    );
                }
            },
            Ok(Err(refused)) => {
                return set(
                    cell,
                    Status::Failed(format!("task on {}: {refused}", at.machine)),
                );
            }
            Err(why) => {
                let mut status = at.status("unreachable");
                status["reason"] = json!(why);
                set(cell, Status::Working(status));
                pause(stop, RETRY_EVERY);
            }
        }
    }
}

impl HostExecutor {
    /// 배치를 맡기는 task 의 회차를 시작한다. 머신을 고르는 일은 스레드가 하고, 여기서는 그 스레드를
    /// 띄우고 조회 handle 을 돌려준다.
    pub(super) fn place_on_network(
        &mut self,
        task: &Task,
        params: Value,
    ) -> Result<DispatchHandle, String> {
        let attempt = dispatch_attempt(task)
            .ok_or("a task placed on the network needs contract_version 2")?;
        let ticket = json!({
            "key": format!("placed:{}:{}:{attempt}", task.workspace_id, task.id),
            "params": params,
        });
        let flight = Flight::start(
            &task.id,
            &ticket,
            None,
            self.ctx.host_ipc.get().cloned(),
            self.ctx.task_waker_hub.clone(),
            task.workspace_id,
        )?;
        self.placements.insert(task.id.clone(), flight);
        Ok(DispatchHandle::PolledDispatch {
            workspace_id: task.workspace_id,
            poll_method: placed::RUN_METHOD.into(),
            poll_params: ticket,
            state_field: "state".into(),
            terminal_states: vec!["succeeded".into()],
            failure_states: vec!["failed".into()],
            interval_ms: 250,
            deadline_ms: None,
        })
    }

    /// 이 task 가 저장해 둔 맡긴 곳. 호스트가 다시 뜬 뒤 이어 기다릴 때 읽는다.
    fn recorded_placement(&self, ws: u32, id: &TaskId) -> Option<Placed> {
        let (seq, id) = (self.ctx.agent_seq.clone(), id.clone());
        let task = self
            .ctx
            .with_memory(move |mem| TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(ws, &id))
            .ok()
            .flatten()?;
        Placed::from_status(task.accepted.as_ref()?.response.as_ref()?)
    }

    pub(super) fn poll_network(&mut self, id: &TaskId, ws: u32, ticket: &Value) -> PollOutcome {
        if !self.placements.contains_key(id) {
            let resume = self.recorded_placement(ws, id);
            match Flight::start(
                id,
                ticket,
                resume,
                self.ctx.host_ipc.get().cloned(),
                self.ctx.task_waker_hub.clone(),
                ws,
            ) {
                Ok(flight) => {
                    self.placements.insert(id.clone(), flight);
                }
                Err(e) => return PollOutcome::Failed(e),
            }
        }
        let Some(flight) = self.placements.get_mut(id) else {
            return PollOutcome::Active;
        };
        match flight.read() {
            Status::Working(status) => {
                if flight.recorded.as_ref() != Some(&status) {
                    let (seq, task_id) = (self.ctx.agent_seq.clone(), id.clone());
                    let accepted = AcceptedResponse::capture(&status);
                    let stored = self.ctx.with_memory(move |mem| {
                        TaskStore::new(mem, HOST_OWNER, seq.as_ref()).set_accepted(
                            ws,
                            &task_id,
                            accepted.clone(),
                        )
                    });
                    match stored {
                        Ok(_) => flight.recorded = Some(status),
                        Err(e) => tracing::warn!("placement of task {id} not recorded: {e}"),
                    }
                }
                PollOutcome::Active
            }
            Status::Done(output) => {
                self.placements.remove(id);
                PollOutcome::Done(TaskResult {
                    exit_code: None,
                    output: Some(output),
                    error: None,
                })
            }
            Status::Failed(why) => {
                self.placements.remove(id);
                PollOutcome::Failed(why)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_status_names_where_the_run_is_and_waiting_names_nowhere() {
        let placed = Placed {
            machine: "box".into(),
            workspace_id: 4,
            workflow: "w:abc".into(),
            run_id: "abc".into(),
        };
        assert_eq!(Placed::from_status(&placed.status("running")), Some(placed));
        assert_eq!(
            Placed::from_status(&json!({"state": "waiting", "reason": "box: busy"})),
            None
        );
    }

    #[test]
    fn outcome_reads_a_finished_run_and_nothing_before_that() {
        assert_eq!(
            outcome(&json!({"run": {"state": "running", "jobs": []}})),
            None
        );
        let done = json!({"run": {"state": "finished", "jobs": [
            {"state": "succeeded", "result": {"outputs": {"output": {"ok": true}}}}]}});
        assert_eq!(outcome(&done), Some(Ok(json!({"ok": true}))));
        let failed = json!({"run": {"state": "finished", "jobs": [
            {"state": "failed", "result": {"outputs": {}}}]}});
        assert!(outcome(&failed).is_some_and(|r| r.is_err_and(|e| e.starts_with("failed"))));
    }

    #[test]
    fn placing_fails_at_once_when_no_registered_machine_can_ever_match() {
        let mut list = Machines::default();
        let none = place_among(&list, "k", &json!({"labels": []}), None).unwrap_err();
        assert!(none.contains("no machine is registered"), "{none}");
        list.add(
            "box",
            tasty_machines::Machine {
                profile: "p".into(),
                this_machine: false,
                labels: vec!["linux".into()],
            },
        )
        .unwrap();
        let wrong = place_among(&list, "k", &json!({"labels": ["mac"]}), None).unwrap_err();
        assert!(wrong.contains("mac"), "{wrong}");
        let bad = place_among(
            &list,
            "k",
            &json!({"labels": [], "resources": {"disk": "1"}}),
            None,
        )
        .unwrap_err();
        assert!(bad.contains("disk"), "{bad}");
    }
}
