//! 주기 통신. 마스터와 허브가 흐름상 하위를 `poll_interval_ms`마다 당긴다(`network.pull`).
//!
//! 하위 하나에 스레드 하나와 주기 통신용 채널 하나를 둔다. 채널은 구성 적용 같은 그 밖의 요청이 쓰는
//! 채널(`channels`)과 따로라, 오래 걸리는 요청이 당기기를 막지 않는다. 받은 응답은 저장한 뒤에만 그
//! `next`를 다음 `ack`로 보낸다. 허브는 자기 "위로 올릴 목록"에, 마스터는 받은 항목 목록에 저장한다. 그 하위로
//! 내려보낼 답도 같은 요청에 싣고, 하위가 저장했다고 답한 뒤에 지운다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::remote_link::RequestError;
use tasty_network_nodes::Gone;
use tasty_network_nodes::replies::REPLIES_BYTES;
use tasty_network_nodes::upward::{
    Inbox, Outbox, PULL_METHOD, PullRequest, PullResponse, Seen, Status,
};
use tasty_settings::NetworkRole;

use crate::below::Channel;
use crate::changes::Fact;
use crate::service::{Inner, lock};
use crate::stops::Lingering;
use crate::store::now_ms;
use crate::{NetworkNodes, Refusal};

/// 주기 통신 하나의 답을 기다리는 시간.
pub(crate) const PULL_TIMEOUT: Duration = Duration::from_secs(10);
/// 당길 하위 목록을 다시 읽는 간격의 상한.
const PLAN_INTERVAL: Duration = Duration::from_secs(1);

/// 지금 당길 대상.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    master: String,
    config_id: String,
    /// 이 노드가 마스터라 받은 항목을 받은 항목 목록에 둔다. 아니면 자기 "위로 올릴 목록"에 더한다.
    as_master: bool,
    below: Vec<String>,
    /// 흐름상 하위. `below`에는 소속을 벗어 흐름에서 빠졌지만 통지 기간 동안 더 당기는 하위도 있다.
    flow: Vec<String>,
    /// 당기는 하위마다 이 노드가 아는 그 하위의 소속(`config_id`). 마스터는 마지막으로 적용한 값이고,
    /// 허브는 자기를 거쳐 적용된 값이다. 적용한 적이 없으면 없다.
    known: BTreeMap<String, String>,
}

/// 소속을 벗었다고 답한 하위. 이 노드가 그것을 위로 알렸다.
#[derive(Debug, Clone)]
struct GoneBelow {
    /// 그 하위가 벗은 소속.
    config_id: String,
    /// 마지막으로 알린 까닭.
    gone: Gone,
    /// 그때 함께 알린, 그 하위가 전하지 못한 해제의 대상. 벗은 직후의 답에는 아직 비어 있을 수 있다.
    undelivered: Vec<String>,
    /// 이때까지는 계속 당긴다. 이 노드의 이탈 통지 기간이다. 그 뒤로는 새 소속이 적용될 때까지 당기지
    /// 않는다.
    until: Instant,
}

/// 하위 하나의 주기 통신 상태.
#[derive(Debug, Clone, Default)]
struct Polled {
    last_pulled_at_ms: Option<u64>,
    /// 마지막으로 성공한 뒤 이어서 실패한 횟수.
    failures: u32,
    /// 이어지는 실패의 첫 시각. 실패가 없으면 없다.
    failing_since_ms: Option<u64>,
    /// 주기 통신용 채널을 연 횟수.
    opens: u32,
    error: Option<String>,
    status: Option<Status>,
}

/// 하위 하나를 당긴 결과의 사본. 그 하위와 그 아래가 닿는지를 정하는 데 쓴다.
pub(crate) struct Pull {
    /// 마지막으로 성공한 시각.
    pub(crate) last_ms: Option<u64>,
    /// 마지막으로 성공한 뒤 이어서 실패한 횟수.
    pub(crate) failures: u32,
    pub(crate) failing_since_ms: Option<u64>,
    pub(crate) error: Option<String>,
    /// 마지막 답. 답을 받은 적이 없으면 없다.
    pub(crate) status: Option<Status>,
}

