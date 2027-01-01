//! 맡긴 실행의 회수. 이 머신의 task 가 끝났는데 맡은 머신의 실행은 남았을 때 그 머신에서 취소한다.
//!
//! 무엇을 어디에 맡겼는지는 저장된 기록에서 읽는다([`Stand::recorded`]). 러너가 없거나 호스트가 다시
//! 뜬 뒤에도 같은 기록으로 회수한다. 맡은 머신이 그 실행의 프로세스까지 정리한 것을 확인할 때까지
//! handle 과 점유를 남기고, 그동안 그 task 의 새 회차는 시작하지 않는다
//! ([`crate::runner_thread::settle`] 의 프로세스 정리와 같은 규칙). 확인하지 못한 것은 남은 것으로 본다.
//!
//! 취소를 한 번 보내고 결과가 올라오기를 기다린다. 그 자리는 이 머신에 있어 기다리는 동안 요청을 보내지
//! 않는다([`cancel_and_wait`]).
//!
//! 회수를 시작할 때 이 머신의 task 가 취소 상태이면 전체 취소에 slot 이 필요하다고 답한 판에만
//! 자리마다 취소를 보낸다. 그 판은 멈춘 까닭을 읽지 않으므로 재배치나 다른 회수에는 쓰지 않는다.
//!
//! 요청이 블로킹이라 task 마다 스레드 하나가 한다. 맡기는 스레드([`super::Flight`])가 아직 돌고 있으면
//! 그것이 끝난 뒤에 시작한다. 그래야 이 호스트의 제출이 회수 뒤에 나가지 않는다. 이미 보낸 제출이
//! 뒤늦게 닿는 것은 그 멱등 키를 먼저 차지해 막는다([`occupy_key`]).

use std::collections::BTreeMap;
use std::sync::Weak;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::task::placed;
use tasty_agent::{TaskId, TaskState};
use tasty_network_nodes::Progress;
use tasty_network_nodes::placement::{Failure, Stop};

use super::keyed::{POLL_EVERY, let_go};
use super::machine::{
    Handed, Lookup, Meaning, Node, Occupied, cancel_run, find_run, meaning, occupy_key, read_run,
    settled, submit,
};
use super::{Placed, RETRY_EVERY, Resend, Stand, Target, unknown_reason, write_place};
use crate::runner_host::{Network, RunnerContext};
use crate::runner_thread::settle::{BACKGROUND_CONFIRM_WAIT, Stored, finalize};
use crate::task_waker::PlacementWork;

/// 한 번 시도한 결과.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// 맡은 머신에 남은 실행이 없다.
    Over,
    /// 남은 실행이 없는데, 멈춘 것이 아니라 스스로 끝난 것이다. 결과가 있다.
    Finished,
    /// 끝나기를 기다린다. 취소를 받았거나, 그 머신이 해제를 받고 스스로 멈출 것이다.
    Ending,
    /// 확인하지 못했다.
    Unknown(String),
    /// 닿을 길이 없어 멈춘 것을 더 확인하지 않는다. 멈추라고 알리는 일은 [`resend_stops`] 가 이어서 한다.
    GivenUp,
}

/// 러너가 지켜보지 않는 handle 이 맡은 머신을 가리키면 회수를 시작하고 참을 돌려준다. 참이면 호출자는
/// handle 과 점유를 건드리지 않는다.
pub(crate) fn takes_over(ctx: &RunnerContext, ws: u32, id: &TaskId, handle: &Value) -> bool {
    if handle.pointer("/data/poll_method") != Some(&json!(placed::RUN_METHOD)) {
        return false;
    }
    match Stand::recorded(handle) {
        Stand::Nowhere => false,
        stand => {
            start(ctx, ws, id, handle, stand, None);
            true
        }
    }
}

