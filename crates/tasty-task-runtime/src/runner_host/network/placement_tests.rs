//! 맡긴 자리의 기록과 이어받기의 판단.

use super::*;

/// 어느 머신 목록에도 없는 이름. 이어받기 스레드가 이 컴퓨터의 목록을 읽어도 닿을 곳이 없다.
const MACHINE: &str = "no-such-machine-in-tests";

fn sent() -> Target {
    Target {
        machine: MACHINE.into(),
        workspace_id: 4,
        key: "placed:1:t:a1".into(),
        resend: Resend::Allowed,
    }
}

#[test]
fn a_recorded_status_names_where_the_run_is_and_waiting_names_nowhere() {
    let placed = sent().accepted_as("w:abc");
    assert_eq!(Placed::from_status(&placed.status("running")), Some(placed));
    assert_eq!(
        Placed::from_status(&json!({"state": "waiting", "reason": "box: busy"})),
        None
    );
}

#[test]
fn outcome_reads_a_finished_run_and_nothing_before_that() {
    assert_eq!(
        outcome(&json!({"run": {"state": "running", "jobs": []}})),
        None
    );
    let done = json!({"run": {"state": "finished", "jobs": [
        {"state": "succeeded", "result": {"outputs": {"output": {"ok": true}}}}]}});
    assert_eq!(outcome(&done), Some(Ok(json!({"ok": true}))));
    let failed = json!({"run": {"state": "finished", "jobs": [
        {"state": "failed", "result": {"outputs": {}}}]}});
    assert!(outcome(&failed).is_some_and(|r| r.is_err_and(|e| e.starts_with("failed"))));
}

fn refusal(list: &Machines, params: Value) -> String {
    match place_among(list, "k", &params, None, &|_| false) {
        Err(why) => why,
        Ok(_) => panic!("placing {params} did not fail"),
    }
}

#[test]
fn placing_fails_at_once_when_no_registered_machine_can_ever_match() {
    let mut list = Machines::default();
    let none = refusal(&list, json!({"labels": []}));
    assert!(none.contains("no machine is registered"), "{none}");
    let machine = tasty_machines::Machine {
        profile: "p".into(),
        this_machine: false,
        labels: vec!["linux".into()],
    };
    list.add("box", machine).unwrap();
    let wrong = refusal(&list, json!({"labels": ["mac"]}));
    assert!(wrong.contains("mac"), "{wrong}");
    let bad = refusal(&list, json!({"labels": [], "resources": {"disk": "1"}}));
    assert!(bad.contains("disk"), "{bad}");
}

fn handle_with(status: Option<Value>) -> Value {
    let handle = serde_json::to_value(polled(1, json!({"key": "k", "params": {}}))).unwrap();
    match status {
        Some(status) => with_placed(handle, &status),
        None => handle,
    }
}

#[test]
fn a_handle_names_the_machine_from_before_the_submission_until_it_waits_again() {
    let read = |status: Value| Stand::recorded(&handle_with(Some(status)), || None);
    assert_eq!(Stand::recorded(&handle_with(None), || None), Stand::Nowhere);
    assert_eq!(read(json!({"state": "placing"})), Stand::Nowhere);
    for state in ["placing", "unreachable"] {
        assert_eq!(read(sent().status(state)), Stand::Maybe(sent()));
    }
    for resend in [Resend::Ran, Resend::KeyTaken] {
        let sent = Target { resend, ..sent() };
        assert_eq!(read(sent.status("unreachable")), Stand::Maybe(sent));
    }
    let at = sent().accepted_as("w:abc");
    assert_eq!(read(at.status("unreachable")), Stand::At(at));
    let waiting = json!({"state": "waiting", "reason": "box: busy"});
    assert_eq!(read(waiting), Stand::Nowhere);
}

/// 0.17.3 까지는 맡긴 곳을 접수 응답에만 적었다. handle 에 적힌 것이 있으면 그것이 먼저다.
#[test]
fn a_handle_without_a_place_is_read_from_the_accepted_response() {
    let at = sent().accepted_as("w:abc");
    let accepted = || Some(at.status("running"));
    assert_eq!(
        Stand::recorded(&handle_with(None), accepted),
        Stand::At(at.clone())
    );
    let waiting = handle_with(Some(json!({"state": "waiting", "reason": "busy"})));
    assert_eq!(Stand::recorded(&waiting, accepted), Stand::Nowhere);
    let other = json!({"kind": "polled_dispatch", "data": {"poll_method": "agent.other"}});
    assert_eq!(Stand::recorded(&other, accepted), Stand::Nowhere);
}