/// 위 방향의 상태: 목록의 메모리 사본과 주기 통신 스레드가 나눠 쓰는 것.
pub(crate) struct Upward {
    pub(crate) outbox: Mutex<Option<Arc<Outbox>>>,
    pub(crate) inbox: Mutex<Option<Arc<Inbox>>>,
    /// 받은 항목 목록이 바뀌었음을 결과를 기다리는 스레드에 알린다. 이 잠금을 쥔 채 사본의 잠금만 잡는다.
    pub(crate) arrived: (Mutex<()>, Condvar),
    /// 지금 이 프로그램이 처리하는, 네트워크로 온 제출의 요청 키와 그 수.
    pub(crate) submitting: Mutex<BTreeMap<String, u32>>,
    /// 이 프로그램이 시작한 뒤 받은 제출의 요청 키. 시작한 뒤의 확인을 마치면 더 모으지 않아 없다.
    pub(crate) taken: Mutex<Option<BTreeSet<String>>>,
    /// 소속 정보의 상위가 마지막으로 당겨 간 시각.
    pub(crate) pulled_at: Mutex<Option<u64>>,
    /// 이 프로그램이 주기 통신을 쓰기로 했다.
    enabled: AtomicBool,
    stopped: AtomicBool,
    /// 관리 스레드가 돌고 있다. 띄울지와 끝낼지를 이 잠금 안에서 정한다.
    running: Mutex<bool>,
    plan: Mutex<Option<Plan>>,
    /// 스레드가 돌고 있는 하위.
    workers: Mutex<BTreeSet<String>>,
    polled: Mutex<BTreeMap<String, Polled>>,
    /// 소속을 벗었다고 답한 하위.
    gone: Mutex<BTreeMap<String, GoneBelow>>,
}

impl Default for Upward {
    fn default() -> Self {
        Self {
            taken: Mutex::new(Some(BTreeSet::new())),
            outbox: Mutex::default(),
            inbox: Mutex::default(),
            arrived: Default::default(),
            submitting: Mutex::default(),
            pulled_at: Mutex::default(),
            enabled: AtomicBool::default(),
            stopped: AtomicBool::default(),
            running: Mutex::default(),
            plan: Mutex::default(),
            workers: Mutex::default(),
            polled: Mutex::default(),
            gone: Mutex::default(),
        }
    }
}

/// 스레드가 서비스를 붙잡아 두지 않게 약한 참조로 든다. 서비스가 사라졌거나 멈췄으면 없다.
pub(crate) fn alive(inner: &Weak<Inner>) -> Option<NetworkNodes> {
    let inner = inner.upgrade()?;
    (!inner.upward.stopped.load(Ordering::Relaxed)).then_some(NetworkNodes { inner })
}

impl NetworkNodes {
    /// 주기 통신을 쓰게 한다. 스레드는 이 노드가 마스터이거나 소속이 있을 때만 돈다. 네트워크를 쓰지 않는
    /// 노드에는 스레드가 없다. 여러 번 불러도 된다.
    pub fn start_polling(&self) {
        self.inner.upward.enabled.store(true, Ordering::SeqCst);
        self.refresh_polling();
    }

    /// 주기 통신이 돌아야 하는가. 마스터이거나 소속이 있을 때, 소속을 벗은 뒤의 일이 남았을 때다.
    fn polling_needed(&self) -> bool {
        let upward = &self.inner.upward;
        upward.enabled.load(Ordering::SeqCst)
            && !upward.stopped.load(Ordering::Relaxed)
            && (self.settings().role == NetworkRole::Master
                || matches!(self.seen(|view| view.membership.clone()), Ok(Some(_)))
                || self.is_departing()
                || self.has_lingering())
    }

