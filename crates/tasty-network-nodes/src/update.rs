//! 저장된 그래프를 새 사실로 고친다. 다시 구성했을 때, 한 노드의 아래만 다시 구성했을 때, 구성 적용을
//! 거절한 노드가 나왔을 때, 구성 뒤에 노드가 소속을 벗은 것을 알았을 때, 하위 연결에 다른 기기가
//! 나타났을 때 쓴다.
//!
//! 자기 머신 목록을 모아 답한 노드에서 나가는 연결선은 그 응답의 것으로 바꾼다. 요청을 받았지만 답하지
//! 못한 노드, 머신 목록을 읽지 못했다고 답한 노드, 이미 지나온 노드라 멈춘 답을 낸 노드에서 나가던
//! 연결선과 그 아래는 앞 그래프의 값을 그대로 둔다. 목록에서 빠졌거나 제외돼 요청을 받지 않은
//! 노드의 아래는 뺀다. 그 뒤에 흐름과 상태를 다시 계산한다.

use std::collections::BTreeSet;

use crate::graph::{ConfigRecord, Edge, Facts, Gone, Graph, Key, known_of_master, rebuild};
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
    let mut facts = renew(prev, fresh, &answered, &master.device_id, |_| false);
    exclude(&mut facts, &config.exclude, &master.device_id);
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
    let mut facts = renew(Some(prev), fresh, &answered, &master, |edge| {
        edge.from == parent && edge.machine == link.machine
    });
    exclude(&mut facts, &config.exclude, &master);
    rebuild(config, &master, facts)
}

/// `from`의 목록에서 이름이 `link.machine`인 머신의 연결에 다른 기기가 나타났다. 그 연결선이 새 기기를
/// 가리키게 하고, 새 기기와 그 아래의 응답(`link`)을 합친다. 그 연결로 닿던 옛 기기의 노드는 건드리지
/// 않는다. 옛 기기로 가던 연결선은 "연결 불가"로 남아, 다른 연결선으로 닿지 않는 옛 기기가 그래프에
/// 남는다.
pub fn new_device(
    prev: &Graph,
    config: ConfigRecord,
    from: &str,
    link: &LinkReport,
    now_ms: u64,
) -> Graph {
    let Some(master) = prev.master().map(str::to_string) else {
        return prev.clone();
    };
    let mut fresh = Facts::default();
    let mut answered = BTreeSet::new();
    fresh.gather(from, std::slice::from_ref(link), now_ms, &mut answered);
    let earlier = prev.links.iter().filter(|edge| {
        edge.from == from && edge.machine == link.machine && edge.to.is_some() && edge.to != link.to
    });
    fresh.edges.extend(earlier.map(|edge| Edge {
        result: LinkResult::Unreachable,
        detail: Some("another device answers on this connection now".to_string()),
        ..edge.clone()
    }));
    let mut facts = renew(Some(prev), fresh, &answered, &master, |edge| {
        edge.from == from && edge.machine == link.machine
    });
    exclude(&mut facts, &config.exclude, &master);
    rebuild(config, &master, facts)
}

/// 구성 뒤에 소속을 벗은 노드를 그 까닭으로 표시하고 흐름을 다시 계산한다. `undelivered`는 그 노드가
/// 해제를 전하지 못했다고 알린 노드다. 둘째 값은 앞 흐름에서 그 노드 아래에 있던 노드다. 그 노드가
/// 허브였으면 이 노드들은 값이 바뀌지 않았어도 소속을 잃었으므로, 마지막으로 적용한 `config_id`를
/// 지운다. 구성 기록은 앞 그래프의 것을 그대로 둔다.
pub fn departed(
    graph: &Graph,
    device_id: &str,
    gone: Gone,
    undelivered: &[String],
) -> (Graph, BTreeSet<String>) {
    let Some(master) = graph.master().map(str::to_string) else {
        return (graph.clone(), BTreeSet::new());
    };
    let lost = graph.flow_below(device_id);
    let mut facts = Facts::of(graph);
    for (key, known) in &mut facts.known {
        let Key::Id(id) = key else { continue };
        if id == device_id {
            known.gone = Some(gone);
            known.undelivered = undelivered.to_vec();
            known.applied_config_id = None;
        } else if lost.contains(id) {
            known.applied_config_id = None;
        }
    }
    let mut next = rebuild(graph.config.clone(), &master, facts);
    next.config = graph.config.clone();
    (next, lost)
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
            kept.gone = None;
            kept.undelivered.clear();
            continue;
        }
        let applied_config_id = kept.applied_config_id.take();
        *kept = known;
        kept.applied_config_id = applied_config_id;
    }
    drop_unpointed(&mut facts, master);
    facts
}

/// 제외 목록의 기기를 가리키는 연결선을 "제외됨"으로 고친다. 이번에 답하지 못한 노드에서 나가던 연결선은
/// 앞 그래프의 값이라, 그 뒤에 제외 목록에 넣은 기기를 아직 "닿음"으로 적고 있다. 제외된 기기의 아래는
/// 그 길로 따라가지 않는다.
fn exclude(facts: &mut Facts, exclude: &[String], master: &str) {
    let mut changed = false;
    for edge in &mut facts.edges {
        let listed = edge.to.as_ref().is_some_and(|to| exclude.contains(to));
        if listed && edge.result != LinkResult::Excluded {
            edge.result = LinkResult::Excluded;
            edge.detail = Some("on the exclude list".to_string());
            changed = true;
        }
    }
    if changed {
        drop_unpointed(facts, master);
    }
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
