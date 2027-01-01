//! 마스터가 구성 응답을 합쳐 만드는 그래프. 파일로 읽고 쓰는 일은 이 crate가 하지 않는다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::release::Undelivered;
use crate::wire::{LinkReport, LinkResult, NodeInfo, ROLE_HUB, ROLE_MASTER, Stop};

/// 구성 한 번의 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    /// 실패한 구성. 흐름에 쓰는 그래프는 바꾸지 않고 이 지도만 따로 남긴다.
    Failed {
        reason: String,
    },
}

/// 그래프에 적는 구성 한 번의 기록.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigRecord {
    pub config_id: String,
    /// 구성한 시각(유닉스 밀리초).
    pub configured_at_ms: u64,
    pub max_depth: u32,
    pub exclude: Vec<String>,
    pub timeout_ms: u64,
    pub max_response_bytes: u64,
    pub outcome: Outcome,
}

/// 노드의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    /// 마스터에서 "닿음"인 연결선만 따라 닿았다. `depth`와 `parent`가 있다.
    Connected,
    /// "닿음"인 연결선이 들어오지만 마스터에서 닿는 길이 없다.
    NoFlow,
    /// 이미 다른 마스터의 네트워크에 속해 있다.
    OtherNetwork,
    /// 이 마스터를 거부한다.
    Rejected,
    /// 구성 뒤에 그 머신에서 명령으로 소속을 벗었다.
    Left,
    /// 구성 뒤에 이 네트워크의 소속을 갖고 있지 않은 것이 드러났다.
    NoMembership,
    Excluded,
    OldVersion,
    OtherMaster,
    /// 이 노드가 올릴 응답이 크기 제한을 넘었다.
    TooLarge,
    /// 들어오는 연결선이 모두 실패했고 그 가운데 시한을 넘긴 것이 있다.
    NoResponse,
    /// 들어오는 연결선이 모두 접속에 실패했다.
    Unreachable,
    /// 접속하지 못했고 그 프로필의 기기 ID 기록도 없다.
    UnreachableUnidentified,
}

/// 구성 뒤에 노드가 소속을 벗은 까닭. 주기 통신으로 알게 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gone {
    /// 자기 마스터를 거부 목록에 넣었다.
    Rejected,
    /// 그 머신에서 명령으로 벗었다.
    Left,
    /// 이 네트워크의 소속을 갖고 있지 않다.
    NoMembership,
}

impl Gone {
    fn state(self) -> NodeState {
        match self {
            Self::Rejected => NodeState::Rejected,
            Self::Left => NodeState::Left,
            Self::NoMembership => NodeState::NoMembership,
        }
    }
}

/// 이 노드를 지정한 쪽과 그 목록에서의 머신 이름.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeName {
    /// 지정한 쪽의 기기 ID.
    pub hub: String,
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    /// 기기 ID. 확인하지 못했으면 없다.
    pub device_id: Option<String>,
    pub role: Option<String>,
    pub state: NodeState,
    pub version: Option<String>,
    /// 마스터에서 가장 짧은 길의 길이. 마스터는 0이다.
    pub depth: Option<u32>,
    /// 그 길에서 바로 위 노드의 기기 ID.
    pub parent: Option<String>,
    /// 그 머신에 물어 읽은 라벨.
    pub labels: Vec<String>,
    /// 라벨을 읽은 시각(유닉스 밀리초). 읽지 못했으면 없다.
    pub labels_read_at_ms: Option<u64>,
    pub names: Vec<NodeName>,
    /// 이 노드에 마지막으로 적용한 구성 적용의 `config_id`. 적용한 적이 없으면 없다. 해제는 이 값을
    /// 싣는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_config_id: Option<String>,
    /// 구성 뒤에 소속을 벗은 까닭. 그 노드가 구성 요청에 다시 답하면 지워진다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<Gone>,
    /// 이 노드가 소속을 벗으면서 해제를 전하지 못했다고 알린 노드의 기기 ID.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undelivered: Vec<String>,
}