    /// 주기 통신이 돌아야 하는데 관리 스레드가 없으면 띄운다. 소속을 저장하거나 지운 뒤, 역할이 바뀐 뒤,
    /// 구성이 끝난 뒤에 부른다. 돌 필요가 없어진 스레드는 다음에 깰 때 스스로 끝난다. 소속은 메모리의
    /// 사본에서 읽으므로 주 스레드에서 불러도 파일이나 느린 잠금에 닿지 않는다.
    pub(crate) fn refresh_polling(&self) {
        let mut running = lock(&self.inner.upward.running);
        if *running || !self.polling_needed() {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("network-poll".into())
            .spawn(move || manage(&inner));
        match spawned {
            Ok(_) => *running = true,
            Err(error) => tracing::warn!(%error, "the network poll thread did not start"),
        }
    }

    /// 관리 스레드가 돌고 있는가.
    #[cfg(test)]
    pub(crate) fn polling(&self) -> bool {
        *lock(&self.inner.upward.running)
    }

    /// 주기 통신을 멈춘다. 돌던 스레드는 다음에 깰 때 끝난다.
    pub fn stop_polling(&self) {
        self.inner.upward.stopped.store(true, Ordering::Relaxed);
    }

    /// 당길 하위 목록을 다시 읽고, 스레드가 없는 하위의 스레드를 띄운다. 다음에 다시 읽을 때까지의
    /// 시간을 돌려준다.
    fn plan_pulls(&self, inner: &Weak<Inner>) -> Duration {
        let plan = self.pull_plan();
        let mut below = plan
            .as_ref()
            .map(|plan| plan.below.clone())
            .unwrap_or_default();
        let flow = plan
            .as_ref()
            .map(|plan| plan.flow.clone())
            .unwrap_or_default();
        let before = std::mem::replace(&mut *lock(&self.inner.upward.plan), plan);
        // 흐름에서 빠진 하위는 해제를 받아 멈추는 중일 수 있다.
        if let Some(before) = before {
            let lost = before.flow.into_iter().filter(|id| !flow.contains(id));
            self.linger(&before.master, &before.config_id, lost);
        }
        let behind = self.lingering(&flow).into_iter();
        let behind: Vec<String> = behind.filter(|id| !below.contains(id)).collect();
        below.extend(behind);
        lock(&self.inner.upward.polled).retain(|device_id, _| below.contains(device_id));
        for device_id in below {
            if !lock(&self.inner.upward.workers).insert(device_id.clone()) {
                continue;
            }
            let (inner, below) = (inner.clone(), device_id.clone());
            let spawned = std::thread::Builder::new()
                .name("network-pull".into())
                .spawn(move || pull_loop(&inner, &below));
            if let Err(error) = spawned {
                tracing::warn!(%error, %device_id, "the pull thread did not start");
                lock(&self.inner.upward.workers).remove(&device_id);
            }
        }
        self.interval().min(PLAN_INTERVAL)
    }

    fn interval(&self) -> Duration {
        Duration::from_millis(self.settings().poll_interval_ms)
    }

    /// 지금 당길 대상. 마스터는 저장된 그래프에서 자기의 흐름상 하위를, 그 밖의 노드는 소속 정보의
    /// 흐름상 하위를 당긴다. 소속이 없는 노드는 당기지 않는다. 소속을 벗었다고 답한 하위는 이 노드의
    /// 이탈 통지 기간 동안만 더 당긴다.
    fn pull_plan(&self) -> Option<Plan> {
        let mut plan = if self.settings().role == NetworkRole::Master {
            let me = self.device_id().ok()?;
            let graph = self.shown_graph().ok()??;
            let below = graph.flow_children(&me);
            let known = below
                .iter()
                .filter_map(|id| Some((id.clone(), graph.node(id)?.applied_config_id.clone()?)))
                .collect();
            Plan {
                flow: below.clone(),
                below,
                known,
                master: me,
                config_id: graph.config.config_id.clone(),
                as_master: true,
            }
        } else {
            let own = self.read_membership().ok()??;
            let below: Vec<String> = own
                .below
                .iter()
                .map(|child| child.device_id.clone())
                .collect();
            Plan {
                flow: below.clone(),
                below,
                known: own
                    .below
                    .iter()
                    .filter_map(|child| Some((child.device_id.clone(), child.config_id.clone()?)))
                    .collect(),
                master: own.master,
                config_id: own.config_id,
                as_master: false,
            }
        };
        let now = Instant::now();
        let mut gone = lock(&self.inner.upward.gone);
        // 흐름상 하위도 아니고 통지 기간도 지난 하위는 잊는다.
        gone.retain(|device_id, left| now < left.until || plan.below.contains(device_id));
        for (device_id, left) in gone.iter() {
            let same = plan.known.get(device_id) == Some(&left.config_id);
            if now < left.until {
                if !plan.below.contains(device_id) {
                    plan.below.push(device_id.clone());
                    plan.known.insert(device_id.clone(), left.config_id.clone());
                }
            } else if same {
                // 그 소속을 벗었다고 알린 하위는 새 소속이 적용될 때까지 당기지 않는다.
                plan.below.retain(|id| id != device_id);
            }
        }
        Some(plan)
    }

    /// 당긴 하위의 답에서 그 하위의 소속을 읽는다. 이 노드가 아는 소속을 벗었으면 한 번 알린다. 마스터는
    /// 바로 그래프에 적고, 허브는 "위로 올릴 목록"에 담아 마스터까지 올린다.
    fn judge(&self, plan: &Plan, below: &str, status: &Status) {
        let seen = match status.seen_from(&plan.master) {
            Seen::Member => {
                lock(&self.inner.upward.gone).remove(below);
                // 옛 소속으로 답하는 노드에 전하지 못한 해제가 있으면 지금 다시 보낸다.
                if let Some(config_id) = &status.config_id {
                    self.saw_old_membership(below, config_id);
                }
                return;
            }
            // 해제를 받아 벗은 것은 해제를 보낸 쪽이 이미 안다.
            Seen::Released => return,
            Seen::Rejected => Gone::Rejected,
            Seen::Left => Gone::Left,
            Seen::NoMembership => Gone::NoMembership,
        };
        // 이 노드를 거쳐 적용된 소속이 없는 하위는 소속이 없는 것이 맞다.
        let Some(config_id) = plan.known.get(below) else {
            return;
        };
        {
            let mut gone = lock(&self.inner.upward.gone);
            let told = gone.get(below).filter(|left| left.config_id == *config_id);
            if told.is_some_and(|left| left.gone == seen && left.undelivered == status.undelivered)
            {
                return;
            }
            let until = told.map_or_else(
                || Instant::now() + self.watch_after_leave(),
                |left| left.until,
            );
            gone.insert(
                below.to_string(),
                GoneBelow {
                    config_id: config_id.clone(),
                    gone: seen,
                    undelivered: status.undelivered.clone(),
                    until,
                },
            );
        }
        tracing::info!(device_id = %below, gone = ?seen, "a node below is no longer a member of this network");
        if plan.as_master {
            self.note_fact(Fact::Departed {
                device_id: below.to_string(),
                config_id: config_id.clone(),
                gone: seen,
                undelivered: status.undelivered.clone(),
            });
            return;
        }
        let body = Fact::departed_body(below, config_id, &status.undelivered);
        if let Err(refusal) = self.push_item(Fact::kind_of(seen), body) {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the change is told again on the next pull",
                refusal.message
            );
            lock(&self.inner.upward.gone).remove(below);
        }
    }

