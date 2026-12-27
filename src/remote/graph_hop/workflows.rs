//! Workflow reads of the holder's host. The holder must hold the workspace it names, at admission and
//! again at delivery.
use super::host_workflows::HostWorkflows;
use super::*;
use crate::runtime::engine::engine_access::EngineMut;
use std::sync::mpsc;
use std::time::Duration;
use tasty_ipc::graph_hop::{RemoteWorkflows, WorkflowScope};
use tasty_ipc::server::IpcWaker;
use tasty_memory::MemoryStorage;
use tasty_memory::writer::{MemoryAccess, MemoryRequest, MemoryTicket};
use tasty_task_runtime::run_card::CardReader;

/// How long a read of the host may take before its request is answered with [`Gap::Timeout`].
const READ_LIMIT: Duration = Duration::from_secs(5);
/// How long the mirror keeps an answer nobody asks for again. Each run a viewer opens is a read of its own.
#[cfg(feature = "gui")]
const UNUSED_LIMIT: Duration = Duration::from_secs(10);
type Answer = Result<HostWorkflows, Gap>;
/// One admitted request: who asked, its id, the workspace it names and what it reads.
pub(crate) type Request = (Peer, u64, u32, Option<WorkflowScope>);

#[derive(Default)]
pub(super) struct Workflows {
    incoming: VecDeque<Request>,
    jobs: HashMap<(Peer, u64), (Instant, u32, mpsc::Receiver<Answer>)>,
    #[cfg(feature = "gui")]
    client: HashMap<(Peer, u32, WorkflowScope), Read>,
}
#[cfg(feature = "gui")]
struct Read {
    id: u64,
    at: Instant,
    delivered: bool,
    result: Option<Result<RemoteWorkflows, Gap>>,
}
pub(super) fn receive(st: &mut State, peer: Peer, msg: GraphHopMsg) {
    match msg {
        GraphHopMsg::GraphWorkflowRequest {
            request_id,
            instance,
            workspace,
            scope,
        } if matches!(peer, Peer::Holder(..))
            && st.router.peers.contains_key(&peer)
            && st.workflows.incoming.len() < 32
            && st.workflows.jobs.len() < 32
            && instance == tasty_ipc::instance::instance_id() =>
        {
            st.workflows
                .incoming
                .push_back((peer, request_id, workspace, scope));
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
                .find(|((p, ..), r)| *p == peer && r.id == request_id)
            {
                r.at = Instant::now();
                r.delivered = false;
                r.result = Some(result);
            }
        }
        _ => {}
    }
}
pub(crate) fn requests() -> Vec<Request> {
    let mut st = state();
    st.workflows.incoming.drain(..).collect()
}
pub(crate) fn fail(peer: Peer, id: u64, reason: Gap) {
    let mut st = state();
    st.workflows.jobs.remove(&(peer, id));
    reply(&mut st, peer, id, Err(reason));
}
fn reply(st: &mut State, peer: Peer, id: u64, result: Result<RemoteWorkflows, Gap>) {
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
/// Starts the read of one request, or answers it when its read has finished. `wake` opens a stream
/// round, the round both hosts call this from. The headless host has no other reason to call it again.
pub(crate) fn poll(
    engine: &EngineMut<'_>,
    memory: &MemoryAccess,
    cards: &CardReader,
    hub: &StreamHub,
    wake: &IpcWaker,
    request: Request,
) -> bool {
    let (_, _, workspace, _) = request;
    if engine.find_workspace_index_for_id(workspace).is_none() {
        return false;
    }
    let cards = cards.clone();
    let now_ms = super::host_workflows::now_ms();
    poll_in(
        &mut state(),
        engine,
        memory,
        move |mem| HostWorkflows::read(mem, &cards, now_ms),
        hub,
        wake,
        request,
    )
}
/// [`poll`] past its check that needs no lock.
fn poll_in(
    st: &mut State,
    engine: &EngineMut<'_>,
    memory: &MemoryAccess,
    mut read: impl FnMut(&mut dyn MemoryStorage) -> Result<HostWorkflows, String> + Send + 'static,
    hub: &StreamHub,
    wake: &IpcWaker,
    (peer, id, workspace, scope): Request,
) -> bool {
    let Peer::Holder(client, _) = peer else {
        return false;
    };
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
        let request = MemoryRequest::unit(0, move |mem| {
            Ok(read(mem).map_err(|error| {
                tracing::warn!("graph workflow read failed: {error}");
                Gap::Gone
            }))
        });
        let Some(answer) = memory
            .submit(request)
            .ok()
            .and_then(|records| finish_read(records, scope.clone(), wake.clone()))
        else {
            reply(st, peer, id, Err(Gap::Limit));
            return true;
        };
        st.workflows
            .jobs
            .insert(key, (Instant::now(), workspace, answer));
    }
    let (start, _, answer) = &st.workflows.jobs[&key];
    let result = if start.elapsed() > READ_LIMIT {
        Err(Gap::Timeout)
    } else {
        match answer.try_recv() {
            Ok(host) => host
                .and_then(|host| wire(host, workspace, engine.task_scope.host_runner_liveness())),
            Err(mpsc::TryRecvError::Empty) => {
                st.workflows
                    .incoming
                    .push_back((peer, id, workspace, scope));
                return true;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(Gap::Gone),
        }
    };
    st.workflows.jobs.remove(&key);
    reply(st, peer, id, result);
    true
}
/// Waits for the read of the records, keeps what `scope` reads and adds the task definitions, which are files, on a thread of its
/// own, then calls `wake`. `None` when the thread did not start.
fn finish_read(
    mut records: MemoryTicket,
    scope: Option<WorkflowScope>,
    wake: IpcWaker,
) -> Option<mpsc::Receiver<Answer>> {
    let (sender, answer) = mpsc::sync_channel(1);
    let mut read = move || {
        let done = records.wait_timeout(READ_LIMIT).ok_or(Gap::Timeout)?;
        let output = tasty_memory::writer::settle(done).map_err(|_| Gap::Gone)?;
        let host = output.into_value::<Answer>().ok_or(Gap::Malformed)??;
        host.narrowed(scope.as_ref(), super::host_workflows::now_ms())
            .with_task_defs(tasty_agent::task_def::files::tasks_dir().as_deref())
            .for_remote()
    };
    let started = std::thread::Builder::new()
        .name("graph-workflow-read".into())
        .spawn(move || {
            if sender.send(read()).is_err() {
                tracing::debug!("graph workflow read ended after its request");
            }
            wake();
        });
    match started {
        Ok(_) => Some(answer),
        Err(error) => {
            tracing::warn!("graph workflow read did not start: {error}");
            None
        }
    }
}
/// The rows are left out when none were counted: an answer without them lets the mirror count its own.
fn wire(host: HostWorkflows, workspace: u32, runner: (bool, bool)) -> Result<RemoteWorkflows, Gap> {
    let value = |v: serde_json::Result<serde_json::Value>| v.map_err(|_| Gap::Malformed);
    Ok(RemoteWorkflows {
        workspace,
        runs: value(serde_json::to_value(&host.runs))?,
        unreadable: host.unreadable,
        task_runs: value(serde_json::to_value(&host.task_runs))?,
        task_defs: value(serde_json::to_value(&host.task_defs))?,
        runner,
        rows: if host.rows.is_empty() {
            serde_json::Value::Null
        } else {
            value(serde_json::to_value(&host.rows))?
        },
        rows_dropped: u32::try_from(host.rows_dropped).unwrap_or(u32::MAX),
    })
}
/// The host shown by a mirror workspace. Its surfaces get the ids they have here, and a surface no
/// mirror shows loses its id. A holder too old to send rows sent every run, so they are counted here.
#[cfg(feature = "gui")]
fn localize(
    data: &RemoteWorkflows,
    local_id: impl Fn(u32) -> Option<u32>,
) -> Result<HostWorkflows, Gap> {
    let mut host = HostWorkflows {
        runs: serde_json::from_value(data.runs.clone()).map_err(|_| Gap::Malformed)?,
        unreadable: data.unreadable.clone(),
        task_runs: serde_json::from_value(data.task_runs.clone()).map_err(|_| Gap::Malformed)?,
        task_defs: serde_json::from_value(data.task_defs.clone()).map_err(|_| Gap::Malformed)?,
        runner: data.runner,
        rows: Vec::new(),
        rows_dropped: data.rows_dropped as usize,
    };
    for run in &mut host.runs {
        run.created_by_surface = run.created_by_surface.and_then(&local_id);
    }
    for card in host.task_runs.values_mut() {
        card.surface_id = card.surface_id.and_then(&local_id);
    }
    if data.rows.is_null() {
        return Ok(host.with_rows(super::host_workflows::now_ms()));
    }
    host.rows = serde_json::from_value(data.rows.clone()).map_err(|_| Gap::Malformed)?;
    for row in &mut host.rows {
        row.created_by_surface = row.created_by_surface.and_then(&local_id);
    }
    Ok(host)
}
#[cfg(feature = "gui")]
pub(crate) fn host(local_ws: u32, scope: &WorkflowScope) -> Option<Result<HostWorkflows, Gap>> {
    host_in(&mut state(), local_ws, scope)
}
#[cfg(feature = "gui")]
fn host_in(
    st: &mut State,
    local_ws: u32,
    scope: &WorkflowScope,
) -> Option<Result<HostWorkflows, Gap>> {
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
    let key = (peer, ws, scope.clone());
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
                localize(data, |remote| mirrors.local_id(local_ws, remote))
            }));
        }
    }
    let active: std::collections::HashSet<_> = st.router.peers.keys().copied().collect();
    st.workflows
        .client
        .retain(|(p, ..), read| active.contains(p) && now.duration_since(read.at) < UNUSED_LIMIT);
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
            scope: Some(scope.clone()),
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

    fn answered(st: &mut State, peer: Peer, ws: u32, data: RemoteWorkflows) {
        assert!(matches!(
            host_in(st, ws, &WorkflowScope::Rows),
            Some(Err(Gap::Pending))
        ));
        let Some((_, GraphHopMsg::GraphWorkflowRequest { request_id, .. })) =
            st.router.outgoing.pop_back()
        else {
            panic!("workflow request");
        };
        let msg = GraphHopMsg::GraphWorkflowResult {
            request_id,
            instance: INSTANCE.into(),
            result: Ok(data),
        };
        receive(
            st,
            peer,
            GraphHopMsg::decode(&msg.encode().unwrap()).unwrap(),
        );
    }

    /// holder 가 보낸 실행과 task 실행이 그대로 온다. 여기서 보이지 않는 surface 의 번호는 뺀다.
    #[test]
    fn a_mirror_reads_the_runs_and_cards_of_the_host() {
        use crate::runtime::workflow_query::fixtures::{card, host, run, slot};
        let mut started = card("tr-1", tasty_agent::TaskState::Running);
        started.surface_id = Some(7);
        let mut remote_run = run("r1", vec![("build", vec![slot("compile", Some("tr-1"))])]);
        remote_run.created_by_surface = Some(9);
        let mut st = State::default();
        let peer = mirror(&mut st, 43, true);
        let workspace = st.mirrors.workspace(43).unwrap().1;
        let sent = wire(
            host(vec![remote_run], vec![started]),
            workspace,
            (true, false),
        )
        .unwrap();
        answered(&mut st, peer, 43, sent);
        let Some(Ok(read)) = host_in(&mut st, 43, &WorkflowScope::Rows) else {
            panic!("remote host");
        };
        assert_eq!(read.runner, (true, false));
        assert_eq!(read.runs[0].run_id, "r1");
        assert_eq!(read.runs[0].created_by_surface, None);
        assert_eq!(
            read.task_runs["tr-1"].state,
            tasty_agent::TaskState::Running
        );
        assert_eq!(read.task_runs["tr-1"].surface_id, None);
    }

    #[test]
    fn surfaces_shown_by_a_mirror_get_their_local_ids() {
        use crate::runtime::workflow_query::fixtures::{card, host, run, slot};
        let mut started = card("tr-1", tasty_agent::TaskState::Running);
        started.surface_id = Some(7);
        let mut remote_run = run("r1", vec![("build", vec![slot("compile", Some("tr-1"))])]);
        remote_run.created_by_surface = Some(9);
        let sent = wire(host(vec![remote_run], vec![started]), 1, (false, false)).unwrap();
        let read = localize(&sent, |remote| (remote == 7).then_some(70)).unwrap();
        assert_eq!(read.task_runs["tr-1"].surface_id, Some(70));
        assert_eq!(read.runs[0].created_by_surface, None);
        assert_eq!(read.rows[0].created_by_surface, None);
        let read = localize(&sent, |remote| (remote == 9).then_some(90)).unwrap();
        assert_eq!(read.rows[0].created_by_surface, Some(90));
    }

    /// 옛 holder 는 요청의 범위를 모르고 실행을 모두 보낸다. 행은 이쪽에서 센다.
    #[test]
    fn the_runs_of_a_holder_without_rows_are_counted_here() {
        use crate::runtime::workflow_query::fixtures::{host, run, slot};
        let sent = HostWorkflows {
            rows: Vec::new(),
            ..host(
                vec![run("r1", vec![("build", vec![slot("a", None)])])],
                Vec::new(),
            )
        };
        let sent = wire(sent, 1, (false, false)).unwrap();
        assert!(sent.rows.is_null());
        let read = localize(&sent, |_| None).unwrap();
        assert_eq!(read.rows.len(), 1);
        assert_eq!(
            (&*read.rows[0].run_id, read.rows[0].slots.waiting),
            ("r1", 1)
        );
    }

    /// 요청은 읽을 범위를 싣고, 범위마다 답을 따로 둔다. 오래 묻지 않은 답은 지운다.
    #[test]
    fn each_scope_is_asked_for_by_itself_and_unused_answers_are_dropped() {
        let mut st = State::default();
        let peer = mirror(&mut st, 44, true);
        let one = |id: &str| WorkflowScope::Run {
            run_id: Some(id.into()),
        };
        let scopes = [WorkflowScope::Rows, one("r1"), one("r2")];
        for scope in &scopes {
            assert!(matches!(
                host_in(&mut st, 44, scope),
                Some(Err(Gap::Pending))
            ));
            let Some((to, GraphHopMsg::GraphWorkflowRequest { scope: sent, .. })) =
                st.router.outgoing.back()
            else {
                panic!("workflow request");
            };
            assert_eq!((*to, sent.as_ref()), (peer, Some(scope)));
        }
        assert_eq!(st.workflows.client.len(), scopes.len());
        let past = Instant::now()
            .checked_sub(UNUSED_LIMIT)
            .expect("monotonic clock is past the limit");
        for read in st.workflows.client.values_mut() {
            read.at = past;
        }
        host_in(&mut st, 44, &one("r3"));
        assert_eq!(st.workflows.client.len(), 1);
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
                host_in(&mut st, 41, &WorkflowScope::Rows),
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
        assert!(matches!(
            host_in(&mut st, 42, &WorkflowScope::Rows),
            Some(Err(Gap::Pending))
        ));
        assert_eq!(sent_workflow_requests(&st), 1);
        assert!(matches!(
            host_in(&mut st, 42, &WorkflowScope::Rows),
            Some(Err(Gap::Pending))
        ));
        assert_eq!(sent_workflow_requests(&st), 1, "one request per read");
        let past = Instant::now()
            .checked_sub(Duration::from_secs(6))
            .expect("monotonic clock is past six seconds");
        for read in st.workflows.client.values_mut() {
            read.at = past;
        }
        assert!(matches!(
            host_in(&mut st, 42, &WorkflowScope::Rows),
            Some(Err(Gap::Timeout))
        ));
        assert!(
            st.router.peers.contains_key(&peer),
            "the graph-hop peer stays"
        );
    }
}

