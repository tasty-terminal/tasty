//! 구성 적용이 닿지 않은 노드가 주기 통신에 답하면 지금 흐름으로 다시 보낸다.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use tasty_network_nodes::upward::{Seen, Status};
use tasty_network_nodes::{BelowSeen, Graph, Membership, Rejoin, plan};
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use crate::NetworkNodes;
use crate::changes::Fact;
use crate::poll::Pull;
use crate::service::lock;
use crate::store::{GRAPH_FILE, load_graph};
use crate::view::lock_io;

const FIRST_WAIT: Duration = Duration::from_secs(5);
const MAX_WAIT: Duration = Duration::from_secs(300);

/// 적용에만 실패하는 노드가 매 주기마다 적용을 받지 않게 한다.
pub(crate) struct Retry {
    config_id: String,
    wait: Duration,
    not_before: Instant,
    departed: bool,
}

impl Retry {
    fn new(config_id: &str, now: Instant) -> Self {
        Self {
            config_id: config_id.into(),
            wait: FIRST_WAIT,
            not_before: now,
            departed: false,
        }
    }

    fn reserve(&mut self, config_id: &str, now: Instant, departed: bool) -> bool {
        if self.config_id != config_id {
            *self = Self::new(config_id, now);
        }
        // 이탈 소식은 재시도 간격과 관계없이 바로 듣고 대기 중인 적용도 취소한다.
        if self.departed && !departed {
            return false;
        }
        if self.departed == departed && now < self.not_before {
            return false;
        }
        self.departed = departed;
        self.not_before = now + FIRST_WAIT;
        true
    }

    fn failed(&mut self, now: Instant) {
        self.wait = (self.wait * 2).min(MAX_WAIT);
        self.not_before = now + self.wait;
    }
}

/// 허브와 하위가 모두 옛 적용을 기억할 수 있어 허브 자신이 받은 값과도 대조한다.
/// 허브만 하위의 옛 적용을 기억할 수 있어 이탈 항목으로 올린 답도 함께 싣는다.
pub(crate) fn unapplied_below<'a>(
    own: &'a Membership,
    pulls: &'a BTreeMap<String, Pull>,
) -> impl Iterator<Item = BelowSeen> + 'a {
    own.below.iter().filter_map(|child| {
        let pull = pulls.get(&child.device_id)?;
        let status = pull.status.as_ref()?;
        if pull.failures != 0 {
            return None;
        }
        let needed = match status.seen_from(&own.master) {
            Seen::Released | Seen::Rejected | Seen::Left | Seen::NoMembership => true,
            Seen::Member => {
                // 하위 허브의 자식 목록만 바뀌면 이 허브의 적용 값은 그대로다.
                child.config_id.is_none()
                    || status.role == tasty_network_nodes::ROLE_HUB
                    || child.config_id != status.config_id
                    || status.config_id.as_ref() != Some(&own.config_id)
            }
        };
        needed.then(|| BelowSeen::new(&child.device_id, status))
    })
}

impl NetworkNodes {
    /// 같은 하위가 다른 길로 옮겨갔으면 옛 길에서 늦게 온 답을 듣지 않는다.
    pub(crate) fn check_rejoins(&self, below: &str, status: &Status, known: bool) {
        let Ok(Some(graph)) = self.shown_graph() else {
            return;
        };
        if graph.unreached.is_empty() {
            return;
        }
        let Some(master) = graph.master() else { return };
        let seen = status.seen_from(master);
        if !known || matches!(seen, Seen::Member | Seen::Released) {
            self.saw_back(&graph, master, below, &BelowSeen::new(below, status));
        } else {
            // 적용한 소속의 이탈은 judge가 이미 넘겼다.
            lock(&self.inner.apply_retries).remove(below);
        }
        if seen == Seen::Member
            && graph
                .node(below)
                .is_some_and(|hub| hub.applied_config_id == status.config_id)
        {
            for child in &status.unapplied {
                if child.device_id != below {
                    self.saw_back(&graph, master, below, child);
                }
            }
        }
    }