    /// 벗었다고 알린 하위를 `until`까지 더 당긴다.
    pub(crate) fn keep_pulling_gone(&self, below: &str, until: Instant) {
        if let Some(gone) = lock(&self.inner.upward.gone).get_mut(below) {
            gone.until = until;
        }
    }

    /// 당기는 하위마다의 결과. 잠금 한 번으로 읽으므로 값이 모두 같은 때의 것이다. 한 판정에서는 이것을 한 번만
    /// 읽는다.
    pub(crate) fn pulls(&self) -> BTreeMap<String, Pull> {
        lock(&self.inner.upward.polled)
            .iter()
            .map(|(id, one)| {
                let pull = Pull {
                    last_ms: one.last_pulled_at_ms,
                    failures: one.failures,
                    failing_since_ms: one.failing_since_ms,
                    error: one.error.clone(),
                    status: one.status.clone(),
                };
                (id.clone(), pull)
            })
            .collect()
    }

    /// 그 하위가 소속을 벗었다고 알린 기억을 지운다. 다음에 당길 때 같은 답을 보면 다시 알린다.
    pub(crate) fn forget_gone(&self, below: &str) {
        lock(&self.inner.upward.gone).remove(below);
    }

    /// 하위 연결에 기록과 다른 기기가 나타났다. `profile`은 그 연결의 프로필이다. 마스터는 자기 목록에서의
    /// 머신 이름과 나타난 기기 ID를 받은 항목 목록에 저장하고 그 연결을 다시 구성한다. 소속이 있는 허브는
    /// 같은 내용을 "위로 올릴 목록"에 담아 마스터까지 올린다. 네트워크에 속하지 않은 노드는 알릴 곳이 없다.
    /// 알릴 것을 저장하지 못했으면 거짓이다.
    pub(crate) fn new_device_below(&self, profile: &str, device_id: &str) -> bool {
        let targets = match self.targets() {
            Ok(targets) => targets,
            Err(refusal) => {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
                return false;
            }
        };
        let Some(target) = targets.into_iter().find(|target| target.profile == profile) else {
            tracing::debug!(%profile, "another device answers on a profile that is not on the machine list");
            return true;
        };
        let machine = target.machine;
        let body = json!({ "machine": machine, "device_id": device_id });
        let kept = if self.settings().role == NetworkRole::Master {
            self.device_id().and_then(|me| {
                self.with_inbox(|inbox| {
                    inbox.add_own(&me, crate::changes::BELOW_NEW_DEVICE, body);
                    ((), true)
                })
            })
        } else {
            match self.read_membership() {
                Ok(Some(_)) => self
                    .push_item(crate::changes::BELOW_NEW_DEVICE, body)
                    .map(|_| ()),
                Ok(None) => return true,
                Err(refusal) => Err(refusal),
            }
        };
        match kept {
            Ok(()) => {
                tracing::info!(%machine, %device_id, "another device appeared on a connection below");
                if self.settings().role == NetworkRole::Master {
                    // 저장해 둔 항목을 꺼내 그 연결을 다시 구성한다.
                    self.handle_changes();
                }
                true
            }
            Err(refusal) => {
                tracing::warn!(
                    reason = refusal.reason,
                    "{}; the new device is told when the connection is opened again",
                    refusal.message
                );
                false
            }
        }
    }

