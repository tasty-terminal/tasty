use super::*;
use crate::runtime::{
    child_graph::{self, NodeId},
    engine_access::EngineMut,
};
use tasty_ipc::graph_hop::{MAX_NODES, Node};

fn key(id: &NodeId) -> Option<NodeKey> {
    match id {
        NodeId::Local(s) => Some(NodeKey::Surface(local(*s))),
        NodeId::External(k) => Some(NodeKey::External {
            instance: tasty_ipc::instance::instance_id().into(),
            key: k.clone(),
        }),
        NodeId::RemoteFrontier { .. } => None,
    }
}
pub(super) fn piece(
    engine: &EngineMut<'_>,
    base: u32,
    full: bool,
    owner: Peer,
    basis: &Query,
    hub: &StreamHub,
) -> Result<Piece, Gap> {
    let live = engine.live_surface_ids();
    let relations = engine.runtime.child_terminals.relations();
    let graph = child_graph::visible(&relations, &live, NodeId::Local(base), full);
    if graph.nodes.len() > MAX_NODES {
        return Err(Gap::Limit);
    }
    let mut piece = Piece::default();
    let mut st = state();
    for n in graph.nodes {
        let Some(id) = key(&n.id) else {
            continue;
        };
        let sid = match n.id {
            NodeId::Local(s) => Some(s),
            _ => None,
        };
        if let (Some(child), Some(NodeId::RemoteFrontier { origin, .. })) = (sid, n.parent.as_ref())
        {
            let target = crate::remote::agent_children::graph_parent_holder(*origin, child)
                .and_then(|client| {
                    if engine.live.occupancy.holder(child) != Some(client) {
                        return Err(Gap::Disconnected);
                    }
                    let peer = holder(hub, client).ok_or(Gap::Disconnected)?;
                    let instance = st.router.peers.get(&peer).ok_or(Gap::Unsupported)?.clone();
                    Ok(Target {
                        peer,
                        instance,
                        query: Query::ParentOfRemote {
                            child,
                            full_tree: full,
                        },
                    })
                });
            piece.frontiers.push(frontier(
                &mut st,
                owner,
                basis,
                true,
                local(child),
                target,
                None,
            ));
        }
        #[cfg(feature = "gui")]
        if let Some(sid) = sid
            && let Some(mirrors::MirrorTarget {
                alias,
                target,
                profile,
            }) = st.mirrors.target(&st.router, sid, full)
        {
            if let Some(alias) = alias {
                piece.aliases.push(alias);
            }
            if !target.as_ref().is_ok_and(|t| t.peer == owner) {
                piece.frontiers.push(frontier(
                    &mut st,
                    owner,
                    basis,
                    false,
                    local(sid),
                    target,
                    profile,
                ));
            }
        }
        let observation = sid.map(|sid| engine.child_liveness_with_live(sid, &live));
        let entry = n.entry;
        piece.nodes.push(Node {
            id,
            parent: n.parent.as_ref().and_then(key),
            nickname: entry.as_ref().and_then(|e| e.nickname.clone()),
            role: entry.as_ref().and_then(|e| e.role.clone()),
            cwd: entry.and_then(|e| e.cwd),
            state: observation.as_ref().map(|v| v.state.as_str().to_owned()),
            evidence: observation.as_ref().map(|v| v.evidence.as_str().to_owned()),
            confidence: observation
                .as_ref()
                .map(|v| v.confidence.as_str().to_owned()),
            last_report_at: sid
                .and_then(|sid| engine.runtime.child_terminals.last_state_report_at(sid)),
        });
    }
    Ok(piece)
}