/// 방향이 있는 연결선(지정한 쪽 → 지정된 쪽).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    /// 지정된 쪽의 기기 ID. 모르면 없고, `from`과 `machine`으로 가리킨다.
    pub to: Option<String>,
    /// `from`의 목록에서의 머신 이름.
    pub machine: String,
    pub result: LinkResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    pub config: ConfigRecord,
    pub nodes: Vec<Node>,
    pub links: Vec<Edge>,
    /// 이 그래프로 바뀌면서 내려보내는 중인 해제. 그래프와 한 파일에 저장해, 내려보내기 전에 꺼진
    /// 마스터가 다시 켜져 마저 전하게 한다. 다 내려보냈으면 비어 있다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub releasing: Vec<Undelivered>,
    /// 이 그래프로 바뀌면서 내려보내는 중인 구성 적용. 그래프와 한 파일에 저장해, 내려보내는 도중에 꺼진
    /// 마스터가 다시 켜져 같은 `config_id`로 마저 내려보내게 한다. 다 내려보냈으면 비어 있다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applying: Vec<Applying>,
    /// 닿지 않은 구성 적용. 그 노드가 다시 답할 때 보낸다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreached: Vec<Applying>,
}

/// 내려보내는 중인 구성 적용 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applying {
    pub device_id: String,
    pub config_id: String,
}

/// 노드를 가리는 열쇠. 기기 ID를 모르는 노드는 보고한 쪽과 머신 이름으로 구분하고 서로 합치지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Key {
    Id(String),
    Unknown { hub: String, machine: String },
}

impl Key {
    /// 연결선이 가리키는 노드의 열쇠.
    pub(crate) fn of(edge: &Edge) -> Self {
        match &edge.to {
            Some(id) => Self::Id(id.clone()),
            None => Self::Unknown {
                hub: edge.from.clone(),
                machine: edge.machine.clone(),
            },
        }
    }
}

/// 노드에 대해 아는 것. 그 노드가 답한 값이거나 앞 그래프에 적혀 있던 값이다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) role: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) labels: Option<Vec<String>>,
    pub(crate) labels_read_at_ms: Option<u64>,
    pub(crate) applied_config_id: Option<String>,
    pub(crate) gone: Option<Gone>,
    pub(crate) undelivered: Vec<String>,
}

/// 그래프를 만드는 사실: 발견한 연결선 전부와 노드마다 아는 것. 흐름과 상태는 여기서 계산한다.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    pub(crate) known: BTreeMap<Key, Known>,
    pub(crate) edges: Vec<Edge>,
}

impl Facts {
    /// 저장된 그래프가 든 사실.
    pub(crate) fn of(graph: &Graph) -> Self {
        let known = graph
            .nodes
            .iter()
            .filter_map(|node| {
                let key = match (&node.device_id, node.names.first()) {
                    (Some(id), _) => Key::Id(id.clone()),
                    (None, Some(name)) => Key::Unknown {
                        hub: name.hub.clone(),
                        machine: name.machine.clone(),
                    },
                    (None, None) => return None,
                };
                let known = Known {
                    role: node.role.clone(),
                    version: node.version.clone(),
                    labels: node
                        .labels_read_at_ms
                        .is_some()
                        .then(|| node.labels.clone()),
                    labels_read_at_ms: node.labels_read_at_ms,
                    applied_config_id: node.applied_config_id.clone(),
                    gone: node.gone,
                    undelivered: node.undelivered.clone(),
                };
                Some((key, known))
            })
            .collect();
        Self {
            known,
            edges: graph.links.clone(),
        }
    }

