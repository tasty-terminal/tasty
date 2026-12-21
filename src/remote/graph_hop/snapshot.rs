use super::*;
use crate::runtime::terminals::child_graph::{self, NodeId};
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
    world: &world::World,
    base: u32,
    full: bool,
    owner: Peer,
    basis: &Query,
    hub: &StreamHub,
) -> Result<Piece, Gap> {
    let graph = child_graph::visible(&world.relations, &world.live, NodeId::Local(base), full);
    if graph.nodes.len() > MAX_NODES {
        return Err(Gap::Limit);
    }
    let mut piece = Piece::default();
    let mut st = state();
    #[cfg(feature = "gui")]
    {
        let mut eligible = std::collections::HashSet::new();
        for n in &graph.nodes {
            if let NodeId::Local(id) = n.id
                && (full
                    || id == base
                    || matches!(n.parent, Some(NodeId::Local(p)) if eligible.contains(&p)))
            {
                eligible.insert(id);
            }
        }
        piece.frontiers.extend(st.lost.frontiers(&eligible));
    }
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
                    if world.holders.get(&child) != Some(&client) {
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
        let observation = sid.and_then(|sid| world.evidence.get(&sid).map(|v| v.0));
        let entry = n.entry;
        piece.nodes.push(Node {
            index: entry.as_ref().map(|e| e.index),
            id,
            parent: n.parent.as_ref().and_then(key),
            workspace: sid.and_then(|s| world.workspace_names_by_surface.get(&s).cloned()),
            nickname: entry.as_ref().and_then(|e| e.nickname.clone()),
            role: entry.as_ref().and_then(|e| e.role.clone()),
            cwd: entry.and_then(|e| e.cwd),
            state: observation.as_ref().map(|v| v.state.as_str().to_owned()),
            evidence: observation.as_ref().map(|v| v.evidence.as_str().to_owned()),
            confidence: observation
                .as_ref()
                .map(|v| v.confidence.as_str().to_owned()),
            last_report_at: sid.and_then(|sid| world.evidence.get(&sid)?.1),
        });
    }
    Ok(piece)
}