#[test]
fn a_known_place_is_not_replaced_by_a_record_that_names_none() {
    let placing = Stand::Nowhere.working();
    let waiting = json!({"state": "waiting", "reason": "box: busy"});
    for stand in [Stand::Maybe(sent()), Stand::At(sent().accepted_as("w:abc"))] {
        assert!(forgets_the_machine(&stand, &placing));
        assert!(!forgets_the_machine(&stand, &waiting));
        assert!(!forgets_the_machine(&stand, &stand.working()));
        // 복원한 자리의 첫 상태는 그 자리를 말한다.
        let Status::Working(first) = Board::new(&stand).read() else {
            panic!("a new board is working");
        };
        assert_eq!(Stand::of(&first), stand);
    }
    assert!(!forgets_the_machine(&Stand::Nowhere, &placing));
}

#[cfg(unix)]
mod answered {
    use super::*;
    use crate::runner_host::RunnerContext;
    use crate::runner_host::scripted_ipc::{Scripted, Step, install, install_responder};
    use std::sync::atomic::AtomicU64;

    fn context(memory: Arc<Mutex<dyn tasty_memory::MemoryStorage>>) -> RunnerContext {
        RunnerContext {
            scope_stopping: Arc::new(AtomicBool::new(false)),
            memory: tasty_memory::writer::MemoryAccess::inline(memory),
            agent_seq: Arc::new(AtomicU64::new(0)),
            host_ipc: Arc::default(),
            task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
            hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
            agent_turns: Default::default(),
            completion: Arc::new(crate::completion::fixture::Resolver::default()),
            report_limits: Default::default(),
            budget: Default::default(),
            host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
        }
    }

    /// 이 컴퓨터 자신을 [`MACHINE`] 으로 등록한 목록.
    fn this_machine() -> Machines {
        let mut list = Machines::default();
        let machine = tasty_machines::Machine {
            profile: String::new(),
            this_machine: true,
            labels: vec![],
        };
        list.add(MACHINE, machine).unwrap();
        list
    }

    /// 정해 둔 순서로 답하는 머신.
    fn machine(steps: Vec<Step>) -> (Reach, Scripted) {
        let ctx = context(Arc::new(Mutex::new(
            tasty_memory::MemoryStore::open_in_memory().unwrap(),
        )));
        let scripted = install(&ctx, steps, false);
        (Reach::Here(ctx.host_ipc.get().unwrap().clone()), scripted)
    }

    fn params() -> Value {
        json!({"definition": {"contract_version": 2,
            "tasks": {placed::REMOTE_TASK: {"command": {"kind": "run", "command": ["true"]}}}}})
    }

    /// 멈춘 board 라 다시 해 보기 전의 대기가 없다.
    fn watched(step: Vec<Step>) -> (Result<Option<Stand>, Status>, Value) {
        let at = sent().accepted_as("w:abc");
        let stand = Stand::At(at.clone());
        let (reach, scripted) = machine(step);
        let board = Board::new(&stand);
        board.stop.store(true, Ordering::Relaxed);
        let params = params();
        let pilot = Pilot {
            ticket_key: "k",
            key_used: Cell::new(false),
            params: &params,
            board: &board,
            here: None,
            wake: &|| {},
        };
        let next = pilot.watch(&at, &stand, &mut Some(reach));
        scripted.assert_all_steps_used();
        let Status::Working(shown) = board.read() else {
            panic!("the board stays at work until the pilot ends");
        };
        (next, shown)
    }

