//! 주기 통신. 마스터와 허브가 흐름상 하위를 `poll_interval_ms`마다 당긴다(`network.pull`).
//!
//! 하위 하나에 스레드 하나와 주기 통신용 채널 하나를 둔다. 채널은 구성 적용 같은 그 밖의 요청이 쓰는
//! 채널(`channels`)과 따로라, 오래 걸리는 요청이 당기기를 막지 않는다. 받은 응답은 저장한 뒤에만 그
//! `next`를 다음 `ack`로 보낸다. 허브는 자기 "위로 올릴 목록"에, 마스터는 받은 항목 목록에 저장한다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::remote_link::RequestError;
use tasty_network_nodes::upward::{Inbox, Outbox, PULL_METHOD, PullRequest, PullResponse, Status};
use tasty_settings::NetworkRole;

use crate::NetworkNodes;
use crate::below::Channel;
use crate::service::{Inner, lock};
use crate::store::now_ms;

/// 주기 통신 하나의 답을 기다리는 시간.
const PULL_TIMEOUT: Duration = Duration::from_secs(10);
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
}

/// 하위 하나의 주기 통신 상태.
#[derive(Debug, Clone, Default)]
struct Polled {
    last_pulled_at_ms: Option<u64>,
    /// 마지막으로 성공한 뒤 이어서 실패한 횟수.
    failures: u32,
    /// 주기 통신용 채널을 연 횟수.
    opens: u32,
    error: Option<String>,
    status: Option<Status>,
}

/// 위 방향의 상태: 목록의 메모리 사본과 주기 통신 스레드가 나눠 쓰는 것.
#[derive(Default)]
pub(crate) struct Upward {
    pub(crate) outbox: Mutex<Option<Arc<Outbox>>>,
    pub(crate) inbox: Mutex<Option<Arc<Inbox>>>,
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
}

/// 스레드가 서비스를 붙잡아 두지 않게 약한 참조로 든다. 서비스가 사라졌거나 멈췄으면 없다.
fn alive(inner: &Weak<Inner>) -> Option<NetworkNodes> {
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

    /// 주기 통신이 돌아야 하는가. 마스터이거나 소속이 있을 때다.
    fn polling_needed(&self) -> bool {
        let upward = &self.inner.upward;
        upward.enabled.load(Ordering::SeqCst)
            && !upward.stopped.load(Ordering::Relaxed)
            && (self.settings().role == NetworkRole::Master
                || matches!(self.seen(|view| view.membership.clone()), Ok(Some(_))))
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
        let below = plan
            .as_ref()
            .map(|plan| plan.below.clone())
            .unwrap_or_default();
        *lock(&self.inner.upward.plan) = plan;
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
    /// 흐름상 하위를 당긴다. 소속이 없는 노드는 당기지 않는다.
    fn pull_plan(&self) -> Option<Plan> {
        if self.settings().role == NetworkRole::Master {
            let me = self.device_id().ok()?;
            let graph = self.shown_graph().ok()??;
            return Some(Plan {
                below: graph.flow_children(&me),
                master: me,
                config_id: graph.config.config_id.clone(),
                as_master: true,
            });
        }
        let own = self.read_membership().ok()??;
        Some(Plan {
            below: own
                .below
                .iter()
                .map(|child| child.device_id.clone())
                .collect(),
            master: own.master,
            config_id: own.config_id,
            as_master: false,
        })
    }

    /// 하위 하나를 한 번 당긴다. 채널이 없으면 열고, 답을 얻지 못한 채널은 버려 다음에 다시 연다.
    fn pull_once(&self, plan: &Plan, below: &str, channel: &mut Option<Box<dyn Channel>>) {
        let failed = |error: String| {
            let mut polled = lock(&self.inner.upward.polled);
            let entry = polled.entry(below.to_string()).or_default();
            entry.failures = entry.failures.saturating_add(1);
            entry.error = Some(error);
        };
        if channel.is_none() {
            match self.open_line(below) {
                Ok(opened) => {
                    *channel = Some(opened);
                    let mut polled = lock(&self.inner.upward.polled);
                    let entry = polled.entry(below.to_string()).or_default();
                    entry.opens = entry.opens.saturating_add(1);
                }
                Err(error) => return failed(error),
            }
        }
        let Some(open) = channel.as_ref() else {
            return;
        };
        let cursor = if plan.as_master {
            self.with_inbox(|inbox| (inbox.cursor(below), false))
        } else {
            self.with_outbox(|outbox| (outbox.cursor(below), false))
        };
        let ack = match cursor {
            Ok(ack) => ack,
            Err(refusal) => return failed(refusal.message),
        };
        let request = PullRequest {
            master: plan.master.clone(),
            config_id: plan.config_id.clone(),
            ack,
        };
        let response = match open.call(PULL_METHOD, json!(request), PULL_TIMEOUT) {
            Ok(answer) => match serde_json::from_value::<PullResponse>(answer) {
                Ok(response) => response,
                Err(error) => return failed(format!("the answer is not a pull answer: {error}")),
            },
            // 하위가 오류로 답했다. 채널은 살아 있다.
            Err(RequestError::Remote(error)) => return failed(error.to_string()),
            Err(error) => {
                *channel = None;
                return failed(format!("{error:?}"));
            }
        };
        // 저장을 마친 뒤에만 이 응답의 `next`가 다음 `ack`가 된다. 실린 것이 없고 `next`가 그대로면
        // 저장할 것이 없다.
        let moved = !response.items.is_empty() || response.next != ack;
        let kept = if plan.as_master {
            self.with_inbox(|inbox| {
                if moved {
                    inbox.take(below, &response);
                }
                ((), moved)
            })
        } else {
            self.with_outbox(|outbox| {
                if moved {
                    outbox.take(below, &response);
                }
                ((), moved)
            })
        };
        if let Err(refusal) = kept {
            return failed(refusal.message);
        }
        if plan.as_master && moved {
            self.handle_waiting();
        }
        let mut polled = lock(&self.inner.upward.polled);
        let entry = polled.entry(below.to_string()).or_default();
        entry.last_pulled_at_ms = Some(now_ms());
        entry.failures = 0;
        entry.error = None;
        entry.status = Some(response.status);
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
                    "opens": polled.opens,
                    "error": polled.error,
                    "status": polled.status,
                }))
                .collect::<Vec<_>>()
        )
    }
}

/// 관리 스레드. 당길 하위 목록을 주기마다 다시 읽는다. 이 노드가 마스터도 아니고 소속도 없어지면 당길
/// 대상을 비우고 끝난다. 하위마다의 스레드는 대상이 비면 스스로 끝난다.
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
                return;
            }
        }
        // 꺼지기 전에 받아 저장해 둔 항목이 있으면 처리한다.
        if service.settings().role == NetworkRole::Master {
            service.handle_waiting();
        }
        let wait = service.plan_pulls(inner);
        drop(service);
        tasty_utils::time::sleep(wait);
    }
}

/// 하위 하나를 주기마다 당긴다. 그 하위가 당길 대상에서 빠지면 끝난다.
fn pull_loop(inner: &Weak<Inner>, below: &str) {
    let mut channel: Option<Box<dyn Channel>> = None;
    while let Some(service) = alive(inner) {
        let plan = lock(&service.inner.upward.plan).clone();
        let Some(plan) = plan.filter(|plan| plan.below.iter().any(|id| id == below)) else {
            lock(&service.inner.upward.workers).remove(below);
            return;
        };
        service.pull_once(&plan, below, &mut channel);
        let wait = service.interval();
        drop(service);
        tasty_utils::time::sleep(wait);
    }
}