    pub(crate) fn pull_failed(&self, below: &str, error: String) {
        let mut polled = lock(&self.inner.upward.polled);
        let entry = polled.entry(below.to_string()).or_default();
        entry.failures = entry.failures.saturating_add(1);
        entry.failing_since_ms.get_or_insert_with(now_ms);
        entry.error = Some(error);
    }

    pub(crate) fn pull_answered(&self, below: &str, status: Status) {
        let mut polled = lock(&self.inner.upward.polled);
        let entry = polled.entry(below.to_string()).or_default();
        entry.last_pulled_at_ms = Some(now_ms());
        entry.failures = 0;
        entry.failing_since_ms = None;
        entry.error = None;
        entry.status = Some(status);
    }

    /// 주기 통신용 채널을 연다. 채널이 없으면 열고, 열지 못하면 실패로 적는다.
    fn open_channel(&self, below: &str, channel: &mut Option<Box<dyn Channel>>) {
        let failed = |error: String| self.pull_failed(below, error);
        // 프로필이 바뀐 하위의 채널은 다음 접속을 기다리지 않고 다시 연다.
        if channel.as_ref().is_some_and(|open| open.stale()) {
            *channel = None;
            self.drop_line(below);
        }
        if channel.is_none() {
            match self.open_line(below) {
                Ok(opened) => {
                    *channel = Some(opened);
                    let mut polled = lock(&self.inner.upward.polled);
                    let entry = polled.entry(below.to_string()).or_default();
                    entry.opens = entry.opens.saturating_add(1);
                }
                Err(error) => failed(error.to_string()),
            }
        }
    }

