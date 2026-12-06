//! Workspace DAG reads are scoped to the holder at admission and again at delivery.
use super::*;
use crate::runtime::engine_access::EngineMut;
use std::time::Duration;
use tasty_ipc::graph_hop::WorkspaceDag;
use tasty_memory::writer::{MemoryAccess, MemoryRequest, MemoryTicket};

#[derive(Default)]
pub(super) struct Dags {
    incoming: VecDeque<(Peer, u64, u32)>,
    jobs: HashMap<(Peer, u64), (Instant, u32, MemoryTicket)>,
    #[cfg(feature = "gui")]
    client: HashMap<(Peer, u32), Read>,
}
#[cfg(feature = "gui")]
struct Read {
    id: u64,
    at: Instant,
    delivered: bool,
    result: Option<Result<WorkspaceDag, Gap>>,
}
pub(super) fn receive(st: &mut State, peer: Peer, msg: GraphHopMsg) {
    match msg {
        GraphHopMsg::GraphDagRequest {
            request_id,
            instance,
            workspace,
        } => {
            if matches!(peer, Peer::Holder(..))
                && st.router.peers.contains_key(&peer)
                && st.dags.incoming.len() < 32
                && st.dags.jobs.len() < 32
                && instance == tasty_ipc::instance::instance_id()
            {
                st.dags.incoming.push_back((peer, request_id, workspace));
            }
        }
        #[cfg(feature = "gui")]
        GraphHopMsg::GraphDagResult {
            request_id,
            instance,
            result,
        } => {
            if st.router.peers.get(&peer) != Some(&instance) {
                return;
            }
            if let Some((_, r)) = st
                .dags
                .client
                .iter_mut()
                .find(|((p, _), r)| *p == peer && r.id == request_id)
            {
                r.at = Instant::now();
                r.delivered = false;
                r.result = Some(result);
            }
        }
        _ => {}
    }
}
pub(crate) fn requests() -> Vec<(Peer, u64, u32)> {
    let mut st = state();
    st.dags.incoming.drain(..).collect()
}
pub(crate) fn fail(peer: Peer, id: u64, reason: Gap) {
    let mut st = state();
    st.dags.jobs.remove(&(peer, id));
    reply(&mut st, peer, id, Err(reason));
}
fn reply(st: &mut State, peer: Peer, id: u64, result: Result<WorkspaceDag, Gap>) {
    if st.router.outgoing.len() < 256 {
        st.router.outgoing.push_back((
            peer,
            GraphHopMsg::GraphDagResult {
                request_id: id,
                instance: tasty_ipc::instance::instance_id().into(),
                result,
            },
        ));
    }
}
pub(crate) fn poll(
    engine: &EngineMut<'_>,
    memory: &MemoryAccess,
    hub: &StreamHub,
    peer: Peer,
    id: u64,
    workspace: u32,
) -> bool {
    let Peer::Holder(client, _) = peer else {
        return false;
    };
    if engine.find_workspace_index_for_id(workspace).is_none() {
        return false;
    }
    let mut st = state();
    let key = (peer, id);
    if st
        .dags
        .jobs
        .get(&key)
        .is_some_and(|(_, ws, _)| *ws != workspace)
    {
        reply(&mut st, peer, id, Err(Gap::Refused));
        return true;
    }
    if holder(hub, client) != Some(peer)
        || engine.live.occupancy.workspace_holder(workspace) != Some(client)
    {
        st.dags.jobs.remove(&key);
        reply(&mut st, peer, id, Err(Gap::Refused));
        return true;
    }
    if !st.dags.jobs.contains_key(&key) {
        if st.dags.jobs.len() >= 32 {
            reply(&mut st, peer, id, Err(Gap::Limit));
            return true;
        }
        let sequence = engine.task_scope.agent_seq().clone();
        let request = MemoryRequest::unit(0, move |mem| {
            let tasks = match tasty_agent::TaskStore::new(mem, tasty_memory::HOST_OWNER, &sequence)
                .list(workspace)
            {
                Ok(tasks) => tasks,
                Err(e) => {
                    tracing::warn!(workspace, "graph DAG read failed: {e}");
                    return Ok(Err(Gap::Gone));
                }
            };
            let data = super::dag_projection::tasks(&tasks);
            Ok(data)
        });
        match memory.submit(request) {
            Ok(ticket) => {
                st.dags
                    .jobs
                    .insert(key, (Instant::now(), workspace, ticket));
            }
            Err(_) => {
                reply(&mut st, peer, id, Err(Gap::Limit));
                return true;
            }
        }
    }
    let (start, _, ticket) = st.dags.jobs.get_mut(&key).expect("admitted read");
    let result = if start.elapsed() > Duration::from_secs(5) {
        Err(Gap::Timeout)
    } else if let Some(done) = ticket.try_take() {
        tasty_memory::writer::settle(done)
            .map_err(|_| Gap::Gone)
            .and_then(|out| {
                out.into_value::<Result<serde_json::Value, Gap>>()
                    .ok_or(Gap::Malformed)?
            })
            .map(|tasks| WorkspaceDag {
                workspace,
                tasks,
                runner: engine.task_scope.runner_liveness(workspace),
            })
    } else {
        st.dags.incoming.push_back((peer, id, workspace));
        return true;
    };
    st.dags.jobs.remove(&key);
    reply(&mut st, peer, id, result);
    true
}
#[cfg(feature = "gui")]
pub(crate) fn workspace(
    local_ws: u32,
) -> Option<Result<crate::runtime::dag_query::WorkspaceSnapshot, Gap>> {
    let mut st = state();
    let (peer, ws, capable, connected) = st.mirrors.workspace(local_ws)?;
    if !connected {
        return Some(Err(Gap::Disconnected));
    }
    if !capable {
        return Some(Err(Gap::Unsupported));
    }
    let Some(instance) = st.router.peers.get(&peer).cloned() else {
        return Some(Err(Gap::Pending));
    };
    let key = (peer, ws);
    let now = Instant::now();
    let State { dags, mirrors, .. } = &mut *st;
    if let Some(read) = dags.client.get_mut(&key) {
        if read.result.is_none() && read.at.elapsed() < Duration::from_secs(5) {
            return Some(Err(Gap::Pending));
        }
        if read.result.is_none() {
            st.dags.client.remove(&key);
            return Some(Err(Gap::Timeout));
        }
        if (!read.delivered || read.at.elapsed() < Duration::from_millis(500))
            && let Some(res) = &read.result
        {
            read.delivered = true;
            return Some(res.as_ref().map_err(|g| *g).and_then(|data| {
                if data.workspace != ws {
                    return Err(Gap::Refused);
                }
                let mut tasks: Vec<tasty_agent::Task> =
                    serde_json::from_value(data.tasks.clone()).map_err(|_| Gap::Malformed)?;
                for task in &mut tasks {
                    task.workspace_id = local_ws;
                    task.created_by_surface = task
                        .created_by_surface
                        .and_then(|sid| mirrors.local_id(local_ws, sid));
                    if let Some(attempt) = &mut task.attempt
                        && let Some(mut agent) = attempt.agent.take()
                        && let Some(local) = mirrors.local_id(local_ws, agent.surface_id)
                    {
                        agent.surface_id = local;
                        attempt.agent = Some(agent);
                    }
                }
                let dags = tasty_agent::group_tasks_into_dags(&tasks);
                Ok(crate::runtime::dag_query::WorkspaceSnapshot {
                    id: local_ws,
                    tasks,
                    dags,
                    runner: data.runner,
                })
            }));
        }
    }
    let active: std::collections::HashSet<_> = st.router.peers.keys().copied().collect();
    st.dags.client.retain(|(p, _), _| active.contains(p));
    if st.dags.client.len() >= 64 && !st.dags.client.contains_key(&key) {
        return Some(Err(Gap::Limit));
    }
    let id = st.router.id();
    st.dags.client.insert(
        key,
        Read {
            id,
            at: now,
            delivered: false,
            result: None,
        },
    );
    st.router.outgoing.push_back((
        peer,
        GraphHopMsg::GraphDagRequest {
            request_id: id,
            instance,
            workspace: ws,
        },
    ));
    Some(Err(Gap::Pending))
}