    fn saw_back(&self, graph: &Graph, master: &str, below: &str, seen: &BelowSeen) {
        let id = &seen.device_id;
        let Some(left) = graph.unreached.iter().find(|left| left.device_id == *id) else {
            return;
        };
        if graph.applying.iter().any(|step| step.device_id == *id)
            || graph.route_to(id).is_none_or(|route| route[0] != below)
        {
            return;
        }
        let applied = graph
            .node(id)
            .and_then(|node| node.applied_config_id.as_deref());
        let other = seen.master.as_deref().is_some_and(|own| own != master);
        let action = plan::rejoin(seen.seen_from(master), other, applied);
        let now = Instant::now();
        let mut retries = lock(&self.inner.apply_retries);
        let departed = matches!(action, Rejoin::Departed(_));
        let retry = retries
            .entry(id.clone())
            .or_insert_with(|| Retry::new(&left.config_id, now));
        if !retry.reserve(&left.config_id, now, departed) {
            return;
        }
        match action {
            Rejoin::Apply => {
                lock(&self.inner.changes.rejoined).insert(id.clone());
                drop(retries);
                self.handle_changes();
            }
            Rejoin::Departed(gone) => {
                drop(retries);
                self.note_fact(Fact::Departed {
                    device_id: id.clone(),
                    config_id: applied.unwrap_or(&left.config_id).into(),
                    gone,
                    undelivered: Vec::new(),
                });
            }
        }
    }

    /// 그래프에서 빠지거나 새 구성을 받은 노드는 앞 구성의 대기 시간을 물려받지 않는다.
    pub(crate) fn retain_retries(&self, graph: &Graph) {
        lock(&self.inner.apply_retries).retain(|id, retry| {
            graph
                .unreached
                .iter()
                .any(|left| left.device_id == *id && left.config_id == retry.config_id)
        });
    }

    /// 그래프 잠금이나 앞 노드의 답을 기다리던 사이 이탈을 알았으면 보내지 않는다.
    pub(crate) fn retry_ready(&self, step: &plan::ApplyStep) -> bool {
        if self
            .seen(|view| view.inbox.clone())
            .is_ok_and(|inbox| inbox.next_change().is_some())
        {
            return false;
        }
        lock(&self.inner.apply_retries)
            .get(&step.device_id)
            .is_some_and(|retry| !retry.departed && retry.config_id == step.request.config_id)
    }

    pub(crate) fn retry_unreached(&self, ids: BTreeSet<String>) {
        #[cfg(test)]
        crate::seam::reach(self, "retry_unreached");
        let _work = lock_io(&self.inner.graph_work);
        if self.settings().role != NetworkRole::Master {
            return;
        }
        let Ok(dir) = self.dir() else { return };
        let mut graph = match load_graph(&dir.join_local(GRAPH_FILE)) {
            Ok(Some(graph)) => graph,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "the graph is unreadable; missed applies wait");
                return;
            }
        };
        if !graph.applying.is_empty() {
            graph = self.finish_applies(&dir, graph);
            self.refresh_polling();
        }
        let steps = plan::unreached_left(&graph, &ids);
        if steps.is_empty() {
            return;
        }
        let Some(master) = graph.master().map(str::to_string) else {
            return;
        };
        self.hold(&graph.flow_children(&master));
        let (graph, tried) = self.apply_rounds(&dir, &master, graph, steps);
        if tried.is_empty() {
            return;
        }
        if let Err(error) = self.keep_graph(&dir, GRAPH_FILE, &graph) {
            tracing::warn!(%error, "the graph was not saved after retrying missed applies");
        }
        // 저장 뒤에도 남은 노드만 실패했다. 전송이 오래 걸려 그동안 쌓인 같은 요청도 비운다.
        let mut retries = lock(&self.inner.apply_retries);
        let mut pending = lock(&self.inner.changes.rejoined);
        for id in ids {
            if let Some(retry) = retries.get_mut(&id)
                && !retry.departed
            {
                retry.failed(Instant::now());
                pending.remove(&id);
            }
        }
        drop(pending);
        drop(retries);
        self.refresh_polling();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delays_double_up_to_the_cap_and_reset_on_a_new_config() {
        let mut now = Instant::now();
        let mut retry = Retry::new("one", now);
        assert!(retry.reserve("one", now, false));
        for seconds in [10, 20, 40, 80, 160, 300, 300] {
            retry.failed(now);
            now += Duration::from_secs(seconds);
            assert!(!retry.reserve("one", now - Duration::from_secs(1), false));
            assert!(retry.reserve("one", now, false));
        }
        retry.failed(now);
        assert!(retry.reserve("two", now, false));
        assert!(retry.reserve("two", now, true));
        assert!(!retry.reserve("two", now + MAX_WAIT, false));
    }
}
