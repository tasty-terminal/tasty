//! Workspace workflow reads are scoped to the holder at admission and again at delivery.
use super::*;
use crate::runtime::engine::engine_access::EngineMut;
use std::sync::Arc;
use std::time::Duration;
use tasty_ipc::graph_hop::WorkspaceWorkflow;
use tasty_memory::writer::{MemoryAccess, MemoryRequest, MemoryTicket};
use tasty_task_runtime::budget::BudgetRuntime;

/// The tasks and budget waits read together on the memory writer.
type Cards = (serde_json::Value, serde_json::Value);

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
    budget: &Arc<BudgetRuntime>,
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
    poll_in(
        &mut state(),
        engine,
        memory,
        budget,
        hub,
        client,
        (peer, id, workspace),
    )
}
/// [`poll`] past its checks that need no lock. `client` is the holder connection of the peer.
fn poll_in(
    st: &mut State,
    engine: &EngineMut<'_>,
    memory: &MemoryAccess,
    budget: &Arc<BudgetRuntime>,
    hub: &StreamHub,
    client: u32,
    (peer, id, workspace): (Peer, u64, u32),
) -> bool {
    let key = (peer, id);
    if st
        .workflows
        .jobs
        .get(&key)
        .is_some_and(|(_, ws, _)| *ws != workspace)
    {
        reply(st, peer, id, Err(Gap::Refused));
        return true;
    }
    if holder(hub, client) != Some(peer)
        || engine.live.occupancy.workspace_holder(workspace) != Some(client)
    {
        st.workflows.jobs.remove(&key);
        reply(st, peer, id, Err(Gap::Refused));
        return true;
    }
    if !st.workflows.jobs.contains_key(&key) {
        if st.workflows.jobs.len() >= 32 {
            reply(st, peer, id, Err(Gap::Limit));
            return true;
        }
        let sequence = engine.task_scope.agent_seq().clone();
        let budget = budget.clone();
        let now_ms = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
            .map_or(0, |d| d.as_millis() as u64);
        let request = MemoryRequest::unit(0, move |mem| {
            let tasks =
                match tasty_agent::TaskStore::new(&mut *mem, tasty_memory::HOST_OWNER, &sequence)
                    .list(workspace)
                {
                    Ok(tasks) => tasks,
                    Err(e) => {
                        tracing::warn!(workspace, "graph workflow read failed: {e}");
                        return Ok(Err(Gap::Gone));
                    }
                };
            let waits = budget
                .ledger_view(&mut *mem, now_ms)
                .map_or_else(Vec::new, |view| {
                    tasty_agent::budget::task_waits(&view, workspace)
                });
            let cards = super::workflow_projection::tasks(&tasks).map(|tasks| {
                let waits = super::workflow_projection::budget_waits(&tasks, &waits);
                (tasks, waits)
            });
            Ok(cards)
        });
        match memory.submit(request) {
            Ok(ticket) => {
                st.workflows
                    .jobs
                    .insert(key, (Instant::now(), workspace, ticket));
            }
            Err(_) => {
                reply(st, peer, id, Err(Gap::Limit));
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
                out.into_value::<Result<Cards, Gap>>()
                    .ok_or(Gap::Malformed)?
            })
            .map(|(tasks, budget_waits)| WorkspaceWorkflow {
                workspace,
                tasks,
                budget_waits,
                runner: engine.task_scope.runner_liveness(workspace),
            })
    } else {
        st.workflows.incoming.push_back((peer, id, workspace));
        return true;
    };
    st.workflows.jobs.remove(&key);
    reply(st, peer, id, result);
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
                    budget_waits: super::workflow_projection::read_budget_waits(&data.budget_waits),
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
            crate::app::attach::attach_client::tests::test_session_with_frames(ws, HashMap::new());
        session.transport.graph_hop = true;
        session.transport.graph_hop_workflow = workflow;
        super::super::mirrors::sync_in(st, std::slice::from_ref(&session));
        let (peer, ..) = st.mirrors.workspace(ws).expect("linked");
        st.router.peers.insert(peer, INSTANCE.into());
        st.router.outgoing.clear();
        peer
    }

    /// holder 가 실은 예산 대기가 mirror 의 스냅샷에 그대로 온다. 필드가 없는 옛 holder 의 답도 읽힌다.
    #[test]
    fn a_remote_snapshot_carries_the_budget_waits_of_the_holder() {
        use tasty_agent::budget::{HeldFor, TaskWait, TaskWaitWhy};
        let wait = TaskWait {
            task_id: "held".into(),
            whys: vec![TaskWaitWhy::MemoryPressure, TaskWaitWhy::ProtectedFor],
            held_for: Some(HeldFor::Request("r9".into())),
        };
        for (ws, sent, expected) in [
            (
                43,
                serde_json::to_value([&wait]).unwrap(),
                vec![wait.clone()],
            ),
            (44, serde_json::Value::Null, Vec::new()),
        ] {
            let mut st = State::default();
            let peer = mirror(&mut st, ws, true);
            assert!(matches!(workspace_in(&mut st, ws), Some(Err(Gap::Pending))));
            let Some((_, GraphHopMsg::GraphWorkflowRequest { request_id, .. })) =
                st.router.outgoing.pop_back()
            else {
                panic!("workflow request");
            };
            let remote = st.mirrors.workspace(ws).unwrap().1;
            receive(
                &mut st,
                peer,
                GraphHopMsg::GraphWorkflowResult {
                    request_id,
                    instance: INSTANCE.into(),
                    result: Ok(WorkspaceWorkflow {
                        workspace: remote,
                        tasks: serde_json::json!([]),
                        runner: (true, false),
                        budget_waits: sent,
                    }),
                },
            );
            let Some(Ok(snapshot)) = workspace_in(&mut st, ws) else {
                panic!("remote snapshot");
            };
            assert_eq!(snapshot.budget_waits, expected);
        }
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

/// holder 가 장부를 읽어 답에 싣는 경로. 화면이 없는 실행도 holder 가 된다.
#[cfg(test)]
mod holder_tests {
    use super::*;
    use std::sync::Mutex;
    use tasty_agent::budget::{
        Amount, Budget, Context, GateDecision, LedgerStore, PressureReading, SystemProbe, TaskWait,
        TaskWaitWhy, runner_request,
    };
    use tasty_agent::task::TaskCreateOpts;
    use tasty_agent::{OnFailure, TaskCommand, TaskStore};
    use tasty_memory::{HOST_OWNER, MemoryStorage};
    use tasty_task_runtime::budget::MemoryProbe;

    const LOW: PressureReading = PressureReading::Measured {
        available_mib: 1024,
        total_mib: 64 * 1024,
    };
    struct LowMemory;
    impl MemoryProbe for LowMemory {
        fn read(&self) -> PressureReading {
            LOW
        }
    }

    /// 앞 task 가 CPU 를 다 쓰고 시스템 메모리도 모자란다. holder 의 답에 뒤 task 와 두 이유가 실린다.
    #[test]
    fn the_holder_answers_with_the_waits_of_its_ledger() {
        let budget = Budget {
            cpu_millis: Some(2000),
            memory_mib: None,
        };
        let storage: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(tasty_memory::testing::InMemoryStorage::new()));
        let (_, mut session) = crate::state::tests::test_state_with_memory(storage.clone());
        let engine = session.borrow_mut();
        let ws = engine.workspace_at(0).expect("workspace").id;
        let now_ms = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
            .map_or(0, |d| d.as_millis() as u64);
        let held = {
            let mut mem = storage.lock().unwrap();
            let seq = std::sync::atomic::AtomicU64::new(0);
            let mut create = |name: &str| {
                TaskStore::new(&mut *mem, HOST_OWNER, &seq)
                    .create(TaskCreateOpts {
                        workspace_id: ws,
                        name: name.into(),
                        command: TaskCommand::Run {
                            command: vec!["true".into()],
                            workspace_id: ws,
                            cwd: None,
                        },
                        depends_on: Vec::new(),
                        on_failure: OnFailure::Abort,
                        metadata: serde_json::Value::Null,
                        now_ms,
                        created_by_surface: None,
                    })
                    .unwrap()
                    .id
            };
            let (first, held) = (create("first"), create("held"));
            let mut request = |id: &str, pressure| {
                let ctx = Context {
                    budget,
                    now_ms,
                    pressure,
                    probe: &SystemProbe,
                };
                let amount = Amount {
                    cpu_millis: 2000,
                    memory_mib: 0,
                };
                LedgerStore::new(&mut *mem, HOST_OWNER)
                    .transact(|ledger| runner_request(ledger, ws, id, amount, &ctx))
                    .unwrap()
            };
            assert_eq!(
                request(&first, PressureReading::Unmeasured),
                GateDecision::Granted
            );
            assert!(matches!(request(&held, LOW), GateDecision::Waiting(_)));
            held
        };
        let runtime = Arc::new(BudgetRuntime::default());
        runtime.set_budget(budget);
        runtime.set_probe(Arc::new(LowMemory));
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let _sink = hub.register(client);
        engine
            .live
            .occupancy
            .acquire_workspace(ws, &[], &[], client)
            .expect("workspace lock");
        let peer = holder(&hub, client).expect("holder");

        let mut st = State::default();
        st.router.peers.insert(peer, "mirror".into());
        receive(
            &mut st,
            peer,
            GraphHopMsg::GraphWorkflowRequest {
                request_id: 5,
                instance: tasty_ipc::instance::instance_id().into(),
                workspace: ws,
            },
        );
        let request = st.workflows.incoming.pop_front().expect("admitted request");
        let memory = MemoryAccess::inline(storage);
        assert!(poll_in(
            &mut st, &engine, &memory, &runtime, &hub, client, request
        ));
        let Some((
            to,
            GraphHopMsg::GraphWorkflowResult {
                request_id: 5,
                result: Ok(answer),
                ..
            },
        )) = st.router.outgoing.pop_back()
        else {
            panic!("workflow answer");
        };
        assert_eq!(to, peer);
        assert_eq!(answer.tasks.as_array().map(Vec::len), Some(2));
        let waits: Vec<TaskWait> =
            serde_json::from_value(answer.budget_waits).expect("budget waits in the answer");
        assert_eq!(
            waits,
            [TaskWait {
                task_id: held,
                whys: vec![TaskWaitWhy::MemoryPressure, TaskWaitWhy::InsufficientCpu],
                held_for: None,
            }]
        );
    }
}
