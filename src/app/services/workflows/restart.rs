//! 네트워크로 맡은 실행 가운데 이어서 하지 않는 것을 멈춘다. 다시 켜진 뒤 앞 프로세스가 돌리던 것을 어떻게 할지
//! 정하고, 그 뒤로는 네트워크에서 벗어 멈춰야 하는 것이 생기기를 기다린다. 멈춘 실행의 정리까지 확인하면
//! 네트워크에 알린다. 부르는 순서는 `tasty_network_runtime`의 `verdicts`에 있다.
//!
//! 마스터가 다른 머신에서 멈춘 것을 확인하지 못한 채 새로 시작한 실행에는 여기서 멈추라고 계속 알린다.
//!
//! 정하고 멈출 것을 취소할 때까지 러너를 띄우지 않는다. 앞 프로세스가 남긴 것을 읽는 일이라 부팅을 막지 않고
//! 전용 스레드가 한다. 해석하지 못하는 실행 기록은 다시 읽어도 같으므로 그 실행만 확인할 수 없는 것으로 다루고
//! 나머지를 정한다. 네트워크 상태나 저장소를 지금 읽지 못하면 [`HOLD_AT_MOST`]까지만 러너를 붙잡고, 정하는 일은
//! 계속 다시 해 본다. 네트워크 상태 파일이 깨졌다고 이 머신에서만 도는 workflow까지 멈춰 두지 않기 위해서다.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tasty_network_runtime::{NetworkNodes, RunSeen};
use tasty_task_runtime::TaskService;
use tasty_workflow::{Error, RunState, SlotState};
use tasty_workflow_runtime::RunChange;

use super::Workflows;
use super::entrusted::{End, Entrusted};
use crate::app::services::AppServices;

const HOLD_AT_MOST: Duration = Duration::from_secs(30);
/// 읽거나 적지 못한 것을 다시 해 보는 간격.
const RETRY_EVERY: Duration = Duration::from_secs(2);
/// 멈춘 실행의 정리가 끝났는지 다시 보는 간격.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// 러너가 꺼져 있을 때 남은 프로세스의 정리를 다시 시키는 간격. 취소가 시작한 정리는 스스로 10분을 기다린다.
const SETTLE_EVERY: Duration = Duration::from_secs(30);

/// 멈춰야 하는 실행이 없을 때 호스트가 끝나는지 보는 간격.
const WAIT_AT_MOST: Duration = Duration::from_secs(1);
/// 다른 머신에 멈추라고 다시 알리는 간격.
const RESEND_EVERY: Duration = Duration::from_secs(30);

/// 러너를 붙잡고 정하기 시작한다. 앞 실행의 점유를 정리하고 엔진을 띄운 뒤, 요청을 받기 전에 부른다. 기다리지
/// 않는다.
pub(crate) fn start(services: &AppServices) {
    // 임시 저장소에는 앞 실행의 기록이 없어 멈출 수도 확인할 수도 없다. 종료 기록은 다음에 켤 때까지 둔다.
    let durable = services.tasks.store_durable();
    if durable {
        services.tasks.hold_runners();
    }
    let judge = Judge {
        own: services.workflows.clone(),
        runs: Entrusted::new(services.workflows.clone()),
        tasks: services.tasks.clone(),
        network: services.network.clone(),
        held_until: durable.then(|| Instant::now() + HOLD_AT_MOST),
    };
    judge.resend_stops_later();
    let spawned = std::thread::Builder::new()
        .name("network-restart".into())
        .spawn(move || judge.run(durable));
    if let Err(error) = spawned {
        tracing::error!(%error, "runs of the network that have to stop go on; the thread did not start");
        services.tasks.let_runners_start();
    }
}

/// 끝난 실행이 취소로 끝난 것인가. 네트워크에 올리는 보고의 `was_cancelled`와 같은 판정이다.
fn was_cancelled(run: &RunChange) -> bool {
    if run.slots.is_empty() {
        return run.jobs.values().any(|job| job["state"] == "cancelled");
    }
    let mut slots = run.slots.values();
    slots.any(|slot| slot.state == SlotState::Cancelled)
}

