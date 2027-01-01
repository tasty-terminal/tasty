//! 멈춰야 하는 회차. 소속을 벗은 노드가 맡은 workflow를 멈추게 하고, 멈춤 확인을 아래에서 모아 위로 보내고,
//! 마스터가 확인을 언제까지 기다리는지 정한다. 규칙은 `tasty_network_nodes::stops`에 있다.
//!
//! 소속을 벗은 허브와, 흐름에서 하위를 잃은 상위는 그 하위를 이탈 통지 기간 동안 더 당긴다("남은 하위"). 하위가
//! 멈추는 중이라고 답하는 동안에는 기간을 다시 센다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use tasty_network_nodes::upward::{PushError, Status};
use tasty_network_nodes::{BelowSeen, StopCause, StoppedRun};
use tasty_settings::NetworkRole;

use crate::poll::Pull;
use crate::service::lock;
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 이어서 이만큼 답하지 않은 하위는 주기 통신에 답하지 않는 노드다.
pub(crate) const SILENT_AFTER: u32 = 3;

impl Pull {
    /// 주기 통신에 답하지 않는 하위인가.
    pub(crate) fn is_silent(&self) -> bool {
        self.failures >= SILENT_AFTER
    }

    /// 이 프로세스가 답하는지를 아직 모르는 하위인가.
    pub(crate) fn is_unheard(&self) -> bool {
        self.status.is_none() && !self.is_silent()
    }
}

/// 당긴 결과에서 읽은 아래 노드의 상태.
#[derive(Debug, Default)]
pub(crate) struct ToldBelow {
    /// 멈추는 중인 노드.
    pub(crate) settling: BTreeSet<String>,
    /// 주기 통신에 답하지 않는 노드.
    pub(crate) silent: BTreeSet<String>,
    /// 답하는지를 위의 허브가 아직 모르는 노드. 이 노드가 직접 당기는 하위는 들지 않는다.
    pub(crate) unheard: BTreeSet<String>,
    pub(crate) unapplied: Vec<BelowSeen>,
}

/// 흐름에서 빠진 하위. 멈춤 확인을 들으려고 더 당긴다.
#[derive(Debug, Clone)]
pub(crate) struct Lingering {
    /// 그 하위를 당기던 네트워크의 마스터와 그때의 구성.
    pub(crate) master: String,
    pub(crate) config_id: String,
    until: Instant,
}

#[derive(Default)]
pub(crate) struct Stops {
    /// 멈춰야 하는 workflow가 생겼음을 기다리는 스레드에 알린다.
    wanted: (Mutex<()>, Condvar),
    lingering: Mutex<BTreeMap<String, Lingering>>,
    /// 하위마다, 이미 넘긴 멈춤 확인.
    heard: Mutex<BTreeMap<String, BTreeSet<StoppedRun>>>,
    /// 벗은 네트워크의 마스터 가운데, 맡긴 workflow를 멈춰야 하는 것으로 아직 옮겨 적지 못한 것. 이 잠금을 쥔 채
    /// "위로 올릴 목록"의 잠금을 잡는다.
    unmoved: Mutex<BTreeSet<String>>,
    /// 마스터가 벗은 것을 안 기기 → 그때나, 그 뒤 멈추는 중이라고 마지막으로 들은 때.
    left_at: Mutex<BTreeMap<String, Instant>>,
    /// 마스터가 구성으로 해제할 기기 가운데 아직 해제를 보내 보지 않은 것.
    releasing: Mutex<BTreeSet<String>>,
}

/// 마스터가 한 구성의 해제를 보내는 동안 쥔다. 기기마다 해제 시도가 끝난 대로 풀고([`Self::tried`]), 버리면 남은
/// 것을 모두 푼다.
pub(crate) struct Releasing {
    service: NetworkNodes,
    /// 해제가 닿아 벗을 기기 → 그것이 받을 해제의 대상. 자기 앞으로 가는 해제가 없으면 위의 허브가 전파한다.
    by: BTreeMap<String, String>,
}

impl Releasing {
    /// `target`에 해제를 보내 보았다. 닿았든 아니든 그 해제로 벗는 기기의 통지 기간과, 흐름에서 빠진 뒤 더 당기는
    /// 기간을 지금부터 센다.
    pub(crate) fn tried(&self, target: &str) {
        let stops = &self.service.inner.stops;
        let now = Instant::now();
        let until = now + self.service.watch_after_leave();
        // 푼 것을 본 스레드가 앞의 시각으로 기간을 재지 않게, 시각을 먼저 적는다.
        let done = self.by.iter().filter(|(_, by)| *by == target);
        for (device_id, _) in done {
            lock(&stops.left_at).insert(device_id.clone(), now);
            if let Some(one) = lock(&stops.lingering).get_mut(device_id) {
                one.until = until;
            }
            lock(&stops.releasing).remove(device_id);
        }
    }
}

