//! 네트워크의 머신에 맡긴 실행을 기다린다. 맡긴 곳은 기기 ID 와 요청 키로 가리킨다.
//!
//! 결과는 위로 올라오는 항목([`tasty_network_nodes::WorkflowResults`])으로만 받는다. 그 자리는 맡은 머신이
//! 다시 시작했는지, 실행을 잃었는지 말해 주지 않으므로 [`RETRY_EVERY`] 마다 상태를 한 번 물어 러너를 켜고
//! 확인되지 않는 실행을 가려낸다. 맡은 머신에 닿지 못하는 동안에도 결과는 계속 기다린다.
//!
//! 실행이 없다는 답만으로는 잃었다고 보지 않는다. 끝난 실행의 기록이 지워지고 결과는 아직 올라오는 중일 수
//! 있다. 올라오는 것도 온 것도 없을 때만 잃은 것이고, 하나라도 답을 받지 못하면 정하지 않는다([`lost`]).
//!
//! 결과를 기다리는 키는 언제나 저장된 handle 에 적혀 있다. handle 을 지우거나 다른 키로 바꾸기 전에
//! [`let_go`] 로 그 키를 놓는다.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use serde_json::Value;
use tasty_agent::task::{RUN_START_UNKNOWN, UnconfirmedCause, UnconfirmedRun, placed};
use tasty_network_nodes::{Progress, Report};

use super::machine::{Meaning, Reach, meaning, node_error, open, read_run, settled};
use super::nodes::Run;
use super::{
    POLL_EVERY, Pilot, Placed, RETRY_EVERY, Remote, Stand, Status, detail_of, needs_a_runner,
    not_admitted, unknown_reason,
};
use crate::runner_host::Network;

/// 결과를 기다리는 동안의 기억.
#[derive(Default)]
pub(super) struct Waiting {
    /// 결과를 기다린다고 알린 키.
    expected: RefCell<Option<String>>,
    /// 상태를 다음에 물을 때.
    pub(super) look_at: Cell<Option<Instant>>,
}

/// 결과를 기다리는 실행 하나.
#[derive(Clone, Copy)]
pub(super) struct Awaited<'a> {
    pub(super) machine: &'a str,
    pub(super) device_id: &'a str,
    pub(super) key: &'a str,
}

impl Placed {
    /// 네트워크의 머신에 맡긴 실행이면 그것을 가리키는 값.
    pub(super) fn awaited(&self) -> Option<Awaited<'_>> {
        match &self.run {
            Run::Listed { .. } => None,
            Run::Keyed { device_id, key } => Some(Awaited {
                machine: &self.machine,
                device_id,
                key,
            }),
        }
    }
}

impl Stand {
    /// 결과를 기다리는 키. 네트워크의 머신에 맡기지 않았으면 없다.
    pub(super) fn awaited_key(&self) -> Option<&str> {
        match self {
            Self::Nowhere => None,
            Self::Maybe(sent) => sent.device.as_ref().map(|_| sent.key.as_str()),
            Self::At(at) => at.awaited().map(|awaited| awaited.key),
        }
    }
}

/// 그 키의 결과를 더 기다리지 않는다. 뒤에 온 결과는 버려진다. 디스크에 쓰므로 저장소 본문 안에서 부르지 않는다.
pub(super) fn let_go(network: &Network, key: &str) -> Result<(), String> {
    match network.results.progress(key)? {
        Progress::NotExpected => Ok(()),
        Progress::Open(_) | Progress::Ended(_) => network.results.done(key),
    }
}

/// 실행이 없다고 답한 머신의 그 실행을 잃은 것인가. 물은 뒤에 도착한 결과도 잃지 않은 것이다.
fn lost(network: &Network, awaited: Awaited<'_>) -> Result<bool, String> {
    let on_the_way = network
        .results
        .on_the_way(awaited.device_id, awaited.key)
        .map_err(|failure| {
            let error = node_error(failure);
            format!("whether its result is on the way is not known: {error}")
        })?;
    if on_the_way {
        return Ok(false);
    }
    Ok(!matches!(
        network.results.progress(awaited.key)?,
        Progress::Ended(_)
    ))
}

