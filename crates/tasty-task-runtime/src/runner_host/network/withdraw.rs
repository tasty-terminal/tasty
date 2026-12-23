//! 맡긴 실행의 회수. 이 머신의 task 가 끝났는데 맡은 머신의 실행은 남았을 때 그 머신에서 취소한다.
//!
//! 무엇을 어디에 맡겼는지는 저장된 기록에서 읽는다([`Stand::recorded`]). 러너가 없거나 호스트가 다시
//! 뜬 뒤에도 같은 기록으로 회수한다. 맡은 머신이 그 실행의 프로세스까지 정리한 것을 확인할 때까지
//! handle 과 점유를 남기고, 그동안 그 task 의 새 회차는 시작하지 않는다
//! ([`crate::runner_thread::settle`] 의 프로세스 정리와 같은 규칙). 확인하지 못한 것은 남은 것으로 본다.
//!
//! 네트워크의 머신에는 취소를 한 번 보내고 결과가 올라오기를 기다린다. 그 자리는 이 머신에 있어 기다리는 동안
//! 요청을 보내지 않는다([`cancel_and_wait`]).
//!
//! 접속이 블로킹이라 task 마다 스레드 하나가 한다. 맡기는 스레드([`super::Flight`])가 아직 돌고 있으면
//! 그것이 끝난 뒤에 시작한다. 그래야 이 호스트의 제출이 회수 뒤에 나가지 않는다. 이미 보낸 제출이
//! 뒤늦게 닿는 것은 그 멱등 키를 먼저 차지해 막는다([`occupy_key`]).

use std::sync::Weak;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::TaskId;
use tasty_agent::task::placed;
use tasty_machines::CallError;
use tasty_network_nodes::Progress;

use super::keyed::let_go;
use super::machine::{
    Handed, Lookup, Meaning, Occupied, Reach, cancel_run, find_run, meaning, occupy_key, open,
    read_run, settled, submit,
};
use super::{POLL_EVERY, Placed, RETRY_EVERY, Resend, Stand, Target, write_place};
use crate::runner_host::{Network, RunnerContext};
use crate::runner_thread::settle::{BACKGROUND_CONFIRM_WAIT, Stored, finalize};
use crate::task_waker::PlacementWork;

