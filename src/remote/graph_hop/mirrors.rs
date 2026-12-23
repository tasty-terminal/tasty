use super::*;
use std::time::Duration;
use tasty_ipc::graph_hop::{Alias, Node};
use tasty_remote::{
    client_session::{AttachClientSession, SessionState},
    connection::ConnectionEpoch,
};

struct Session {
    peer: Peer,
    epoch: ConnectionEpoch,
    capable: bool,
    /// 서버가 `graph_hop::WORKFLOW_CAPABILITY` 를 광고했다. 아니면 workflow 조회를 보내지 않고
    /// `Unsupported` 로 끝낸다(공용 VERSION 은 그대로라 일반 graph 요청은 계속 된다).
    workflow: bool,
    connected: bool,
    remote_ws: u32,
    row: Option<u32>,
    profile: Option<String>,
    instance: Option<String>,
    mapping: HashMap<u32, u32>,
}
#[derive(Default)]
pub(super) struct Mirrors {
    links: HashMap<u32, Session>,
    reads: HashMap<(Peer, u32, bool, bool), Cached>,
}
struct Cached {
    pending: Option<u64>,
    at: Instant,
    last: Result<Piece, Gap>,
}
pub(super) struct MirrorTarget {
    pub alias: Option<Alias>,
    pub target: Result<Target, Gap>,
    pub profile: Option<String>,
}
impl Mirrors {
    pub(super) fn instance(&self, ws: u32) -> Option<&str> {
        self.links.get(&ws)?.instance.as_deref()
    }
    pub(super) fn connected(&mut self, ws: u32, instance: &str, lost: &mut lost::LostLinks) {
        if let Some(link) = self.links.get_mut(&ws) {
            link.instance = Some(instance.to_owned());
            lost.reconnected(ws, link.remote_ws, link.profile.as_deref(), instance);
        }
    }
    /// workflow 조회 대상. 셋째 값은 그 연결이 workflow 조회를 받는지다.
    pub(super) fn workspace(&self, ws: u32) -> Option<(Peer, u32, bool, bool)> {
        let s = self.links.get(&ws)?;
        Some((s.peer, s.remote_ws, s.capable && s.workflow, s.connected))
    }
    /// 원격 호스트의 surface 를 보여 주는 로컬 surface. 같은 호스트의 mirror 가 여럿이면 모두 본다.
    pub(super) fn local_id(&self, ws: u32, remote: u32) -> Option<u32> {
        let host = self.links.get(&ws)?;
        self.links
            .values()
            .filter(|s| {
                s.peer == host.peer || (s.instance.is_some() && s.instance == host.instance)
            })
            .flat_map(|s| &s.mapping)
            .find_map(|(l, r)| (*r == remote).then_some(*l))
    }

