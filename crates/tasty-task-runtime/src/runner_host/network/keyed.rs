//! 맡긴 실행을 기다린다. 맡긴 곳은 기기 ID 와 요청 키로 가리킨다.
//!
//! 결과는 위로 올라오는 항목([`tasty_network_nodes::WorkflowResults`])으로만 받는다. 그 자리는 맡은 머신이
//! 다시 시작했는지, 실행을 잃었는지 말해 주지 않으므로 [`RETRY_EVERY`] 마다 상태를 한 번 물어 러너를 켜고
//! 확인되지 않는 실행을 가려낸다. 맡은 머신에 닿지 못하는 동안에도 결과는 계속 기다린다.
//!
//! 실행이 없다는 답만으로는 잃었다고 보지 않는다. 끝난 실행의 기록이 지워지고 결과는 아직 올라오는 중일 수
//! 있다. 올라오는 것도 온 것도 없을 때만 잃은 것이고, 하나라도 답을 받지 못하면 정하지 않는다([`lost`]).
//!
//! 끝난 실행의 결과가 올라오다 사라질 수 있다. 결과를 받아 둔 허브가 네트워크에서 벗은 경우다. 끝난 실행을 봤는데
//! 올라오는 것도 온 것도 없으면 그 조회의 결과를 쓴다([`Pilot::read_there`]).
//!
//! 맡은 머신이 네트워크에서 벗었으면 앞 실행을 멈추고, 멈춘 것을 확인한 뒤에
//! 다음 회차를 연다([`Pilot::stop_first`]).
//!
//! 함께 맡긴 task 가운데 하나의 결과를 알 수 없으면 나머지는 아직 돌 수 있다. 이때도 앞 실행을 같은 길로 멈춘 뒤에
//! 다음 회차를 연다. 까닭은 결과를 모르는 것으로 적는다([`Pilot::unconfirmed`]).
//!
//! 도는 중의 상태도 올라오다 사라질 수 있다. 조회한 상태가 마지막으로 들은 것과 다르고 올라오는 것이 없으면 맡은
//! 머신에서 읽는다([`Pilot::catch_up`]).
//!
//! 결과를 기다리는 키는 언제나 저장된 handle 에 적혀 있다. handle 을 지우거나 다른 키로 바꾸기 전에
//! [`let_go`] 로 그 키를 놓는다.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::task::{RUN_START_UNKNOWN, UnconfirmedCause, UnconfirmedRun, placed};
use tasty_network_nodes::placement::Stop;
use tasty_network_nodes::results::STREAMS;
use tasty_network_nodes::{Progress, Report, StopCause};

use super::machine::{Node, read_run, settled};
use super::withdraw::{self, Step};
use super::{
    Exit, Pilot, Placed, RETRY_EVERY, Remote, Stand, Status, Target, needs_a_runner, not_admitted,
    unknown_reason,
};
use crate::reason::{streams_in, without_streams};
use crate::runner_host::Network;

/// 결과를 한 번에 기다리는 상한. 그 사이의 취소는 그만큼 늦게 본다.
pub(super) const POLL_EVERY: Duration = Duration::from_millis(500);

/// 결과를 기다리는 동안의 기억.
#[derive(Default)]
pub(super) struct Waiting {
    /// 결과를 기다린다고 알린 키.
    expected: RefCell<Option<String>>,
    /// 상태를 다음에 물을 때.
    pub(super) look_at: Cell<Option<Instant>>,
    /// 앞의 조회에서, 올라오는 결과 없이 멈춰서 끝난 실행을 봤다.
    stopped: Cell<bool>,
    /// 올라온 것 가운데 마지막으로 반영한 자리마다의 상태. 직접 읽은 더 새것을 이것으로 되돌리지 않는다.
    told: RefCell<BTreeMap<String, Value>>,
}

/// 결과를 기다리는 실행 하나.
#[derive(Clone, Copy)]
pub(super) struct Awaited<'a> {
    pub(super) machine: &'a str,
    pub(super) device_id: &'a str,
    pub(super) key: &'a str,
}

impl Placed {
    pub(super) fn awaited(&self) -> Awaited<'_> {
        Awaited {
            machine: &self.machine,
            device_id: &self.device_id,
            key: &self.key,
        }
    }
}

impl Target {
    pub(super) fn awaited(&self) -> Awaited<'_> {
        Awaited {
            machine: &self.machine,
            device_id: &self.device_id,
            key: &self.key,
        }
    }
}

impl Stand {
    /// 결과를 기다리는 키. 아무 데도 보내지 않았으면 없다.
    pub(super) fn awaited_key(&self) -> Option<&str> {
        match self {
            Self::Nowhere => None,
            Self::Maybe(sent) => Some(&sent.key),
            Self::At(at) => Some(&at.key),
        }
    }
}