/// 한 번 시도한 결과.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// 맡은 머신에 남은 실행이 없다.
    Over,
    /// 취소를 받았고 끝나기를 기다린다.
    Ending,
    /// 확인하지 못했다.
    Unknown(String),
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
        let done = match step(ctx, &mut stand, params, &mut keep, &going_on) {
            Step::Over => released(ctx, &stand),
            other => other,
        };
        let wait = match done {
            Step::Over => return true,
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

fn step(
    ctx: &RunnerContext,
    stand: &mut Stand,
    params: &Value,
    keep: &mut dyn FnMut(&Target),
    going_on: &dyn Fn() -> bool,
) -> Step {
    // 앞의 시도에서 저장하지 못했으면 다시 저장한다.
    if let Stand::Maybe(sent) = &*stand {
        keep(sent);
    }
    let Some(site) = stand.site() else {
        return Step::Over;
    };
    let link = match open(site, ctx.host_ipc.get(), ctx.network.get()) {
        Ok(link) => link,
        Err(why) => return Step::Unknown(why),
    };
    if let Stand::Maybe(sent) = stand {
        match accepted_run(&link, sent, params, keep) {
            Ok(Some(at)) => *stand = Stand::At(at),
            Ok(None) => return Step::Over,
            Err(error) => return unconfirmed(&error),
        }
    }
    match &*stand {
        Stand::At(at) => match (at.awaited(), ctx.network.get()) {
            (Some(awaited), Some(network)) => {
                cancel_and_wait(network, &link, at, awaited.key, going_on)
            }
            _ => cancel(&link, at),
        },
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

/// 실행이 없다는 답만 끝난 것으로 읽는다.
fn unconfirmed(error: &CallError) -> Step {
    match meaning(error) {
        Meaning::Absent => Step::Over,
        _ => Step::Unknown(error.to_string()),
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
    link: &Reach,
    sent: &mut Target,
    params: &Value,
    keep: &mut dyn FnMut(&Target),
) -> Result<Option<Placed>, CallError> {
    if let Some(at) = listed_run(link, sent)? {
        return Ok(Some(at));
    }
    if sent.resend == Resend::Ran {
        return Ok(None);
    }
    match occupy_key(link, sent)? {
        Occupied::Ours => listed_run(link, sent),
        Occupied::ByTheSubmission if sent.resend == Resend::KeyTaken => Err(
            CallError::Unreachable("another request holds the key of the submission".into()),
        ),
        Occupied::ByTheSubmission => match submit(link, sent, params) {
            Handed::Accepted(at) => Ok(Some(at)),
            Handed::Busy(_) | Handed::Refused(_) => Ok(None),
            Handed::NotTaken(why) | Handed::Unknown(why) | Handed::Unreadable(why) => {
                Err(CallError::Unreachable(why))
            }
            Handed::LookUp(resend, why) => {
                sent.resend = resend;
                keep(sent);
                if resend == Resend::KeyTaken {
                    return Err(CallError::Unreachable(why));
                }
                listed_run(link, sent)
            }
        },
    }
}

/// 조회에 나온 실행. 읽지 못한 기록이 있으면 그것이 이 제출의 실행일 수 있으므로 없다고 하지 않고 오류다.
fn listed_run(link: &Reach, sent: &Target) -> Result<Option<Placed>, CallError> {
    match find_run(link, sent)? {
        Lookup::Found(at) => Ok(Some(at)),
        Lookup::Absent => Ok(None),
        Lookup::Unreadable(why) => Err(CallError::Unreachable(why)),
    }
}

/// 네트워크의 머신에 맡긴 실행을 끝낸다. 취소를 한 번 보내고 [`RETRY_EVERY`] 동안 결과가 올라오기를 기다린다.
/// 결과가 왔다는 것은 실행이 끝났다는 뜻일 뿐이라 그 프로세스까지 정리됐는지는 따로 묻는다. 결과를 기다리는
/// 키가 아니면(이미 놓은 뒤 꺼진 경우) 상태를 물어 정한다.
pub(super) fn cancel_and_wait(
    network: &Network,
    link: &Reach,
    at: &Placed,
    key: &str,
    going_on: &dyn Fn() -> bool,
) -> Step {
    let ended = |progress| matches!(progress, Ok(Progress::Ended(_)));
    if ended(network.results.progress(key)) {
        return tidied(link, at);
    }
    let cancelled = cancel_run(link, at);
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
        match network.results.wait(key, POLL_EVERY) {
            Ok(Progress::Ended(_)) => return tidied(link, at),
            Ok(Progress::Open(_)) => {}
            Ok(Progress::NotExpected) | Err(_) => break,
        }
    }
    judged(link, at, cancelled)
}

/// 끝난 실행의 프로세스까지 정리됐는가.
fn tidied(link: &Reach, at: &Placed) -> Step {
    match settled(link, at) {
        Ok(true) => Step::Over,
        Ok(false) => Step::Ending,
        Err(error) => Step::Unknown(error.to_string()),
    }
}

/// 직접 맡긴 실행을 취소하고 바로 상태를 묻는다.
pub(super) fn cancel(link: &Reach, at: &Placed) -> Step {
    // 이미 끝난 실행이면 거절한다. 남았는지는 아래 조회로 정한다.
    judged(link, at, cancel_run(link, at))
}

/// 취소를 보낸 뒤의 상태를 물어 정한다.
fn judged(link: &Reach, at: &Placed, cancelled: Result<(), CallError>) -> Step {
    match (read_run(link, at), cancelled) {
        (Ok(view), _) if view["workflow"]["state"] == "finished" => tidied(link, at),
        (Ok(_), Ok(_)) => Step::Ending,
        (Ok(_), Err(error)) => Step::Unknown(error.to_string()),
        (Err(error), _) => unconfirmed(&error),
    }
}
