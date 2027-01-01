use std::collections::{HashMap, HashSet};

pub const FAILS_TO_SILENT: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkRole {
    Master,
    Hub,
    Leaf,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NetworkRead {
    Loading,
    #[default]
    Ready,
    Error(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MapView {
    #[default]
    Current,
    Attempt,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NodeConfigState {
    #[default]
    Connected,
    NoFlow,
    OtherNetwork,
    Rejected,
    Left,
    NoMembership,
    Excluded,
    OldVersion,
    OtherMaster,
    TooLarge,
    NoResponse,
    Unreachable,
    UnreachableUnidentified,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkResult {
    Reached,
    AlreadyVisited,
    Failed(NodeConfigState),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeName {
    pub hub: String,
    pub machine: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkNode {
    pub id: Option<String>,
    pub names: Vec<NodeName>,
    pub role: Option<NetworkRole>,
    pub state: NodeConfigState,
    pub depth: Option<u32>,
    pub parent: Option<String>,
    pub version: Option<String>,
    pub labels: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkLink {
    pub from: String,
    pub to: Option<String>,
    pub machine: String,
    pub result: LinkResult,
    pub detail: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkGraph {
    pub config_id: Option<String>,
    pub at: Option<String>,
    pub nodes: Vec<NetworkNode>,
    pub links: Vec<NetworkLink>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedAttempt {
    pub id: String,
    pub at: String,
    pub reason: String,
    pub graph: Option<NetworkGraph>,
}
#[derive(Clone, Debug)]
pub struct Machine {
    pub key: String,
    pub node: NetworkNode,
}
impl std::ops::Deref for Machine {
    type Target = NetworkNode;
    fn deref(&self) -> &NetworkNode {
        &self.node
    }
}

pub fn node_key(n: &NetworkNode) -> String {
    n.id.clone().unwrap_or_else(|| {
        n.names
            .first()
            .map(|name| format!("?{}/{}", name.hub, name.machine))
            .unwrap_or_default()
    })
}
pub fn link_target(l: &NetworkLink) -> String {
    l.to.clone()
        .unwrap_or_else(|| format!("?{}/{}", l.from, l.machine))
}
pub fn machines(g: &NetworkGraph) -> Vec<Machine> {
    let mut by = HashMap::<String, NetworkNode>::new();
    for n in &g.nodes {
        let entry = by.entry(node_key(n)).or_insert_with(|| n.clone());
        for name in &n.names {
            if !entry.names.contains(name) {
                entry.names.push(name.clone())
            }
        }
    }
    let mut list: Vec<_> = by
        .into_iter()
        .map(|(key, node)| Machine { key, node })
        .collect();
    list.sort_by_cached_key(|m| {
        (
            m.depth.unwrap_or(u32::MAX),
            m.names.first().map(|n| n.machine.to_lowercase()),
            m.key.clone(),
        )
    });
    list
}
pub fn is_self(n: &NetworkNode) -> bool {
    n.depth == Some(0)
}
pub fn path_to<'a>(list: &'a [Machine], key: &str) -> Option<Vec<&'a str>> {
    let mut key = key;
    let mut seen = HashSet::new();
    let mut path = vec![];
    loop {
        let n = list.iter().find(|n| n.key == key)?;
        if !seen.insert(n.key.as_str()) {
            return None;
        }
        path.push(n.key.as_str());
        if is_self(n) {
            path.reverse();
            return Some(path);
        }
        key = n.parent.as_deref()?;
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Reach {
    pub reachable: bool,
    pub last: Option<String>,
    pub since: Option<String>,
    pub reason: Option<String>,
    pub behind: Option<String>,
}
pub type ReachMap = HashMap<String, Option<Reach>>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachKind {
    Local,
    Ok,
    Silent,
    Blocked,
    Retry,
    First,
    Unknown,
    Outside,
}
pub const REACH_ORDER: [ReachKind; 7] = [
    ReachKind::Ok,
    ReachKind::Silent,
    ReachKind::Blocked,
    ReachKind::Retry,
    ReachKind::First,
    ReachKind::Unknown,
    ReachKind::Outside,
];
#[derive(Clone, Copy, Debug)]
pub struct Verdict<'a> {
    pub kind: ReachKind,
    pub observation: Option<&'a Reach>,
}
pub fn judge<'a>(n: &NetworkNode, reach: Option<&'a ReachMap>) -> Verdict<'a> {
    use ReachKind::*;
    let observation = reach.and_then(|map| map.get(n.id.as_ref()?)?.as_ref());
    let kind = match observation {
        _ if is_self(n) => Local,
        _ if n.state != NodeConfigState::Connected => Outside,
        None => Unknown,
        Some(r) if !r.reachable => {
            if r.behind.is_some() {
                Blocked
            } else {
                Silent
            }
        }
        Some(r) if n.depth == Some(1) && r.since.is_some() => Retry,
        Some(r) if n.depth == Some(1) && r.last.is_none() => First,
        _ => Ok,
    };
    Verdict {
        kind,
        observation: if matches!(kind, Local | Outside) {
            None
        } else {
            observation
        },
    }
}
pub fn judge_on<'a>(
    view: MapView,
    n: &NetworkNode,
    reach: Option<&'a ReachMap>,
) -> Option<Verdict<'a>> {
    (view == MapView::Current).then(|| judge(n, reach))
}
pub fn tally<'a>(list: &'a [Machine], reach: Option<&ReachMap>) -> [(ReachKind, Vec<&'a str>); 7] {
    let mut counts = REACH_ORDER.map(|kind| (kind, vec![]));
    for m in list {
        let k = judge(m, reach).kind;
        if let Some((_, ids)) = counts.iter_mut().find(|(kind, _)| *kind == k) {
            ids.push(m.key.as_str())
        }
    }
    counts
}
#[derive(Clone, Copy)]
pub struct FieldLimit {
    pub min: u32,
    pub max: u32,
    pub initial: u32,
}
pub const LIMITS: [FieldLimit; 2] = [
    FieldLimit {
        min: 1,
        max: 600,
        initial: 10,
    },
    FieldLimit {
        min: 64,
        max: 1024,
        initial: 1024,
    },
];
pub fn digits_only(text: &mut String) {
    text.retain(|c| c.is_ascii_digit())
}
pub fn field_value(limit: FieldLimit, text: &str) -> Option<u32> {
    if !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse()
        .ok()
        .filter(|n| (limit.min..=limit.max).contains(n))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigureRequest {
    pub timeout: u32,
    pub size: u32,
}
impl ConfigureRequest {
    pub fn from_fields(fields: &[String; 2]) -> Option<Self> {
        Some(Self {
            timeout: field_value(LIMITS[0], &fields[0])?,
            size: field_value(LIMITS[1], &fields[1])?,
        })
    }
}
