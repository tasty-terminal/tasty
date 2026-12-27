//! Read-only graph queries over negotiated, live attach streams.
pub(crate) mod host_workflows;
#[cfg(feature = "gui")]
pub(crate) mod lost;
#[cfg(feature = "gui")]
pub(crate) mod mirrors;
#[cfg(feature = "gui")]
pub(crate) mod projection;
mod routing;
pub(crate) mod run_rows;
mod snapshot;
pub(crate) mod workflows;
pub(crate) mod world;
pub(crate) use routing::Peer;
#[cfg(feature = "gui")]
use routing::Walk;
use routing::{Destination, Router, Target};
use std::{
    collections::{HashMap, VecDeque},
    sync::{LazyLock, Mutex, MutexGuard},
    time::Instant,
};
use tasty_ipc::graph_hop::{Address, Frontier, Gap, GraphHopMsg, MAX_HOPS, NodeKey, Piece, Query};
use tasty_ipc::stream_hub::StreamHub;

#[derive(Default)]
struct State {
    router: Router,
    workflows: workflows::Workflows,
    requests: VecDeque<(Peer, u64, u8, Query)>,
    #[cfg(feature = "gui")]
    mirrors: mirrors::Mirrors,
    #[cfg(feature = "gui")]
    lost: lost::LostLinks,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
fn state() -> MutexGuard<'static, State> {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    tasty_utils::poison::recover_mutex(STATE.lock(), "attach graph queries", &REPORTED)
}

