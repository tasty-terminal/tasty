//! Workspace workflow reads are scoped to the holder at admission and again at delivery.
use super::*;
use crate::runtime::engine_access::EngineMut;
use std::time::Duration;
use tasty_ipc::graph_hop::WorkspaceWorkflow;
use tasty_memory::writer::{MemoryAccess, MemoryRequest, MemoryTicket};

#[derive(Default)]
pub(super) struct Workflows {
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
    result: Option<Result<WorkspaceWorkflow, Gap>>,
}
pub(super) fn receive(st: &mut State, peer: Peer, msg: GraphHopMsg) {
    match msg {
        GraphHopMsg::GraphWorkflowRequest {
            request_id,
            instance,
            workspace,
        } if matches!(peer, Peer::Holder(..))
            && st.router.peers.contains_key(&peer)
            && st.workflows.incoming.len() < 32
            && st.workflows.jobs.len() < 32
            && instance == tasty_ipc::instance::instance_id() =>
        {
            st.workflows
                .incoming
                .push_back((peer, request_id, workspace));
        }
        #[cfg(feature = "gui")]
        GraphHopMsg::GraphWorkflowResult {
            request_id,
            instance,
            result,
        } => {
            if st.router.peers.get(&peer) != Some(&instance) {
                return;
            }
            if let Some((_, r)) = st
                .workflows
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
    st.workflows.incoming.drain(..).collect()
}
pub(crate) fn fail(peer: Peer, id: u64, reason: Gap) {
    let mut st = state();
    st.workflows.jobs.remove(&(peer, id));
    reply(&mut st, peer, id, Err(reason));
}
fn reply(st: &mut State, peer: Peer, id: u64, result: Result<WorkspaceWorkflow, Gap>) {
    if st.router.outgoing.len() < 256 {
        st.router.outgoing.push_back((
            peer,
            GraphHopMsg::GraphWorkflowResult {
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
        .workflows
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
        st.workflows.jobs.remove(&key);
        reply(&mut st, peer, id, Err(Gap::Refused));
        return true;
    }
    if !st.workflows.jobs.contains_key(&key) {
        if st.workflows.jobs.len() >= 32 {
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
                    tracing::warn!(workspace, "graph workflow read failed: {e}");
                    return Ok(Err(Gap::Gone));
                }
            };
            let data = super::workflow_projection::tasks(&tasks);
            Ok(data)
        });
        match memory.submit(request) {
            Ok(ticket) => {
                st.workflows
                    .jobs
                    .insert(key, (Instant::now(), workspace, ticket));
            }
            Err(_) => {
                reply(&mut st, peer, id, Err(Gap::Limit));
                return true;
            }
        }
    }
    let (start, _, ticket) = st.workflows.jobs.get_mut(&key).expect("admitted read");
    let result = if start.elapsed() > Duration::from_secs(5) {
        Err(Gap::Timeout)
    } else if let Some(done) = ticket.try_take() {
        tasty_memory::writer::settle(done)
            .map_err(|_| Gap::Gone)
            .and_then(|out| {
                out.into_value::<Result<serde_json::Value, Gap>>()
                    .ok_or(Gap::Malformed)?
            })
            .map(|tasks| WorkspaceWorkflow {
                workspace,
                tasks,
                runner: engine.task_scope.runner_liveness(workspace),
            })
    } else {
        st.workflows.incoming.push_back((peer, id, workspace));
        return true;
    };
    st.workflows.jobs.remove(&key);
    reply(&mut st, peer, id, result);
    true
}
#[cfg(feature = "gui")]
pub(crate) fn workspace(
    local_ws: u32,
) -> Option<Result<crate::runtime::workflow_query::WorkspaceSnapshot, Gap>> {
    workspace_in(&mut state(), local_ws)
}
#[cfg(feature = "gui")]
fn workspace_in(
    st: &mut State,
    local_ws: u32,
) -> Option<Result<crate::runtime::workflow_query::WorkspaceSnapshot, Gap>> {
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
    let State {
        workflows, mirrors, ..
    } = &mut *st;
    if let Some(read) = workflows.client.get_mut(&key) {
        if read.result.is_none() && read.at.elapsed() < Duration::from_secs(5) {
            return Some(Err(Gap::Pending));
        }
        if read.result.is_none() {
            st.workflows.client.remove(&key);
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
                let workflows = tasty_agent::group_tasks_into_workflows(&tasks);
                Ok(crate::runtime::workflow_query::WorkspaceSnapshot {
                    id: local_ws,
                    tasks,
                    workflows,
                    runs: Vec::new(),
                    budget_waits: Vec::new(),
                    runner: data.runner,
                })
            }));
        }
    }
    let active: std::collections::HashSet<_> = st.router.peers.keys().copied().collect();
    st.workflows.client.retain(|(p, _), _| active.contains(p));
    if st.workflows.client.len() >= 64 && !st.workflows.client.contains_key(&key) {
        return Some(Err(Gap::Limit));
    }
    let id = st.router.id();
    st.workflows.client.insert(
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
        GraphHopMsg::GraphWorkflowRequest {
            request_id: id,
            instance,
            workspace: ws,
        },
    ));
    Some(Err(Gap::Pending))
}