/// 올라온 결과에서 맡긴 task 의 출력을 읽는다.
pub(super) fn reported(report: &Report) -> Result<Value, String> {
    if let Some(bytes) = report.too_large {
        return Err(format!(
            "its result of {bytes} bytes is too large to be sent"
        ));
    }
    let Some(job) = report.jobs.get(placed::REMOTE_TASK) else {
        return Err("the run finished without a result".into());
    };
    let state = job["state"].as_str().unwrap_or("unknown");
    if state != "succeeded" {
        return Err(format!("{state}: {}", detail_of(job)));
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

/// 맡은 머신의 task 가 `reason` 으로 결과 불명일 때 확인하지 못한 까닭.
fn cause_of(reason: &str) -> UnconfirmedCause {
    if reason.starts_with(RUN_START_UNKNOWN) {
        UnconfirmedCause::StartUnknown
    } else {
        UnconfirmedCause::ResultLost
    }
}

impl Pilot<'_> {
    /// 그 키의 결과를 기다린다고 알리고, 이미 왔으면 돌려준다.
    fn heard(&self, network: &Network, awaited: Awaited<'_>) -> Result<Option<Report>, String> {
        if self.waiting.expected.borrow().as_deref() != Some(awaited.key) {
            network.results.expect(awaited.device_id, awaited.key)?;
            self.waiting.expected.replace(Some(awaited.key.to_string()));
        }
        Ok(match network.results.progress(awaited.key)? {
            Progress::Ended(report) => Some(report),
            Progress::Open(_) => None,
            Progress::NotExpected => {
                self.waiting.expected.take();
                None
            }
        })
    }

    /// 접수했는지 모르는 제출의 결과가 이미 왔는가.
    pub(super) fn has_arrived(&self, awaited: Awaited<'_>) -> Result<bool, String> {
        match self.nodes {
            Some(network) => Ok(self.heard(network, awaited)?.is_some()),
            None => Ok(false),
        }
    }

    /// 실행이 없다고 답한 제출을 잃은 것인가.
    pub(super) fn is_lost(&self, awaited: Awaited<'_>) -> Result<bool, String> {
        let network = self.nodes.ok_or("this Tasty runs without network nodes")?;
        lost(network, awaited)
    }

    /// 확인할 수 없는 실행으로 끝낸다. 이 머신의 풀 요소를 받은 task 는 앞의 실행이 그 요소를 아직 쓰고 있을 수
    /// 있어 다음 회차를 열지 않고 결과 불명으로 끝낸다.
    pub(super) fn unconfirmed(
        &self,
        awaited: Awaited<'_>,
        cause: UnconfirmedCause,
        why: &str,
    ) -> Status {
        let machine = awaited.machine;
        let holds_elements = self.params["elements"]
            .as_array()
            .is_some_and(|held| !held.is_empty());
        if holds_elements {
            return Status::Lost(format!("machine {machine}: {why}"));
        }
        tracing::warn!("machine {machine}: {why}; the task is placed again");
        Status::Unconfirmed(UnconfirmedRun {
            device_id: awaited.device_id.to_string(),
            machine: machine.to_string(),
            cause,
        })
    }

    /// 결과가 올 때까지 한 걸음 기다린다. 한 번에 [`POLL_EVERY`] 넘게 멈추지 않아 그 사이의 취소를 본다.
    pub(super) fn wait_for_result(
        &self,
        at: &Placed,
        awaited: Awaited<'_>,
        stand: &Stand,
        link: &mut Option<Reach>,
    ) -> Result<Option<Stand>, Status> {
        let Some(network) = self.nodes else {
            self.unreachable(stand, "this Tasty runs without network nodes".into());
            return Ok(None);
        };
        match self.heard(network, awaited) {
            Ok(Some(report)) => return Err(self.ended(at, &report)),
            Ok(None) => {}
            Err(why) => {
                self.unreachable(stand, why);
                return Ok(None);
            }
        }
        let due = self.waiting.look_at.get();
        let mut next = None;
        if due.is_none_or(|due| Instant::now() >= due) {
            self.waiting.look_at.set(Some(Instant::now() + RETRY_EVERY));
            next = self.look(at, awaited, stand, link)?;
            if matches!(next, Some(Stand::Nowhere)) {
                return Ok(next);
            }
        }
        match network.results.wait(awaited.key, POLL_EVERY) {
            Ok(Progress::Open(_) | Progress::Ended(_)) => {}
            // 다음 차례에 다시 알린다.
            Ok(Progress::NotExpected) => {
                self.waiting.expected.take();
                self.board.pause(POLL_EVERY);
            }
            Err(why) => self.unreachable(stand, why),
        }
        Ok(next)
    }

    fn ended(&self, at: &Placed, report: &Report) -> Status {
        // 실행이 끝났어도 그 프로세스는 아직 살아 있을 수 있다.
        let gone = open(at.site(), self.here, self.nodes)
            .is_ok_and(|link| settled(&link, at).is_ok_and(|settled| settled));
        let remote = if gone {
            Remote::Gone
        } else {
            Remote::MayRemain
        };
        match reported(report) {
            Ok(output) => Status::Done(output, remote),
            Err(why) => Status::Failed(format!("task on {}: {why}", at.machine), remote),
        }
    }

    /// 맡은 머신에 실행의 상태를 한 번 묻는다. 닿지 못하면 상태에만 적고 쉬지 않는다.
    fn look(
        &self,
        at: &Placed,
        awaited: Awaited<'_>,
        stand: &Stand,
        link: &mut Option<Reach>,
    ) -> Result<Option<Stand>, Status> {
        let opened = match link.take() {
            Some(link) => link,
            None => {
                self.runner.reconnected();
                match open(at.site(), self.here, self.nodes) {
                    Ok(link) => link,
                    Err(why) => {
                        self.show_unreachable(stand, why);
                        return Ok(None);
                    }
                }
            }
        };
        let view = match read_run(&opened, at) {
            Ok(view) => view,
            Err(error) if meaning(&error) == Meaning::Absent => {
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
        if let Some(reason) = unknown_reason(&view) {
            let why = format!("its task ended with an unknown outcome: {reason}");
            return Err(self.unconfirmed(awaited, cause_of(reason), &why));
        }
        // 맡은 머신은 받지 않은 실행의 끝을 올리지 않으므로 여기서만 알 수 있다.
        if view["workflow"]["state"] == "finished"
            && let Some(why) = not_admitted(&view)
        {
            self.key_used.set(true);
            self.wait(awaited.key, format!("{}: {why}", at.machine));
            return Ok(Some(Stand::Nowhere));
        }
        let started = needs_a_runner(&view)
            .then(|| {
                // 묻는 간격은 이미 지났다.
                self.runner.next.set(None);
                self.runner.keep(&opened, at)
            })
            .flatten()
            .map(Stand::At);
        let status = started.as_ref().unwrap_or(stand).working();
        self.board.set(Status::Working(status));
        *link = Some(opened);
        Ok(started)
    }
}