pub(crate) fn receive(peer: Peer, msg: GraphHopMsg) {
    let mut st = state();
    match msg {
        msg @ (GraphHopMsg::GraphWorkflowRequest { .. }
        | GraphHopMsg::GraphWorkflowResult { .. }) => workflows::receive(&mut st, peer, msg),
        GraphHopMsg::GraphHopHello { instance, version } => {
            if version != tasty_ipc::graph_hop::VERSION
                || instance.len() != 32
                || !instance.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return;
            }
            if st
                .router
                .peers
                .get(&peer)
                .is_some_and(|old| old != &instance)
            {
                return;
            }
            if st.router.peers.len() >= 256 && !st.router.peers.contains_key(&peer) {
                return;
            }
            #[cfg(feature = "gui")]
            if let Peer::Mirror(ws, _) = peer {
                let State { mirrors, lost, .. } = &mut *st;
                mirrors.connected(ws, &instance, lost);
            }
            let first = st.router.peers.insert(peer, instance).is_none();
            if first && matches!(peer, Peer::Holder(..)) {
                st.router.outgoing.push_back((peer, hello()));
            }
        }
        GraphHopMsg::GraphHopRequest {
            request_id,
            instance,
            depth,
            query,
        } => {
            if !st.router.peers.contains_key(&peer) {
                return;
            }
            if instance != tasty_ipc::instance::instance_id() {
                st.router.answer(peer, request_id, Err(Gap::Stale));
                return;
            }
            if depth > MAX_HOPS || st.requests.len() >= 128 {
                st.router.answer(peer, request_id, Err(Gap::Limit));
                return;
            }
            st.requests.push_back((peer, request_id, depth, query));
        }
        GraphHopMsg::GraphHopResult {
            request_id,
            instance,
            result,
        } => st
            .router
            .finish(peer, request_id, &instance, result, Instant::now()),
    }
}
fn hello() -> GraphHopMsg {
    GraphHopMsg::GraphHopHello {
        instance: tasty_ipc::instance::instance_id().to_owned(),
        version: tasty_ipc::graph_hop::VERSION,
    }
}
pub(crate) fn holder(hub: &StreamHub, id: u32) -> Option<Peer> {
    Some(Peer::Holder(id, hub.client_identity(id)?.0))
}
pub(crate) fn take_requests() -> Vec<(Peer, u64, u8, Query)> {
    state().requests.drain(..).collect()
}
pub(crate) fn take_output(hub: &StreamHub) -> Vec<(Peer, GraphHopMsg)> {
    let mut st = state();
    st.router.peers.retain(|p, _| match p {
        Peer::Holder(id, epoch) => holder(hub, *id) == Some(Peer::Holder(*id, *epoch)),
        Peer::Mirror(..) => true,
    });
    st.router.expire(Instant::now());
    st.router.outgoing.drain(..).collect()
}
pub(crate) fn send_holder(hub: &StreamHub, peer: Peer, msg: GraphHopMsg) {
    let Peer::Holder(id, epoch) = peer else {
        return;
    };
    let Some((live, binding)) = hub.client_identity(id) else {
        return;
    };
    if live != epoch {
        return;
    }
    let Ok(bytes) = encode(msg) else {
        return;
    };
    let frame = tasty_ipc::stream::StreamFrame::new(tasty_ipc::stream::StreamTag::Control, bytes);
    if !matches!(
        hub.push_bound(id, &binding, frame),
        tasty_ipc::stream_hub::PushResult::Sent
    ) {
        tracing::debug!(id, "graph hop holder disconnected");
    }
}
/// Answer a query without reading anything, after structure publication halted. Other messages need
/// no answer.
pub(crate) fn refuse(hub: &StreamHub, client: u32, msg: &GraphHopMsg) {
    let instance = || tasty_ipc::instance::instance_id().to_owned();
    let reply = match *msg {
        GraphHopMsg::GraphHopRequest { request_id, .. } => GraphHopMsg::GraphHopResult {
            request_id,
            instance: instance(),
            result: Err(Gap::Refused),
        },
        GraphHopMsg::GraphWorkflowRequest { request_id, .. } => GraphHopMsg::GraphWorkflowResult {
            request_id,
            instance: instance(),
            result: Err(Gap::Refused),
        },
        GraphHopMsg::GraphHopHello { .. }
        | GraphHopMsg::GraphHopResult { .. }
        | GraphHopMsg::GraphWorkflowResult { .. } => return,
    };
    if let Some(peer) = holder(hub, client) {
        send_holder(hub, peer, reply);
    }
}
pub(crate) fn encode(msg: GraphHopMsg) -> Result<Vec<u8>, Gap> {
    match msg.encode() {
        Ok(b) => Ok(b),
        Err(e) => match msg {
            GraphHopMsg::GraphWorkflowResult {
                request_id,
                instance,
                ..
            } => GraphHopMsg::GraphWorkflowResult {
                request_id,
                instance,
                result: Err(e),
            }
            .encode(),
            GraphHopMsg::GraphHopResult {
                request_id,
                instance,
                ..
            } => GraphHopMsg::GraphHopResult {
                request_id,
                instance,
                result: Err(e),
            }
            .encode(),
            _ => Err(e),
        },
    }
}
pub(crate) fn missing(peer: Peer, id: u64) {
    state().router.answer(peer, id, Err(Gap::Gone));
}
pub(crate) fn answer(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    peer: Peer,
    id: u64,
    query: &Query,
    depth: u8,
    hub: &StreamHub,
    world: &world::World,
) -> bool {
    let forwarded = if let Query::Follow { route } = query {
        let route = { state().router.follow(peer, route, Instant::now()) };
        match route {
            Ok(pair) => Some(pair),
            Err(gap) => {
                state().router.answer(peer, id, Err(gap));
                return true;
            }
        }
    } else {
        None
    };
    let basis = forwarded.as_ref().map_or(query, |(basis, _)| basis);
    let (base, full) = match (peer, basis) {
        (Peer::Holder(client, _), Query::Tree { surface, full_tree }) => {
            if !engine.live_surface_ids().contains(surface) {
                return false;
            }
            if holder(hub, client) != Some(peer)
                || engine.live.occupancy.holder(*surface) != Some(client)
            {
                state().router.answer(peer, id, Err(Gap::Refused));
                return true;
            }
            (*surface, *full_tree)
        }
        #[cfg(feature = "gui")]
        (Peer::Mirror(ws, _), Query::ParentOfRemote { child, full_tree }) => {
            let Some(sid) = mirrors::map_child(peer, ws, *child) else {
                state().router.answer(peer, id, Err(Gap::Stale));
                return true;
            };
            if !engine.live_surface_ids().contains(&sid) {
                return false;
            }
            (sid, *full_tree)
        }
        _ => {
            state().router.answer(peer, id, Err(Gap::Refused));
            return true;
        }
    };
    if let Some((basis, target)) = forwarded {
        let mut st = state();
        if let Err(gap) = st.router.send(
            target,
            depth,
            Destination::Relay(peer, id, basis),
            Instant::now(),
        ) {
            st.router.answer(peer, id, Err(gap));
        }
        return true;
    }
    let piece = snapshot::piece(world, base, full, peer, basis, hub);
    state().router.answer(peer, id, piece);
    true
}
fn local(sid: u32) -> Address {
    Address {
        instance: tasty_ipc::instance::instance_id().into(),
        surface: sid,
    }
}
fn frontier(
    st: &mut State,
    owner: Peer,
    basis: &Query,
    upward: bool,
    at: Address,
    target: Result<Target, Gap>,
    profile: Option<String>,
) -> Frontier {
    match target.and_then(|target| st.router.grant(owner, basis, target, Instant::now())) {
        Ok(route) => Frontier {
            upward,
            at,
            route: Some(route),
            gap: None,
            profile,
        },
        Err(gap) => Frontier {
            upward,
            at,
            route: None,
            gap: Some(gap),
            profile,
        },
    }
}

#[cfg(test)]
mod tests;