impl Drop for Releasing {
    fn drop(&mut self) {
        lock(&self.service.inner.stops.releasing).clear();
    }
}

impl NetworkNodes {
    /// 마스터: 곧 해제를 보낸다. `by`는 벗을 기기마다 그것이 받을 해제의 대상이다. 거기 맡긴 회차를 멈춰야 하는
    /// 것으로 적기 전에 부른다. 해제를 보내 볼 때까지 그 회차에 취소를 보내지 않고([`Self::is_releasing`]) 멈춤
    /// 확인을 포기하지도 않는다([`Self::stop_is_out_of_reach`]). 구성은 하나씩 돌므로 한 번에 하나만 있다.
    pub(crate) fn releasing(&self, by: BTreeMap<String, String>) -> Releasing {
        *lock(&self.inner.stops.releasing) = by.keys().cloned().collect();
        Releasing {
            service: self.clone(),
            by,
        }
    }

    /// 마스터가 해제할 그 기기에 해제를 아직 보내 보지 않았는가. 해제를 받은 노드는 맡은 것을 스스로 멈추고 알린다.
    /// 해제보다 취소가 먼저 닿아 실행이 끝나면, 그 끝난 보고를 상위가 이미 가져간 노드는 벗을 때 알릴 것이 남지 않아
    /// 멈춤 확인을 보내지 않는다. 마스터는 해제한 노드에 물을 길도 없다.
    pub(crate) fn is_releasing(&self, device_id: &str) -> bool {
        lock(&self.inner.stops.releasing).contains(device_id)
    }

    fn notice(&self) -> Duration {
        Duration::from_secs(self.settings().leave_notice_secs)
    }

    /// 벗은 하위를 더 당기는 기간. 하위의 통지 기간이 이 노드의 것과 같아도 하위가 기억을 지운 뒤의 답("소속
    /// 없음")을 보도록 당기는 간격 세 번만큼 길다.
    pub(crate) fn watch_after_leave(&self) -> Duration {
        let interval = self.settings().poll_interval_ms;
        self.notice() + Duration::from_millis(interval.saturating_mul(3))
    }

    /// `master`의 네트워크에서 벗었다. 그 마스터가 맡긴 workflow를 멈춰야 하는 것으로 옮긴다. 적지 못하면 켜져
    /// 있는 동안 다시 하고([`NetworkNodes::mind_departure`]), 꺼졌으면 다시 켜질 때 옮긴다
    /// ([`NetworkNodes::resume_stops`]).
    pub(crate) fn stop_runs_of(&self, master: &str) {
        lock_io(&self.inner.stops.unmoved).insert(master.to_string());
        if let Err(refusal) = self.move_left_runs() {
            tracing::error!(
                reason = refusal.reason,
                "{}; what the network this Tasty left entrusted goes on until this can be saved",
                refusal.message
            );
        }
        self.tell_runs_to_stop();
    }

    /// 벗은 네트워크에서 맡은 것 가운데 아직 옮겨 적지 못한 것을 옮긴다. 오류면 남은 것이 있다. 새로 맡기 전에
    /// 부르므로, 같은 네트워크에 다시 들어가 맡은 것은 옮기지 않는다.
    pub(crate) fn move_left_runs(&self) -> Result<(), Refusal> {
        let mut unmoved = lock_io(&self.inner.stops.unmoved);
        if unmoved.is_empty() {
            return Ok(());
        }
        let me = self.device_id()?;
        self.with_outbox(|outbox| {
            let mut changed = false;
            for master in unmoved.iter() {
                changed |= outbox.leave(&me, master);
            }
            ((), changed)
        })?;
        unmoved.clear();
        drop(unmoved);
        self.tell_runs_to_stop();
        Ok(())
    }

    /// `master`의 네트워크에서 벗으면서 멈출 것을 아직 옮겨 적지 못했는가.
    pub(crate) fn has_left_runs(&self, master: &str) -> bool {
        lock_io(&self.inner.stops.unmoved).contains(master)
    }

    pub(crate) fn tell_runs_to_stop(&self) {
        let (held, wanted) = &self.inner.stops.wanted;
        drop(lock(held));
        wanted.notify_all();
    }

    /// 멈춰야 하는데 멈춘 것을 아직 확인하지 않은 workflow의 요청 키. 제출이 아직 처리되는 중인 것은 뺀다.
    pub fn runs_to_stop(&self) -> Vec<String> {
        let Ok(outbox) = self.seen(|view| view.outbox.clone()) else {
            return Vec::new();
        };
        let submitting = lock(&self.inner.upward.submitting);
        let mut stopping = outbox.stopping();
        stopping.retain(|key| !submitting.contains_key(key));
        stopping
    }