fn text(error: Error) -> String {
    error.to_string()
}

struct Judge {
    own: Workflows,
    runs: Entrusted,
    tasks: TaskService,
    network: NetworkNodes,
    /// 러너를 붙잡고 있으면 놓을 때.
    held_until: Option<Instant>,
}

impl Judge {
    fn run(mut self, durable: bool) {
        if durable && !self.judge() {
            return;
        }
        self.stop_runs(durable);
    }

    /// 앞 프로세스가 돌리던 것을 정하고, 멈출 것의 취소를 저장한 뒤 러너를 놓는다. 호스트가 끝나는 중이라
    /// 그만두었으면 거짓이다.
    fn judge(&mut self) -> bool {
        let Some(keys) = self.until_done("the last shutdown", |own| {
            own.network
                .judge_restart(&|key| own.seen(key))
                .map_err(|refusal| refusal.message)
        }) else {
            return false;
        };
        for key in &keys {
            let cancelled = self.until_done(key, |own| match own.runs.cancel(key) {
                // 다시 해도 같다. 멈추는 쪽([`Self::stop_one`])이 확인할 수 없는 실행으로 끝낸다.
                Err(Error::Unreadable(_)) => Ok(()),
                other => other.map_err(text),
            });
            if cancelled.is_none() {
                return false;
            }
        }
        self.let_go();
        true
    }