    /// 요청 하나를 보내 답을 받는다. 답을 얻지 못한 채널은 버려 다음에 다시 연다.
    fn call_pull(
        &self,
        below: &str,
        channel: &mut Option<Box<dyn Channel>>,
        request: &PullRequest,
    ) -> Option<PullResponse> {
        let answer = channel
            .as_ref()?
            .call(PULL_METHOD, json!(request), PULL_TIMEOUT);
        let why = match answer {
            Ok(answer) => match serde_json::from_value::<PullResponse>(answer) {
                Ok(response) => return Some(response),
                Err(error) => format!("the answer is not a pull answer: {error}"),
            },
            // 하위가 오류로 답했다. 채널은 살아 있다.
            Err(RequestError::Remote(error)) => error.to_string(),
            Err(error) => {
                *channel = None;
                format!("{error:?}")
            }
        };
        self.pull_failed(below, why);
        None
    }

    /// 하위 `below`의 응답에 실린 항목을 저장한다. 저장을 마친 뒤에만 그 응답의 `next`가 다음 `ack`가 된다. 실린
    /// 것이 없고 `next`가 보낸 `ack` 그대로면 항목으로는 저장할 것이 없다. 하위가 저장했다고 답한 답(`replies`)은
    /// 지운다.
    fn keep_pulled(
        &self,
        as_master: bool,
        below: &str,
        request: &PullRequest,
        response: &PullResponse,
    ) -> Result<(), Refusal> {
        let moved = !response.items.is_empty() || response.next != request.ack;
        let delivered = response.took_replies;
        if as_master {
            self.with_inbox(|inbox| {
                if moved {
                    inbox.take(below, response);
                }
                if delivered {
                    inbox.replies.delivered(below, &request.replies);
                }
                ((), moved || delivered)
            })?;
        } else {
            self.with_outbox(|outbox| {
                if moved {
                    outbox.take(below, response);
                }
                if delivered {
                    outbox.replies.delivered(below, &request.replies);
                }
                ((), moved || delivered)
            })?;
        }
        if as_master && moved {
            self.handle_changes();
            self.handle_submissions();
        }
        Ok(())
    }

    /// 흐름에서 빠진 하위를 한 번 당긴다. 상태와, 그 하위가 벗었으면 끝난 결과만 달라고 한다. 해제가 닿지 않아 아직
    /// 옛 소속인 하위의 항목은 다음 상위가 가져간다.
    fn pull_behind(&self, behind: &Lingering, below: &str, channel: &mut Option<Box<dyn Channel>>) {
        self.open_channel(below, channel);
        if channel.is_none() {
            return;
        }
        // 그 하위를 당기던 때 마스터였으면 받은 항목 목록에 둔다. 지금 역할은 그 뒤에 바뀌었을 수 있다.
        let as_master = self.device_id().is_ok_and(|me| me == behind.master);
        let cursor = if as_master {
            self.with_inbox(|inbox| (inbox.cursor(below), false))
        } else {
            self.with_outbox(|outbox| (outbox.cursor(below), false))
        };
        let ack = match cursor {
            Ok(ack) => ack,
            Err(refusal) => return self.pull_failed(below, refusal.message),
        };
        let request = PullRequest {
            master: behind.master.clone(),
            config_id: behind.config_id.clone(),
            ack,
            replies: Vec::new(),
            status_only: true,
            left_results: true,
        };
        let Some(response) = self.call_pull(below, channel, &request) else {
            return;
        };
        if let Err(refusal) = self.keep_pulled(as_master, below, &request, &response) {
            return self.pull_failed(below, refusal.message);
        }
        self.hear_stops(&behind.master, below, &response.status);
        if response.status.seen_from(&behind.master) == Seen::Member
            && let Some(config_id) = &response.status.config_id
        {
            self.saw_old_membership(below, config_id);
        }
        self.pull_answered(below, response.status);
    }