    pub(super) fn target(
        &self,
        router: &Router,
        local_id: u32,
        full: bool,
    ) -> Option<MirrorTarget> {
        self.links.values().find_map(|s| {
            let remote = *s.mapping.get(&local_id)?;
            let target = target(
                router,
                s,
                Query::Tree {
                    surface: remote,
                    full_tree: full,
                },
            );
            let alias = target.as_ref().ok().map(|t| Alias {
                mirror: local(local_id),
                profile: s.profile.clone(),
                original: Address {
                    instance: t.instance.clone(),
                    surface: remote,
                },
            });
            Some(MirrorTarget {
                alias,
                target,
                profile: s.profile.clone(),
            })
        })
    }
}
fn target(router: &Router, session: &Session, query: Query) -> Result<Target, Gap> {
    if !session.connected || !session.epoch.is_active() {
        return Err(Gap::Disconnected);
    }
    if !session.capable {
        return Err(Gap::Unsupported);
    }
    Ok(Target {
        peer: session.peer,
        instance: router.peers.get(&session.peer).ok_or(Gap::Pending)?.clone(),
        query,
    })
}
pub(crate) fn sync(sessions: &[AttachClientSession]) {
    sync_in(&mut state(), sessions);
}
pub(super) fn sync_in(st: &mut State, sessions: &[AttachClientSession]) {
    let live: std::collections::HashSet<_> =
        sessions.iter().map(|s| s.state.local_workspace).collect();
    st.mirrors.links.retain(|ws, _| live.contains(ws));
    for s in sessions {
        let connected = s.state.phase == SessionState::Connected
            && s.state.stop_after_events.is_none()
            && s.transport.frame_tx.epoch().is_active();
        let ws = s.state.local_workspace;
        let epoch = s.transport.frame_tx.epoch();
        if !st
            .mirrors
            .links
            .get(&ws)
            .is_some_and(|l| l.epoch.same(&epoch))
        {
            let peer = Peer::Mirror(ws, st.router.id());
            st.mirrors.links.insert(
                ws,
                Session {
                    peer,
                    epoch,
                    profile: s.state.profile.clone(),
                    capable: s.transport.graph_hop,
                    workflow: s.transport.graph_hop_workflow,
                    connected,
                    remote_ws: s.state.remote_workspace,
                    row: s.state.saved_row,
                    instance: None,
                    mapping: HashMap::new(),
                },
            );
            if connected && s.transport.graph_hop {
                st.router.outgoing.push_back((peer, hello()));
            }
        }
        if let Some(link) = st.mirrors.links.get_mut(&ws) {
            let announce = connected && !link.connected && link.capable;
            link.connected = connected;
            let peer = link.peer;
            link.mapping
                .retain(|local, remote| s.state.remote_to_local.get(remote) == Some(local));
            for (remote, local) in &s.state.remote_to_local {
                link.mapping.insert(*local, *remote);
            }
            if announce {
                st.router.outgoing.push_back((peer, hello()));
            }
        }
    }
    let now = Instant::now();
    let State {
        mirrors, router, ..
    } = st;
    router.peers.retain(|p, _| match p {
        Peer::Mirror(ws, _) => mirrors
            .links
            .get(ws)
            .is_some_and(|s| s.peer == *p && s.connected),
        Peer::Holder(..) => true,
    });
    mirrors.reads.retain(|(peer, ..), cached| {
        let keep = router.peers.contains_key(peer)
            && now.duration_since(cached.at) < Duration::from_secs(30);
        if !keep && let Some(id) = cached.pending {
            router.roots.remove(&id);
        }
        keep
    });
}
pub(crate) fn peer_of(ws: u32, epoch: &ConnectionEpoch) -> Option<Peer> {
    state()
        .mirrors
        .links
        .get(&ws)
        .filter(|s| s.connected && s.epoch.same(epoch) && s.epoch.is_active())
        .map(|s| s.peer)
}
pub(super) fn map_child(peer: Peer, ws: u32, remote: u32) -> Option<u32> {
    let local = crate::remote::agent_children::client().local_of(ws, remote)?;
    state()
        .mirrors
        .links
        .get(&ws)
        .filter(|s| {
            s.connected
                && s.peer == peer
                && s.epoch.is_active()
                && s.mapping.get(&local) == Some(&remote)
        })
        .map(|_| local)
}
pub(crate) struct BaseIdentity {
    pub workspace: u32,
    pub surface: u32,
    pub row: Option<u32>,
    pub profile: Option<String>,
    pub instance: String,
}
pub(crate) fn identity(local_id: u32) -> Option<BaseIdentity> {
    let st = state();
    st.mirrors.links.values().find_map(|s| {
        Some(BaseIdentity {
            workspace: s.remote_ws,
            surface: *s.mapping.get(&local_id)?,
            row: s.row,
            profile: s.profile.clone(),
            instance: st.router.peers.get(&s.peer)?.clone(),
        })
    })
}
pub(super) type MirrorRead = (Address, Option<String>, Result<Piece, Gap>);
pub(crate) fn read(local_id: u32, full: bool) -> Option<MirrorRead> {
    let mut st = state();
    let MirrorTarget {
        alias,
        target,
        profile,
    } = st.mirrors.target(&st.router, local_id, full)?;
    let base = alias.map_or_else(|| local(local_id), |a| a.original);
    let t = match target {
        Ok(t) => t,
        Err(e) => return Some((base, profile, Err(e))),
    };
    Some((
        base.clone(),
        profile,
        read_target(&mut st, t, base.surface, full, false),
    ))
}
pub(crate) fn read_parent(
    child: u32,
    origin: u64,
    holder: Option<u32>,
    full: bool,
) -> Result<Piece, Gap> {
    let client = crate::remote::agent_children::graph_parent_holder(origin, child)?;
    if Some(client) != holder {
        return Err(Gap::Disconnected);
    }
    let mut st = state();
    let (&peer, instance) = st
        .router
        .peers
        .iter()
        .find(|(p, _)| matches!(p,Peer::Holder(c,_) if *c==client))
        .ok_or(Gap::Unsupported)?;
    let target = Target {
        peer,
        instance: instance.clone(),
        query: Query::ParentOfRemote {
            child,
            full_tree: full,
        },
    };
    read_target(&mut st, target, child, full, true)
}
fn read_target(
    st: &mut State,
    target: Target,
    surface: u32,
    full: bool,
    up: bool,
) -> Result<Piece, Gap> {
    let now = Instant::now();
    let key = (target.peer, surface, full, up);
    if st.mirrors.reads.len() >= 128 && !st.mirrors.reads.contains_key(&key) {
        return Err(Gap::Limit);
    }
    let cached = st.mirrors.reads.entry(key).or_insert(Cached {
        pending: None,
        at: now,
        last: Err(Gap::Pending),
    });
    if let Some(root) = cached.pending {
        if st.router.roots.get(&root).is_some_and(|r| r.done) {
            let walk = st.router.roots.remove(&root).expect("completed walk");
            cached.pending = None;
            cached.last = if let Some(err) = walk.error {
                Err(err)
            } else {
                Ok(Piece {
                    nodes: walk.nodes.into_values().collect(),
                    aliases: walk.aliases,
                    frontiers: walk.gaps,
                })
            };
            cached.at = now;
        }
    } else if cached.last == Err(Gap::Pending)
        || now.duration_since(cached.at) >= Duration::from_millis(500)
    {
        let root = st.router.id();
        st.router
            .send(target, 1, Destination::Root(root, 1, None), now)?;
        st.router.roots.insert(root, Walk::new());
        cached.pending = Some(root);
        cached.at = now;
    }
    cached.last.clone()
}
/// Merge mirror aliases before deduplicating nodes. A local parent survives when the origin has none.
pub(crate) fn canonical_nodes(piece: Piece) -> Vec<Node> {
    let aliases: HashMap<_, _> = piece
        .aliases
        .into_iter()
        .map(|a| (a.mirror, a.original))
        .collect();
    let resolve = |mut key: NodeKey| {
        for _ in 0..MAX_HOPS {
            let NodeKey::Surface(ref at) = key else {
                break;
            };
            let Some(next) = aliases.get(at) else {
                break;
            };
            if next == at {
                break;
            }
            key = NodeKey::Surface(next.clone());
        }
        key
    };
    let mut nodes = std::collections::BTreeMap::new();
    let mut input = piece.nodes;
    input.sort_by_key(|n| matches!(&n.id, NodeKey::Surface(a) if aliases.contains_key(a)));
    for mut n in input {
        n.id = resolve(n.id);
        n.parent = n.parent.map(&resolve).filter(|p| p != &n.id);
        let key = match &n.id {
            NodeKey::Surface(a) => format!("s:{}:{}", a.instance, a.surface),
            NodeKey::External { instance, key } => format!("e:{instance}:{key}"),
        };
        nodes
            .entry(key)
            .and_modify(|old| super::routing::merge_relation(old, &n))
            .or_insert(n);
    }
    nodes.into_values().collect()
}
