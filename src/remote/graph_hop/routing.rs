//! Continuations are grants bound to the receiving stream registration. A reconnect gets a new peer.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use tasty_ipc::graph_hop::{
    Address, Alias, Frontier, Gap, GraphHopMsg, MAX_HOPS, MAX_NODES, MAX_QUERIES, Node, NodeKey,
    Piece, Query,
};
pub(super) const WAIT: Duration = Duration::from_secs(5);
const GRANT_TTL: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 128;
const MAX_GRANTS: usize = 4096;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Peer {
    Holder(u32, u128),
    #[cfg_attr(
        not(feature = "gui"),
        expect(dead_code, reason = "headless processes only serve holder links")
    )]
    Mirror(u32, u64),
}
#[derive(Clone)]
pub(super) struct Target {
    pub peer: Peer,
    pub instance: String,
    pub query: Query,
}
struct Grant {
    owner: Peer,
    basis: Query,
    target: Target,
    expires: Instant,
}
pub(super) struct Call {
    pub peer: Peer,
    pub instance: String,
    pub until: Instant,
    pub destination: Destination,
}
pub(super) enum Destination {
    Relay(Peer, u64, Query),
    #[cfg_attr(
        not(feature = "gui"),
        expect(dead_code, reason = "only GUI clients open a traversal")
    )]
    Root(u64, u8, Option<Frontier>),
}
#[derive(Default)]
pub(super) struct Router {
    next: u64,
    grants: HashMap<String, Grant>,
    pub peers: HashMap<Peer, String>,
    pub calls: HashMap<u64, Call>,
    pub outgoing: VecDeque<(Peer, GraphHopMsg)>,
    pub roots: HashMap<u64, Walk>,
}
#[derive(Default)]
pub(super) struct Walk {
    pub nodes: HashMap<NodeKey, Node>,
    pub aliases: Vec<Alias>,
    pub gaps: Vec<Frontier>,
    visited: HashSet<(Address, bool)>,
    queries: usize,
    pub pending: usize,
    pub done: bool,
    pub error: Option<Gap>,
}
/// Two directions can report the same terminal. One side may only know its identity.
pub(super) fn merge_relation(known: &mut Node, other: &Node) {
    if known.parent.is_none() {
        known.parent.clone_from(&other.parent);
    }
    if known.nickname.is_none() {
        known.nickname.clone_from(&other.nickname);
    }
    known.index = known.index.or(other.index);
}

// Admit a whole response or mark the link where it stopped. A partial response can
// leave edges pointing to nodes never admitted to this traversal.
pub(super) fn merge_piece(
    nodes: &mut HashMap<NodeKey, Node>,
    aliases: &mut Vec<Alias>,
    piece: Piece,
) -> Result<Vec<Frontier>, Gap> {
    let new_nodes: HashSet<_> = piece
        .nodes
        .iter()
        .map(|n| &n.id)
        .filter(|id| !nodes.contains_key(*id))
        .collect();
    let mut seen: HashSet<_> = aliases.iter().cloned().collect();
    let new_aliases: Vec<_> = piece
        .aliases
        .into_iter()
        .filter(|a| seen.insert(a.clone()))
        .collect();
    if nodes.len() + new_nodes.len() > MAX_NODES || aliases.len() + new_aliases.len() > MAX_NODES {
        return Err(Gap::Limit);
    }
    for node in piece.nodes {
        nodes
            .entry(node.id.clone())
            .and_modify(|known| merge_relation(known, &node))
            .or_insert(node);
    }
    aliases.extend(new_aliases);
    Ok(piece.frontiers)
}

impl Walk {
    fn record_gap(&mut self, frontier: Frontier) {
        if self.gaps.len() < MAX_NODES {
            self.gaps.push(frontier);
        } else {
            self.error = Some(Gap::Limit);
        }
    }