    /// 마스터이면 다른 머신에 남은 실행에 멈추라고 되풀이해 알리는 스레드를 띄운다. 답을 기다리는 일이라 따로 한다.
    fn resend_stops_later(&self) {
        let (tasks, own) = (self.tasks.clone(), self.own.clone());
        let spawned = std::thread::Builder::new()
            .name("network-resend".into())
            .spawn(move || {
                let mut next = Instant::now() + RESEND_EVERY;
                while !own.stopping.load(Ordering::Acquire) {
                    if Instant::now() >= next {
                        tasks.resend_network_stops();
                        next = Instant::now() + RESEND_EVERY;
                    }
                    tasty_utils::time::sleep(WAIT_AT_MOST);
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "runs left on other machines are not told to stop; the thread did not start");
        }
    }

    fn let_go(&mut self) {
        if self.held_until.take().is_some() {
            self.tasks.let_runners_start();
        }
    }

    fn stopping(&self) -> bool {
        self.own.stopping.load(Ordering::Acquire)
    }

    /// 될 때까지 되풀이한다. 호스트가 끝나는 중이면 그만둔다.
    fn until_done<T>(
        &mut self,
        what: &str,
        step: impl Fn(&Self) -> Result<T, String>,
    ) -> Option<T> {
        let mut told = None;
        loop {
            if self.stopping() {
                return None;
            }
            match step(self) {
                Ok(done) => return Some(done),
                Err(why) if told.as_ref() != Some(&why) => {
                    tracing::warn!(%what, %why, "work left for the network is not settled yet");
                    told = Some(why);
                }
                Err(_) => {}
            }
            if self.held_until.is_some_and(|until| Instant::now() >= until) {
                self.let_go();
            }
            self.pause(RETRY_EVERY);
        }
    }

    fn pause(&self, total: Duration) {
        let until = Instant::now() + total;
        while !self.stopping() && Instant::now() < until {
            tasty_utils::time::sleep(Duration::from_millis(50));
        }
    }

    fn seen(&self, key: &str) -> Result<RunSeen, String> {
        let found = match self.runs.run_of(key) {
            Err(Error::Unreadable(why)) => {
                tracing::warn!(%key, %why, "a run of the network is unreadable");
                return Ok(RunSeen::Unreadable);
            }
            found => found.map_err(text)?,
        };
        Ok(match found {
            None => RunSeen::Absent,
            Some(run) if run.state == RunState::Open => RunSeen::Open,
            Some(run) if was_cancelled(&run) => RunSeen::Cancelled,
            Some(_) => RunSeen::Ended,
        })
    }

    /// 멈춰야 하는 실행이 나올 때마다 취소하고, 프로세스와 쥔 요소까지 정리된 것을 확인하는 대로 알린다. 호스트가
    /// 끝날 때까지 돈다.
    fn stop_runs(&self, durable: bool) {
        // 마지막으로 로그에 남긴, 나아가지 못한 까닭.
        let mut open: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut settle_at = Instant::now() + SETTLE_EVERY;
        while !self.stopping() {
            let keys = if open.is_empty() {
                settle_at = Instant::now() + SETTLE_EVERY;
                self.network.wait_for_runs_to_stop(WAIT_AT_MOST)
            } else {
                self.network.runs_to_stop()
            };
            open.retain(|key, _| keys.contains(key));
            for key in keys {
                let told = open.entry(key.clone()).or_default();
                match self.stop_one(&key, durable) {
                    Ok(true) => {
                        open.remove(&key);
                    }
                    Ok(false) => {}
                    Err(why) if told.as_ref() != Some(&why) => {
                        tracing::warn!(%key, %why, "a run of the network that has to stop is not settled yet");
                        *told = Some(why);
                    }
                    Err(_) => {}
                }
            }
            if open.is_empty() {
                continue;
            }
            if Instant::now() >= settle_at {
                self.tasks.settle_left_runs();
                settle_at = Instant::now() + SETTLE_EVERY;
            }
            self.pause(LOOK_EVERY);
        }
    }

    /// 실행 하나를 취소하고 어디까지 멈췄는지 본다.
    fn stopped(&self, key: &str, durable: bool) -> Result<End, Error> {
        self.runs.cancel(key)?;
        // 임시 저장소에 실행이 없는 것은 앞 프로세스가 돌리던 것이라 멈췄는지 알 수 없다.
        if !durable && self.runs.run_of(key)?.is_none() {
            return Ok(End::Unknown);
        }
        self.runs.end_of(key)
    }

    /// 실행 하나를 취소하고, 정리가 끝났으면 알린다. 더 할 일이 없으면 참이다.
    fn stop_one(&self, key: &str, durable: bool) -> Result<bool, String> {
        let end = match self.stopped(key, durable) {
            // 다시 읽어도 같으므로 멈췄는지 알 수 없는 실행이다.
            Err(Error::Unreadable(why)) => {
                tracing::warn!(%key, %why, "whether a run of the network stopped is not known");
                End::Unknown
            }
            end => end.map_err(text)?,
        };
        let told = match end {
            End::Open => return Ok(false),
            End::Settled => self.network.run_stopped(key),
            End::Unknown => self.network.run_unknown(key),
        };
        told.map(|()| true).map_err(|refusal| refusal.message)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_workflow::SlotReport;

    use super::*;

    fn ended(job: &str, slots: [&str; 2]) -> RunChange {
        let of = |state: &str| -> SlotReport {
            serde_json::from_value(json!({ "state": state })).expect("a state")
        };
        RunChange {
            run_id: "w-1".into(),
            request_key: Some("k".into()),
            state: RunState::Finished,
            jobs: [("main".to_string(), json!({ "state": job }))].into(),
            slots: [
                ("a".to_string(), of(slots[0])),
                ("b".to_string(), of(slots[1])),
            ]
            .into(),
            read_outside: Default::default(),
        }
    }

    #[test]
    fn a_cancelled_task_beside_a_failed_one_makes_the_run_a_cancelled_one() {
        assert!(was_cancelled(&ended(
            "cancelled",
            ["succeeded", "cancelled"]
        )));
        assert!(was_cancelled(&ended("failed", ["failed", "cancelled"])));
        assert!(!was_cancelled(&ended("failed", ["failed", "skipped"])));
        // 밖의 실패로 건너뛴 자리만 있어도 job 은 cancelled 다. 멈춘 실행이면 취소된 자리가 있다.
        assert!(!was_cancelled(&ended(
            "cancelled",
            ["succeeded", "skipped"]
        )));
        // 자리의 상태를 싣지 않는 실행은 job 으로 안다.
        let mut alone = ended("cancelled", ["succeeded", "skipped"]);
        alone.slots.clear();
        assert!(was_cancelled(&alone));
    }
}