    /// `from`이 적은 연결선과 그 아래에서 올라온 응답을 사실로 옮긴다. 자기 머신 목록을 모아 답한 노드의
    /// 기기 ID는 `answered`에 모은다. 이미 지나온 노드라 멈춘 답과 목록을 읽지 못했다는 답은 그 노드의
    /// 목록을 알려 주지 않으므로 모으지 않는다.
    pub(crate) fn gather(
        &mut self,
        from: &str,
        links: &[LinkReport],
        now_ms: u64,
        answered: &mut BTreeSet<String>,
    ) {
        for link in links {
            let edge = Edge {
                from: from.to_string(),
                to: link.to.clone(),
                machine: link.machine.clone(),
                result: link.result,
                detail: link.detail.clone(),
            };
            let key = Key::of(&edge);
            self.edges.push(edge);
            let Some(response) = &link.response else {
                continue;
            };
            // 평소의 답이 멈춘 답보다 많이 알려 준다(버전, 라벨). 먼저 본 평소의 답을 남긴다.
            let known = self.known.entry(key).or_default();
            // 구성 요청에 답한 노드는 소속을 벗었다는 앞 표시를 벗는다. 그 답이 지금의 사실이다.
            known.gone = None;
            known.undelivered.clear();
            if known.labels.is_none() {
                known.role = Some(response.node.role.clone());
                if response.node.stop.is_none() {
                    known.version.clone_from(&response.node.version);
                    known.labels.clone_from(&response.node.labels);
                    known.labels_read_at_ms = response.node.labels.is_some().then_some(now_ms);
                }
            }
            // 기기 ID는 응답 본문이 아니라 연결선에 적힌(handshake가 확인한) 값을 쓴다.
            if let Some(id) = &link.to {
                let listed =
                    response.node.stop != Some(Stop::AlreadyVisited) && !response.links_unread;
                if listed {
                    answered.insert(id.clone());
                }
                self.gather(id, &response.links, now_ms, answered);
            }
        }
    }
}

/// 모인 응답을 한 번에 합쳐 그래프를 만든다. `master`는 마스터 자신의 정보, `links`는 마스터가 자기 머신
/// 목록의 머신마다 적은 연결선이다. `config.outcome`은 여기서 정한다.
pub fn merge(config: ConfigRecord, master: &NodeInfo, links: &[LinkReport], now_ms: u64) -> Graph {
    let mut facts = Facts::default();
    facts.known.insert(
        Key::Id(master.device_id.clone()),
        known_of_master(master, now_ms),
    );
    facts.gather(&master.device_id, links, now_ms, &mut BTreeSet::new());
    rebuild(config, &master.device_id, facts)
}

pub(crate) fn known_of_master(master: &NodeInfo, now_ms: u64) -> Known {
    Known {
        role: Some(master.role.clone()),
        version: master.version.clone(),
        labels: master.labels.clone(),
        labels_read_at_ms: master.labels.is_some().then_some(now_ms),
        ..Known::default()
    }
}

#[derive(Default)]
struct Draft {
    names: BTreeSet<NodeName>,
    incoming: Vec<LinkResult>,
}

