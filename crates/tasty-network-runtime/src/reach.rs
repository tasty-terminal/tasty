//! 소속이 있는 노드가 지금 마스터에 닿는지. 마스터가 주기 통신의 결과로 정해 그래프 조회의 노드마다
//! 붙이고(`reach`), 노드가 답하지 않게 되거나 다시 답하면 이 crate를 쓰는 프로그램에 알린다.
//!
//! 닿지 않는 것은 마스터에서 그 노드까지의 흐름 위에 주기 통신에 답하지 않는 노드가 있을 때다. 멈춤 확인을
//! 기다리지 않는 기준([`NetworkNodes::stop_is_out_of_reach`])과 같다. 다만 멈춤 확인은 `silent`만 보고, `reach`는
//! 이미 닿지 않는 노드를 그 위의 허브가 아직 모르는 동안(`unheard`)에도 닿지 않는 것으로 둔다. 소속(`state`)은
//! 바꾸지 않는다.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tasty_network_nodes::Graph;
use tasty_settings::NetworkRole;

use crate::NetworkNodes;
use crate::placement::machine_name;
use crate::service::lock;
use crate::store::now_ms;

/// 소속이 있는 노드가 답하지 않게 됐거나 다시 답한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachChange {
    pub device_id: String,
    /// 마스터의 머신 목록에 있는 이름. 없으면 그 노드를 지정한 허브의 이름이다.
    pub name: String,
    pub reachable: bool,
    /// 닿지 않게 된 시각. 다시 닿은 변화에서는 끝난 그 기간의 시작이다.
    pub since_ms: u64,
    /// 닿지 않는 까닭. 다시 닿은 변화에서는 마지막 까닭이다.
    pub reason: String,
    /// 답하지 않는다고 전한 허브의 이름. 마스터가 직접 당기는 노드면 없다.
    pub reported_by: Option<String>,
}

/// 닿지 않는 노드.
#[derive(Debug, Clone)]
pub(crate) struct Unreached {
    since_ms: u64,
    pub(crate) reason: String,
    /// 길을 막은 노드. 스스로 답하지 않는 것이면 없다.
    behind: Option<String>,
    /// 이 노드가 답하지 않는다고 알렸다.
    told: bool,
}

