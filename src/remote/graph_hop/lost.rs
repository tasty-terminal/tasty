//! Keep only the locally observed end of a relation when a disconnected mirror is removed.
use super::*;
use crate::core::child_parent::ParentKey;
use std::collections::HashSet;
use tasty_ipc::graph_hop::MAX_NODES;
use tasty_remote::client_session::AttachClientSession;

struct Lost {
    parent: u32,
    row: u32,
    remote_ws: u32,
    instance: Option<String>,
    profile: Option<String>,
    at: Instant,
}
#[derive(Default)]
pub(super) struct LostLinks(VecDeque<Lost>);

pub(crate) fn disconnected<'a>(
    session: &AttachClientSession,
    engines: impl Iterator<Item = crate::runtime::engine::engine_access::EngineRef<'a>>,
) {
    let ws = session.state.local_workspace;
    let mut parents = HashSet::new();
    for e in engines {
        if e.core.find_workspace_index_for_id(ws).is_none() {
            continue;
        }
        let relations = e.runtime.child_terminals.relations();
        for id in session.state.remote_to_local.values() {
            if let Some(ParentKey::Surface(p)) = relations.parent_of(*id) {
                parents.insert(*p);
            }
        }
    }
    let mut st = state();
    let instance = st.mirrors.instance(ws).map(str::to_owned);
    for parent in parents {
        if st.lost.0.len() >= MAX_NODES {
            st.lost.0.pop_front();
        }
        st.lost.0.push_back(Lost {
            parent,
            row: ws,
            remote_ws: session.state.remote_workspace,
            instance: instance.clone(),
            profile: session.state.profile.clone(),
            at: Instant::now(),
        });
    }
}
impl LostLinks {
    pub(super) fn reconnected(
        &mut self,
        row: u32,
        remote_ws: u32,
        profile: Option<&str>,
        instance: &str,
    ) {
        self.0.retain(|l| {
            !(l.row == row
                || (l.remote_ws == remote_ws
                    && (l.instance.as_deref() == Some(instance)
                        || profile.is_some() && profile == l.profile.as_deref())))
        });
    }
    pub(super) fn frontiers(&mut self, eligible: &HashSet<u32>) -> Vec<Frontier> {
        self.0
            .retain(|l| l.at.elapsed() < std::time::Duration::from_secs(600));
        self.0
            .iter()
            .filter(|l| eligible.contains(&l.parent))
            .map(|l| Frontier {
                at: local(l.parent),
                upward: false,
                gap: Some(Gap::Disconnected),
                route: None,
                profile: l.profile.clone(),
            })
            .collect()
    }
}

/// Local trees arrive parent first. Narrow views can expand below the base but never beside an ancestor.
pub(super) fn eligible<'a>(
    base: &serde_json::Value,
    rows: impl Iterator<Item = (&'a serde_json::Value, &'a serde_json::Value)>,
    full: bool,
) -> HashSet<u32> {
    let mut subtree = HashSet::new();
    for (id, parent) in rows {
        if let Some(sid) = id.as_u64().and_then(|n| u32::try_from(n).ok())
            && (full
                || id == base
                || parent == base
                || parent
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .is_some_and(|p| subtree.contains(&p)))
        {
            subtree.insert(sid);
        }
    }
    subtree
}