/// 혼합 버전에서 mirror 가 보는 workflow 조회 결과. 공용 graph-hop VERSION 은 그대로다.
#[cfg(all(test, feature = "gui"))]
mod mixed_version_tests {
    use super::*;
    use std::collections::HashMap;

    const INSTANCE: &str = "0123456789abcdef0123456789abcdef";

    /// graph-hop 을 광고한 holder 에 붙은 mirror 하나. `workflow` 는 holder 가 workflow
    /// capability 도 광고했는지다. hello 교환을 마친 것처럼 peer 를 등록한다.
    fn mirror(st: &mut State, ws: u32, workflow: bool) -> Peer {
        let (mut session, _frames) =
            crate::app::attach_client::tests::test_session_with_frames(ws, HashMap::new());
        session.transport.graph_hop = true;
        session.transport.graph_hop_workflow = workflow;
        super::super::mirrors::sync_in(st, std::slice::from_ref(&session));
        let (peer, ..) = st.mirrors.workspace(ws).expect("linked");
        st.router.peers.insert(peer, INSTANCE.into());
        st.router.outgoing.clear();
        peer
    }

    fn sent_workflow_requests(st: &State) -> usize {
        st.router
            .outgoing
            .iter()
            .filter(|(_, m)| matches!(m, GraphHopMsg::GraphWorkflowRequest { .. }))
            .count()
    }

    /// 새 mirror → 옛 holder: 옛 holder 는 workflow capability 를 광고하지 않으므로 mirror 는
    /// 요청을 보내지 않고 바로 `Unsupported` 를 보인다(`Pending`·`Timeout` 에 머물지 않는다).
    /// 연결과 peer 는 그대로라 일반 graph 요청은 계속 된다.
    #[test]
    fn a_new_mirror_reports_unsupported_for_a_holder_without_the_workflow_capability() {
        let mut st = State::default();
        let peer = mirror(&mut st, 41, false);
        for _ in 0..2 {
            assert!(matches!(
                workspace_in(&mut st, 41),
                Some(Err(Gap::Unsupported))
            ));
        }
        assert_eq!(sent_workflow_requests(&st), 0);
        assert!(
            st.router.peers.contains_key(&peer),
            "the graph-hop peer stays"
        );
    }

    /// 새 mirror → 새 holder: 요청을 한 번 보내고 답을 기다린다. holder 가 답하지 않으면
    /// (옛 mirror 가 새 holder 에 옛 이름으로 보낸 요청이 버려진 경우와 같다) 5초 뒤 `Timeout` 이다.
    #[test]
    fn a_workflow_read_waits_for_its_answer_and_times_out_without_one() {
        let mut st = State::default();
        let peer = mirror(&mut st, 42, true);
        assert!(matches!(workspace_in(&mut st, 42), Some(Err(Gap::Pending))));
        assert_eq!(sent_workflow_requests(&st), 1);
        assert!(matches!(workspace_in(&mut st, 42), Some(Err(Gap::Pending))));
        assert_eq!(sent_workflow_requests(&st), 1, "one request per read");
        let past = Instant::now()
            .checked_sub(Duration::from_secs(6))
            .expect("monotonic clock is past six seconds");
        for read in st.workflows.client.values_mut() {
            read.at = past;
        }
        assert!(matches!(workspace_in(&mut st, 42), Some(Err(Gap::Timeout))));
        assert!(
            st.router.peers.contains_key(&peer),
            "the graph-hop peer stays"
        );
    }
}