impl NetworkNodes {
    /// 마스터: 노드마다 닿는지를 다시 정하고, 답하지 않게 된 노드와 다시 답하는 노드를 알린다. 답하지 않는
    /// 허브 뒤의 노드는 닿지 않는 것으로만 적고 알리지 않는다. 그래프에서 빠졌거나 "연결됨"이 아니게 된
    /// 노드는 알리지 않고 잊는다. 관리 스레드만 부른다.
    pub(crate) fn mind_reach(&self) {
        if self.settings().role != NetworkRole::Master {
            self.forget_reach();
            return;
        }
        let (Ok(me), Ok(graph)) = (self.seen_device_id(), self.shown_graph()) else {
            return;
        };
        let Some(graph) = graph else {
            self.forget_reach();
            return;
        };
        let pulls = self.pulls();
        let below = self.told_in(&pulls);
        let name = |id: &str| {
            let named = graph.node(id).and_then(|node| machine_name(node, &me));
            named.unwrap_or(id).to_string()
        };
        let mut changes = Vec::new();
        {
            let mut unreached = lock(&self.inner.unreached);
            let mut before = std::mem::take(&mut *unreached);
            for id in graph
                .nodes
                .iter()
                .filter_map(|node| node.device_id.as_ref())
            {
                let Some(route) = graph.route_to(id) else {
                    continue;
                };
                let mut was = before.remove(id);
                let hub = match route.as_slice() {
                    [.., hub, _] => Some(hub),
                    _ => None,
                };
                let first = route.first().and_then(|first| pulls.get(first));
                // 마스터가 직접 당기는 노드에만 자기 주기 통신의 상태가 있다.
                let own = first.filter(|_| route.len() == 1);
                let blocker = route.iter().find(|on_way| below.silent.contains(*on_way));
                let ended = |was: &Unreached| match own {
                    // 답을 받으면 이어지는 실패의 첫 시각이 바뀐다. 그 뒤에 다시 3번 실패했어도 앞의 기간은
                    // 끝났다. 답을 받은 적이 없으면 상태가 비워졌을 뿐이다.
                    Some(pull) => {
                        pull.last_ms.is_some() && pull.failing_since_ms != Some(was.since_ms)
                    }
                    // 허브가 답해도 길 위에 그 허브가 아직 모르는 노드가 있으면 다시 닿은 것이 아니다.
                    None => {
                        blocker.is_none()
                            && !route.iter().any(|on_way| below.unheard.contains(on_way))
                            && first
                                .and_then(|pull| pull.last_ms)
                                .is_some_and(|last_ms| last_ms >= was.since_ms)
                    }
                };
                if let Some(was) = was.take_if(|was| ended(was))
                    && was.told
                {
                    changes.push(ReachChange {
                        device_id: id.clone(),
                        name: name(id),
                        reachable: true,
                        since_ms: was.since_ms,
                        reason: was.reason,
                        reported_by: hub.map(|hub| name(hub)),
                    });
                }
                let Some(blocker) = blocker else {
                    unreached.extend(was.map(|was| (id.clone(), was)));
                    continue;
                };
                let reason = if blocker != id {
                    format!("{} on the way does not answer", name(blocker))
                } else if let Some(hub) = hub {
                    format!("the hub {} reports that it does not answer", name(hub))
                } else {
                    own.and_then(|pull| pull.error.clone()).unwrap_or_default()
                };
                let since_ms = was
                    .as_ref()
                    .map(|was| was.since_ms)
                    .or(own.and_then(|pull| pull.failing_since_ms))
                    .unwrap_or_else(now_ms);
                let told = was.is_some_and(|was| was.told);
                let answers_not = blocker == id;
                if answers_not && !told {
                    changes.push(ReachChange {
                        device_id: id.clone(),
                        name: name(id),
                        reachable: false,
                        since_ms,
                        reason: reason.clone(),
                        reported_by: hub.map(|hub| name(hub)),
                    });
                }
                unreached.insert(
                    id.clone(),
                    Unreached {
                        since_ms,
                        reason,
                        behind: (!answers_not).then(|| blocker.clone()),
                        told: told || answers_not,
                    },
                );
            }
        }
        for change in changes {
            let (device_id, name) = (&change.device_id, &change.name);
            if change.reachable {
                tracing::info!(%device_id, %name, "a node of the network answers again");
            } else {
                tracing::warn!(%device_id, %name, reason = %change.reason, "a node of the network does not answer");
            }
            self.host().reach_changed(&change);
        }
    }

    pub(crate) fn forget_reach(&self) {
        lock(&self.inner.unreached).clear();
    }

    /// 그래프의 노드 순서대로, 조회에 붙일 `reach`. 마스터 자신과 "연결됨"이 아닌 노드는 `null`이다. 주
    /// 스레드가 부르므로 메모리의 값만 읽는다.
    pub(crate) fn reach_view(&self, graph: &Graph) -> Vec<Value> {
        let pulls = self.pulls();
        let unreached: BTreeMap<String, Unreached> = lock(&self.inner.unreached).clone();
        let reach = |id: &String| {
            let route = graph.route_to(id)?;
            let own = pulls.get(id).filter(|_| route.len() == 1);
            let lost = unreached.get(id);
            let since = lost
                .map(|lost| lost.since_ms)
                .or(own.and_then(|pull| pull.failing_since_ms));
            let reason = lost
                .map(|lost| lost.reason.clone())
                .or(own.and_then(|pull| pull.error.clone()));
            Some(json!({
                "reachable": lost.is_none(),
                "last_pulled_at_ms": own.and_then(|pull| pull.last_ms),
                "failing_since_ms": since,
                "reason": reason,
                "behind": lost.and_then(|lost| lost.behind.clone()),
            }))
        };
        graph
            .nodes
            .iter()
            .map(|node| node.device_id.as_ref().and_then(reach).unwrap_or_default())
            .collect()
    }
}
