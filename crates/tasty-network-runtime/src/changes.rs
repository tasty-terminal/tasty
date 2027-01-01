//! 구성 명령 없이 알게 된 변화를 마스터의 그래프에 적는다. 구성 뒤에 노드가 마스터를 거부했거나 연결을
//! 끊었거나 소속이 없는 것, 하위 연결에 다른 기기가 나타난 것이다. 마스터가 직접 당긴 하위에서 본 것은
//! 바로 넘겨받고, 허브가 본 것은 "위로 올릴 목록"의 항목으로 올라와 받은 항목 목록에서 꺼낸다.
//!
//! 소속을 벗은 노드는 그 까닭으로 표시하고 흐름을 다시 계산해, 자리가 바뀐 노드와 그 노드 아래에 있던
//! 노드에 구성 적용을 다시 내려보낸다. 다른 기기가 나타난 연결은 그 연결 하나만 다시 구성한다. 그래프를
//! 읽어 고쳐 쓰는 일은 구성과 함께 하나씩 돈다.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::upward::Carried;
use tasty_network_nodes::{
    CONFIGURE_METHOD, ConfigureRequest, ConfigureResponse, Gone, Graph, LinkReport, LinkResult,
    NodeState, Outcome, forward, plan, update,
};
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use crate::NetworkNodes;
use crate::channels::CallError;
use crate::fanout::Deadlines;
use crate::membership::describe;
use crate::service::lock;
use crate::store::{FAILED_GRAPH_FILE, GRAPH_FILE, load_graph, now_ms, record};
use crate::view::lock_io;

/// 하위가 마스터를 거부한다고 알리는 항목.
pub(crate) const BELOW_REJECTED: &str = "below_rejected";
/// 하위가 연결을 끊었다고 알리는 항목.
pub(crate) const BELOW_LEFT: &str = "below_left";
/// 하위에 소속이 없다고 알리는 항목.
pub(crate) const BELOW_NO_MEMBERSHIP: &str = "below_no_membership";
/// 하위에 다른 기기가 나타났다고 알리는 항목.
pub(crate) const BELOW_NEW_DEVICE: &str = "below_new_device";

/// 구성 명령 없이 알게 된 변화 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fact {
    /// 노드가 소속을 벗었다. `config_id`는 본 쪽이 알던 그 노드의 소속이다. 마스터가 그 노드에 마지막으로 적용했거나
    /// 보내려던 값과 같을 때만 듣는다. 그 뒤에 다시 편입된 노드에 옛 소식이 적용되지 않게 한다.
    Departed {
        device_id: String,
        config_id: String,
        gone: Gone,
        undelivered: Vec<String>,
    },
    /// `from`의 목록에서 이름이 `machine`인 머신의 연결에 다른 기기가 나타났다.
    NewDevice {
        from: String,
        machine: String,
        device_id: String,
    },
}

impl Fact {
    /// 소속을 벗은 까닭마다의 항목 종류.
    pub(crate) fn kind_of(gone: Gone) -> &'static str {
        match gone {
            Gone::Rejected => BELOW_REJECTED,
            Gone::Left => BELOW_LEFT,
            Gone::NoMembership => BELOW_NO_MEMBERSHIP,
        }
    }

    /// 소속을 벗은 하위를 알리는 항목의 내용.
    pub(crate) fn departed_body(device_id: &str, config_id: &str, undelivered: &[String]) -> Value {
        json!({ "device_id": device_id, "config_id": config_id, "undelivered": undelivered })
    }

    /// 올라온 항목이 알리는 변화. 그래프와 관계없는 항목이면 없다.
    fn of_item(item: &Carried) -> Option<Self> {
        let text = |name: &str| item.body[name].as_str().map(str::to_string);
        let gone = match item.kind.as_str() {
            BELOW_REJECTED => Gone::Rejected,
            BELOW_LEFT => Gone::Left,
            BELOW_NO_MEMBERSHIP => Gone::NoMembership,
            BELOW_NEW_DEVICE => {
                return Some(Self::NewDevice {
                    from: item.origin.clone(),
                    machine: text("machine")?,
                    device_id: text("device_id")?,
                });
            }
            _ => return None,
        };
        let undelivered = item.body["undelivered"]
            .as_array()
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Some(Self::Departed {
            device_id: text("device_id")?,
            config_id: text("config_id")?,
            gone,
            undelivered,
        })
    }
}