/// 사실에서 흐름과 상태를 정해 그래프를 만든다("취합 뒤 재구성"의 3~5번). `config.outcome`은 여기서
/// 정한다.
pub(crate) fn rebuild(mut config: ConfigRecord, master: &str, facts: Facts) -> Graph {
    let Facts { known, mut edges } = facts;
    let master_key = Key::Id(master.to_string());
    let mut drafts: BTreeMap<Key, Draft> = BTreeMap::new();
    drafts.entry(master_key.clone()).or_default();
    for edge in &edges {
        let draft = drafts.entry(Key::of(edge)).or_default();
        draft.names.insert(NodeName {
            hub: edge.from.clone(),
            machine: edge.machine.clone(),
        });
        draft.incoming.push(edge.result);
    }
    let role_of = |key: &Key| known.get(key).and_then(|known| known.role.as_deref());
    let gone_of = |key: &Key| known.get(key).and_then(|known| known.gone);

    // 마스터에서 "닿음"인 연결선만 따라 너비 우선으로 간다. 허브(와 마스터)에서 나가는 연결선만 더 따라간다.
    // 한 층을 다 본 뒤에 다음 층의 부모를 정해, 길이가 같은 길에서는 부모의 기기 ID가 작은 쪽이 남는다.
    let mut flow: BTreeMap<String, (u32, Option<String>)> = BTreeMap::new();
    flow.insert(master.to_string(), (0, None));
    let mut layer: VecDeque<String> = VecDeque::from([master.to_string()]);
    let mut depth = 0;
    while !layer.is_empty() {
        depth += 1;
        let mut next: BTreeMap<String, String> = BTreeMap::new();
        for from in layer.drain(..) {
            if from != master && role_of(&Key::Id(from.clone())) != Some(ROLE_HUB) {
                continue;
            }
            for edge in edges.iter().filter(|edge| edge.from == from) {
                let (LinkResult::Reached, Some(to)) = (edge.result, edge.to.as_ref()) else {
                    continue;
                };
                // 소속을 벗은 노드로는 흐름이 가지 않는다.
                if flow.contains_key(to) || gone_of(&Key::Id(to.clone())).is_some() {
                    continue;
                }
                let parent = next.entry(to.clone()).or_insert_with(|| from.clone());
                if from < *parent {
                    *parent = from.clone();
                }
            }
        }
        for (to, parent) in next {
            flow.insert(to.clone(), (depth, Some(parent)));
            layer.push_back(to);
        }
    }

    let is_other_master = |key: &Key, draft: &Draft| {
        *key != master_key
            && (draft.incoming.contains(&LinkResult::OtherMaster)
                || role_of(key) == Some(ROLE_MASTER))
    };
    let other_master = drafts
        .iter()
        .any(|(key, draft)| is_other_master(key, draft));
    let too_large = edges.iter().any(|edge| edge.result == LinkResult::TooLarge);
    config.outcome = match (other_master, too_large) {
        (true, _) => Outcome::Failed {
            reason: "another master is in the configured range".to_string(),
        },
        (false, true) => Outcome::Failed {
            reason: "a configure answer exceeded the size limit".to_string(),
        },
        (false, false) => Outcome::Completed,
    };

    let mut nodes: Vec<Node> = drafts
        .iter()
        .map(|(key, draft)| {
            let device_id = match key {
                Key::Id(id) => Some(id.clone()),
                Key::Unknown { .. } => None,
            };
            let flow = device_id.as_ref().and_then(|id| flow.get(id));
            let known = known.get(key).cloned().unwrap_or_default();
            let state = if is_other_master(key, draft) {
                NodeState::OtherMaster
            } else if let Some(gone) = known.gone.filter(|_| flow.is_none()) {
                gone.state()
            } else {
                state_of(key, draft, flow.is_some())
            };
            Node {
                state,
                role: known.role,
                version: known.version,
                depth: flow.map(|(depth, _)| *depth),
                parent: flow.and_then(|(_, parent)| parent.clone()),
                labels_read_at_ms: known.labels_read_at_ms,
                labels: known.labels.unwrap_or_default(),
                names: draft.names.iter().cloned().collect(),
                // 네트워크에 들어와 있는 것은 "연결됨"과, 위가 답하지 않아 흐름만 없는 노드, 이번에 답하지
                // 못한 노드다. 답하지 못한 노드는 소속을 그대로 갖고 있으므로 앞 값을 옮겨 온다.
                applied_config_id: known.applied_config_id.filter(|_| {
                    matches!(
                        state,
                        NodeState::Connected
                            | NodeState::NoFlow
                            | NodeState::NoResponse
                            | NodeState::Unreachable
                    )
                }),
                gone: known.gone,
                undelivered: known.undelivered,
                device_id,
            }
        })
        .collect();
    nodes.sort_by(|a, b| {
        (a.depth.is_none(), a.depth, &a.device_id, &a.names).cmp(&(
            b.depth.is_none(),
            b.depth,
            &b.device_id,
            &b.names,
        ))
    });
    edges.sort_by(|a, b| (&a.from, &a.machine).cmp(&(&b.from, &b.machine)));
    Graph {
        config,
        nodes,
        links: edges,
        releasing: Vec::new(),
        applying: Vec::new(),
        unreached: Vec::new(),
    }
}

