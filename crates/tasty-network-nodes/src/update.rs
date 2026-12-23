//! 저장된 그래프를 새 응답으로 고친다. 다시 구성했을 때, 한 노드의 아래만 다시 구성했을 때, 구성 적용을
//! 거절한 노드가 나왔을 때 쓴다.
//!
//! 자기 머신 목록을 모아 답한 노드에서 나가는 연결선은 그 응답의 것으로 바꾼다. 요청을 받았지만 답하지
//! 못한 노드, 머신 목록을 읽지 못했다고 답한 노드, 이미 지나온 노드라 멈춘 답을 낸 노드에서 나가던
//! 연결선과 그 아래는 앞 그래프의 값을 그대로 둔다. 목록에서 빠졌거나 제외돼 요청을 받지 않은
//! 노드의 아래는 뺀다. 그 뒤에 흐름과 상태를 다시 계산한다.

use std::collections::BTreeSet;

use crate::graph::{ConfigRecord, Facts, Graph, Key, known_of_master, rebuild};
use crate::wire::{LinkReport, LinkResult, NodeInfo};

/// 다시 구성한 결과를 앞 그래프에 합친다. `links`는 마스터가 자기 머신 목록의 머신마다 적은 연결선이다.
/// 앞 그래프가 없으면 [`crate::merge`]와 같다.
pub fn reconfigured(
    prev: Option<&Graph>,
    config: ConfigRecord,
    master: &NodeInfo,
    links: &[LinkReport],
    now_ms: u64,
) -> Graph {
    let mut fresh = Facts::default();
    let mut answered = BTreeSet::from([master.device_id.clone()]);
    fresh.known.insert(
        Key::Id(master.device_id.clone()),
        known_of_master(master, now_ms),
    );
    fresh.gather(&master.device_id, links, now_ms, &mut answered);
    let facts = renew(prev, fresh, &answered, &master.device_id, |_| false);
    rebuild(config, &master.device_id, facts)
}

/// 한 노드의 아래만 다시 구성한 결과를 그래프에 합친다. `parent`는 그 노드의 흐름상 상위, `link`는 상위에서
/// 그 노드로 가는 연결선과 그 노드의 응답이다. 마스터가 없는 그래프는 그대로 돌려준다.
pub fn reconfigured_under(
    prev: &Graph,
    config: ConfigRecord,
    parent: &str,
    link: &LinkReport,
    now_ms: u64,
) -> Graph {
    let Some(master) = prev.master().map(str::to_string) else {
        return prev.clone();
    };
    let mut fresh = Facts::default();
    let mut answered = BTreeSet::new();
    fresh.gather(parent, std::slice::from_ref(link), now_ms, &mut answered);
    let facts = renew(Some(prev), fresh, &answered, &master, |edge| {
        edge.from == parent && edge.machine == link.machine
    });
    rebuild(config, &master, facts)
}

/// 구성 적용을 거절한 노드를 "다른 네트워크 소속"으로 고치고 흐름을 다시 계산한다. 그 노드로 들어오던
/// "닿음" 연결선의 결과를 바꾼다.
pub fn marked_other_network(graph: &Graph, device_id: &str) -> Graph {
    let Some(master) = graph.master().map(str::to_string) else {
        return graph.clone();
    };
    let mut facts = Facts::of(graph);
    for edge in &mut facts.edges {
        if edge.to.as_deref() == Some(device_id) && edge.result == LinkResult::Reached {
            edge.result = LinkResult::OtherNetwork;
            edge.detail = Some("refused the apply: it belongs to another network".to_string());
        }
    }
    drop_unpointed(&mut facts, &master);
    rebuild(graph.config.clone(), &master, facts)
}

/// 노드에 마지막으로 적용한 `config_id`를 적는다. 그 노드가 없으면 거짓이다.
pub fn set_applied(graph: &mut Graph, device_id: &str, config_id: &str) -> bool {
    let node = graph
        .nodes
        .iter_mut()
        .find(|node| node.device_id.as_deref() == Some(device_id));
    node.is_some_and(|node| {
        node.applied_config_id = Some(config_id.to_string());
        true
    })
}

/// 노드에 다시 물어 읽은 라벨을 적는다. 그 노드가 없으면 거짓이다.
pub fn set_labels(graph: &mut Graph, device_id: &str, labels: Vec<String>, now_ms: u64) -> bool {
    let node = graph
        .nodes
        .iter_mut()
        .find(|node| node.device_id.as_deref() == Some(device_id));
    node.is_some_and(|node| {
        node.labels = labels;
        node.labels_read_at_ms = Some(now_ms);
        true
    })
}

fn renew(
    prev: Option<&Graph>,
    fresh: Facts,
    answered: &BTreeSet<String>,
    master: &str,
    replaced: impl Fn(&crate::Edge) -> bool,
) -> Facts {
    let mut facts = prev.map(Facts::of).unwrap_or_default();
    facts
        .edges
        .retain(|edge| !answered.contains(&edge.from) && !replaced(edge));
    facts.edges.extend(fresh.edges);
    for (key, known) in fresh.known {
        let kept = facts.known.entry(key).or_default();
        // 멈춘 답은 역할만 알려 준다. 앞 그래프에 적힌 버전과 라벨을 지우지 않는다.
        if known.labels.is_none() && kept.labels.is_some() {
            kept.role = known.role;
            continue;
        }
        let applied_config_id = kept.applied_config_id.take();
        *kept = known;
        kept.applied_config_id = applied_config_id;
    }
    drop_unpointed(&mut facts, master);
    facts
}

/// 마스터에서 연결선을 따라 닿지 않는 노드에서 나가는 연결선을 뺀다. 제외된 노드에는 요청이 가지 않았으므로
/// 그 아래로는 따라가지 않는다. 가리키는 연결선이 하나도 남지 않은 노드는 그래프에서 빠진다.
fn drop_unpointed(facts: &mut Facts, master: &str) {
    let mut pointed = BTreeSet::from([master.to_string()]);
    let mut frontier = vec![master.to_string()];
    while let Some(from) = frontier.pop() {
        for edge in facts.edges.iter().filter(|edge| edge.from == from) {
            let (Some(to), true) = (&edge.to, edge.result != LinkResult::Excluded) else {
                continue;
            };
            if pointed.insert(to.clone()) {
                frontier.push(to.clone());
            }
        }
    }
    facts.edges.retain(|edge| pointed.contains(&edge.from));
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