/// 마스터가 직접 본 변화와 그것을 적는 스레드.
#[derive(Default)]
pub(crate) struct Changes {
    seen: Mutex<VecDeque<Fact>>,
    /// 적는 스레드가 돌고 있다.
    running: Mutex<bool>,
    /// 내려보내다 만 구성 적용이 저장된 그래프에 있는지 스레드가 한 번 본다.
    resume: AtomicBool,
    /// 적용이 닿지 않은 뒤 다시 답한 노드.
    pub(crate) rejoined: Mutex<BTreeSet<String>>,
}

impl NetworkNodes {
    /// 마스터가 직접 본 변화를 넘긴다. 그래프에 적는 일은 따로 띄운 스레드가 한다.
    pub(crate) fn note_fact(&self, fact: Fact) {
        lock(&self.inner.changes.seen).push_back(fact);
        self.handle_changes();
    }

    /// 넘겨받은 변화와 받아 둔 항목을 처리하는 스레드를 띄운다. 돌고 있으면 그 스레드가 마저 처리한다.
    pub(crate) fn handle_changes(&self) {
        let mut running = lock(&self.inner.changes.running);
        if *running {
            return;
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("network-changes".into())
            .spawn(move || service.work_through_changes());
        match spawned {
            Ok(_) => *running = true,
            Err(error) => {
                tracing::warn!(%error, "the thread that writes changes on the graph did not start")
            }
        }
    }

    /// 이 마스터의 저장된 그래프에 내려보내다 만 구성 적용이 있으면 마저 내려보내게 한다. 사본만 보므로
    /// 주 스레드에서 불러도 된다. 내려보내는 일은 변화를 적는 스레드가 한다.
    pub(crate) fn resume_applies_later(&self) {
        if self.settings().role != NetworkRole::Master {
            return;
        }
        let left = self
            .shown_graph()
            .ok()
            .flatten()
            .is_some_and(|graph| !graph.applying.is_empty());
        if left {
            self.inner.changes.resume.store(true, Ordering::SeqCst);
            self.handle_changes();
        }
    }

    /// 저장된 그래프에 내려보내다 만 구성 적용이 있으면 마저 내려보낸다. 구성이 돌고 있으면 끝나기를
    /// 기다리고, 그 구성이 마저 내려보냈으면 할 일이 없다.
    fn resume_applies(&self) {
        if self.settings().role != NetworkRole::Master {
            return;
        }
        let _work = lock_io(&self.inner.graph_work);
        let Ok(dir) = self.dir() else {
            return;
        };
        if let Ok(Some(graph)) = load_graph(&dir.join_local(GRAPH_FILE))
            && !graph.applying.is_empty()
        {
            self.finish_applies(&dir, graph);
            self.refresh_polling();
        }
    }

    fn work_through_changes(&self) {
        loop {
            if self.inner.changes.resume.swap(false, Ordering::SeqCst) {
                self.resume_applies();
                continue;
            }
            let seen = lock(&self.inner.changes.seen).pop_front();
            if let Some(fact) = seen {
                if !self.change_graph(&fact)
                    && let Fact::Departed { device_id, .. } = &fact
                {
                    // 그래프에 적지 못했다. 본 것을 잊어 다음 주기 통신이 같은 변화를 다시 넘기게 한다.
                    self.forget_gone(device_id);
                }
                continue;
            }
            if self.handle_received() {
                continue;
            }
            // 대기 중에 이탈 소식이 왔으면 먼저 그래프에서 뺀다.
            let rejoined = std::mem::take(&mut *lock(&self.inner.changes.rejoined));
            if !rejoined.is_empty() {
                self.retry_unreached(rejoined);
                continue;
            }
            // 끝내기로 정하는 것과 새 변화를 넘겨받는 것이 엇갈리지 않게 잠금 안에서 한 번 더 본다.
            let mut running = lock(&self.inner.changes.running);
            if lock(&self.inner.changes.seen).is_empty()
                && lock(&self.inner.changes.rejoined).is_empty()
                && !self.inner.changes.resume.load(Ordering::SeqCst)
            {
                *running = false;
                return;
            }
        }
    }

    /// 받아 둔 항목 하나를 처리한다. 넘어온 제출은 따로 처리한다(`submit`). 항목이 알리는 변화를 그래프에 적은 뒤에 처리한 것으로 적는다. 적다가
    /// 꺼지면 다시 켜져 같은 항목을 다시 처리하는데, 이미 적힌 변화는 다시 적히지 않는다. 그래프를 읽거나
    /// 저장하지 못했으면 항목을 그대로 두고 끝낸다. 주기 통신의 관리 스레드가 다음 주기에 다시 처리하게
    /// 한다. 처리한 항목이 있으면 참이다.
    fn handle_received(&self) -> bool {
        if self.settings().role != NetworkRole::Master {
            return false;
        }
        let next = self.with_inbox(|inbox| (inbox.next_change().cloned(), false));
        let item = match next {
            Ok(Some(item)) => item,
            Ok(None) => return false,
            Err(refusal) => {
                tracing::warn!(
                    reason = refusal.reason,
                    "{}; the received items wait",
                    refusal.message
                );
                return false;
            }
        };
        if let Some(fact) = Fact::of_item(&item)
            && !self.change_graph(&fact)
        {
            tracing::warn!(origin = %item.origin, seq = item.seq, kind = %item.kind, "the change of a received item was not written on the graph; the item waits");
            return false;
        }
        let handled = self.with_inbox(|inbox| {
            let handled = inbox.finish(&item.origin, item.seq, None, now_ms());
            let changed = handled.is_some();
            (handled, changed)
        });
        match handled {
            Ok(Some(item)) => {
                tracing::info!(origin = %item.origin, seq = item.seq, kind = %item.kind, "handled an item that came up from a node below");
                true
            }
            Ok(None) => false,
            Err(refusal) => {
                tracing::warn!(
                    reason = refusal.reason,
                    "{}; the received items wait",
                    refusal.message
                );
                false
            }
        }
    }

    /// 변화 하나를 저장된 그래프에 적고 구성 적용을 다시 내려보낸다. 마스터만 한다. 그래프를 읽지
    /// 못했거나 저장하지 못했으면 거짓이다. 그 변화는 처리되지 않은 것이다.
    fn change_graph(&self, fact: &Fact) -> bool {
        if self.settings().role != NetworkRole::Master {
            return true;
        }
        let _work = lock_io(&self.inner.graph_work);
        let Ok(dir) = self.dir() else {
            return false;
        };
        let path = dir.join_local(GRAPH_FILE);
        let prev = match load_graph(&path) {
            Ok(Some(graph)) => graph,
            Ok(None) => return true,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "the graph is unreadable; a change seen after the configure is not written");
                return false;
            }
        };
        let written = match fact {
            Fact::Departed {
                device_id,
                config_id,
                gone,
                undelivered,
            } => self.write_departed(&dir, &prev, device_id, config_id, *gone, undelivered),
            Fact::NewDevice {
                from,
                machine,
                device_id,
            } => self.configure_new_device(&dir, &prev, from, machine, device_id),
        };
        self.refresh_polling();
        written
    }

    fn write_departed(
        &self,
        dir: &std::path::Path,
        prev: &Graph,
        device_id: &str,
        config_id: &str,
        gone: Gone,
        undelivered: &[String],
    ) -> bool {
        // 내려보내다 만 구성 적용이 있으면 먼저 마저 보낸다.
        let finished = (!prev.applying.is_empty()).then(|| self.finish_applies(dir, prev.clone()));
        let prev = finished.as_ref().unwrap_or(prev);
        let Some(master) = prev.master().map(str::to_string) else {
            return true;
        };
        let Some(node) = prev.node(device_id) else {
            return true;
        };
        let known = node.applied_config_id.as_deref();
        // 이미 벗은 것으로 적힌 노드는 까닭("연결을 끊음" 뒤의 "소속 없음")과 전하지 못한 해제만 바뀐다.
        // 통지 기간이 지난 답에는 전하지 못한 해제가 실리지 않으므로 빈 목록은 적어 둔 것을 지우지 않는다.
        let told_again = node.gone.is_some_and(|told| {
            told != gone || (!undelivered.is_empty() && node.undelivered != undelivered)
        });
        let undelivered = if undelivered.is_empty() && node.gone.is_some() {
            node.undelivered.as_slice()
        } else {
            undelivered
        };
        let pending = prev
            .unreached
            .iter()
            .any(|left| left.device_id == device_id && left.config_id == config_id);
        if known != Some(config_id) && !told_again && !pending {
            tracing::debug!(%device_id, %config_id, ?known, "a change for a membership the master no longer counts is dropped");
            return true;
        }
        tracing::info!(%device_id, ?gone, "a node left the network after the configure; computing the flow again");
        let (mut graph, lost) = update::departed(prev, device_id, gone, undelivered);
        plan::carry_unreached(prev, &mut graph);
        // 적용의 답만 잃었어도 이탈한 노드와 해제를 전파받는 하위가 맡은 회차를 멈춘다.
        // 그래프보다 먼저 적어야 도중에 꺼져도 다시 처리한다. 이미 적은 이탈의 갱신은 건너뛴다.
        if known == Some(config_id) || pending {
            let mut left = lost.clone();
            left.insert(device_id.to_string());
            if let Err(refusal) = self.mark_left(&left) {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
                return false;
            }
        }
        // 그래프를 다시 계산해 내려보내는 구성 적용은 새 config_id를 쓴다.
        let new_id = crate::master::new_config_id();
        let steps = plan::applies_after_change(prev, &graph, &new_id, &lost);
        // 흐름과 내려보낼 구성 적용을 먼저 저장한다. 내려보내는 도중에 꺼져도 다시 켠 마스터가 새 흐름을
        // 알고 같은 config_id로 마저 내려보낸다.
        graph.applying = plan::applying_of(&steps);
        if self.keep_graph(dir, GRAPH_FILE, &graph).is_err() {
            return false;
        }
        self.hold(&graph.flow_children(&master));
        let (graph, applied) = self.apply_rounds(dir, &master, graph, steps);
        tracing::info!(%device_id, applied = %json!(applied), "applied the flow computed again");
        match self.keep_graph(dir, GRAPH_FILE, &graph) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "the graph computed again was not saved");
                false
            }
        }
    }

    /// 다른 기기가 나타난 연결 하나만 다시 구성한다. 그 프로필을 가진 노드가 자기 목록의 그 머신에 구성
    /// 요청을 보내게 하고(그 노드가 마스터면 직접 보낸다), 돌아온 응답을 합친다. `depth` · 제외 목록 ·
    /// 시한 · 크기 제한은 구성할 때와 같은 기준이다.
    fn configure_new_device(
        &self,
        dir: &std::path::Path,
        prev: &Graph,
        from: &str,
        machine: &str,
        device_id: &str,
    ) -> bool {
        let Some(master) = prev.master().map(str::to_string) else {
            return true;
        };
        let Some(holder) = prev
            .node(from)
            .filter(|node| node.state == NodeState::Connected)
        else {
            return true;
        };
        let points_there =
            |edge: &&tasty_network_nodes::Edge| edge.from == from && edge.machine == machine;
        if !prev.links.iter().any(|edge| points_there(&edge))
            || prev.links.iter().filter(points_there).any(|edge| {
                edge.to.as_deref() == Some(device_id) && edge.result == LinkResult::Reached
            })
        {
            return true;
        }
        tracing::info!(%from, %machine, %device_id, "another device appeared on a connection below; configuring that connection again");
        let settings = self.settings();
        let config_id = crate::master::new_config_id();
        let timeout_ms = prev
            .config
            .timeout_ms
            .clamp(crate::TIMEOUT_MS_RANGE.0, crate::TIMEOUT_MS_RANGE.1);
        let max_response_bytes = prev.config.max_response_bytes.clamp(
            crate::MAX_RESPONSE_BYTES_RANGE.0,
            crate::MAX_RESPONSE_BYTES_RANGE.1,
        );
        let holder_depth = holder.depth.unwrap_or(0);
        let mut request = ConfigureRequest {
            config_id: config_id.clone(),
            master: master.clone(),
            path: vec![master.clone()],
            depth: settings.max_depth.saturating_sub(holder_depth),
            exclude: settings.exclude.clone(),
            remaining_ms: timeout_ms,
            max_response_bytes,
            only: None,
        };
        let failed = |result, detail: String| LinkReport {
            machine: machine.to_string(),
            result,
            to: Some(device_id.to_string()),
            detail: Some(detail),
            response: None,
        };
        let link = if from == master {
            // 마스터에 직접 붙은 노드가 더 내려갈 수 있는 칸 수를 보낸다.
            request.depth = settings.max_depth.saturating_sub(1);
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let deadlines = Deadlines {
                answer: deadline,
                collect: deadline,
            };
            match self.send_to_all(dir, &request, deadlines, Some(machine)) {
                Ok(mut reports) if !reports.is_empty() => reports.remove(0),
                // 그 이름의 머신이 목록에서 빠졌다. 다음 구성이 그 연결선을 뺀다.
                Ok(_) => return true,
                Err(refusal) => failed(LinkResult::Unreachable, refusal.message),
            }
        } else {
            let Some(route) = prev.route_to(from) else {
                return true;
            };
            request
                .path
                .extend(route.iter().take(route.len() - 1).cloned());
            request.remaining_ms = timeout_ms - forward::margin_ms(timeout_ms);
            request.only = Some(machine.to_string());
            let answer = self.send_down(
                &master,
                &route,
                CONFIGURE_METHOD,
                json!(request),
                None,
                Duration::from_millis(timeout_ms),
            );
            match answer.map(serde_json::from_value::<ConfigureResponse>) {
                Ok(Ok(response)) => {
                    match response
                        .links
                        .into_iter()
                        .find(|link| link.machine == machine)
                    {
                        Some(link) => link,
                        None => return true,
                    }
                }
                Ok(Err(error)) => failed(
                    LinkResult::Unreachable,
                    format!("the answer is not a configure answer: {error}"),
                ),
                Err(error @ CallError::NoAnswer(_)) => {
                    failed(LinkResult::NoResponse, describe(&error))
                }
                Err(error) => failed(LinkResult::Unreachable, describe(&error)),
            }
        };
        let config = record(
            config_id.clone(),
            &settings,
            timeout_ms,
            max_response_bytes,
            now_ms(),
        );
        let now = config.configured_at_ms;
        let merged = update::new_device(prev, config.clone(), from, &link, now);
        let graph = if merged.config.outcome == Outcome::Completed {
            merged
        } else {
            // 크기 제한을 넘었거나 다른 마스터를 만난 갱신은 실패다. 모인 지도는 따로 저장하고, 흐름에 쓰는
            // 그래프에는 그 연결선이 새 기기를 가리킨다는 것과 그 결과만 적는다.
            if let Err(error) = self.keep_graph(dir, FAILED_GRAPH_FILE, &merged) {
                tracing::warn!(%error, "the map of the failed update was not saved");
            }
            let mut graph = update::new_device(prev, config, from, &only_the_link(&link), now);
            graph.config = prev.config.clone();
            graph
        };
        let (graph, saved, membership) = self.settle_flow(dir, Some(prev), graph, &config_id);
        tracing::info!(%from, %machine, saved = ?saved, membership = %membership, nodes = graph.nodes.len(), "configured the connection again");
        saved.is_ok()
    }
}