    #[test]
    fn a_passing_error_while_watching_keeps_the_place() {
        for step in [
            Step::Error(-32065, "queue full".into()),
            Step::Error(-32061, "timeout".into()),
            // 0.17.3 까지의 머신은 해석하지 못한 기록에도 인자 오류로 답한다.
            Step::Error(-32602, "workflow_run is not json".into()),
            maybe_stored("io"),
            Step::ErrorWith(-32603, json!({"storage_failure": "busy"})),
            Step::ErrorWith(-32603, json!({"outcome": "unknown"})),
            // 실행 기록은 있지만 해석하지 못했다.
            Step::Error(-32603, "unreadable record".into()),
        ] {
            let (next, shown) = watched(vec![step]);
            assert_eq!(next, Ok(None));
            assert_eq!(shown["state"], "unreachable");
            assert_eq!(Stand::of(&shown), Stand::At(sent().accepted_as("w:abc")));
        }
    }

    #[test]
    fn a_run_that_can_no_longer_be_read_is_lost_and_not_failed() {
        let (next, _) = watched(vec![Step::Error(
            -32602,
            tasty_utils::target::unowned_target_message("workspace", 4, "agent.workflow_get"),
        )]);
        assert!(matches!(next, Err(Status::Lost(_))), "{next:?}");
    }

    #[test]
    fn a_submission_is_refused_only_when_the_definition_is() {
        let of = |step| {
            let (reach, _scripted) = machine(vec![step]);
            submit(&reach, &sent(), &params())
        };
        assert!(matches!(
            of(Step::ErrorWith(-32603, json!({"outcome": "unknown"}))),
            Handed::Unknown(_)
        ));
        assert!(matches!(
            of(Step::Error(-32065, "queue full".into())),
            Handed::NotTaken(_)
        ));
        for unstored in [
            Step::ErrorWith(
                -32603,
                json!({"storage_failure": "busy", "writer": "saturated"}),
            ),
            Step::ErrorWith(
                -32603,
                json!({"storage_failure": "other", "writer": "closed"}),
            ),
            // 트랜잭션을 시작하지 못했다.
            Step::ErrorWith(-32603, json!({"storage_failure": "io"})),
            Step::Error(-32603, "memory: quota_exceeded".into()),
            Step::Error(-32007, "quota_exceeded (regular): used 9, limit 8".into()),
        ] {
            assert!(matches!(of(unstored), Handed::Busy(_)));
        }
        assert!(matches!(
            of(Step::Error(-32602, "bad definition".into())),
            Handed::Refused(_)
        ));
        assert!(matches!(
            of(Step::answer(json!({"id": "w:abc"}))),
            Handed::Accepted(_)
        ));
    }

    fn no_run() -> Step {
        Step::answer(json!({"workflows": []}))
    }

    fn the_run() -> Step {
        Step::answer(json!({"workflows": [{"id": "w:abc"}]}))
    }

    /// 저장했는지 모른다는 저장 실패. 본문이나 commit 에서 실패한 제출이 받는 답이다.
    fn maybe_stored(failure: &str) -> Step {
        Step::ErrorWith(
            -32603,
            json!({"storage_failure": failure, "outcome": "unknown"}),
        )
    }

    #[test]
    fn a_submission_whose_storage_is_in_doubt_is_settled_by_one_lookup() {
        let of = |lookup| {
            let (reach, scripted) = machine(vec![maybe_stored("disk_full"), lookup]);
            let handed = submit(&reach, &sent(), &params());
            scripted.assert_all_steps_used();
            handed
        };
        assert!(matches!(of(no_run()), Handed::Busy(_)));
        let Handed::Accepted(at) = of(the_run()) else {
            panic!("the stored run was not taken over");
        };
        assert_eq!(at, sent().accepted_as("w:abc"));
        assert!(matches!(
            of(Step::Error(-32065, "queue full".into())),
            Handed::Unknown(_)
        ));
    }

    mod held {
        use std::time::Instant;

        use tasty_agent::task::{TaskCreateOpts, contract::TaskContract};
        use tasty_agent::{OnFailure, SemaphoreStore, TaskCommand, TaskState};
        use tasty_memory::testing::faults::{Faults, FaultyStore};

        use super::*;
        use crate::runner_host::HANDLE_KEY_PREFIX;

        /// 맡긴 task 하나가 도는 중인 저장소. 이 머신에서 semaphore 를 하나 쥔다.
        struct Placing {
            faults: Arc<Faults>,
            ctx: RunnerContext,
            task: Task,
            ticket: Value,
        }