/// 그 키의 결과를 더 기다리지 않는다. 뒤에 온 결과는 버려진다. 디스크에 쓰므로 저장소 본문 안에서 부르지 않는다.
pub(super) fn let_go(network: &Network, key: &str) -> Result<(), String> {
    match network.results.progress(key)? {
        Progress::NotExpected => Ok(()),
        _ => network.results.done(key),
    }
}

/// 실행이 없다고 답한 머신의 그 실행을 잃은 것인가. 물은 뒤에 도착한 결과도 잃지 않은 것이다.
fn lost(network: &Network, awaited: Awaited<'_>) -> Result<bool, String> {
    let on_the_way = network
        .results
        .on_the_way(awaited.device_id, awaited.key)
        .map_err(|failure| format!("whether its result is on the way is not known: {failure}"))?;
    if on_the_way {
        return Ok(false);
    }
    Ok(!matches!(
        network.results.progress(awaited.key)?,
        Progress::Ended(_) | Progress::Stopped
    ))
}

/// 올라온 결과에서 맡긴 task 의 출력을 읽는다. 여러 task 를 함께 맡겼으면(`bundle`) 끝난 것이 곧 성공이고 출력은
/// 없다. task 마다의 성공과 실패는 [`Report::slots`] 에 있다.
pub(super) fn reported(report: &Report, bundle: bool) -> Result<Value, String> {
    if let Some(bytes) = report.too_large {
        return Err(format!(
            "its result of {bytes} bytes is too large to be sent"
        ));
    }
    if bundle {
        return Ok(Value::Null);
    }
    let Some(job) = report.jobs.get(placed::REMOTE_TASK) else {
        return Err("the run finished without a result".into());
    };
    let state = job["state"].as_str().unwrap_or("unknown");
    if state != "succeeded" {
        return Err(format!("the run ended there as {state}"));
    }
    let output = placed::REMOTE_TASK_OUTPUT;
    let cut = job["output_missing"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|missing| missing["name"] == output && missing["reason"] == "too_large");
    if let Some(cut) = cut {
        return Err(format!(
            "its output of {} bytes is too large to be sent",
            cut["bytes"]
        ));
    }
    job["outputs"]
        .get(output)
        .cloned()
        .ok_or_else(|| "the run finished without an output".to_string())
}

/// 혼자 맡긴 task 의 종료 코드.
fn exit_code(slot: &Value) -> Option<i32> {
    slot["exit_code"].as_i64()?.try_into().ok()
}

/// 혼자 맡긴 task 가 실패한 까닭과 끝난 모양.
fn how_it_failed(slot: &Value) -> Option<(String, Exit)> {
    let error = &slot["error"];
    let why = without_streams(error["message"].as_str()?);
    let mut report = streams_in(&slot[STREAMS]).unwrap_or_else(|| json!({}));
    report[placed::FAILURE] = json!({"stage": error["stage"], "code": error["code"],
        "location": error["location"]});
    let code = exit_code(slot);
    Some((why, Exit { code, report }))
}

/// 맡은 머신의 task 가 `reason` 으로 결과 불명일 때 확인하지 못한 까닭.
fn cause_of(reason: &str) -> UnconfirmedCause {
    if reason.starts_with(RUN_START_UNKNOWN) {
        UnconfirmedCause::StartUnknown
    } else {
        UnconfirmedCause::ResultLost
    }
}