/// holder 가 이 호스트의 실행을 읽어 답하는 경로. 화면이 없는 실행도 holder 가 된다.
#[cfg(test)]
mod holder_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// workspace 를 잡은 연결에만 답한다. 답은 그 workspace 가 아니라 호스트의 실행이다.
    #[test]
    fn the_holder_answers_with_the_runs_of_its_host_only_while_it_holds_the_workspace() {
        let storage: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(tasty_memory::testing::InMemoryStorage::new()));
        let (_, mut session) = crate::state::tests::test_state_with_memory(storage.clone());
        let engine = session.borrow_mut();
        let ws = engine.workspace_at(0).expect("workspace").id;
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let _sink = hub.register(client);
        let peer = holder(&hub, client).expect("holder");
        let memory = MemoryAccess::inline(storage);
        let mut st = State::default();
        st.router.peers.insert(peer, "mirror".into());
        let (woken, wakes) = mpsc::channel();
        let wake: IpcWaker = Arc::new(move || {
            woken.send(()).ok();
        });
        let mut ask = |engine: &_, request_id| {
            receive(
                &mut st,
                peer,
                GraphHopMsg::GraphWorkflowRequest {
                    request_id,
                    instance: tasty_ipc::instance::instance_id().into(),
                    workspace: ws,
                    scope: Some(WorkflowScope::Rows),
                },
            );
            let request = st.workflows.incoming.pop_front().expect("admitted request");
            let read = |_: &mut dyn MemoryStorage| {
                Ok(HostWorkflows {
                    unreadable: vec!["r-old".into()],
                    ..Default::default()
                })
            };
            assert!(poll_in(
                &mut st, engine, &memory, read, &hub, &wake, request
            ));
            // 읽기는 따로 도는 스레드가 끝낸다. 끝났다는 깨움을 받은 뒤 한 번만 더 물으면 답이 나온다.
            if let Some(request) = st.workflows.incoming.pop_front() {
                wakes
                    .recv_timeout(READ_LIMIT)
                    .expect("the finished read wakes the loop");
                poll_in(&mut st, engine, &memory, read, &hub, &wake, request);
            }
            match st.router.outgoing.pop_back() {
                Some((to, GraphHopMsg::GraphWorkflowResult { result, .. })) if to == peer => result,
                other => panic!("workflow answer: {other:?}"),
            }
        };
        assert_eq!(ask(&engine, 5), Err(Gap::Refused));
        engine
            .live
            .occupancy
            .acquire_workspace(ws, &[], &[], client)
            .expect("workspace lock");
        let answer = ask(&engine, 6).expect("host runs");
        assert_eq!(answer.workspace, ws);
        assert_eq!(answer.unreadable, ["r-old"]);
    }
}