        impl Placing {
            fn new(handle_status: Option<Value>, accepted: Option<Value>) -> Self {
                let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
                let ctx = context(Arc::new(Mutex::new(FaultyStore::new(faults.clone()))));
                let contract: TaskContract =
                    serde_json::from_value(json!({"contract_version": 2})).unwrap();
                let command: TaskCommand = serde_json::from_value(json!({
                    "kind": "custom", "ipc_method": placed::RUN_METHOD,
                    "params": {"labels": [MACHINE]}}))
                .unwrap();
                let seq = ctx.agent_seq.clone();
                let ticket = json!({"key": "k", "params": params()});
                let record = {
                    let handle = serde_json::to_value(polled(1, ticket.clone())).unwrap();
                    handle_status.map_or(handle.clone(), |status| with_placed(handle, &status))
                };
                let task = ctx.with_store(|mem| {
                    let mut store = TaskStore::new(&mut *mem, HOST_OWNER, seq.as_ref());
                    let id = store
                        .create_typed(
                            TaskCreateOpts {
                                created_by_surface: None,
                                workspace_id: 1,
                                name: "placed".into(),
                                command,
                                depends_on: vec![],
                                on_failure: OnFailure::Abort,
                                metadata: json!({"semaphore": {"name": "gpu", "max": 1}}),
                                now_ms: 1000,
                            },
                            contract,
                        )
                        .unwrap()
                        .id;
                    store.set_state(1, &id, TaskState::Running, 1100).unwrap();
                    if let Some(accepted) = accepted {
                        store
                            .set_accepted(1, &id, AcceptedResponse::capture(&accepted))
                            .unwrap();
                    }
                    let task = store.get(1, &id).unwrap().unwrap();
                    let mut semaphores = SemaphoreStore::new(&mut *mem, HOST_OWNER);
                    semaphores.create(1, "gpu", 1, 1000).unwrap();
                    semaphores.acquire(1, "gpu", &id, None, 1100).unwrap();
                    let attempt = task.attempt.as_ref().map(|a| a.id.clone());
                    let value = handle_value(record, attempt.as_deref());
                    mem.put(
                        HOST_OWNER,
                        &Scope::Workspace(1),
                        &handle_key(&id),
                        &value,
                        &PutOpts::default(),
                    )
                    .unwrap();
                    task
                });
                Self {
                    faults,
                    ctx,
                    task,
                    ticket,
                }
            }

            fn at() -> Placed {
                sent().accepted_as("w:abc")
            }

            fn restored(&self) -> HostExecutor {
                let mut exec = HostExecutor::new(self.ctx.clone());
                exec.adopt_restored_run(1, &self.task);
                exec
            }

            fn stand(&self, exec: &HostExecutor) -> Stand {
                exec.stored_placement(1, &self.task.id).unwrap()
            }

            fn holders(&self) -> usize {
                self.ctx.with_store(|mem| {
                    SemaphoreStore::new(mem, HOST_OWNER)
                        .get(1, "gpu")
                        .unwrap()
                        .map_or(0, |s| s.holders.len())
                })
            }
        }