impl Pilot<'_> {
    /// 그 키의 결과를 기다린다고 알리고, 지금까지 온 것을 돌려준다.
    fn heard(&self, network: &Network, awaited: Awaited<'_>) -> Result<Progress, String> {
        if self.waiting.expected.borrow().as_deref() != Some(awaited.key) {
            network.results.expect(awaited.device_id, awaited.key)?;
            self.waiting.expected.replace(Some(awaited.key.to_string()));
        }
        let progress = network.results.progress(awaited.key)?;
        if progress == Progress::NotExpected {
            self.waiting.expected.take();
        }
        Ok(progress)
    }

    /// 접수했는지 모르는 제출의 결과가 이미 왔거나, 맡은 머신이 그 실행을 멈췄다고 알렸는가.
    pub(super) fn has_arrived(&self, awaited: Awaited<'_>) -> Result<bool, String> {
        match self.nodes {
            Some(network) => Ok(matches!(
                self.heard(network, awaited)?,
                Progress::Ended(_) | Progress::Stopped
            )),
            None => Ok(false),
        }
    }

    /// 실행이 없다고 답한 제출을 잃은 것인가.
    pub(super) fn is_lost(&self, awaited: Awaited<'_>) -> Result<bool, String> {
        let network = self.nodes.ok_or("this Tasty runs without network nodes")?;
        lost(network, awaited)
    }

    /// 확인할 수 없거나 맡은 머신이 멈춘 실행으로 끝낸다. 이 머신의 풀 요소를 받은 task 는 앞의 실행이 그 요소를
    /// 아직 쓰고 있을 수 있어 다음 회차를 열지 않고 결과 불명으로 끝낸다.
    ///
    /// 한 task 의 결과를 몰라 멈춘 실행이면 까닭은 `cause` 가 아니라 결과를 모르는 것이다.
    pub(super) fn unconfirmed(
        &self,
        awaited: Awaited<'_>,
        cause: UnconfirmedCause,
        why: &str,
    ) -> Status {
        let machine = awaited.machine;
        if self.holds_elements() {
            return Status::Lost(format!("machine {machine}: {why}"));
        }
        let stopped_for = self
            .nodes
            .and_then(|network| network.results.stop_cause(awaited.key).ok().flatten());
        let cause = match stopped_for {
            Some(StopCause::StartUnknown) => UnconfirmedCause::StartUnknown,
            Some(StopCause::ResultLost) => UnconfirmedCause::ResultLost,
            Some(StopCause::Left) | None => cause,
        };
        tracing::warn!("machine {machine}: {why}; the task is placed again");
        Status::Unconfirmed(UnconfirmedRun {
            device_id: awaited.device_id.to_string(),
            machine: machine.to_string(),
            cause,
        })
    }

    /// 이 머신의 풀 요소를 받은 task 인가.
    fn holds_elements(&self) -> bool {
        let held = self.params["elements"].as_array();
        held.is_some_and(|held| !held.is_empty())
    }

    /// 결과가 올 때까지 한 걸음 기다린다. 한 번에 [`POLL_EVERY`] 넘게 멈추지 않아 그 사이의 취소를 본다.
    pub(super) fn wait_for_result(
        &self,
        at: &Placed,
        stand: &Stand,
    ) -> Result<Option<Stand>, Status> {
        let awaited = at.awaited();
        let Some(network) = self.nodes else {
            self.unreachable(stand, "this Tasty runs without network nodes".into());
            return Ok(None);
        };
        match self.heard(network, awaited) {
            Ok(Progress::Ended(report)) => return Err(self.ended(at, &report)),
            Ok(Progress::Stopped) => {
                return Err(self.unconfirmed(
                    awaited,
                    UnconfirmedCause::Stopped,
                    "it stopped the run, and does not go on with it",
                ));
            }
            Ok(Progress::Open(Some(report))) => {
                if *self.waiting.told.borrow() != report.slots {
                    self.hear(&report);
                    self.waiting.told.replace(report.slots);
                }
            }
            Ok(Progress::Open(None) | Progress::NotExpected | Progress::Stopping { .. }) => {}
            Err(why) => {
                self.unreachable(stand, why);
                return Ok(None);
            }
        }
        let due = self.waiting.look_at.get();
        let mut next = None;
        if due.is_none_or(|due| Instant::now() >= due) {
            self.waiting.look_at.set(Some(Instant::now() + RETRY_EVERY));
            next = self.look(at, awaited, stand, false)?;
            if matches!(next, Some(Stand::Nowhere)) {
                return Ok(next);
            }
        }
        match network.results.wait(awaited.key, POLL_EVERY) {
            Ok(
                Progress::Open(_)
                | Progress::Ended(_)
                | Progress::Stopped
                | Progress::Stopping { .. },
            ) => {}
            // 다음 차례에 다시 알린다.
            Ok(Progress::NotExpected) => {
                self.waiting.expected.take();
                self.board.pause(POLL_EVERY);
            }
            Err(why) => self.unreachable(stand, why),
        }
        Ok(next)
    }

    /// 맡은 머신이 올린 자리마다의 상태를 러너가 저장하게 한다.
    fn hear(&self, report: &Report) {
        if self.board.hear(&report.slots) {
            (self.wake)();
        }
    }

    /// 함께 맡긴 task 의 지금 상태(`view`)가 마지막으로 들은 것과 다른데 올라오는 것이 없으면 맡은 머신에서 읽는다.
    /// 상태를 받아 둔 허브가 위로 넘기지 못하고 사라지면 그 상태는 다시 올라오지 않는다.
    fn catch_up(&self, node: &Node, at: &Placed, view: &Value) {
        let states = withdraw::states_together(view);
        if states.is_empty() || !self.board.differs(&states) {
            return;
        }
        let results = &node.network.results;
        if !matches!(results.on_the_way(&at.device_id, &at.key), Ok(false)) {
            return;
        }
        match node.network.nodes.read_report(&node.device_id, &at.key) {
            Ok(Some(report)) => self.hear(&report),
            Ok(None) => {}
            Err(error) => {
                tracing::debug!("machine {}: its tasks were not read: {error}", at.machine);
            }
        }
    }

    fn ended(&self, at: &Placed, report: &Report) -> Status {
        // 실행이 끝났어도 그 프로세스는 아직 살아 있을 수 있다.
        let gone = Node::open(&at.device_id, self.nodes)
            .is_ok_and(|node| settled(&node, at).is_ok_and(|settled| settled));
        let remote = if gone {
            Remote::Gone
        } else {
            Remote::MayRemain
        };
        let bundle = placed::is_bundle(self.params);
        if bundle {
            self.hear(report);
        }
        // 묶음의 자리 이름은 사용자가 정하므로 혼자 맡긴 task 의 이름과 같을 수 있다. 끝난 모양은 자리마다 따로 있다.
        let alone = report.slots.get(placed::REMOTE_TASK).filter(|_| !bundle);
        let slot = alone.unwrap_or(&Value::Null);
        match reported(report, bundle) {
            Ok(output) => Status::Done(output, exit_code(slot), remote),
            // task 가 실패한 까닭은 이 머신에서 돈 것과 같게 적는다. 머신은 맡긴 곳의 기록에 있다.
            Err(why) => match how_it_failed(slot) {
                Some((why, exit)) => Status::Failed(why, Some(exit), remote),
                None => Status::Failed(format!("task on {}: {why}", at.machine), None, remote),
            },
        }
    }

    /// 앞 실행을 멈추고 새로 시작해야 하면 그 일을 한 걸음 한다. 아니면 `None` 이다.
    ///
    /// 맡은 머신에 닿는 동안에는 멈춘 것을 확인할 때까지 취소를 되풀이해 보낸다. 닿을 길이 없어 더 기다리지 않기로
    /// 했을 때만 확인 없이 다음 회차를 연다. 그 실행에는 멈추라고 계속 알린다([`withdraw::resend_stops`]).
    pub(super) fn stop_first(&self, stand: &Stand) -> Option<Result<Option<Stand>, Status>> {
        let network = self.nodes?;
        let awaited = match stand {
            Stand::Nowhere => return None,
            Stand::Maybe(sent) => sent.awaited(),
            Stand::At(at) => at.awaited(),
        };
        match network.results.progress(awaited.key) {
            Ok(Progress::Stopping { give_up: true }) => Some(Err(self.unconfirmed(
                awaited,
                UnconfirmedCause::StopUnconfirmed,
                "its run has to stop, and the machine cannot be reached to confirm that it did",
            ))),
            Ok(Progress::Stopping { give_up: false }) => {
                Some(self.stop_there(network, awaited, stand))
            }
            _ => None,
        }
    }

    fn stop_there(
        &self,
        network: &Network,
        awaited: Awaited<'_>,
        stand: &Stand,
    ) -> Result<Option<Stand>, Status> {
        // 멈추기 전에 이미 끝났거나 확인할 수 없는 실행이면 여기서 정해진다.
        if let Stand::At(at) = stand
            && let Some(next) = self.look(at, awaited, stand, true)?
        {
            return Ok(Some(next));
        }
        let going_on = || {
            !self.board.stopped()
                && matches!(
                    network.results.progress(awaited.key),
                    Ok(Progress::Stopping { give_up: false })
                )
        };
        let mut next = stand.clone();
        let mut keep = |sent: &Target| {
            if *stand != Stand::Maybe(sent.clone()) {
                self.announce(sent);
            }
        };
        let stopped = withdraw::step(
            Some(network),
            &mut next,
            self.params,
            Stop::Run,
            &mut keep,
            &going_on,
        );
        match stopped {
            Step::Over => {
                if let Err(why) = network.results.confirm_stop(awaited.device_id, awaited.key) {
                    self.unreachable(stand, why);
                }
            }
            // 취소가 닿기 전에 스스로 끝났다. 다음 차례의 조회가 그 결과를 읽는다.
            Step::Finished | Step::GivenUp => {}
            Step::Ending => self.board.pause(POLL_EVERY),
            Step::Unknown(why) => self.unreachable(&next, why),
        }
        Ok(Some(next))
    }

    /// 끝난 실행의 결과가 올라오는 길에도 여기에도 없으면 조회(`view`)에서 읽는다. 멈추려는 실행(`stopping`)이
    /// 스스로 끝난 것이면 올라오는 중이어도 바로 읽는다. 기다리는 사이에 멈춘 것으로 정해지면 끝난 일을 다시 한다.
    ///
    /// 멈추느라 취소한 자리가 있으면 결과가 아니다. 멈췄다는 알림이 곧 올라올 수 있으므로 다음 조회에서도 그대로일
    /// 때만 멈춘 실행으로 다룬다. 사용자가 자리만 취소한 실행은 다른 실행과 같이 그 결과대로 끝난다.
    fn read_there(
        &self,
        node: &Node,
        at: &Placed,
        view: &Value,
        stopping: bool,
    ) -> Result<(), Status> {
        let awaited = at.awaited();
        let stopped = withdraw::was_stopped(view);
        if (stopped || !stopping) && !matches!(lost(&node.network, awaited), Ok(true)) {
            self.waiting.stopped.set(false);
            return Ok(());
        }
        if !stopped {
            // 올릴 때와 같은 모양으로 묻는다. 그 사이 기록이 지워졌으면 `None` 이다.
            return match node.network.nodes.read_report(&node.device_id, &at.key) {
                Ok(Some(report)) => Err(self.ended(at, &report)),
                Ok(None) => Ok(()),
                Err(error) => {
                    self.show_unreachable(&Stand::At(at.clone()), error.to_string());
                    Ok(())
                }
            };
        }
        let again = self.waiting.stopped.replace(true);
        if !stopping && again && withdraw::tidied(node, at, Stop::Run) == Step::Over {
            return Err(self.unconfirmed(
                awaited,
                UnconfirmedCause::Stopped,
                "its run was stopped there, and no result is on the way",
            ));
        }
        Ok(())
    }

    /// 맡은 머신에 실행의 상태를 한 번 묻는다. 닿지 못하면 상태에만 적고 쉬지 않는다. `stopping` 이면 멈추려는
    /// 실행이라 러너를 켜지 않는다.
    fn look(
        &self,
        at: &Placed,
        awaited: Awaited<'_>,
        stand: &Stand,
        stopping: bool,
    ) -> Result<Option<Stand>, Status> {
        let node = match Node::open(&at.device_id, self.nodes) {
            Ok(node) => node,
            Err(why) => {
                self.show_unreachable(stand, why);
                return Ok(None);
            }
        };
        let view = match read_run(&node, at) {
            Ok(Some(view)) => view,
            Ok(None) => {
                return match self.is_lost(awaited) {
                    Ok(true) => Err(self.unconfirmed(
                        awaited,
                        UnconfirmedCause::NoRecord,
                        "it has no record of the run, and no result is on the way",
                    )),
                    Ok(false) => Ok(None),
                    Err(why) => {
                        self.show_unreachable(stand, why);
                        Ok(None)
                    }
                };
            }
            Err(error) => {
                self.show_unreachable(stand, error.to_string());
                return Ok(None);
            }
        };
        let here = node.network.nodes.is_here(&node.device_id);
        if self.board.read_questions(&view, here) {
            (self.wake)();
        }
        if let Some(reason) = unknown_reason(&view) {
            let cause = cause_of(reason);
            if self.holds_elements() || !withdraw::others_may_run(&view) {
                let why = format!("its task ended with an unknown outcome: {reason}");
                return Err(self.unconfirmed(awaited, cause, &why));
            }
            // 함께 맡긴 다른 task 가 돌고 있을 수 있다. 다음 차례부터 멈춘다([`Self::stop_first`]).
            let cause = match cause {
                UnconfirmedCause::StartUnknown => StopCause::StartUnknown,
                _ => StopCause::ResultLost,
            };
            if let Err(why) = node.network.results.must_stop(awaited.key, cause) {
                self.show_unreachable(stand, why);
            }
            return Ok(None);
        }
        // 맡은 머신은 받지 않은 실행의 끝을 올리지 않으므로 여기서만 알 수 있다.
        if view["workflow"]["state"] == "finished" {
            if let Some(why) = not_admitted(&view) {
                self.key_used.set(true);
                self.wait(awaited.key, format!("{}: {why}", at.machine));
                return Ok(Some(Stand::Nowhere));
            }
            self.read_there(&node, at, &view, stopping)?;
        } else if !stopping {
            self.catch_up(&node, at, &view);
        }
        if stopping {
            return Ok(None);
        }
        let started = needs_a_runner(&view)
            .then(|| self.runner.keep(&node, at))
            .flatten()
            .map(Stand::At);
        let status = started.as_ref().unwrap_or(stand).working();
        self.board.set(Status::Working(status));
        Ok(started)
    }
}