    /// 하위 하나를 한 번 당긴다.
    fn pull_once(&self, plan: &Plan, below: &str, channel: &mut Option<Box<dyn Channel>>) {
        let failed = |error: String| self.pull_failed(below, error);
        self.open_channel(below, channel);
        if channel.is_none() {
            return;
        }
        let due = if plan.as_master {
            self.with_inbox(|inbox| {
                let replies = inbox.replies.page(below, REPLIES_BYTES);
                ((inbox.cursor(below), replies), false)
            })
        } else {
            self.with_outbox(|outbox| {
                let replies = outbox.replies.page(below, REPLIES_BYTES);
                ((outbox.cursor(below), replies), false)
            })
        };
        let (ack, replies) = match due {
            Ok(due) => due,
            Err(refusal) => return failed(refusal.message),
        };
        let request = PullRequest {
            master: plan.master.clone(),
            config_id: plan.config_id.clone(),
            ack,
            replies,
            status_only: false,
            left_results: true,
        };
        let Some(response) = self.call_pull(below, channel, &request) else {
            return;
        };
        if let Err(refusal) = self.keep_pulled(plan.as_master, below, &request, &response) {
            return failed(refusal.message);
        }
        self.judge(plan, below, &response.status);
        if plan.as_master && plan.flow.iter().any(|id| id == below) {
            self.check_rejoins(below, &response.status, plan.known.contains_key(below));
        }
        self.hear_stops(&plan.master, below, &response.status);
        self.pull_answered(below, response.status);
    }

    /// 하위마다의 주기 통신 상태. 그래프 조회에 붙인다.
    pub(crate) fn poll_view(&self) -> Value {
        let polled = lock(&self.inner.upward.polled);
        json!(
            polled
                .iter()
                .map(|(device_id, polled)| json!({
                    "device_id": device_id,
                    "last_pulled_at_ms": polled.last_pulled_at_ms,
                    "failures": polled.failures,
                    "failing_since_ms": polled.failing_since_ms,
                    "opens": polled.opens,
                    "error": polled.error,
                    "status": polled.status,
                }))
                .collect::<Vec<_>>()
        )
    }
}

/// 관리 스레드. 당길 하위 목록을 주기마다 다시 읽는다. 이 노드가 마스터도 아니고 소속도 없고 소속을 벗은 뒤의
/// 일도 끝나면 당길 대상을 비우고 끝난다. 하위마다의 스레드는 대상이 비면 스스로 끝난다.
fn manage(inner: &Weak<Inner>) {
    loop {
        let Some(inner_now) = inner.upgrade() else {
            return;
        };
        let service = NetworkNodes { inner: inner_now };
        {
            let mut running = lock(&service.inner.upward.running);
            if !service.polling_needed() {
                *running = false;
                *lock(&service.inner.upward.plan) = None;
                lock(&service.inner.upward.polled).clear();
                lock(&service.inner.upward.gone).clear();
                service.forget_reach();
                return;
            }
        }
        // 꺼지기 전에 받아 저장해 둔 항목이 있으면 처리한다.
        if service.settings().role == NetworkRole::Master
            && let Ok(inbox) = service.seen(|view| view.inbox.clone())
        {
            if inbox.next_change().is_some() {
                service.handle_changes();
            }
            service.handle_submissions();
        }
        service.mind_departure();
        let wait = service.plan_pulls(inner);
        service.mind_reach();
        drop(service);
        tasty_utils::time::sleep(wait);
    }
}

/// 하위 하나를 주기마다 당긴다. 그 하위가 당길 대상에서 빠지면 끝난다.
fn pull_loop(inner: &Weak<Inner>, below: &str) {
    let mut channel: Option<Box<dyn Channel>> = None;
    while let Some(service) = alive(inner) {
        #[cfg(test)]
        crate::seam::reach(&service, "pulling");
        let plan = lock(&service.inner.upward.plan).clone();
        match plan.filter(|plan| plan.below.iter().any(|id| id == below)) {
            Some(plan) => service.pull_once(&plan, below, &mut channel),
            None => match service.lingering_of(below) {
                Some(behind) => service.pull_behind(&behind, below, &mut channel),
                None => {
                    lock(&service.inner.upward.workers).remove(below);
                    return;
                }
            },
        }
        let wait = service.interval();
        drop(service);
        tasty_utils::time::sleep(wait);
    }
}