        /// 같은 머신에 다른 Tasty 가 같은 workspace·task·회차의 키로 남긴 실행이 있어도 그것을 이어받지
        /// 않는다.
        #[test]
        fn a_new_placement_does_not_take_a_run_someone_else_left_under_the_old_key() {
            let f = Placing::new(None, None);
            let attempt = dispatch_attempt(&f.task).unwrap();
            let old = format!("placed:{}:{}:{attempt}", f.task.workspace_id, f.task.id);
            let mut exec = HostExecutor::new(f.ctx.clone());
            let mut key = || {
                let DispatchHandle::PolledDispatch { poll_params, .. } = exec
                    .place_on_network(&f.task, json!({"labels": ["no such label"]}))
                    .unwrap()
                else {
                    panic!("a placed task is polled");
                };
                poll_params["key"].as_str().unwrap().to_string()
            };
            let (key, again) = (key(), key());

            let _scripted = install_responder(&f.ctx, move |cmd| {
                let of_old = cmd.request.params["request_key"] == json!(old)
                    || cmd.request.idempotency_key.as_ref() == Some(&old);
                match cmd.request.method.as_str() {
                    "agent.budget_list" => Step::answer(json!({"limits": {}, "used": {}})),
                    "workspace.list" => Step::answer(json!([{"id": 4, "name": REMOTE_WORKSPACE}])),
                    "agent.task_run" => Step::answer(json!({})),
                    "agent.workflow_list" if of_old => {
                        Step::answer(json!({"workflows": [{"id": "w:theirs"}]}))
                    }
                    "agent.workflow_list" => no_run(),
                    "agent.workflow_submit" if of_old => {
                        Step::Error(-32063, "key already used".into())
                    }
                    "agent.workflow_submit" => Step::answer(json!({"id": "w:ours"})),
                    other => panic!("unexpected command {other}"),
                }
            });
            let here = f.ctx.host_ipc.get().unwrap();
            let choice = place_among(&this_machine(), &key, &params(), Some(here), &|_| true);
            let Ok(Choice::Stand(stand, _)) = choice else {
                panic!("the task was not placed");
            };
            let mine = Target { key, ..sent() };
            assert_eq!(stand, Stand::At(mine.accepted_as("w:ours")));
            assert_ne!(mine.key, again);
        }

        #[test]
        fn the_first_poll_after_a_restore_keeps_the_recorded_place() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            assert!(matches!(outcome, PollOutcome::Active));
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        /// 맡긴 task 가 쥔 점유는 재시작 정리의 대상이 아니다. handle 을 읽지 못해도 실행이 남은 것으로 본다.
        #[test]
        fn a_restart_neither_fails_the_task_nor_returns_its_holdings() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            for unread in [0, 1] {
                Faults::arm(&f.faults.key_reads, unread);
                crate::runner_thread::purge_stale_agent_state_on_boot(&f.ctx, &[1]);
                assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
                let seq = f.ctx.agent_seq.clone();
                let task = f.ctx.with_store(|mem| {
                    TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(1, &f.task.id)
                });
                assert_eq!(task.unwrap().unwrap().state, TaskState::Running);
                assert_eq!(f.holders(), 1);
            }
        }

        #[test]
        fn a_run_recorded_only_in_the_accepted_response_is_resumed() {
            let f = Placing::new(None, Some(Placing::at().status("running")));
            let mut exec = f.restored();
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
            exec.poll_network(&f.task.id, 1, &f.ticket);
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        #[test]
        fn an_unread_record_does_not_place_again() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            Faults::arm(&f.faults.key_reads, 1);
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            assert!(matches!(outcome, PollOutcome::Active));
            assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
            assert!(exec.placements.is_empty());
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        /// 확인할 수 없는 실행은 실패가 아니라 결과 불명으로 끝난다.
        #[test]
        fn a_lost_run_ends_unknown() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            let board = Board::new(&Stand::At(Placing::at()));
            board.set(Status::Lost("its run cannot be read".into()));
            exec.placements.insert(f.task.id.clone(), Flight(board));
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            let PollOutcome::Lost(reason) = outcome else {
                panic!("{outcome:?}");
            };
            assert!(reason.starts_with(DISPATCH_OUTCOME_UNKNOWN), "{reason}");
        }

        /// 맡기는 스레드가 멈춘 뒤에도 자리가 남는지 잠시 본다. 자리를 잃는 쓰기는 runner 의 조회에서만
        /// 나오므로 조회를 되풀이한다.
        #[test]
        fn an_unreachable_machine_stays_recorded_while_the_runner_polls() {
            let f = Placing::new(Some(sent().status("placing")), None);
            let mut exec = f.restored();
            let reported = tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(10),
                Duration::from_millis(10),
                |_| {
                    exec.poll_network(&f.task.id, 1, &f.ticket);
                    assert_eq!(f.stand(&exec), Stand::Maybe(sent()));
                    let seq = f.ctx.agent_seq.clone();
                    f.ctx.with_store(|mem| {
                        let task = TaskStore::new(mem, HOST_OWNER, seq.as_ref())
                            .get(1, &f.task.id)
                            .unwrap()
                            .unwrap();
                        task.accepted.and_then(|a| a.response).unwrap()["state"] == "unreachable"
                    })
                },
            );
            assert!(reported);
        }
    }
}
