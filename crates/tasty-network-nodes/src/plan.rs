//! 구성이 수립된 뒤 마스터가 내려보낼 해제와 구성 적용의 대상과 순서. 해제가 먼저고(깊은 노드부터), 그다음이
//! 적용이다(얕은 노드부터).

use std::collections::BTreeSet;

use crate::graph::{Applying, Gone, Graph, Node, NodeState};
use crate::membership::ApplyRequest;
use crate::upward::Seen;

/// 해제 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseStep {
    pub device_id: String,
    /// 그 노드에 마지막으로 적용한 `config_id`.
    pub config_id: String,
    /// 앞 그래프의 흐름. 마스터 다음 노드부터 그 노드까지다. 앞 그래프에서 흐름이 없던 노드는 그 노드를
    /// 가리키는 연결선을 적은 "연결됨" 노드를 거친다. 그런 노드도 없으면 없다.
    pub route: Option<Vec<String>>,
}

/// 앞 그래프에서 네트워크에 속했다가 빠지는 노드의 해제. 새 그래프에 가리키는 연결선이 하나도 남지 않은
/// 노드와 "제외됨"이 된 노드다. 앞 그래프의 `depth`가 큰 노드부터 늘어놓는다.
pub fn releases(prev: &Graph, next: &Graph) -> Vec<ReleaseStep> {
    let leaves = |node: &&Node| {
        let Some(id) = node.device_id.as_deref() else {
            return false;
        };
        next.node(id)
            .is_none_or(|now| now.state == NodeState::Excluded)
    };
    let mut leaving: Vec<&Node> = prev
        .nodes
        .iter()
        .filter(|node| node.applied_config_id.is_some())
        .filter(leaves)
        .collect();
    leaving.sort_by(|a, b| (b.depth, &a.device_id).cmp(&(a.depth, &b.device_id)));
    leaving
        .into_iter()
        .filter_map(|node| {
            let device_id = node.device_id.clone()?;
            Some(ReleaseStep {
                route: prev
                    .route_to(&device_id)
                    .or_else(|| prev.route_by_link(&device_id)),
                config_id: node.applied_config_id.clone()?,
                device_id,
            })
        })
        .collect()
}

/// 구성 적용 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyStep {
    pub device_id: String,
    /// 마스터 다음 노드부터 그 노드까지의 흐름.
    pub route: Vec<String>,
    pub request: ApplyRequest,
}

/// "연결됨" 노드마다의 구성 적용. `depth`가 작은 노드부터 늘어놓는다. 마스터 자신은 없다.
pub fn applies(graph: &Graph, config_id: &str) -> Vec<ApplyStep> {
    ordered(
        graph
            .nodes
            .iter()
            .filter_map(|node| apply_step(graph, node, config_id)),
    )
}

fn apply_step(graph: &Graph, node: &Node, config_id: &str) -> Option<ApplyStep> {
    let device_id = node.device_id.clone()?;
    let mut below = graph.flow_children(&device_id);
    below.sort();
    Some(ApplyStep {
        route: graph.route_to(&device_id)?,
        request: ApplyRequest {
            master: graph.master()?.to_string(),
            config_id: config_id.to_string(),
            parent: node.parent.clone()?,
            depth: node.depth?,
            below,
        },
        device_id,
    })
}

fn ordered(steps: impl Iterator<Item = ApplyStep>) -> Vec<ApplyStep> {
    let mut steps: Vec<_> = steps.collect();
    steps.sort_by(|a, b| (a.request.depth, &a.device_id).cmp(&(b.request.depth, &b.device_id)));
    steps
}

/// 그래프에 적어 둔 구성 적용의 `(노드, config_id)`.
pub fn applying_of(steps: &[ApplyStep]) -> Vec<Applying> {
    steps
        .iter()
        .map(|step| Applying {
            device_id: step.device_id.clone(),
            config_id: step.request.config_id.clone(),
        })
        .collect()
}

/// 그래프에 내려보내는 중으로 적혀 있는 구성 적용. 적어 둔 `config_id` 그대로다. 그사이 "연결됨"이 아니게 된
/// 노드의 것은 없다. `depth`가 작은 노드부터 늘어놓는다.
pub fn applies_left(graph: &Graph) -> Vec<ApplyStep> {
    from_saved(graph, graph.applying.iter())
}

fn from_saved<'a>(graph: &Graph, saved: impl Iterator<Item = &'a Applying>) -> Vec<ApplyStep> {
    ordered(
        saved.filter_map(|left| apply_step(graph, graph.node(&left.device_id)?, &left.config_id)),
    )
}

/// 닿지 않은 적용은 노드마다 마지막 것만 남긴다.
pub fn note_unreached(graph: &mut Graph, device_id: &str, config_id: &str) {
    reached(graph, device_id);
    graph.unreached.push(Applying {
        device_id: device_id.into(),
        config_id: config_id.into(),
    });
}

pub fn reached(graph: &mut Graph, device_id: &str) {
    graph.unreached.retain(|left| left.device_id != device_id);
}

/// 흐름이 남은 노드의 적용만 옮긴다.
pub fn carry_unreached(before: &Graph, after: &mut Graph) {
    after.unreached = before
        .unreached
        .iter()
        .filter(|left| after.route_to(&left.device_id).is_some())
        .cloned()
        .collect();
}

/// 다시 답한 노드의 요청을 지금 흐름으로 만든다.
pub fn unreached_left(graph: &Graph, only: &BTreeSet<String>) -> Vec<ApplyStep> {
    from_saved(
        graph,
        graph
            .unreached
            .iter()
            .filter(|left| only.contains(&left.device_id)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejoin {
    Apply,
    Departed(Gone),
}

/// 닿지 않은 적용이 있는 노드가 답했다. 소속이 없으면 이미 적용한 적이 있는지가 이탈의 기준이다.
pub fn rejoin(seen: Seen, other_master: bool, applied: Option<&str>) -> Rejoin {
    match seen {
        Seen::Rejected => Rejoin::Departed(Gone::Rejected),
        Seen::Left => Rejoin::Departed(Gone::Left),
        _ if other_master => Rejoin::Departed(Gone::NoMembership),
        Seen::NoMembership if applied.is_some() => Rejoin::Departed(Gone::NoMembership),
        Seen::Member | Seen::Released | Seen::NoMembership => Rejoin::Apply,
    }
}

/// 그래프를 다시 계산한 뒤 다시 내려보낼 구성 적용. `parent`나 `depth`, 흐름상 하위 목록이 `before`와
/// 달라진 "연결됨" 노드와, `also`에 든 노드다.
pub fn applies_after_change(
    before: &Graph,
    after: &Graph,
    config_id: &str,
    also: &BTreeSet<String>,
) -> Vec<ApplyStep> {
    let shape = |graph: &Graph, id: &str| {
        let node = graph.node(id)?;
        let mut below = graph.flow_children(id);
        below.sort();
        Some((node.parent.clone()?, node.depth?, below))
    };
    applies(after, config_id)
        .into_iter()
        .filter(|step| {
            also.contains(&step.device_id)
                || shape(before, &step.device_id) != shape(after, &step.device_id)
        })
        .collect()
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
