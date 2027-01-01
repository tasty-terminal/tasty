//! 정본 network_model.js의 표본. 창이 닫혀도 호스트가 실행과 시계를 보관한다.
use super::*;
use std::collections::{HashMap, HashSet};
pub const MASTER: &str = "7f3a1c52-9b0e-4d6a-8e21-5c0d4b7a9f10";
pub const DESK: &str = "c2d94e07-1f6b-4a83-9d5e-b8a7032f6e41";
pub const HUB: &str = "a81b6f3d-52c7-4e90-b3fa-0d9e7c1a2b58";
pub const RENDER: &str = "e5067b9a-d4f1-4c2e-a6b8-91f3c0d7e264";
pub const LAPTOP: &str = "3b9e8d70-6a25-4f1c-8c47-f2e1a5b06d93";
pub const REJECTED: &str = "00000001-1c2d-4e3f-8a9b-0c1d2e3f4a5b";
const START: u32 = 580;
const TIMEOUT: &str = "no answer in 5s";
pub fn clock(m: u32) -> String {
    format!("{:02}:{:02}", m / 60 % 24, m % 60)
}
fn date(m: u32) -> String {
    format!("2026-12-28 {}", clock(m))
}
fn name(hub: &str, machine: &str) -> NodeName {
    NodeName {
        hub: hub.into(),
        machine: machine.into(),
    }
}
fn link(
    from: &str,
    to: Option<&str>,
    machine: &str,
    result: LinkResult,
    detail: Option<&str>,
) -> NetworkLink {
    NetworkLink {
        from: from.into(),
        to: to.map(String::from),
        machine: machine.into(),
        result,
        detail: detail.map(String::from),
    }
}
fn member(g: &mut NetworkGraph, id: &str, hub: &str, machine: &str, role: NetworkRole) {
    g.nodes.push(NetworkNode {
        id: Some(id.into()),
        names: vec![name(hub, machine)],
        role: Some(role),
        depth: Some(if hub == MASTER { 1 } else { 2 }),
        parent: Some(hub.into()),
        version: Some("0.20.0".into()),
        ..Default::default()
    });
    g.links
        .push(link(hub, Some(id), machine, LinkResult::Reached, None));
}
fn sample_graph() -> NetworkGraph {
    let mut g = NetworkGraph {
        config_id: Some("cfg-0a41".into()),
        at: Some(date(552)),
        nodes: vec![NetworkNode {
            id: Some(MASTER.into()),
            role: Some(NetworkRole::Master),
            depth: Some(0),
            version: Some("0.20.0".into()),
            ..Default::default()
        }],
        links: vec![],
    };
    member(&mut g, DESK, MASTER, "desk", NetworkRole::Leaf);
    member(&mut g, HUB, MASTER, "lab-hub", NetworkRole::Hub);
    member(&mut g, LAPTOP, MASTER, "old-laptop", NetworkRole::Leaf);
    member(&mut g, RENDER, HUB, "render-01", NetworkRole::Leaf);
    g.nodes[1].labels = vec!["build".into(), "linux".into()];
    g.nodes[3].version = Some("0.18.2".into());
    g.nodes[4].labels = vec!["gpu".into()];
    g
}
fn answers(last: Option<u32>) -> Reach {
    Reach {
        reachable: true,
        last: last.map(clock),
        ..Default::default()
    }
}
fn sample_reach() -> ReachMap {
    ReachMap::from([
        (MASTER.into(), None),
        (DESK.into(), Some(answers(Some(START)))),
        (HUB.into(), Some(answers(Some(START)))),
        (
            LAPTOP.into(),
            Some(Reach {
                last: Some(clock(START - 26)),
                since: Some(clock(START - 25)),
                reason: Some(TIMEOUT.into()),
                ..Default::default()
            }),
        ),
        (RENDER.into(), Some(answers(None))),
    ])
}
pub fn axis(budget: Option<u64>, used: u64, direct: u64) -> Axis {
    Axis {
        budget,
        used,
        direct,
    }
}
pub fn read(cpu: Axis, memory: Axis) -> BudgetRead {
    BudgetRead::Ready(BudgetValues {
        at: clock(START),
        cpu,
        memory,
    })
}
fn sample_budgets() -> BudgetMap {
    BudgetMap::from([
        (
            MASTER.into(),
            read(axis(None, 1000, 2000), axis(None, 2048, 4096)),
        ),
        (
            DESK.into(),
            read(axis(Some(8000), 2000, 1000), axis(Some(16384), 4096, 2048)),
        ),
        (
            HUB.into(),
            read(axis(Some(4000), 0, 0), axis(Some(8192), 0, 0)),
        ),
        (
            RENDER.into(),
            read(
                axis(Some(16000), 12000, 6000),
                axis(Some(65536), 32768, 8192),
            ),
        ),
        (
            LAPTOP.into(),
            BudgetRead::Failed {
                reason: TIMEOUT.into(),
                previous: None,
            },
        ),
    ])
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Given,
    Null,
    Undefined,
    Empty,
    Missing,
}
#[derive(Clone)]
pub struct Sample {
    pub graph: NetworkGraph,
    pub reach: ReachMap,
    pub budgets: BudgetMap,
    pub role: NetworkRole,
    pub read: NetworkRead,
    pub run: Option<String>,
    pub attempt: Option<FailedAttempt>,
    pub now: u32,
    pub fail_next: bool,
    pub down: HashSet<String>,
    pub budget_down: bool,
    fails: HashMap<String, u32>,
    load: u8,
    seq: u32,
}
pub fn initial() -> Sample {
    Sample {
        graph: sample_graph(),
        reach: sample_reach(),
        budgets: sample_budgets(),
        role: NetworkRole::Master,
        read: NetworkRead::Ready,
        run: None,
        attempt: None,
        now: START,
        fail_next: false,
        down: HashSet::from([LAPTOP.into()]),
        budget_down: false,
        fails: HashMap::from([(LAPTOP.into(), 25)]),
        load: 0,
        seq: 0,
    }
}
pub fn unconfigured() -> Sample {
    let mut s = initial();
    s.graph.nodes.truncate(1);
    s.graph.links.clear();
    s.graph.at = None;
    s.graph.config_id = None;
    s.fails.clear();
    s.reach.retain(|k, _| k == MASTER);
    s
}
impl Sample {
    pub fn variant(&self, mode: Status) -> Option<ReachMap> {
        match mode {
            Status::Given => Some(self.reach.clone()),
            Status::Null | Status::Undefined => None,
            Status::Empty => Some(ReachMap::new()),
            Status::Missing => {
                let mut map = self.reach.clone();
                map.remove(HUB);
                Some(map)
            }
        }
    }
    pub fn configure(&mut self) {
        if self.run.is_none() && self.role == NetworkRole::Master {
            self.seq += 1;
            self.run = Some(format!("cfg-0a{:x}", 0x41 + self.seq));
        }
    }
    pub fn finish(&mut self) {
        let Some(id) = self.run.take() else { return };
        self.now += 1;
        let at = date(self.now);
        let mut g = sample_graph();
        g.config_id = Some(id.clone());
        g.at = Some(at.clone());
        if std::mem::take(&mut self.fail_next) {
            g.nodes.pop();
            g.links.pop();
            let n = &mut g.nodes[2];
            n.state = NodeConfigState::TooLarge;
            n.depth = None;
            n.role = None;
            n.parent = None;
            n.version = None;
            let reason = "the response is larger than the size limit";
            g.links[1].result = LinkResult::Failed(n.state);
            g.links[1].detail = Some(reason.into());
            self.attempt = Some(FailedAttempt {
                id,
                at,
                reason: format!("lab-hub: {reason}"),
                graph: Some(g),
            });
        } else {
            self.attempt = None;
            self.fails.clear();
            self.reach = g
                .nodes
                .iter()
                .filter_map(|m| Some((m.id.clone()?, (!is_self(m)).then(|| answers(None)))))
                .collect();
            self.graph = g;
        }
    }
    pub fn load(&mut self) {
        self.load = (self.load + 1) % 3;
        self.round();
    }
    pub fn round(&mut self) {
        self.now += 1;
        let list = machines(&self.graph);
        let mut reach = ReachMap::new();
        let mut fresh = sample_budgets();
        match self.load {
            1 => {
                fresh.insert(
                    DESK.into(),
                    read(axis(Some(8000), 7500, 1500), axis(Some(16384), 12288, 2048)),
                );
            }
            2 => {
                fresh.insert(
                    DESK.into(),
                    read(axis(Some(8000), 0, 0), axis(Some(16384), 0, 0)),
                );
            }
            _ => {}
        }
        for m in &list {
            let Some(id) = &m.id else { continue };
            let path = path_to(&list, id).unwrap_or_default();
            let parent = path.iter().copied().filter(|&k| k != id).find(|&k| {
                reach
                    .get(k)
                    .and_then(Option::as_ref)
                    .is_some_and(|r| !r.reachable)
            });
            let old = self
                .reach
                .get(id)
                .and_then(Option::as_ref)
                .cloned()
                .unwrap_or_else(|| answers(None));
            let direct = m.depth == Some(1);
            let answer = if is_self(m) || m.state != NodeConfigState::Connected {
                None
            } else if let Some(p) = parent {
                Some(Reach {
                    behind: Some(p.into()),
                    since: if old.reachable {
                        Some(clock(self.now))
                    } else {
                        old.since
                    },
                    reason: Some(TIMEOUT.into()),
                    ..Default::default()
                })
            } else if self.down.contains(id) {
                let fails = self.fails.entry(id.clone()).or_default();
                *fails += 1;
                let silent = *fails >= FAILS_TO_SILENT;
                let since = old
                    .since
                    .filter(|_| old.behind.is_none())
                    .unwrap_or_else(|| clock(self.now));
                Some(Reach {
                    reachable: !silent,
                    last: old.last.filter(|_| direct),
                    since: (direct || silent).then_some(since),
                    reason: (direct || silent).then(|| TIMEOUT.into()),
                    behind: None,
                })
            } else {
                self.fails.remove(id);
                Some(answers(direct.then_some(self.now)))
            };
            reach.insert(id.clone(), answer);
            let Some(reading) = fresh.remove(id) else {
                continue;
            };
            let cut = path.iter().any(|k| self.down.contains(*k));
            let budget = if cut || id == DESK && self.budget_down {
                BudgetRead::Failed {
                    previous: self.budgets.get(id).and_then(BudgetRead::values).cloned(),
                    reason: if cut {
                        TIMEOUT
                    } else {
                        "the machine answered, but its budget ledger could not be read"
                    }
                    .into(),
                }
            } else {
                let mut b = reading.values().cloned().unwrap_or_else(|| BudgetValues {
                    at: String::new(),
                    cpu: axis(Some(2000), 0, 0),
                    memory: axis(Some(4096), 0, 0),
                });
                b.at = clock(self.now);
                BudgetRead::Ready(b)
            };
            self.budgets.insert(id.clone(), budget);
        }
        self.reach = reach;
    }
}
pub fn hub_down() -> Sample {
    let mut s = initial();
    s.down.insert(HUB.into());
    for _ in 0..3 {
        s.round()
    }
    s
}
pub fn failed() -> Sample {
    let mut s = initial();
    s.fail_next = true;
    s.configure();
    s.finish();
    s
}
pub fn multipath() -> Sample {
    let mut s = initial();
    let g = &mut s.graph;
    g.nodes.remove(3);
    g.links.remove(2);
    let other = "5d20f7c4-83ae-4b19-9e6d-7a1c4f0b8e35";
    member(g, other, MASTER, "attic-hub", NetworkRole::Hub);
    g.nodes[3].names.push(name(other, "gpu-box"));
    g.links.push(link(
        other,
        Some(RENDER),
        "gpu-box",
        LinkResult::AlreadyVisited,
        None,
    ));
    s.reach.insert(other.into(), Some(answers(Some(START))));
    s.down.clear();
    s
}
pub fn unidentified() -> Sample {
    let mut s = initial();
    for hub in [MASTER, HUB] {
        s.graph.nodes.push(NetworkNode {
            names: vec![name(hub, "nas")],
            state: NodeConfigState::UnreachableUnidentified,
            ..Default::default()
        });
        s.graph.links.push(link(
            hub,
            None,
            "nas",
            LinkResult::Failed(NodeConfigState::Unreachable),
            Some("ssh: connect to host nas port 22: No route to host"),
        ));
    }
    s
}
pub fn cycle() -> Sample {
    let mut s = initial();
    s.graph.links.extend([
        link(
            RENDER,
            Some(MASTER),
            "studio-master",
            LinkResult::AlreadyVisited,
            None,
        ),
        link(HUB, Some(DESK), "desk", LinkResult::AlreadyVisited, None),
    ]);
    s
}
pub fn failed_link() -> Sample {
    let mut s = initial();
    s.graph.nodes[4].names.push(name(MASTER, "render-direct"));
    s.graph.links.push(link(
        MASTER,
        Some(RENDER),
        "render-direct",
        LinkResult::Failed(NodeConfigState::Unreachable),
        Some("ssh: connect to host 10.0.4.12 port 22: Connection timed out"),
    ));
    s
}
pub fn results() -> Sample {
    use NodeConfigState::*;
    let mut s = initial();
    let g = &mut s.graph;
    g.nodes
        .retain(|m| !matches!(m.id.as_deref(), Some(DESK | LAPTOP)));
    g.links
        .retain(|l| !matches!(l.to.as_deref(), Some(DESK | LAPTOP)));
    for (i, (machine, state, version)) in [
        ("ci-runner", Rejected, Some("0.20.0")),
        ("archive", Left, Some("0.20.0")),
        ("old-tower", NoResponse, None),
        ("team-mac", OtherNetwork, Some("0.19.4")),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("0000000{}-1c2d-4e3f-8a9b-0c1d2e3f4a5b", i + 1);
        g.links.push(link(
            MASTER,
            Some(&id),
            machine,
            if state == Left {
                LinkResult::Reached
            } else {
                LinkResult::Failed(state)
            },
            None,
        ));
        g.nodes.push(NetworkNode {
            id: Some(id),
            names: vec![name(MASTER, machine)],
            state,
            version: version.map(String::from),
            role: version.map(|_| NetworkRole::Leaf),
            ..Default::default()
        });
    }
    s
}
pub fn long() -> Sample {
    let mut s = initial();
    let machine = "render-farm-basement-rack-02-slot-11-reserved-for-nightly-release-builds";
    s.graph.nodes[3].names = vec![
        name(MASTER, machine),
        name(HUB, "rack-02-slot-11-through-the-lab-hub"),
    ];
    s.graph.nodes[3].labels = ["build", "linux", "nightly-release", "signed-artifacts-only"]
        .map(String::from)
        .into();
    s.graph.links[2].machine = machine.into();
    if let Some(Some(r)) = s.reach.get_mut(LAPTOP) {
        r.reason=Some("ssh: connect to host render-farm-basement-rack-02-slot-11.internal.example.net port 22: Operation timed out after waiting for the banner exchange".into())
    }
    s
}
pub fn many() -> Sample {
    let mut s = initial();
    for i in 2..=12 {
        let id = format!("f0f0f0{i:02}-7a6b-4c5d-9e8f-1a2b3c4d5e6f");
        member(
            &mut s.graph,
            &id,
            HUB,
            &format!("render-{i:02}"),
            NetworkRole::Leaf,
        );
        s.reach.insert(id, Some(answers(None)));
    }
    s
}