    /// 멈춰야 하는 workflow가 생길 때까지, 길어도 `timeout`까지 기다린다.
    pub fn wait_for_runs_to_stop(&self, timeout: Duration) -> Vec<String> {
        crate::view::off_main("a wait for runs to stop");
        let (held, wanted) = &self.inner.stops.wanted;
        let guard = lock(held);
        let stopping = self.runs_to_stop();
        if stopping.is_empty() {
            drop(wanted.wait_timeout(guard, timeout));
            return self.runs_to_stop();
        }
        stopping
    }

    /// 흐름에서 빠진 하위를 얼마 동안 더 당긴다.
    pub(crate) fn linger(
        &self,
        master: &str,
        config_id: &str,
        below: impl Iterator<Item = String>,
    ) {
        let until = Instant::now() + self.watch_after_leave();
        let mut lingering = lock(&self.inner.stops.lingering);
        for id in below {
            lingering.entry(id).or_insert_with(|| Lingering {
                master: master.to_string(),
                config_id: config_id.to_string(),
                until,
            });
        }
    }

    /// 더 당길 하위. 다시 흐름에 든 것(`in_flow`)과 기간이 지난 것은 뺀다. 아직 해제를 보내 보지 않은 하위는 기간이
    /// 지나도 남긴다. 멈춤 확인은 해제를 받은 뒤에야 온다.
    pub(crate) fn lingering(&self, in_flow: &[String]) -> Vec<String> {
        let now = Instant::now();
        // 먼저 읽는다. 여기 없는 것은 기간을 이미 다시 셌다([`Releasing::tried`]).
        let releasing = lock(&self.inner.stops.releasing).clone();
        let mut lingering = lock(&self.inner.stops.lingering);
        lingering
            .retain(|id, one| (now < one.until || releasing.contains(id)) && !in_flow.contains(id));
        lingering.keys().cloned().collect()
    }

    pub(crate) fn lingering_of(&self, below: &str) -> Option<Lingering> {
        lock(&self.inner.stops.lingering).get(below).cloned()
    }

    pub(crate) fn has_lingering(&self) -> bool {
        !lock(&self.inner.stops.lingering).is_empty()
    }

    /// `master`의 네트워크에서 벗은 뒤 더 당기는 하위와 그 아래에서, 아직 멈추는 중인 노드.
    pub(crate) fn settling_behind(&self, master: &str) -> Vec<String> {
        let behind: Vec<String> = lock(&self.inner.stops.lingering)
            .iter()
            .filter(|(_, one)| one.master == master)
            .map(|(id, _)| id.clone())
            .collect();
        let mut settling: Vec<String> = self
            .pulls()
            .into_iter()
            .filter(|(id, pull)| behind.contains(id) && !pull.is_silent())
            .filter_map(|(_, pull)| pull.status)
            .flat_map(|status| status.settling)
            .collect();
        settling.sort();
        settling.dedup();
        settling
    }

    /// 이 노드 아래의 지금 상태.
    pub(crate) fn told_below(&self) -> ToldBelow {
        self.told_in(&self.pulls())
    }

    /// 당긴 결과 `pulls`에서 읽은 이 노드 아래의 상태. 흐름에서 빠져 더 당기는 하위는 다른 길로 마스터에 답하고
    /// 있을 수 있으므로, 그 하위와 그 아래에서는 멈추는 중인 노드만 본다.
    pub(crate) fn told_in(&self, pulls: &BTreeMap<String, Pull>) -> ToldBelow {
        let behind: BTreeSet<String> = lock(&self.inner.stops.lingering).keys().cloned().collect();
        let mut told = ToldBelow::default();
        for (id, pull) in pulls {
            let in_flow = !behind.contains(id);
            if pull.is_silent() {
                if in_flow {
                    told.silent.insert(id.clone());
                }
                continue;
            }
            let Some(status) = &pull.status else {
                continue;
            };
            told.settling.extend(status.settling.iter().cloned());
            if in_flow {
                told.silent.extend(status.silent.iter().cloned());
                told.unheard.extend(status.unheard.iter().cloned());
                if pull.failures == 0 {
                    told.unapplied.extend_from_slice(&status.unapplied);
                }
            }
        }
        told
    }

