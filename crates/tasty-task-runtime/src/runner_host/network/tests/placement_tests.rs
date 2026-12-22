//! 맡긴 자리의 기록과 이어받기, 회수의 판단.

use super::*;

/// 어느 머신 목록에도 없는 이름. 회수·이어받기 스레드가 이 컴퓨터의 목록을 읽어도 닿을 곳이 없다.
const MACHINE: &str = "no-such-machine-in-tests";

fn sent() -> Target {
    Target {
        machine: MACHINE.into(),
        workspace_id: 4,
        key: "placed:1:t:a1".into(),
        resend: Resend::Allowed,
        runner_on: None,
    }
}

#[test]
fn a_recorded_status_names_where_the_run_is_and_waiting_names_nowhere() {
    let placed = sent().accepted_as("w:abc");
    assert_eq!(Placed::from_status(&placed.status("running")), Some(placed));
    let on = Target {
        runner_on: Some("first".into()),
        ..sent()
    };
    assert_eq!(Target::from_status(&on.status("placing")), Some(on.clone()));
    let placed = on.accepted_as("w:abc");
    assert_eq!(placed.runner_on.as_deref(), Some("first"));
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
            pools: Default::default(),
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
            runner: RunnerWatch::default(),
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

    fn finished() -> Step {
        Step::answer(json!({"run": {"state": "finished", "jobs": [
            {"state": "succeeded", "result": {"outputs": {"output": 0}}}]}}))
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

    /// 맡은 머신의 task 가 결과 불명이면 그 실행은 저절로 끝나지 않는다.
    #[test]
    fn a_run_whose_task_ended_unknown_on_its_machine_is_lost() {
        let view = json!({"run": {"state": "open", "jobs": [{"state": "active", "waiting_on":
            [{"task": "r.task", "state": "unknown"}], "judgment_pending": false}]}});
        let (next, _) = watched(vec![Step::answer(view)]);
        let Err(Status::Lost(why)) = next else {
            panic!("{next:?}");
        };
        assert!(why.contains(MACHINE), "{why}");
    }

    #[test]
    fn a_finished_run_leaves_nothing_only_after_its_machine_settled_it() {
        let (next, _) = watched(vec![finished(), Step::answer(json!({"dry_run": true}))]);
        assert_eq!(next, Err(Status::Done(json!(0), Remote::Gone)));
        for step in [
            Step::Error(-32602, "waiting for exit confirmation".into()),
            Step::Error(-32065, "queue full".into()),
            Step::Error(-32603, "unreadable record".into()),
        ] {
            let (next, _) = watched(vec![finished(), step]);
            assert_eq!(next, Err(Status::Done(json!(0), Remote::MayRemain)));
        }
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

    fn accepted_run(
        reach: &Reach,
        sent: &mut Target,
        params: &Value,
    ) -> Result<Option<Placed>, tasty_machines::CallError> {
        withdraw::accepted_run(reach, sent, params, &mut |_| {})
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

    /// 앞의 제출이 저장하지 못한 채 끝났으면 회수할 실행이 없다.
    #[test]
    fn a_withdrawal_ends_when_the_submission_was_not_stored() {
        let find = |lookup| {
            let known = Step::Error(-32063, "key already used".into());
            let (reach, scripted) =
                machine(vec![no_run(), known, maybe_stored("disk_full"), lookup]);
            let found = accepted_run(&reach, &mut sent(), &params());
            scripted.assert_all_steps_used();
            found
        };
        assert_eq!(find(no_run()), Ok(None));
        assert_eq!(find(the_run()), Ok(Some(sent().accepted_as("w:abc"))));
        assert!(find(Step::Error(-32065, "queue full".into())).is_err());
    }

    /// 키를 차지한 뒤에도 없을 때만 실행이 없다. 차지하는 사이 접수된 실행은 다시 찾은 조회에 나온다.
    #[test]
    fn a_submission_never_ran_only_once_its_key_is_taken() {
        let find = |steps| {
            let (reach, scripted) = machine(steps);
            let found = accepted_run(&reach, &mut sent(), &params());
            scripted.assert_all_steps_used();
            found
        };
        let taken = || Step::ErrorWith(-32023, json!({"reason": "run_not_found"}));
        let known = || Step::Error(-32063, "key already used".into());
        let run = Some(sent().accepted_as("w:abc"));
        assert_eq!(find(vec![the_run()]), Ok(run.clone()));
        assert_eq!(find(vec![no_run(), taken(), no_run()]), Ok(None));
        assert_eq!(find(vec![no_run(), taken(), the_run()]), Ok(run.clone()));
        let replayed = Step::answer(json!({"id": "w:abc"}));
        assert_eq!(find(vec![no_run(), known(), replayed]), Ok(run));
        let refused = Step::answer(json!({"admission": "busy"}));
        assert_eq!(find(vec![no_run(), known(), refused]), Ok(None));
        let running = Step::Error(-32061, "still running".into());
        assert!(find(vec![no_run(), known(), running]).is_err());
        let full = Step::Error(-32065, "queue full".into());
        assert!(find(vec![no_run(), full]).is_err());
    }

    /// 다시 보내지 말라는 답을 받은 제출은 회수를 되풀이해도 다시 보내지 않는다. 모의 머신은 예정하지 않은
    /// 요청이 오면 실패한다.
    #[test]
    fn a_submission_answered_with_do_not_resend_is_only_looked_up_afterwards() {
        let find = |sent: &mut Target, steps| {
            let (reach, scripted) = machine(steps);
            let found = accepted_run(&reach, sent, &params());
            scripted.assert_all_steps_used();
            found
        };
        let known = || Step::Error(-32063, "key already used".into());
        let ran = || Step::Error(-32064, "did run, answer not kept".into());
        let full = || Step::Error(-32065, "queue full".into());
        let run = Some(sent().accepted_as("w:abc"));

        for (answer, expected) in [(the_run(), run), (no_run(), None)] {
            let mut sent = sent();
            assert_eq!(
                find(&mut sent, vec![no_run(), known(), ran(), answer]),
                Ok(expected)
            );
        }
        let mut already = sent();
        assert!(find(&mut already, vec![no_run(), known(), ran(), full()]).is_err());
        assert_eq!(find(&mut already, vec![no_run()]), Ok(None));

        // 키를 쥔 것이 모양이 다른 앞의 제출일 수 있어, 직접 차지할 때까지 없다고 하지 않는다.
        let mut taken = sent();
        assert!(find(&mut taken, vec![no_run(), known(), known()]).is_err());
        assert!(find(&mut taken, vec![no_run(), known()]).is_err());
        let ours = Step::ErrorWith(-32023, json!({"reason": "run_not_found"}));
        assert_eq!(find(&mut taken, vec![no_run(), ours, no_run()]), Ok(None));
    }

    /// 실행 기록을 해석하지 못했다는 답은 실행이 없다는 답이 아니다.
    #[test]
    fn a_cancelled_run_is_over_only_when_the_machine_says_it_is_absent() {
        let at = sent().accepted_as("w:abc");
        let cancelled = |view| {
            let (reach, scripted) =
                machine(vec![Step::Error(-32603, "unreadable record".into()), view]);
            let step = withdraw::cancel(&reach, &at);
            scripted.assert_all_steps_used();
            step
        };
        for (code, message) in [
            (-32603, "unreadable record"),
            (-32602, "workflow_run is not json"),
        ] {
            let unread = cancelled(Step::Error(code, message.into()));
            assert!(matches!(unread, withdraw::Step::Unknown(_)), "{unread:?}");
        }
        let absent = cancelled(Step::Error(-32602, "unknown workflow id: w:abc".into()));
        assert_eq!(absent, withdraw::Step::Over);
    }

    mod held {
        use std::time::Instant;

        use tasty_agent::runner::{DispatchOutcome, RunnerLoop, TaskExecutor};
        use tasty_agent::task::{TaskCreateOpts, contract::TaskContract};
        use tasty_agent::{OnFailure, TaskCommand, TaskState};
        use tasty_memory::testing::faults::{Faults, FaultyStore};

        use super::*;
        use crate::pool::fixture as pool_fixture;
        use crate::runner_host::HANDLE_KEY_PREFIX;

        /// 맡긴 task 하나가 도는 중인 저장소. 이 머신에서 풀 `gpu` 의 하나뿐인 요소가 그 task 에 이어져 있다.
        struct Placing {
            faults: Arc<Faults>,
            ctx: RunnerContext,
            task: Task,
            ticket: Value,
            /// 풀 정의를 둔 폴더.
            _pool_defs: tempfile::TempDir,
        }

        impl Placing {
            fn new(handle_status: Option<Value>, accepted: Option<Value>) -> Self {
                let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
                let ctx = context(Arc::new(Mutex::new(FaultyStore::new(faults.clone()))));
                let pool_defs = tempfile::tempdir().unwrap();
                pool_fixture::define_slots(&ctx.pools, pool_defs.path(), "gpu", 1);
                let contract: TaskContract = serde_json::from_value(json!({
                    "contract_version": 2,
                    "input_schema": {"type": "object",
                                     "fields": {"gpu": {"type": "pool_element"}}},
                    "bindings": {"gpu": {"take": "gpu"}}}))
                .unwrap();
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
                                metadata: Value::Null,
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
                    pool_fixture::task_takes(&ctx.pools, "gpu", 1, &id);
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
                    _pool_defs: pool_defs,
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

            /// 저장소의 task 를 `state` 로 끝낸다. 러너는 끝난 task 의 회차를 놓는다. 끝나지 않은 task 의
            /// 요소는 회차를 놓아도 그 task 에 남으므로, 요소가 남는 이유를 가리려면 먼저 끝낸다.
            fn ends(&self, state: TaskState) {
                let seq = self.ctx.agent_seq.clone();
                self.ctx.with_store(|mem| {
                    TaskStore::new(mem, HOST_OWNER, seq.as_ref())
                        .set_state(1, &self.task.id, state, 1200)
                        .unwrap();
                });
            }

            fn stand(&self, exec: &HostExecutor) -> Stand {
                let found = exec.stored_placement(1, &self.task.id).unwrap();
                found.expect("the handle stays").1
            }

            /// 풀 `gpu` 의 요소를 쥔 주인의 수. 쥔 주인은 이 task 뿐이어야 한다.
            fn holders(&self) -> usize {
                let holders = pool_fixture::holders(&self.ctx.pools, "gpu");
                assert!(holders.iter().all(|id| *id == self.task.id), "{holders:?}");
                holders.len()
            }
        }

        /// 같은 머신에 다른 Tasty 가 같은 workspace·task·회차의 키로 남긴 실행이 있어도 그것을 이어받거나
        /// 취소하지 않는다.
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
                    "system.info" => host("first"),
                    "agent.task_run" => Step::answer(runner(true, "running")),
                    "agent.workflow_list" if of_old => {
                        Step::answer(json!({"workflows": [{"id": "w:theirs"}]}))
                    }
                    "agent.workflow_list" => no_run(),
                    "agent.workflow_submit" | "agent.workflow_delete" if of_old => {
                        Step::Error(-32063, "key already used".into())
                    }
                    "agent.workflow_submit" => Step::answer(json!({"id": "w:ours"})),
                    "agent.workflow_delete" => {
                        Step::ErrorWith(-32023, json!({"reason": "run_not_found"}))
                    }
                    other => panic!("unexpected command {other}"),
                }
            });
            let here = f.ctx.host_ipc.get().unwrap();
            let choice = place_among(&this_machine(), &key, &params(), Some(here), &|_| true);
            let Ok(Choice::Stand(stand, _)) = choice else {
                panic!("the task was not placed");
            };
            let mut mine = Target {
                key,
                runner_on: Some("first".into()),
                ..sent()
            };
            assert_eq!(stand, Stand::At(mine.accepted_as("w:ours")));
            let reach = Reach::Here(here.clone());
            assert_eq!(accepted_run(&reach, &mut mine, &params()), Ok(None));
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

        /// 다시 고르기를 기다리던 기록은 첫 조회 뒤에도 남는다. 또 꺼져도 거절을 받은 키를 다시 쓰지 않는다.
        #[test]
        fn a_restored_wait_stays_recorded_after_the_first_poll() {
            let waiting = json!({"state": "waiting", "reason": "busy"});
            let f = Placing::new(Some(waiting.clone()), None);
            let mut exec = f.restored();
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            assert!(matches!(outcome, PollOutcome::Active));
            let (handle, _) = exec.stored_placement(1, &f.task.id).unwrap().unwrap();
            assert_eq!(
                waiting_status(&handle).map(|s| s["state"].clone()),
                Some(json!("waiting"))
            );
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
        fn cancelling_before_the_first_poll_after_a_restore_keeps_the_holdings() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            f.ends(TaskState::Cancelled);
            exec.release_permit(&f.task.id);
            assert_eq!(f.holders(), 1);
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        #[test]
        fn a_task_that_was_never_handed_over_returns_its_holdings_at_once() {
            let f = Placing::new(Some(json!({"state": "waiting", "reason": "busy"})), None);
            let mut exec = f.restored();
            f.ends(TaskState::Cancelled);
            exec.release_permit(&f.task.id);
            assert_eq!(f.holders(), 0);
            assert!(exec.stored_placement(1, &f.task.id).unwrap().is_none());
        }

        #[test]
        fn an_unread_record_neither_places_again_nor_returns_the_holdings() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            Faults::arm(&f.faults.key_reads, 1);
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            assert!(matches!(outcome, PollOutcome::Active));
            assert!(matches!(
                exec.placements.get(&f.task.id),
                Some(Placement::Restored)
            ));
            f.ends(TaskState::Cancelled);
            Faults::arm(&f.faults.key_reads, 1);
            exec.release_permit(&f.task.id);
            assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
            assert_eq!(f.holders(), 1);
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        /// 확인할 수 없는 실행은 결과 불명으로 끝나고, 회수를 확인할 때까지 점유가 남는다.
        #[test]
        fn a_lost_run_ends_unknown_and_keeps_the_holdings() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = f.restored();
            let board = Board::new(&Stand::At(Placing::at()));
            board.set(Status::Lost("its run cannot be read".into()));
            let flight = Placement::Flying(Flight(board));
            exec.placements.insert(f.task.id.clone(), flight);
            let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
            let PollOutcome::Lost(reason) = outcome else {
                panic!("{outcome:?}");
            };
            assert!(reason.starts_with(DISPATCH_OUTCOME_UNKNOWN), "{reason}");
            f.ends(TaskState::Unknown {
                reason: Some(reason),
            });
            exec.release_permit(&f.task.id);
            assert_eq!(f.holders(), 1);
        }

        /// 러너가 취소를 보기 전에 재시도가 저장돼도 옛 실행을 회수하고, 회수가 끝나면 재시도한 회차를
        /// 시작한다.
        #[test]
        fn a_retry_saved_before_the_runner_saw_the_cancel_withdraws_the_run_and_then_starts() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let id = f.task.id.clone();
            let mut runner = RunnerLoop::new(f.restored());
            runner
                .running
                .insert(id.clone(), polled(1, f.ticket.clone()));
            let in_store = |work: &dyn Fn(&mut TaskStore<'_>)| {
                f.ctx
                    .with_store(|mem| work(&mut TaskStore::new(mem, HOST_OWNER, &f.ctx.agent_seq)));
            };
            in_store(&|store| {
                store.cancel(1, &id, 1200).unwrap();
                store.retry(1, &id, false, 1300).unwrap();
            });
            let current = || {
                let found = Cell::new(None);
                in_store(&|store| found.set(store.get(1, &id).unwrap()));
                found.into_inner().unwrap()
            };
            let tick = |runner: &mut RunnerLoop<HostExecutor>| {
                runner.tick(
                    1,
                    1400,
                    &[current()],
                    |_, id, state, now| {
                        in_store(&|store| {
                            drop(store.set_state(1, id, state.clone(), now).unwrap())
                        });
                        Ok(())
                    },
                    |_, id, _, _| panic!("{id} has nothing to report"),
                );
            };

            tick(&mut runner);
            assert_eq!(current().state, TaskState::Ready);
            assert_eq!(f.holders(), 1);
            assert_eq!(f.stand(&runner.executor), Stand::At(Placing::at()));
            let over = runner.executor.withdrawals.get(&id).expect("a withdrawal");

            over.store(true, Ordering::Release);
            tick(&mut runner);
            let task = current();
            assert_eq!(task.state, TaskState::Running);
            assert_eq!(task.attempt.unwrap().number, 2);
            assert_eq!(f.holders(), 1);
            assert!(matches!(
                runner.executor.placements.get(&id),
                Some(Placement::Flying(_))
            ));
        }

        /// 0.17.3 은 맡긴 곳을 접수 응답에만 적었고 재시도는 그 응답을 지운다. 새 버전으로 다시 시작할 때
        /// handle 에 옮겨 적으므로, 러너가 취소를 보기 전에 재시도해도 옛 실행을 회수한다.
        #[test]
        fn a_restart_moves_an_accepted_place_to_the_handle_before_a_retry_can_erase_it() {
            let f = Placing::new(None, Some(Placing::at().status("running")));
            crate::runner_thread::purge_stale_agent_state_on_boot(&f.ctx, &[1]);
            let task = f.ctx.with_store(|mem| {
                let mut store = TaskStore::new(mem, HOST_OWNER, &f.ctx.agent_seq);
                store.cancel(1, &f.task.id, 1200).unwrap();
                store.retry(1, &f.task.id, false, 1300).unwrap()
            });
            assert!(task.accepted.is_none());
            crate::runner_thread::settle::settle_unwatched_handles(
                &f.ctx,
                1,
                &mut Default::default(),
                |_| false,
            );
            assert_eq!(f.holders(), 1);
            let exec = HostExecutor::new(f.ctx.clone());
            assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
        }

        /// 회수 중에 다시 보내지 말라는 답을 받은 머신. 그 답을 낸 뒤 첫 조회에서 호스트가 꺼진다.
        struct Refusing {
            _home: Home,
            _scripted: Scripted,
            submissions: Arc<AtomicU64>,
        }

        /// 이 스레드의 데이터 홈. 이 컴퓨터 자신을 [`MACHINE`] 으로 등록한다.
        struct Home(tempfile::TempDir);

        impl Home {
            fn new() -> Self {
                let home = Self(tempfile::tempdir().unwrap());
                tasty_utils::path::push_home_override(home.0.path().to_path_buf());
                this_machine().save_to(&Machines::path().unwrap()).unwrap();
                home
            }
        }

        impl Drop for Home {
            fn drop(&mut self) {
                tasty_utils::path::pop_home_override();
            }
        }

        impl Refusing {
            fn behind(f: &Placing, refusal: i32, on_refusal: impl Fn() + Send + 'static) -> Self {
                let submissions = Arc::new(AtomicU64::new(0));
                let (count, stopping) = (submissions.clone(), f.ctx.scope_stopping.clone());
                let scripted =
                    install_responder(&f.ctx, move |cmd| match cmd.request.method.as_str() {
                        "agent.workflow_delete" => {
                            // 답을 받은 뒤의 시도다. 여기까지 왔으면 그만둔다.
                            if count.load(Ordering::SeqCst) > 0 {
                                stopping.store(true, Ordering::SeqCst);
                            }
                            Step::Error(-32063, "key already used".into())
                        }
                        "agent.workflow_submit" => {
                            count.fetch_add(1, Ordering::SeqCst);
                            stopping.store(true, Ordering::SeqCst);
                            on_refusal();
                            Step::Error(refusal, "do not resend".into())
                        }
                        "agent.workflow_list" if stopping.load(Ordering::SeqCst) => {
                            Step::Error(-32065, "queue full".into())
                        }
                        "agent.workflow_list" => no_run(),
                        other => panic!("unexpected command {other}"),
                    });
                Self {
                    _home: Home::new(),
                    _scripted: scripted,
                    submissions,
                }
            }

            /// 저장된 handle 을 새로 읽어 회수한다.
            fn withdraw(&self, f: &Placing) -> bool {
                f.ctx.scope_stopping.store(false, Ordering::SeqCst);
                let exec = HostExecutor::new(f.ctx.clone());
                let (handle, stand) = exec.stored_placement(1, &f.task.id).unwrap().unwrap();
                withdraw::until_over(&f.ctx, 1, &f.task.id, &handle, stand)
            }
        }

        /// 이 컴퓨터를 맡은 머신으로 두고 정해 둔 답을 낸다. 길은 맡기는 스레드가 새로 연다.
        fn reopened<T>(steps: Vec<Step>, work: impl Fn(&Pilot<'_>, &mut Option<Reach>) -> T) -> T {
            let _home = Home::new();
            let ctx = context(Arc::new(Mutex::new(
                tasty_memory::MemoryStore::open_in_memory().unwrap(),
            )));
            let scripted = install(&ctx, steps, false);
            let board = Board::new(&Stand::Nowhere);
            board.stop.store(true, Ordering::Relaxed);
            let params = params();
            let pilot = Pilot {
                ticket_key: "k",
                key_used: Cell::new(false),
                runner: RunnerWatch::default(),
                params: &params,
                board: &board,
                here: ctx.host_ipc.get(),
                wake: &|| {},
            };
            let out = work(&pilot, &mut None);
            scripted.assert_all_steps_used();
            out
        }

        /// 맡은 머신이 해석하지 못한 실행 기록이 있으면, 그 기록이 이 제출의 실행일 수 있다.
        #[test]
        fn a_submission_is_not_sent_again_while_a_run_record_is_unreadable() {
            let unreadable = Step::answer(json!({"total": 0, "workflows": [],
                "unreadable": [{"workspace_id": 4, "run_id": "w-4-1", "error": "not json"}]}));
            let stand = Stand::Maybe(sent());
            let next = reopened(vec![unreadable], |pilot, link| {
                let next = pilot.claim(&sent(), &stand, link);
                let Status::Working(shown) = pilot.board.read() else {
                    panic!("the board stays at work");
                };
                assert_eq!(shown["state"], "unreachable");
                assert_eq!(Stand::of(&shown), stand);
                next
            });
            assert_eq!(next, Ok(None));
        }

        /// `agent.task_run` 의 실제 응답.
        fn runner(running: bool, state: &str) -> Value {
            json!({"running": running, "crashed": false, "state": state, "ready_count": 0,
                   "running_count": 1, "store_error": null, "list_failures": 0})
        }

        fn host(instance: &'static str) -> Step {
            Step::Reply(Box::new(move |cmd| {
                assert_eq!(cmd.request.method, "system.info");
                json!({"version": "0", "instance_id": instance})
            }))
        }

        fn start(running: bool, state: &'static str) -> Step {
            Step::Reply(Box::new(move |cmd| {
                assert_eq!(cmd.request.method, "agent.task_run");
                runner(running, state)
            }))
        }

        fn still_running() -> Step {
            unfinished(json!([{"task": "r.task", "state": "running"}]), false)
        }

        fn unfinished(waiting_on: Value, judgment_pending: bool) -> Step {
            Step::answer(json!({"run": {"state": "open", "jobs": [{"state": "active",
                "waiting_on": waiting_on, "judgment_pending": judgment_pending}]}}))
        }

        /// 러너를 켠 호스트를 모르면(옛 기록, 이 머신의 재시작 전 기록) 새로 접속했을 때 한 번 켜고 적는다.
        /// 켜지 못했으면 다시 요청하되 조회마다 하지 않고, 켠 뒤에는 되풀이하지 않는다.
        #[test]
        fn a_run_met_on_a_new_connection_gets_its_runner_started_once() {
            let at = Placing::at();
            let steps = vec![
                still_running(),
                host("first"),
                Step::Error(-32065, "queue full".into()),
                // 방금 실패했으므로 이번 조회에서는 묻지 않는다.
                still_running(),
                still_running(),
                host("first"),
                start(false, "stopping"),
                still_running(),
                host("first"),
                start(true, "running"),
                still_running(),
                host("first"),
            ];
            reopened(steps, |pilot, link| {
                // 기한은 시험이 정한다. 실제로 지난 시간에 기대지 않는다.
                let mut look = |at: &Placed, due: bool| {
                    let before = std::time::Instant::now();
                    let next = (!due).then(|| before + Duration::from_secs(3600));
                    pilot.runner.next.set(next);
                    let seen = pilot.watch(at, &Stand::At(at.clone()), link);
                    let next = pilot.runner.next.get().expect("the next check is set");
                    assert!(next >= before + RETRY_EVERY);
                    seen
                };
                assert_eq!(look(&at, true), Ok(None));
                assert_eq!(look(&at, false), Ok(None));
                assert_eq!(look(&at, true), Ok(None));
                let on = Placed {
                    runner_on: Some("first".into()),
                    ..at.clone()
                };
                assert_eq!(look(&at, true), Ok(Some(Stand::At(on.clone()))));
                let Status::Working(shown) = pilot.board.read() else {
                    panic!("the board stays at work");
                };
                assert_eq!(shown["runner_instance"], "first");
                assert_eq!(look(&on, true), Ok(None));
            });
            // 끝난 task 의 판정만 남은 실행도 runner 가 있어야 끝난다.
            let steps = vec![
                unfinished(json!([]), true),
                host("first"),
                start(true, "running"),
            ];
            reopened(steps, |pilot, link| {
                let next = pilot.watch(&at, &Stand::At(at.clone()), link);
                assert!(matches!(next, Ok(Some(Stand::At(_)))), "{next:?}");
            });
        }

        /// id 를 주지 않는 호스트는 새로 접속했을 때만 한 번 켠다.
        #[test]
        fn a_host_without_an_id_gets_its_runner_started_once_per_connection() {
            let nameless = || Step::answer(json!({"version": "0"}));
            let at = Placing::at();
            let stand = Stand::At(at.clone());
            let steps = vec![
                still_running(),
                nameless(),
                start(true, "running"),
                still_running(),
                nameless(),
            ];
            reopened(steps, |pilot, link| {
                assert_eq!(pilot.watch(&at, &stand, link), Ok(Some(stand.clone())));
                pilot.runner.next.set(None);
                assert_eq!(pilot.watch(&at, &stand, link), Ok(None));
            });
        }

        /// 접수 응답을 잃은 제출의 실행을 찾았으면 그 실행을 지켜보는 쪽이 러너를 켤지 정한다. 시작하지 않은
        /// 것으로 적힌 실행이면 켜지 않고, 끝난 실행이면 호스트를 묻지 않고 결과를 받는다.
        #[test]
        fn a_run_found_by_its_key_is_watched_before_its_runner_is_started() {
            let sent = Target {
                runner_on: Some("first".into()),
                ..sent()
            };
            let found = || Step::answer(json!({"workflows": [{"id": "w:abc"}], "unreadable": []}));
            let taken_up = |steps: Vec<Step>| {
                reopened(steps, |pilot, link| {
                    let next = pilot.claim(&sent, &Stand::Maybe(sent.clone()), link);
                    let Ok(Some(stand @ Stand::At(_))) = next else {
                        panic!("{next:?}");
                    };
                    let Stand::At(at) = &stand else {
                        unreachable!();
                    };
                    pilot.watch(at, &stand, link)
                })
            };
            let ready = unfinished(json!([{"task": "r.task", "state": "ready"}]), false);
            assert_eq!(taken_up(vec![found(), ready]), Ok(None));

            let finished = Step::answer(json!({"run": {"state": "finished", "jobs": [
                {"state": "succeeded", "result": {"outputs": {"output": 7}}}]}}));
            let settled = Step::answer(json!({"deleted": []}));
            let done = taken_up(vec![found(), finished, settled]);
            assert!(
                matches!(&done, Err(Status::Done(v, _)) if v == &json!(7)),
                "{done:?}"
            );

            assert_eq!(
                taken_up(vec![found(), still_running(), host("first")]),
                Ok(None)
            );
            let steps = vec![
                found(),
                still_running(),
                host("second"),
                start(true, "running"),
            ];
            let Ok(Some(Stand::At(at))) = taken_up(steps) else {
                panic!("the runner was started on the new host");
            };
            assert_eq!(at.runner_on.as_deref(), Some("second"));
        }

        /// id 를 주지 않는 호스트에서 찾은 실행도 새로 접속한 것이라 한 번 켠다.
        #[test]
        fn a_run_found_on_a_host_without_an_id_gets_its_runner_started_once() {
            let nameless = || Step::answer(json!({"version": "0"}));
            let steps = vec![
                Step::answer(json!({"workflows": [{"id": "w:abc"}], "unreadable": []})),
                still_running(),
                nameless(),
                start(true, "running"),
                still_running(),
                nameless(),
            ];
            reopened(steps, |pilot, link| {
                let next = pilot.claim(&sent(), &Stand::Maybe(sent()), link);
                let Ok(Some(Stand::At(at))) = next else {
                    panic!("{next:?}");
                };
                let stand = Stand::At(at.clone());
                assert_eq!(pilot.watch(&at, &stand, link), Ok(Some(stand.clone())));
                pilot.runner.next.set(None);
                assert_eq!(pilot.watch(&at, &stand, link), Ok(None));
            });
        }

        /// 러너를 켠 호스트가 적힌 실행을 본다. 앞의 접속이 살아 있으면 `linked` 다.
        fn watched_after_starting_on(host: &str, linked: bool, steps: Vec<Step>) {
            let mut status = Placing::at().status("running");
            status["runner_instance"] = json!(host);
            let stand = Stand::of(&status);
            let Stand::At(at) = &stand else {
                panic!("{stand:?}");
            };
            reopened(steps, |pilot, link| {
                *link = linked.then(|| Reach::Here(pilot.here.unwrap().clone()));
                assert!(pilot.watch(at, &stand, link).is_ok());
            });
        }

        /// 같은 주소에서 다시 뜬 호스트는 조회가 한 번도 실패하지 않아도 알아본다.
        #[test]
        fn a_host_replaced_behind_the_same_address_gets_its_runner_started() {
            let steps = vec![still_running(), host("second"), start(true, "running")];
            watched_after_starting_on("first", true, steps);
        }

        /// 같은 호스트면 접속이 끊겼다 이어졌어도 켜지 않는다. 사람이 멈춘 러너일 수 있다.
        #[test]
        fn a_new_connection_to_the_same_host_does_not_start_its_runner_again() {
            watched_after_starting_on("first", false, vec![still_running(), host("first")]);
        }

        /// 러너가 멈추는 중이거나 스레드를 만들지 못하면 그 머신은 오류 없이 `running: false` 로 답한다.
        #[test]
        fn a_runner_is_started_only_when_the_machine_says_it_runs() {
            for (answer, started) in [
                (runner(true, "running"), true),
                (runner(false, "stopping"), false),
                (runner(false, "stopped"), false),
                (json!({}), true),
            ] {
                let (reach, scripted) = machine(vec![Step::answer(answer.clone())]);
                assert_eq!(start_runner(&reach, 4).is_ok(), started, "{answer}");
                scripted.assert_all_steps_used();
            }
        }

        /// 아직 시작하지 않은 것으로 적힌 task 는, 시작한 뒤 기록하기 전에 꺼졌을 수 있어 켜지 않는다.
        #[test]
        fn a_run_whose_task_is_not_recorded_as_started_does_not_get_a_runner() {
            let at = sent().accepted_as("w:abc");
            let stand = Stand::At(at.clone());
            let ready = json!([{"task": "r.task", "state": "ready"}]);
            reopened(vec![unfinished(ready, false)], |pilot, link| {
                assert_eq!(pilot.watch(&at, &stand, link), Ok(None));
            });
        }

        #[test]
        fn a_withdrawal_started_again_does_not_resend_a_refused_submission() {
            let f = Placing::new(Some(sent().status("unreachable")), None);
            let machine = Refusing::behind(&f, -32064, || {});
            assert!(!machine.withdraw(&f));
            assert_eq!(machine.submissions.load(Ordering::SeqCst), 1);
            let exec = HostExecutor::new(f.ctx.clone());
            let resend = Resend::Ran;
            assert_eq!(f.stand(&exec), Stand::Maybe(Target { resend, ..sent() }));
            assert!(machine.withdraw(&f));
            assert_eq!(machine.submissions.load(Ordering::SeqCst), 1);
        }

        /// 저장하지 못했으면 다음 시도에서 다시 저장한다.
        #[test]
        fn a_refusal_that_was_not_saved_is_saved_by_the_next_try() {
            let f = Placing::new(Some(sent().status("unreachable")), None);
            let (faults, stopping) = (f.faults.clone(), f.ctx.scope_stopping.clone());
            let machine = Refusing::behind(&f, -32063, move || {
                Faults::arm(&faults.key_reads, 1);
                stopping.store(false, Ordering::SeqCst);
            });
            assert!(!machine.withdraw(&f));
            assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
            assert_eq!(machine.submissions.load(Ordering::SeqCst), 1);
            let exec = HostExecutor::new(f.ctx.clone());
            let resend = Resend::KeyTaken;
            assert_eq!(f.stand(&exec), Stand::Maybe(Target { resend, ..sent() }));
        }

        /// 같은 task 의 새 회차가 handle 을 바꿔 썼으면 옛 회차의 답을 적지 않는다.
        #[test]
        fn a_refusal_is_not_written_over_the_handle_of_a_later_attempt() {
            let f = Placing::new(Some(sent().status("unreachable")), None);
            let (ctx, id) = (f.ctx.clone(), f.task.id.clone());
            let later = Target {
                key: "placed:later".into(),
                ..sent()
            };
            let handle = serde_json::to_value(polled(1, f.ticket.clone())).unwrap();
            let handle = with_placed(handle, &later.status("placing"));
            let machine = Refusing::behind(&f, -32064, move || {
                let value = handle_value(handle.clone(), Some("a later attempt"));
                let (scope, key) = (Scope::Workspace(1), handle_key(&id));
                ctx.with_store(|mem| {
                    mem.put(HOST_OWNER, &scope, &key, &value, &PutOpts::default())
                })
                .unwrap();
            });
            assert!(!machine.withdraw(&f));
            let exec = HostExecutor::new(f.ctx.clone());
            assert_eq!(f.stand(&exec), Stand::Maybe(later));
        }

        /// 러너가 없는 정리도 읽지 못한 handle 을 없는 것으로 보지 않는다.
        #[test]
        fn settling_keeps_a_handle_it_could_not_read() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            Faults::arm(&f.faults.key_reads, 1);
            assert!(!crate::runner_thread::settle_ended_task(&f.ctx, 1, &f.task));
            assert_eq!(f.holders(), 1);
        }

        #[test]
        fn an_attempt_is_not_started_while_an_earlier_handle_is_unread_or_the_task_has_ended() {
            let f = Placing::new(Some(Placing::at().status("running")), None);
            let mut exec = HostExecutor::new(f.ctx.clone());
            Faults::arm(&f.faults.key_reads, 1);
            assert!(matches!(exec.dispatch(&f.task), DispatchOutcome::Deferred));
            f.ctx.with_store(|mem| {
                mem.delete(
                    HOST_OWNER,
                    &Scope::Workspace(1),
                    &handle_key(&f.task.id),
                    None,
                )
                .unwrap();
                TaskStore::new(mem, HOST_OWNER, f.ctx.agent_seq.as_ref())
                    .cancel(1, &f.task.id, 1200)
                    .unwrap();
            });
            assert!(matches!(exec.dispatch(&f.task), DispatchOutcome::Deferred));
            assert!(exec.placements.is_empty());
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