/// 회수를 시작한다. 같은 task 의 회수가 이미 돌고 있으면 그대로 둔다.
///
/// 확인을 마치면 handle 을 지우고 점유를 반환한다. 그 일을 할 러너가 있으면(`owner` 가 살아 있으면)
/// 남겨 두고 `over` 만 세운다.
pub(super) fn start(
    ctx: &RunnerContext,
    ws: u32,
    id: &TaskId,
    handle: &Value,
    stand: Stand,
    owner: Option<Weak<std::sync::atomic::AtomicBool>>,
) {
    let Some(work) = ctx
        .task_waker_hub
        .begin_placement(ws, id, PlacementWork::Withdraw)
    else {
        return;
    };
    let (ctx, task_id, handle) = (ctx.clone(), id.clone(), handle.clone());
    let spawned = thread::Builder::new()
        .name(format!("machine-withdraw-{id}"))
        .spawn(move || {
            let _work = work;
            if !until_over(&ctx, ws, &task_id, &handle, stand) {
                return;
            }
            match owner.as_ref().and_then(Weak::upgrade) {
                Some(over) => {
                    over.store(true, Ordering::Release);
                    ctx.task_waker_hub.wake_runner(ws);
                }
                // 남으면 러너 tick 이나 다음 러너 시작이 회수를 다시 시작한다.
                None => {
                    finalize(&ctx, ws, &task_id, &Stored::of(&handle));
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!("agent task {id} (ws {ws}): withdraw thread: {error}");
    }
}

/// 남은 실행이 없는 것을 확인할 때까지 다시 시도한다. 상한을 넘기면 handle 을 남기고 그만둔다. 러너가
/// 켜져 있으면 tick 이, 아니면 다음 러너 시작이나 부팅이 다시 시작한다.
pub(super) fn until_over(
    ctx: &RunnerContext,
    ws: u32,
    id: &TaskId,
    handle: &Value,
    mut stand: Stand,
) -> bool {
    let why = match crate::runner_thread::read_task(ctx, ws, id) {
        Ok(Some(task)) if task.state == TaskState::Cancelled => Stop::Cancelled,
        Ok(_) => Stop::Run,
        Err(error) => {
            tracing::warn!(
                "agent task {id} (ws {ws}): cannot read its state for withdrawal: {error}"
            );
            Stop::Run
        }
    };
    let params = handle
        .pointer("/data/poll_params/params")
        .unwrap_or(&Value::Null);
    let deadline = Instant::now() + BACKGROUND_CONFIRM_WAIT;
    let going_on = || !ctx.scope_stopping.load(Ordering::Acquire) && Instant::now() < deadline;
    let _placing = loop {
        match ctx
            .task_waker_hub
            .begin_placement(ws, id, PlacementWork::Place)
        {
            Some(hold) => break hold,
            None if going_on() => tasty_utils::time::sleep(Duration::from_millis(50)),
            None => return false,
        }
    };
    let mut kept = match &stand {
        Stand::Maybe(sent) => sent.resend,
        Stand::Nowhere | Stand::At(_) => Resend::Allowed,
    };
    // 이 스레드가 그만두거나 호스트가 꺼져도 같은 제출을 다시 보내지 않도록 받은 즉시 저장한다.
    let mut keep = |sent: &Target| {
        if sent.resend == kept {
            return;
        }
        match write_place(ctx, ws, id, handle, &sent.status("placing")) {
            Ok(()) => kept = sent.resend,
            Err(error) => tracing::warn!(
                "agent task {id} (ws {ws}): the refusal of its submission is not recorded yet: {error}"
            ),
        }
    };
    let mut told = None;
    while going_on() {
        let done = match step(
            ctx.network.get(),
            &mut stand,
            params,
            why,
            &mut keep,
            &going_on,
        ) {
            Step::Over | Step::Finished | Step::GivenUp => released(ctx, &stand),
            other => other,
        };
        let wait = match done {
            Step::Over | Step::Finished | Step::GivenUp => return true,
            Step::Ending => POLL_EVERY,
            Step::Unknown(why) => {
                if told.as_ref() != Some(&why) {
                    tracing::warn!(
                        "agent task {id} (ws {ws}): its run on the other machine is not confirmed ended yet: {why}"
                    );
                    told = Some(why);
                }
                RETRY_EVERY
            }
        };
        let until = Instant::now() + wait;
        while going_on() && Instant::now() < until {
            tasty_utils::time::sleep(Duration::from_millis(50));
        }
    }
    false
}

/// 맡긴 실행을 멈추고 멈춘 것을 확인하는 일을 한 번 해 본다.
pub(super) fn step(
    network: Option<&Network>,
    stand: &mut Stand,
    params: &Value,
    why: Stop,
    keep: &mut dyn FnMut(&Target),
    going_on: &dyn Fn() -> bool,
) -> Step {
    // 앞의 시도에서 저장하지 못했으면 다시 저장한다.
    if let Stand::Maybe(sent) = &*stand {
        keep(sent);
    }
    let device_id = match &*stand {
        Stand::Nowhere => return Step::Over,
        Stand::Maybe(sent) => &sent.device_id,
        Stand::At(at) => &at.device_id,
    };
    let node = match Node::open(device_id, network) {
        Ok(node) => node,
        Err(why) => return Step::Unknown(why),
    };
    if let Stand::Maybe(sent) = stand {
        match accepted_run(&node, sent, params, keep) {
            Ok(Some(at)) => *stand = Stand::At(at),
            Ok(None) => return Step::Over,
            Err(error) => return Step::Unknown(error.to_string()),
        }
    }
    match &*stand {
        Stand::At(at) => cancel_and_wait(&node, at, why, going_on),
        Stand::Nowhere | Stand::Maybe(_) => Step::Over,
    }
}

/// 남은 실행이 없는 것을 확인했다. 호출자가 handle 을 지우기 전에 결과를 기다리던 것을 놓는다.
fn released(ctx: &RunnerContext, stand: &Stand) -> Step {
    match (stand.awaited_key(), ctx.network.get()) {
        (Some(key), Some(network)) => match let_go(network, key) {
            Ok(()) => Step::Over,
            Err(why) => Step::Unknown(why),
        },
        _ => Step::Over,
    }
}

/// 접수했는지 모르는 제출이 남긴 실행. `None` 이면 그 제출은 실행되지 않았고 앞으로도 실행되지 않는다.
///
/// 조회에 없다는 것만으로는 부족하다. 보낸 제출이 아직 처리되지 않았을 수 있다. 그래서 멱등 키를 먼저
/// 차지하고, 그 뒤에도 없을 때만 없다고 본다. 그 머신이 이미 아는 키면 같은 제출을 다시 보내, 새로
/// 실행하지 않고 앞의 답을 받는다. 다시 보내지 말라는 답이면 `sent` 에 적고 `keep` 으로 저장한 뒤, 그
/// 뒤로는 조회로만 확인한다.
///
/// 이미 실행됐다는 답(`Ran`)이면 접수한 실행은 조회에 나오므로, 조회에 없으면 남은 실행이 없다. 다른
/// 요청이 키를 쓴다는 답(`KeyTaken`)이면 그것이 버전이 달라 모양이 바뀐 앞의 제출이고 아직 처리 중일
/// 수 있다. 그래서 조회에 없어도 키가 만료돼 직접 차지할 때까지 확인하지 못한 것으로 둔다.
pub(super) fn accepted_run(
    node: &Node,
    sent: &mut Target,
    params: &Value,
    keep: &mut dyn FnMut(&Target),
) -> Result<Option<Placed>, Failure> {
    if let Some(at) = listed_run(node, sent)? {
        return Ok(Some(at));
    }
    if sent.resend == Resend::Ran {
        return Ok(None);
    }
    match occupy_key(node, sent)? {
        Occupied::Ours => listed_run(node, sent),
        Occupied::ByTheSubmission if sent.resend == Resend::KeyTaken => Err(Failure::NoAnswer(
            "another request holds the key of the submission".into(),
        )),
        Occupied::ByTheSubmission => match submit(node, sent, params) {
            Handed::Accepted(at) => Ok(Some(at)),
            Handed::Busy(_) | Handed::Refused(_) => Ok(None),
            Handed::NotTaken(why) | Handed::Unknown(why) | Handed::Unreadable(why) => {
                Err(Failure::NoAnswer(why))
            }
            Handed::LookUp(resend, why) => {
                sent.resend = resend;
                keep(sent);
                if resend == Resend::KeyTaken {
                    return Err(Failure::NoAnswer(why));
                }
                listed_run(node, sent)
            }
        },
    }
}

/// 조회에 나온 실행. 읽지 못한 기록이 있으면 그것이 이 제출의 실행일 수 있으므로 없다고 하지 않고 오류다.
fn listed_run(node: &Node, sent: &Target) -> Result<Option<Placed>, Failure> {
    match find_run(node, sent)? {
        Lookup::Found(at) => Ok(Some(at)),
        Lookup::Absent => Ok(None),
        Lookup::Unreadable(why) => Err(Failure::NoAnswer(why)),
    }
}

/// 맡긴 실행을 끝낸다. 취소를 한 번 보내고 [`RETRY_EVERY`] 동안 결과가 올라오기를 기다린다.
/// 결과가 왔다는 것은 실행이 끝났다는 뜻일 뿐이라, 그 프로세스와 같은 키의 다른 실행까지 정리됐는지는 따로
/// 확인한다([`tidied`]). 결과를 기다리는
/// 키가 아니면(이미 놓은 뒤 꺼진 경우) 상태를 물어 정한다.
pub(super) fn cancel_and_wait(
    node: &Node,
    at: &Placed,
    why: Stop,
    going_on: &dyn Fn() -> bool,
) -> Step {
    let results = &node.network.results;
    match results.progress(&at.key) {
        Ok(Progress::Ended(_)) => return tidied(node, at, why),
        // 정리까지 확인하고 알린 것이다.
        Ok(Progress::Stopped) => return Step::Over,
        Ok(Progress::Stopping { give_up: true }) => return Step::GivenUp,
        Ok(Progress::Open(_) | Progress::Stopping { .. } | Progress::NotExpected) | Err(_) => {}
    }
    // 해제를 받은 머신이 스스로 멈추고 알린다. 취소가 해제보다 먼저 닿으면 그 알림이 오지 않을 수 있다.
    if results.is_leaving(&at.device_id) {
        return Step::Ending;
    }
    let cancelled = cancel_run(node, at, why);
    if let Err(error) = &cancelled {
        match meaning(error) {
            Meaning::Absent => return Step::Over,
            Meaning::NotTaken | Meaning::Unknown => return Step::Unknown(error.to_string()),
            // 이미 끝난 실행이면 거절한다. 남았는지는 아래에서 정한다.
            _ => {}
        }
    }
    let until = Instant::now() + RETRY_EVERY;
    while going_on() && Instant::now() < until {
        match results.wait(&at.key, POLL_EVERY) {
            Ok(Progress::Ended(_)) => return tidied(node, at, why),
            Ok(Progress::Stopped) => return Step::Over,
            Ok(Progress::Stopping { give_up: true }) => return Step::GivenUp,
            Ok(Progress::Open(_) | Progress::Stopping { .. }) => {}
            Ok(Progress::NotExpected) | Err(_) => break,
        }
    }
    judged(node, at, why, cancelled)
}

/// 멈춘 것을 확인하지 못한 채 다음 회차를 연 실행마다, 한 번씩 상태를 묻고 멈추라고 알린다. 멈춰서 정리까지
/// 끝났으면 더 알리지 않는다. 그 머신에 실행이 없거나 결과 불명으로 남았으면 다시 물어도 같은 답이므로 역시 더
/// 알리지 않는다. 함께 맡긴 다른 task 가 돌 수 있으면 결과 불명이 있어도 멈추라고 알린다. 요청을 보내고 답을 기다린다.
pub(crate) fn resend_stops(network: &Network) {
    let left = match network.results.stops_left() {
        Ok(left) => left,
        Err(why) => return tracing::warn!("the runs that still have to stop are not known: {why}"),
    };
    for (device_id, key) in left {
        let node = Node {
            network: network.clone(),
            device_id: device_id.clone(),
        };
        let at = Placed {
            machine: device_id,
            device_id: node.device_id.clone(),
            key,
            runner_on: None,
        };
        let over = match read_run(&node, &at) {
            Ok(None) => true,
            Ok(Some(view)) if unknown_reason(&view).is_some() && !others_may_run(&view) => true,
            Ok(Some(view)) if view["workflow"]["state"] == "finished" => {
                matches!(tidied(&node, &at, Stop::Run), Step::Over)
            }
            Ok(Some(_)) => {
                if let Err(error) = cancel_run(&node, &at, Stop::Run) {
                    tracing::debug!(
                        "machine {}: its run was not told to stop: {error}",
                        at.machine
                    );
                }
                false
            }
            // 다음에 다시 알린다.
            Err(_) => false,
        };
        if over && let Err(why) = network.results.confirm_stop(&at.device_id, &at.key) {
            tracing::warn!(
                "machine {}: the end of its run is not recorded yet: {why}",
                at.machine
            );
        }
    }
}

/// 끝난 실행의 프로세스까지 정리됐는가. 끝난 것은 그 키의 실행 하나이고, 같은 키의 다른 실행이 열려 있을 수 있다.
/// 정리되지 않았으면 취소를 보내 그것도 닫는다. 이미 끝난 실행은 취소를 받지 않으므로 그 결과는 그대로다.
pub(super) fn tidied(node: &Node, at: &Placed, why: Stop) -> Step {
    let left = match settled(node, at) {
        Ok(true) => return Step::Over,
        Ok(false) => cancel_run(node, at, why),
        Err(error) => Err(error),
    };
    match left {
        Ok(()) => Step::Ending,
        Err(error) => Step::Unknown(error.to_string()),
    }
}

/// job 의 조회에서 그 실행이 돌리는 자리. 끝난 모양만 받는 자리는 뺀다.
pub(super) fn own_slots(job: &Value) -> impl Iterator<Item = &Value> {
    let slots = job["slots"].as_array().into_iter().flatten();
    slots.filter(|slot| slot["work"]["kind"] != "given")
}

/// 실행의 조회(`view`)에서 그 실행이 돌리는 자리마다의 상태. 자리가 하나뿐이면 비어 있다.
pub(super) fn states_together(view: &Value) -> BTreeMap<&str, &Value> {
    let jobs = view["workflow"]["jobs"].as_array().into_iter().flatten();
    let own = jobs.flat_map(own_slots);
    let states: BTreeMap<_, _> = own
        .filter_map(|slot| Some((slot["id"].as_str()?, &slot["state"])))
        .collect();
    if states.len() < 2 {
        return BTreeMap::new();
    }
    states
}

/// 결과를 모르는 자리가 있는 실행(`view`)에서 다른 자리가 아직 돌 수 있는가.
pub(super) fn others_may_run(view: &Value) -> bool {
    view["workflow"]["state"] != "finished" && !states_together(view).is_empty()
}

/// 끝난 실행의 조회(`view`)가 멈춰서 끝난 것인가. [`tasty_network_nodes::Report::was_stopped`]와 같은 판정이다.
pub(super) fn was_stopped(view: &Value) -> bool {
    let jobs = view["workflow"]["jobs"].as_array().into_iter().flatten();
    jobs.flat_map(own_slots)
        .any(|slot| slot["state"] == "cancelled" && slot["cancel_cause"] == "stopped")
}

/// 취소를 보낸 뒤의 상태를 물어 정한다.
fn judged(node: &Node, at: &Placed, why: Stop, cancelled: Result<(), Failure>) -> Step {
    match (read_run(node, at), cancelled) {
        // 실행이 없으면 끝난 것이다.
        (Ok(None), _) => Step::Over,
        (Ok(Some(view)), _) if view["workflow"]["state"] == "finished" => {
            match tidied(node, at, why) {
                Step::Over if !was_stopped(&view) => Step::Finished,
                tidied => tidied,
            }
        }
        (Ok(Some(_)), Ok(())) => Step::Ending,
        (Ok(Some(_)), Err(error)) | (Err(error), _) => Step::Unknown(error.to_string()),
    }
}