fn state_of(key: &Key, draft: &Draft, in_flow: bool) -> NodeState {
    let has = |result: LinkResult| draft.incoming.contains(&result);
    if in_flow {
        NodeState::Connected
    } else if has(LinkResult::TooLarge) {
        NodeState::TooLarge
    } else if has(LinkResult::Rejected) {
        NodeState::Rejected
    } else if has(LinkResult::OtherNetwork) {
        NodeState::OtherNetwork
    } else if has(LinkResult::Excluded) {
        NodeState::Excluded
    } else if has(LinkResult::OldVersion) {
        NodeState::OldVersion
    } else if has(LinkResult::Reached) {
        NodeState::NoFlow
    } else if has(LinkResult::NoResponse) {
        NodeState::NoResponse
    } else if matches!(key, Key::Unknown { .. }) {
        NodeState::UnreachableUnidentified
    } else {
        NodeState::Unreachable
    }
}

impl Graph {
    /// 구성을 한 번도 하지 않은 마스터의 그래프. 마스터 자신만 있다.
    pub fn of_master_alone(config: ConfigRecord, master: &NodeInfo, now_ms: u64) -> Self {
        merge(config, master, &[], now_ms)
    }

    /// 마스터의 기기 ID. 흐름의 시작점이다.
    pub fn master(&self) -> Option<&str> {
        self.nodes
            .iter()
            .find(|node| node.depth == Some(0))
            .and_then(|node| node.device_id.as_deref())
    }

    /// 그 기기 ID의 노드.
    pub fn node(&self, device_id: &str) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|node| node.device_id.as_deref() == Some(device_id))
    }

    /// 마스터에서 그 노드까지의 흐름. 마스터 다음 노드부터 그 노드까지의 기기 ID다. "연결됨"이 아닌
    /// 노드와 마스터 자신에는 없다.
    pub fn route_to(&self, device_id: &str) -> Option<Vec<String>> {
        let mut route = Vec::new();
        let mut at = self.node(device_id)?;
        while let Some(parent) = &at.parent {
            route.push(at.device_id.clone()?);
            // 그래프가 깨져 parent가 돌아도 끝나게 한다.
            if route.len() > self.nodes.len() {
                return None;
            }
            at = self.node(parent)?;
        }
        (at.depth == Some(0) && !route.is_empty()).then(|| {
            route.reverse();
            route
        })
    }

    /// 흐름이 없는 노드로 가는 길. 그 노드를 가리키는 연결선을 적은 "연결됨" 노드(마스터나 허브) 가운데
    /// 가장 얕고, 깊이가 같으면 기기 ID가 작은 노드를 거친다. 답하지 못해 흐름에서 빠진 노드에 해제를
    /// 보낼 때 쓴다.
    pub fn route_by_link(&self, device_id: &str) -> Option<Vec<String>> {
        let (depth, via) = self
            .links
            .iter()
            .filter(|edge| edge.to.as_deref() == Some(device_id))
            .filter_map(|edge| {
                let from = self.node(&edge.from)?;
                let depth = from.depth?;
                (depth == 0 || from.role.as_deref() == Some(ROLE_HUB))
                    .then_some((depth, edge.from.as_str()))
            })
            .min()?;
        let mut route = if depth == 0 {
            Vec::new()
        } else {
            self.route_to(via)?
        };
        route.push(device_id.to_string());
        Some(route)
    }

    /// 흐름에서 그 노드 아래에 있는 노드 전부의 기기 ID. 그 노드 자신은 없다.
    pub fn flow_below(&self, device_id: &str) -> BTreeSet<String> {
        let mut below = BTreeSet::new();
        let mut frontier = vec![device_id.to_string()];
        while let Some(at) = frontier.pop() {
            for child in self.flow_children(&at) {
                if below.insert(child.clone()) {
                    frontier.push(child);
                }
            }
        }
        below
    }

    /// 그 노드의 흐름상 하위(그 노드가 `parent`인 노드)의 기기 ID.
    pub fn flow_children(&self, device_id: &str) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|node| node.parent.as_deref() == Some(device_id))
            .filter_map(|node| node.device_id.clone())
            .collect()
    }
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