    /// 하위의 답에서 멈춤 확인과 멈추는 중인 노드를 읽는다. `master`는 그 하위를 당긴 네트워크의 마스터다.
    /// 마스터는 바로 반영하고, 소속이 남은 허브는 항목으로 올리고, 소속을 벗은 허브는 자기 통지에 합친다. 넘기지
    /// 못한 것은 다음에 당길 때 다시 넘긴다.
    pub(crate) fn hear_stops(&self, master: &str, below: &str, status: &Status) {
        if !status.settling.is_empty() {
            let until = Instant::now() + self.watch_after_leave();
            if let Some(one) = lock(&self.inner.stops.lingering).get_mut(below) {
                one.until = until;
            }
            self.keep_pulling_gone(below, until);
        }
        let is_master = self.settings().role == NetworkRole::Master;
        if is_master {
            let mut left_at = lock(&self.inner.stops.left_at);
            for id in &status.settling {
                left_at.insert(id.clone(), Instant::now());
            }
        }
        let told: BTreeSet<StoppedRun> = status.stopped.iter().cloned().collect();
        let known = lock(&self.inner.stops.heard)
            .get(below)
            .cloned()
            .unwrap_or_default();
        let mut kept = BTreeSet::new();
        for run in told {
            if known.contains(&run) {
                kept.insert(run);
                continue;
            }
            match self.pass_stop(is_master, master, &run) {
                Ok(()) => {
                    tracing::info!(device_id = %run.device_id, key = %run.key, "a node that left stopped a run of the network");
                    kept.insert(run);
                }
                Err(refusal) => tracing::warn!(
                    reason = refusal.reason,
                    "{}; the stop of a run is told again on the next pull",
                    refusal.message
                ),
            }
        }
        let mut heard = lock(&self.inner.stops.heard);
        if kept.is_empty() {
            heard.remove(below);
        } else {
            heard.insert(below.to_string(), kept);
        }
    }

    fn pass_stop(&self, is_master: bool, master: &str, run: &StoppedRun) -> Result<(), Refusal> {
        if is_master {
            return self.with_inbox(|inbox| ((), inbox.confirm_stop(&run.device_id, &run.key)));
        }
        if self.add_stopped_below(master, run) {
            return Ok(());
        }
        let me = self.device_id()?;
        self.with_outbox(|outbox| {
            let carried = outbox.carry_stopped(&me, master, run);
            let changed = carried.is_ok();
            (carried, changed)
        })?
        .map_err(|PushError::TooLarge { bytes }| {
            Refusal::new("item_too_large", format!("the item takes {bytes} bytes"))
        })
    }

    /// 마스터: 그 기기들이 네트워크에서 벗었다. 거기 맡긴 회차를 멈춰야 하는 것으로 적는다. 그래프에 적기 전에
    /// 부른다. 사이에 꺼지면 같은 변화를 다시 처리하면서 다시 적는다.
    pub(crate) fn mark_left(&self, devices: &BTreeSet<String>) -> Result<(), Refusal> {
        if devices.is_empty() {
            return Ok(());
        }
        let me = self.device_id()?;
        self.with_inbox(|inbox| {
            let gone = |_: &str, on: &str| on != me && devices.contains(on);
            ((), inbox.must_stop(StopCause::Left, gone))
        })?;
        let now = Instant::now();
        let mut left_at = lock(&self.inner.stops.left_at);
        left_at.extend(devices.iter().map(|id| (id.clone(), now)));
        Ok(())
    }

    /// 마스터: 그 기기의 멈춤 확인을 더 기다리지 않는가. 흐름이 없거나 그 기기나 길 위의 노드가 주기 통신에 답하지
    /// 않을 때만이다. 네트워크에서 벗은 기기는 그 뒤로도 통지 기간만큼 기다린다. 해제할 기기는 해제를 보내 볼 때까지
    /// 기다리고 그때부터 기간을 센다.
    pub(crate) fn stop_is_out_of_reach(&self, device_id: &str, cause: StopCause) -> bool {
        // 이 머신에는 언제나 닿는다. 흐름에는 자기에게 가는 길이 없다.
        if self.device_id().is_ok_and(|me| me == device_id) {
            return false;
        }
        let Ok(graph) = self.shown_graph() else {
            return false;
        };
        let route = graph.and_then(|graph| graph.route_to(device_id));
        let reached = route.is_some_and(|route| {
            let silent = self.told_below().silent;
            !route.iter().any(|id| silent.contains(id))
        });
        if reached {
            return false;
        }
        match cause {
            StopCause::StartUnknown | StopCause::ResultLost => true,
            StopCause::Left if self.is_releasing(device_id) => false,
            StopCause::Left => {
                let mut left_at = lock(&self.inner.stops.left_at);
                // 다시 켜진 마스터는 그때부터 센다.
                let since = *left_at
                    .entry(device_id.to_string())
                    .or_insert_with(Instant::now);
                since.elapsed() >= self.notice()
            }
        }
    }
}