    #[cfg(feature = "gui")]
    pub fn new() -> Self {
        Self {
            pending: 1,
            queries: 1,
            ..Self::default()
        }
    }
}
impl Router {
    pub fn id(&mut self) -> u64 {
        self.next = self
            .next
            .checked_add(1)
            .expect("graph request IDs exhausted");
        self.next
    }
    pub fn grant(
        &mut self,
        owner: Peer,
        basis: &Query,
        target: Target,
        now: Instant,
    ) -> Result<String, Gap> {
        self.grants.retain(|_, g| g.expires > now);
        if self.grants.len() >= MAX_GRANTS {
            return Err(Gap::Limit);
        }
        let handle = format!("{:032x}", rand::random::<u128>());
        self.grants.insert(
            handle.clone(),
            Grant {
                owner,
                basis: basis.clone(),
                target,
                expires: now + GRANT_TTL,
            },
        );
        Ok(handle)
    }
    pub fn follow(
        &mut self,
        owner: Peer,
        route: &str,
        now: Instant,
    ) -> Result<(Query, Target), Gap> {
        let grant = self.grants.get(route).ok_or(Gap::Stale)?;
        if grant.owner != owner {
            return Err(Gap::Refused);
        }
        if grant.expires <= now {
            return Err(Gap::Stale);
        }
        let target = grant.target.clone();
        if self.peers.get(&target.peer) != Some(&target.instance) {
            return Err(Gap::Disconnected);
        }
        Ok((grant.basis.clone(), target))
    }
    pub fn send(
        &mut self,
        target: Target,
        depth: u8,
        destination: Destination,
        now: Instant,
    ) -> Result<(), Gap> {
        if depth > MAX_HOPS || self.calls.len() >= MAX_PENDING || self.outgoing.len() >= MAX_PENDING
        {
            return Err(Gap::Limit);
        }
        if self.peers.get(&target.peer) != Some(&target.instance) {
            return Err(Gap::Disconnected);
        }
        let id = self.id();
        self.calls.insert(
            id,
            Call {
                peer: target.peer,
                instance: target.instance.clone(),
                until: now + WAIT,
                destination,
            },
        );
        self.outgoing.push_back((
            target.peer,
            GraphHopMsg::GraphHopRequest {
                request_id: id,
                instance: target.instance,
                depth,
                query: target.query,
            },
        ));
        Ok(())
    }
    pub fn answer(&mut self, peer: Peer, id: u64, mut result: Result<Piece, Gap>) {
        let instance = tasty_ipc::instance::instance_id().to_owned();
        if self.outgoing.len() >= MAX_PENDING * 2 {
            return;
        }
        if result
            .as_ref()
            .is_ok_and(|p| p.nodes.len() + p.aliases.len() + p.frontiers.len() > MAX_NODES)
        {
            result = Err(Gap::Limit);
        }
        self.outgoing.push_back((
            peer,
            GraphHopMsg::GraphHopResult {
                request_id: id,
                instance,
                result,
            },
        ));
    }
    pub fn finish(
        &mut self,
        peer: Peer,
        id: u64,
        instance: &str,
        result: Result<Piece, Gap>,
        now: Instant,
    ) {
        if self
            .calls
            .get(&id)
            .is_none_or(|c| c.peer != peer || c.instance != instance)
        {
            return;
        }
        let call = self.calls.remove(&id).expect("matched call");
        match call.destination {
            Destination::Relay(owner, original, basis) => {
                let result = result.map(|mut p| {
                    for f in &mut p.frontiers {
                        if let Some(route) = f.route.take() {
                            let target = Target {
                                peer,
                                instance: instance.into(),
                                query: Query::Follow { route },
                            };
                            match self.grant(owner, &basis, target, now) {
                                Ok(proxy) => f.route = Some(proxy),
                                Err(gap) => f.gap = Some(gap),
                            }
                        }
                    }
                    p
                });
                self.answer(owner, original, result);
            }
            Destination::Root(root, depth, via) => {
                let Some(mut walk) = self.roots.remove(&root) else {
                    return;
                };
                walk.pending = walk.pending.saturating_sub(1);
                let result =
                    result.and_then(|piece| merge_piece(&mut walk.nodes, &mut walk.aliases, piece));
                if let Err(gap) = &result {
                    if let Some(mut f) = via {
                        f.gap = Some(*gap);
                        walk.record_gap(f);
                    } else {
                        walk.error = Some(*gap);
                    }
                }
                if let Ok(frontiers) = result {
                    for mut f in frontiers {
                        if let Some(route) = f.route.take() {
                            if !walk.visited.insert((f.at.clone(), f.upward)) {
                                continue;
                            }
                            let target = Target {
                                peer,
                                instance: instance.into(),
                                query: Query::Follow { route },
                            };
                            let sent = if walk.queries >= MAX_QUERIES {
                                Err(Gap::Limit)
                            } else {
                                self.send(
                                    target,
                                    depth + 1,
                                    Destination::Root(root, depth + 1, Some(f.clone())),
                                    now,
                                )
                            };
                            match sent {
                                Ok(()) => {
                                    walk.pending += 1;
                                    walk.queries += 1;
                                    continue;
                                }
                                Err(gap) => f.gap = Some(gap),
                            }
                        }
                        walk.record_gap(f);
                    }
                }
                walk.done = walk.pending == 0;
                self.roots.insert(root, walk);
            }
        }
    }
    pub fn expire(&mut self, now: Instant) {
        self.grants.retain(|_, g| g.expires > now);
        let dead: Vec<_> = self
            .calls
            .iter()
            .filter(|(_, c)| c.until <= now || self.peers.get(&c.peer) != Some(&c.instance))
            .map(|(id, c)| {
                (
                    *id,
                    c.peer,
                    c.instance.clone(),
                    if c.until <= now {
                        Gap::Timeout
                    } else {
                        Gap::Disconnected
                    },
                )
            })
            .collect();
        for (id, p, i, g) in dead {
            self.finish(p, id, &i, Err(g), now);
        }
    }
}