/// 연결선이 가리키는 기기와 그 결과만 남긴 것. 새 기기가 답했으면 그 노드의 정보는 두고, 그 아래에서 나온
/// 연결선은 뺀다. 아래를 모른다고 적어 앞 그래프에 있던 그 기기의 아래가 그대로 남게 한다.
fn only_the_link(link: &LinkReport) -> LinkReport {
    LinkReport {
        response: link.response.as_ref().map(|response| ConfigureResponse {
            node: response.node.clone(),
            too_large: false,
            links_unread: true,
            links: Vec::new(),
        }),
        ..link.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(origin: &str, kind: &str, body: Value) -> Carried {
        Carried {
            origin: origin.into(),
            seq: 1,
            slot: 1,
            kind: kind.into(),
            master: None,
            wants_reply: false,
            body,
        }
    }

    #[test]
    fn an_item_from_a_hub_names_the_change_it_reports() {
        let body = Fact::departed_body("x", "c1", &["y".to_string()]);
        for (gone, kind) in [
            (Gone::Rejected, BELOW_REJECTED),
            (Gone::Left, BELOW_LEFT),
            (Gone::NoMembership, BELOW_NO_MEMBERSHIP),
        ] {
            assert_eq!(Fact::kind_of(gone), kind);
            assert_eq!(
                Fact::of_item(&item("h", kind, body.clone())),
                Some(Fact::Departed {
                    device_id: "x".into(),
                    config_id: "c1".into(),
                    gone,
                    undelivered: vec!["y".into()],
                })
            );
        }
        // 다른 기기를 본 쪽은 항목을 만든 노드다.
        assert_eq!(
            Fact::of_item(&item(
                "h",
                BELOW_NEW_DEVICE,
                json!({"machine": "box", "device_id": "z"})
            )),
            Some(Fact::NewDevice {
                from: "h".into(),
                machine: "box".into(),
                device_id: "z".into(),
            })
        );
        assert_eq!(Fact::of_item(&item("h", "debug", json!({}))), None);
        assert_eq!(
            Fact::of_item(&item("h", BELOW_LEFT, json!({"device_id": "x"}))),
            None
        );
    }
}
