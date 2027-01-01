//! 맡긴 자리의 기록과 이어받기, 회수의 판단.

use tasty_network_nodes::Needs;
use tasty_network_nodes::placement::{Failure, Found, Stop, Submitted};

use super::fake::*;
use super::*;

fn sent() -> Target {
    Target {
        runner_on: None,
        ..sent_to("a")
    }
}

#[test]
fn a_recorded_status_names_where_the_run_is_and_waiting_names_nowhere() {
    let placed = sent().accepted();
    assert_eq!(Placed::from_status(&placed.status("running")), Some(placed));
    let on = Target {
        runner_on: Some("first".into()),
        ..sent()
    };
    assert_eq!(Target::from_status(&on.status("placing")), Some(on.clone()));
    let placed = on.accepted();
    assert_eq!(placed.runner_on.as_deref(), Some("first"));
    assert_eq!(Placed::from_status(&placed.status("running")), Some(placed));
    assert_eq!(
        Placed::from_status(&json!({"state": "waiting", "reason": "box: busy"})),
        None
    );
}

#[test]
fn a_run_that_was_never_admitted_is_told_apart_from_a_failed_one() {
    let ended =
        |error: &str| json!({"task_runs": {"tr-1": {"state": {"kind": "failed", "error": error}}}});
    let busy = "admission_busy: the machine budget is not available";
    assert_eq!(not_admitted(&ended(busy)).as_deref(), Some(busy));
    assert_eq!(not_admitted(&ended("exit code 1")), None);
    assert_eq!(
        not_admitted(&json!({"workflow": {"state": "finished"}})),
        None
    );
}

/// 읽을 수 없는 자원 요청은 기다려도 풀리지 않는다.
#[test]
fn placing_fails_at_once_when_the_request_cannot_be_read() {
    let network = Arc::new(FakeNetwork::default());
    let mut params = params();
    params["tasks"][0]["resources"] = json!({"disk": "1"});
    let choice = nodes::place("k", &params, Some(&ways(&network)), &|_| true);
    assert!(choice.is_err_and(|why| why.contains("disk")));
    let asked: Vec<(Needs, bool)> = std::mem::take(&mut network.asked.lock().unwrap());
    assert!(asked.is_empty(), "{asked:?}");
}

/// 맡은 머신의 답은 정의를 받지 않았을 때만 거절이다.
#[test]
fn a_submission_is_refused_only_when_the_definition_is() {
    let of = |answer| {
        let network = Arc::new(FakeNetwork {
            submits: answers(vec![answer]),
            ..Default::default()
        });
        submit(&node(&network), &sent(), &params())
    };
    let unknown = answered(-32603, Some(json!({"outcome": "unknown"})));
    assert!(matches!(of(Err(unknown)), Handed::Unknown(_)));
    assert!(matches!(of(Err(no_answer())), Handed::Unknown(_)));
    assert!(matches!(of(Err(full())), Handed::NotTaken(_)));
    for unstored in [
        answered(
            -32603,
            Some(json!({"storage_failure": "busy", "writer": "saturated"})),
        ),
        answered(
            -32603,
            Some(json!({"storage_failure": "other", "writer": "closed"})),
        ),
        // 트랜잭션을 시작하지 못했다.
        answered(-32603, Some(json!({"storage_failure": "io"}))),
        says(-32603, "memory: quota_exceeded", None),
        says(-32007, "quota_exceeded (regular): used 9, limit 8", None),
    ] {
        assert!(matches!(of(Err(unstored)), Handed::Busy(_)));
    }
    assert!(matches!(
        of(Err(answered(-32602, None))),
        Handed::Refused(_)
    ));
    assert!(matches!(of(Ok(Submitted::Accepted)), Handed::Accepted(_)));
    // 실제 호스트가 디스크가 찼을 때 내는 답.
    let stored: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/attach_common/unstored_submission.json"
    ))
    .unwrap();
    let message = stored["message"].as_str().unwrap();
    let failure = says(stored["code"].as_i64().unwrap(), message, None);
    assert!(matches!(of(Err(failure)), Handed::Busy(_)));
}

fn full() -> Failure {
    answered(-32065, None)
}

/// 저장했는지 모른다는 저장 실패. 본문이나 commit 에서 실패한 제출이 받는 답이다.
fn maybe_stored(failure: &str) -> Failure {
    let data = json!({"storage_failure": failure, "outcome": "unknown"});
    answered(-32603, Some(data))
}

#[test]
fn a_submission_whose_storage_is_in_doubt_is_settled_by_one_lookup() {
    let of = |lookup| {
        let network = Arc::new(FakeNetwork {
            submits: answers(vec![Err(maybe_stored("disk_full"))]),
            finds: answers(vec![lookup]),
            ..Default::default()
        });
        let handed = submit(&node(&network), &sent(), &params());
        assert_eq!(network.calls(), ["submit id-a k", "find id-a k"]);
        handed
    };
    assert!(matches!(of(Ok(Found::Absent)), Handed::Busy(_)));
    let Handed::Accepted(at) = of(Ok(Found::Here)) else {
        panic!("the stored run was not taken over");
    };
    assert_eq!(at, sent().accepted());
    assert!(matches!(of(Err(full())), Handed::Unknown(_)));
}

#[test]
fn a_passing_error_while_watching_keeps_the_place() {
    for error in [
        full(),
        no_answer(),
        answered(-32061, None),
        answered(-32602, None),
        maybe_stored("io"),
        answered(-32603, Some(json!({"storage_failure": "busy"}))),
        answered(-32603, Some(json!({"outcome": "unknown"}))),
        // 실행 기록은 있지만 해석하지 못했다.
        answered(-32603, None),
    ] {
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![Err(error)]),
            ..Default::default()
        });
        let at = sent().accepted();
        let stand = Stand::At(at.clone());
        let (next, shown) = piloted(&network, &params(), |pilot| {
            pilot.wait_for_result(&at, &stand)
        });
        assert_eq!(next, Ok(None));
        assert_eq!(shown["state"], "unreachable");
        assert_eq!(Stand::of(&shown), stand);
    }
}

/// 접수했는지 모르는 제출을 회수할 때 맡은 머신이 내는 답.
#[derive(Default)]
struct Answers {
    finds: Vec<Result<Found, Failure>>,
    holds: Vec<Result<bool, Failure>>,
    submits: Vec<Result<Submitted, Failure>>,
}

/// 정해 둔 답을 모두 써야 한다.
fn left_by(sent: &mut Target, answered: Answers) -> Result<Option<Placed>, Failure> {
    let (finds, holds, submits) = (
        answered.finds.len(),
        answered.holds.len(),
        answered.submits.len(),
    );
    let network = Arc::new(FakeNetwork {
        finds: answers(answered.finds),
        holds: answers(answered.holds),
        submits: answers(answered.submits),
        ..Default::default()
    });
    let found = withdraw::accepted_run(&node(&network), sent, &params(), &mut |_| {});
    let calls = network.calls();
    let asked = |what: &str| calls.iter().filter(|call| call.starts_with(what)).count();
    assert_eq!(
        (asked("find"), asked("hold"), asked("submit")),
        (finds, holds, submits),
        "{calls:?}"
    );
    found
}

fn absent() -> Result<Found, Failure> {
    Ok(Found::Absent)
}

fn unreadable() -> Result<Found, Failure> {
    Ok(Found::Unreadable("w-1".into()))
}

/// 앞의 제출이 저장하지 못한 채 끝났으면 회수할 실행이 없다.
#[test]
fn a_withdrawal_ends_when_the_submission_was_not_stored() {
    let find = |lookup| {
        left_by(
            &mut sent(),
            Answers {
                finds: vec![absent(), lookup],
                holds: vec![Ok(false)],
                submits: vec![Err(maybe_stored("disk_full"))],
            },
        )
    };
    assert_eq!(find(absent()), Ok(None));
    assert_eq!(find(Ok(Found::Here)), Ok(Some(sent().accepted())));
    assert!(find(Err(full())).is_err());
    assert!(find(unreadable()).is_err());
}

/// 읽지 못한 기록이 이 제출의 실행일 수 있다. 어느 차례의 조회에서든 실행이 없다고 하지 않는다.
#[test]
fn a_withdrawal_does_not_take_an_unreadable_record_for_no_run() {
    let looked = |sent: &mut Target, finds, holds| {
        let submits = vec![];
        left_by(
            sent,
            Answers {
                finds,
                holds,
                submits,
            },
        )
    };
    assert!(looked(&mut sent(), vec![unreadable()], vec![]).is_err());
    let after = looked(&mut sent(), vec![absent(), unreadable()], vec![Ok(true)]);
    assert!(after.is_err());
    let mut ran = Target {
        resend: Resend::Ran,
        ..sent()
    };
    assert!(looked(&mut ran, vec![unreadable()], vec![]).is_err());
    assert_eq!(looked(&mut ran, vec![absent()], vec![]), Ok(None));
}

/// 키를 차지한 뒤에도 없을 때만 실행이 없다. 차지하는 사이 접수된 실행은 다시 찾은 조회에 나온다.
#[test]
fn a_submission_never_ran_only_once_its_key_is_taken() {
    let find = |finds, holds, submits| {
        left_by(
            &mut sent(),
            Answers {
                finds,
                holds,
                submits,
            },
        )
    };
    let here = || Ok(Found::Here);
    let run = Some(sent().accepted());
    assert_eq!(find(vec![here()], vec![], vec![]), Ok(run.clone()));
    assert_eq!(
        find(vec![absent(), absent()], vec![Ok(true)], vec![]),
        Ok(None)
    );
    assert_eq!(
        find(vec![absent(), here()], vec![Ok(true)], vec![]),
        Ok(run.clone())
    );
    // 그 머신이 아는 키면 같은 제출을 다시 보내 앞의 답을 받는다.
    let known = |answer| find(vec![absent()], vec![Ok(false)], vec![answer]);
    assert_eq!(known(Ok(Submitted::Accepted)), Ok(run));
    assert_eq!(known(Ok(Submitted::Busy)), Ok(None));
    assert!(known(Err(answered(-32061, None))).is_err());
    assert!(find(vec![absent()], vec![Err(full())], vec![]).is_err());
}

/// 다시 보내지 말라는 답을 받은 제출은 회수를 되풀이해도 다시 보내지 않는다.
#[test]
fn a_submission_answered_with_do_not_resend_is_only_looked_up_afterwards() {
    let refused = |code, lookup: Option<Result<Found, Failure>>| Answers {
        finds: [Some(absent()), lookup].into_iter().flatten().collect(),
        holds: vec![Ok(false)],
        submits: vec![Err(answered(code, None))],
    };
    let looked = |finds, holds| Answers {
        finds,
        holds,
        submits: vec![],
    };
    let (ran, taken) = (-32064, -32063);
    for (answer, expected) in [(Ok(Found::Here), Some(sent().accepted())), (absent(), None)] {
        assert_eq!(
            left_by(&mut sent(), refused(ran, Some(answer))),
            Ok(expected)
        );
    }
    let mut already = sent();
    assert!(left_by(&mut already, refused(ran, Some(Err(full())))).is_err());
    assert_eq!(
        left_by(&mut already, looked(vec![absent()], vec![])),
        Ok(None)
    );

    // 키를 쥔 것이 모양이 다른 앞의 제출일 수 있어, 직접 차지할 때까지 없다고 하지 않는다.
    let mut held = sent();
    assert!(left_by(&mut held, refused(taken, None)).is_err());
    assert!(left_by(&mut held, looked(vec![absent()], vec![Ok(false)])).is_err());
    let ours = looked(vec![absent(), absent()], vec![Ok(true)]);
    assert_eq!(left_by(&mut held, ours), Ok(None));
}

/// 실행 기록을 해석하지 못했다는 답은 실행이 없다는 답이 아니다.
#[test]
fn a_cancelled_run_is_over_only_when_the_machine_says_it_is_absent() {
    let cancelled = |view| {
        let network = Arc::new(FakeNetwork {
            cancels: answers(vec![Err(answered(-32603, None))]),
            reads: answers(vec![view]),
            ..Default::default()
        });
        withdraw::cancel_and_wait(&node(&network), &sent().accepted(), Stop::Run, &|| true)
    };
    for code in [-32603, -32602] {
        let unread = cancelled(Err(answered(code, None)));
        assert!(matches!(unread, withdraw::Step::Unknown(_)), "{unread:?}");
    }
    assert_eq!(cancelled(Ok(None)), withdraw::Step::Over);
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
    let read = |status: Value| Stand::recorded(&handle_with(Some(status)));
    assert_eq!(Stand::recorded(&handle_with(None)), Stand::Nowhere);
    assert_eq!(read(json!({"state": "placing"})), Stand::Nowhere);
    for state in ["placing", "unreachable"] {
        assert_eq!(read(sent().status(state)), Stand::Maybe(sent()));
    }
    for resend in [Resend::Ran, Resend::KeyTaken] {
        let sent = Target { resend, ..sent() };
        assert_eq!(read(sent.status("unreachable")), Stand::Maybe(sent));
    }
    let at = sent().accepted();
    assert_eq!(read(at.status("unreachable")), Stand::At(at));
    let waiting = json!({"state": "waiting", "reason": "box: busy"});
    assert_eq!(read(waiting), Stand::Nowhere);
    let other = json!({"kind": "polled_dispatch", "data": {"poll_method": "agent.other"}});
    let other = with_placed(other, &sent().status("placing"));
    assert_eq!(Stand::recorded(&other), Stand::Nowhere);
}

#[test]
fn a_known_place_is_not_replaced_by_a_record_that_names_none() {
    let placing = Stand::Nowhere.working();
    let waiting = json!({"state": "waiting", "reason": "box: busy"});
    for stand in [Stand::Maybe(sent()), Stand::At(sent().accepted())] {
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

/// 맡은 머신이 해석하지 못한 실행 기록이 있으면, 그 기록이 이 제출의 실행일 수 있다.
#[test]
fn a_submission_is_not_sent_again_while_a_run_record_is_unreadable() {
    let network = Arc::new(FakeNetwork {
        finds: answers(vec![unreadable()]),
        ..Default::default()
    });
    let stand = Stand::Maybe(sent());
    let (next, shown) = piloted(&network, &params(), |pilot| pilot.claim(&sent(), &stand));
    assert_eq!(next, Ok(None));
    assert_eq!(shown["state"], "unreachable");
    assert_eq!(Stand::of(&shown), stand);
    assert_eq!(network.calls(), ["expect id-a k", "find id-a k"]);
}

mod runner_on_the_machine {
    use super::*;

    fn on(host: &str) -> Placed {
        Placed {
            runner_on: Some(host.into()),
            ..sent().accepted()
        }
    }

    /// 상태를 물을 때가 된 것으로 하고 한 걸음 본다. 그동안의 호스트 조회와 러너 켜기를 함께 돌려준다.
    fn look(
        network: &FakeNetwork,
        pilot: &Pilot<'_>,
        at: &Placed,
    ) -> (Result<Option<Stand>, Status>, Vec<String>) {
        network.calls();
        pilot.waiting.look_at.set(None);
        let next = pilot.wait_for_result(at, &Stand::At(at.clone()));
        let mut calls = network.calls();
        calls.retain(|call| call.starts_with("instance") || call.starts_with("start"));
        (next, calls)
    }

    const ASKED: &str = "instance id-a";
    const STARTED: &str = "start id-a";

    /// 켜지 못했으면 다음에 상태를 물을 때 다시 하고, 켠 뒤에는 켠 호스트를 적고 되풀이하지 않는다.
    #[test]
    fn a_runner_that_did_not_start_is_started_again_and_then_left_alone() {
        let running = || view(json!({"kind": "running"}));
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![running(), running(), running(), running()]),
            instances: answers(vec![Err(full())]),
            starts: answers(vec![Err(no_answer())]),
            ..Default::default()
        });
        let at = sent().accepted();
        let ((), shown) = piloted(&network, &params(), |pilot| {
            let look = |at: &Placed| look(&network, pilot, at);
            assert_eq!(look(&at), (Ok(None), vec![ASKED.into()]));
            let asked = vec![ASKED.to_string(), STARTED.to_string()];
            assert_eq!(look(&at), (Ok(None), asked.clone()));
            let started = Ok(Some(Stand::At(on("first"))));
            assert_eq!(look(&at), (started, asked));
            assert_eq!(look(&on("first")), (Ok(None), vec![ASKED.into()]));
        });
        assert_eq!(shown["state"], "running");
    }

    /// 같은 주소에서 다시 뜬 호스트는 조회가 한 번도 실패하지 않아도 알아본다. 맡은 머신은 시작했는지 모르는
    /// task 를 결과 불명으로 끝내므로, 시작하지 않은 것으로 적힌 task 도 러너를 켜야 나아간다. 같은 호스트의
    /// 멈춘 러너는 사람이 멈춘 것일 수 있어 켜지 않는다.
    #[test]
    fn a_runner_is_started_only_on_a_host_that_was_replaced() {
        for state in ["running", "ready"] {
            for (now, asked) in [("first", vec![ASKED]), ("second", vec![ASKED, STARTED])] {
                let network = Arc::new(FakeNetwork {
                    reads: answers(vec![view(json!({ "kind": state }))]),
                    instances: answers(vec![Ok(now)]),
                    ..Default::default()
                });
                let ((next, calls), shown) = piloted(&network, &params(), |pilot| {
                    look(&network, pilot, &on("first"))
                });
                let replaced = (now == "second").then(|| Stand::At(on("second")));
                assert_eq!(next, Ok(replaced));
                assert_eq!(calls, asked);
                assert_eq!(shown["runner_instance"], now);
            }
        }
    }

    /// 접수 응답을 잃은 제출의 실행을 찾았으면 결과를 기다리는 쪽이 상태를 읽고 러너를 켤지 정한다. 끝난
    /// 실행이면 호스트를 묻지 않고 결과를 받는다.
    #[test]
    fn a_run_found_by_its_key_is_watched_before_its_runner_is_started() {
        let sent = sent_to("a");
        let taken_up = |now, came: bool| {
            let network = Arc::new(FakeNetwork {
                finds: answers(vec![Ok(Found::Here)]),
                reads: answers(vec![view(json!({"kind": "running"}))]),
                instances: answers(vec![Ok(now)]),
                ..Default::default()
            });
            let (seen, _) = piloted(&network, &params(), |pilot| {
                let next = pilot.claim(&sent, &Stand::Maybe(sent.clone()));
                assert_eq!(next, Ok(Some(Stand::At(sent.accepted()))));
                assert_eq!(network.calls(), ["expect id-a k", "find id-a k"]);
                if came {
                    *network.ended.lock().unwrap() = Some(succeeded());
                }
                look(&network, pilot, &sent.accepted())
            });
            seen
        };
        let done = Err(Status::Done(json!(7), None, Remote::Gone));
        assert_eq!(taken_up("first", true), (done, vec![]));
        assert_eq!(taken_up("first", false), (Ok(None), vec![ASKED.into()]));
        let started = Ok(Some(Stand::At(on("second"))));
        let asked = vec![ASKED.to_string(), STARTED.to_string()];
        assert_eq!(taken_up("second", false), (started, asked));
    }
}

mod held {
    use std::time::Instant;

    use tasty_agent::TaskState;
    use tasty_agent::runner::{DispatchOutcome, RunnerLoop, TaskExecutor};
    use tasty_memory::testing::faults::{Faults, FaultyStore};

    use super::*;
    use crate::pool::fixture as pool_fixture;
    use crate::runner_host::HANDLE_KEY_PREFIX;
    use crate::runner_host::RunnerContext;
    use crate::test_runs::{run_of, started};

    /// 정해 둔 답을 내는 네트워크 없이 도는 러너. 회수와 맡기는 스레드가 닿을 곳이 없다.
    fn context(memory: Arc<Mutex<dyn tasty_memory::MemoryStorage>>) -> RunnerContext {
        RunnerContext {
            scope_stopping: Arc::new(AtomicBool::new(false)),
            memory: tasty_memory::writer::MemoryAccess::inline(memory),
            host_ipc: Arc::default(),
            network: Arc::default(),
            task_waker_hub: Arc::new(crate::task_waker::TaskWakerHub::new()),
            hook_task_waits: Arc::new(crate::hook_wait::HookTaskWaits::new()),
            agent_turns: Default::default(),
            completion: Arc::new(crate::completion::fixture::Resolver::default()),
            report_limits: Default::default(),
            budget: Default::default(),
            pools: Default::default(),
            host_dispatch_timeout: crate::runner_host::HOST_DISPATCH_TIMEOUT,
            workflow_workspace: Default::default(),
            run_root: crate::test_runs::run_root(),
        }
    }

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
        fn new(handle_status: Option<Value>) -> Self {
            Self::with_params(handle_status, json!({}))
        }

        fn with_params(handle_status: Option<Value>, command_params: Value) -> Self {
            let faults = Arc::new(Faults::default().reading(HANDLE_KEY_PREFIX));
            let ctx = context(Arc::new(Mutex::new(FaultyStore::new(faults.clone()))));
            let pool_defs = tempfile::tempdir().unwrap();
            pool_fixture::define_slots(&ctx.pools, pool_defs.path(), "gpu", 1);
            let ticket = json!({"key": "k", "params": params()});
            let record = {
                let handle = serde_json::to_value(polled(1, ticket.clone())).unwrap();
                handle_status.map_or(handle.clone(), |status| with_placed(handle, &status))
            };
            let task = ctx.with_store(|mem| {
                let run = run_of(
                    "tr-placed",
                    json!({"command": {"kind": "custom", "ipc_method": placed::RUN_METHOD,
                           "params": command_params}}),
                );
                let task = started(&mut *mem, pool_fixture::wants(run, "gpu", "gpu"));
                let id = task.id.clone();
                pool_fixture::task_takes(&ctx.pools, "gpu", 1, &id);
                let attempt = task.attempt.as_ref().map(|a| a.id.clone());
                let value = handle_value(record, attempt.as_deref());
                mem.put(
                    HOST_OWNER,
                    &Scope::Global,
                    &handle_key(&id),
                    &crate::runner_host::store_keys::with_workspace(&value, 1),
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
            sent().accepted()
        }

        fn restored(&self) -> HostExecutor {
            let mut exec = HostExecutor::new(self.ctx.clone());
            exec.adopt_restored_run(1, &self.task);
            exec
        }

        /// 저장소의 task 를 `state` 로 끝낸다. 러너는 끝난 task 의 회차를 놓는다. 끝나지 않은 task 의
        /// 요소는 회차를 놓아도 그 task 에 남으므로, 요소가 남는 이유를 가리려면 먼저 끝낸다.
        fn ends(&self, state: TaskState) {
            self.ctx.with_store(|mem| {
                TaskStore::new(mem, HOST_OWNER)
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

    #[test]
    fn placed_questions_keep_session_ids_only_on_the_host_that_owns_them() {
        use tasty_agent::task::input_wait::question_view;
        let mut params = params();
        params["definition"]["jobs"][0]["graph"]["tasks"][0]["task"]["command"] = json!({
            "kind":"agent","provider":"claude","session":{"kind":"new"},"instruction":"review"
        });
        let view = |surface| {
            json!({
                "workflow":{"state":"running","jobs":[{"slots":[{"id":"task","task_run":"tr-1"}]}]},
                "task_runs":{"tr-1":{"activity":{"phase":"awaiting_input"},
                    "awaiting_input_since":12,"surface_id":surface}}
            })
        };
        for machine in ["far", "here"] {
            let f = Placing::with_params(None, params.clone());
            let ticket = json!({"attempt":f.task.attempt.as_ref().unwrap().id});
            let network = Arc::new(FakeNetwork {
                reads: answers(vec![Ok(Some(view(7))), Ok(Some(view(8)))]),
                ..Default::default()
            });
            let at = accepted_on(machine);
            piloted(&network, &params, |pilot| {
                for surface in [7, 8] {
                    pilot.waiting.look_at.set(None);
                    assert_eq!(pilot.wait_for_result(&at, &Stand::At(at.clone())), Ok(None));
                    pilot.board.record_questions(&f.ctx, &f.task.id, &ticket);
                    let task = f
                        .ctx
                        .with_store(|mem| TaskStore::locate(mem, &f.task.id).unwrap().unwrap().0);
                    let question = question_view(&task, 20).unwrap();
                    let saved = serde_json::to_value(&task.attempt.unwrap().remote_waits).unwrap();
                    let expected = (machine == "here").then_some(json!(surface));
                    assert_eq!(saved["task"].get("surface_id"), expected.as_ref());
                    assert_eq!(question.get("surface_id"), expected.as_ref());
                }
            });
        }
    }

    #[test]
    fn a_bundle_keeps_the_last_questions_when_the_next_read_fails() {
        let mut params = params();
        params["inputs"] = json!({});
        let f = Placing::with_params(None, params.clone());
        let ticket = json!({"attempt":f.task.attempt.as_ref().unwrap().id});
        let view = json!({
            "workflow":{"state":"running","jobs":[{"slots":[{"id":"a/b","task_run":"tr-1"}]}]},
            "task_runs":{"tr-1":{"state":{"kind":"running"},"activity":{"phase":"awaiting_input"},
                "input_wait":{"wait_id":"1.1","prompt":"ship?","source":"declared","opened_at":12}}}
        });
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![Ok(Some(view)), Err(no_answer())]),
            ..Default::default()
        });
        let at = accepted_on("a");
        piloted(&network, &params, |pilot| {
            for _ in 0..2 {
                pilot.waiting.look_at.set(None);
                assert_eq!(pilot.wait_for_result(&at, &Stand::At(at.clone())), Ok(None));
                pilot.board.record_questions(&f.ctx, &f.task.id, &ticket);
                let task = f
                    .ctx
                    .with_store(|mem| TaskStore::locate(mem, &f.task.id).unwrap().unwrap().0);
                assert_eq!(
                    tasty_agent::task::input_wait::question_key(&task).as_deref(),
                    Some("1:a/b/1.1")
                );
            }
        });
    }

    /// workspace·task·회차의 id 는 같은 머신에 맡기는 다른 Tasty 에서도 같을 수 있다. 그 Tasty 의 실행을
    /// 이어받거나 취소하지 않도록 키는 맡길 때마다 다르다.
    #[test]
    fn every_placement_of_the_same_attempt_has_a_key_of_its_own() {
        let f = Placing::new(None);
        let mut exec = HostExecutor::new(f.ctx.clone());
        let mut key = || {
            let DispatchHandle::PolledDispatch { poll_params, .. } =
                exec.place_on_network(&f.task, params()).unwrap()
            else {
                panic!("a placed task is polled");
            };
            poll_params["key"].as_str().unwrap().to_string()
        };
        let (one, other) = (key(), key());
        let attempt = dispatch_attempt(&f.task);
        assert!(one.contains(&attempt), "{one}");
        assert_ne!(one, other);
    }

    #[test]
    fn the_first_poll_after_a_restore_keeps_the_recorded_place() {
        let f = Placing::new(Some(Placing::at().status("running")));
        let mut exec = f.restored();
        let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
        assert!(matches!(outcome, PollOutcome::Active));
        assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
    }

    /// 맡긴 task 가 쥔 점유는 재시작 정리의 대상이 아니다. handle 을 읽지 못해도 실행이 남은 것으로 본다.
    #[test]
    fn a_restart_neither_fails_the_task_nor_returns_its_holdings() {
        let f = Placing::new(Some(Placing::at().status("running")));
        for unread in [0, 1] {
            Faults::arm(&f.faults.key_reads, unread);
            crate::runner_thread::purge_stale_agent_state_on_boot(&f.ctx, &[1]);
            assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
            let task = f
                .ctx
                .with_store(|mem| TaskStore::new(mem, HOST_OWNER).get(1, &f.task.id));
            assert_eq!(task.unwrap().unwrap().state, TaskState::Running);
            assert_eq!(f.holders(), 1);
        }
    }

    /// 다시 고르기를 기다리던 기록은 첫 조회 뒤에도 남는다. 또 꺼져도 거절을 받은 키를 다시 쓰지 않는다.
    #[test]
    fn a_restored_wait_stays_recorded_after_the_first_poll() {
        let waiting = json!({"state": "waiting", "reason": "busy"});
        let f = Placing::new(Some(waiting.clone()));
        let mut exec = f.restored();
        let outcome = exec.poll_network(&f.task.id, 1, &f.ticket);
        assert!(matches!(outcome, PollOutcome::Active));
        let (handle, _) = exec.stored_placement(1, &f.task.id).unwrap().unwrap();
        assert_eq!(
            waiting_status(&handle).map(|s| s["state"].clone()),
            Some(json!("waiting"))
        );
    }

    /// 거절을 받고 기다리다 꺼졌으면 다시 켠 뒤에는 새 키로 제출한다. 앞의 키로는 보관된 거절만 돌아온다.
    #[test]
    fn a_restored_wait_submits_under_a_new_key() {
        let f = Placing::new(Some(json!({"state": "waiting", "reason": "busy"})));
        let network = Arc::new(FakeNetwork {
            ready: vec!["a"],
            submits: answers(vec![Ok(Submitted::Accepted)]),
            reads: answers(vec![Err(no_answer())]),
            ..Default::default()
        });
        assert!(f.ctx.network.set(ways(&network)).is_ok());
        let mut exec = f.restored();
        let mut submitted = None;
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(10),
            Duration::from_millis(10),
            |_| {
                exec.poll_network(&f.task.id, 1, &f.ticket);
                let calls = network.calls();
                let sent = calls
                    .iter()
                    .find_map(|call| call.strip_prefix("submit id-a "));
                submitted = sent.map(str::to_string);
                submitted.is_some()
            },
        );
        let key = submitted.expect("a submission");
        assert!(key.starts_with("k:"), "{key}");
    }

    #[test]
    fn cancelling_before_the_first_poll_after_a_restore_keeps_the_holdings() {
        let f = Placing::new(Some(Placing::at().status("running")));
        let mut exec = f.restored();
        f.ends(TaskState::Cancelled);
        exec.release_permit(&f.task.id);
        assert_eq!(f.holders(), 1);
        assert_eq!(f.stand(&exec), Stand::At(Placing::at()));
    }

    #[test]
    fn a_task_that_was_never_handed_over_returns_its_holdings_at_once() {
        let f = Placing::new(Some(json!({"state": "waiting", "reason": "busy"})));
        let mut exec = f.restored();
        f.ends(TaskState::Cancelled);
        exec.release_permit(&f.task.id);
        assert_eq!(f.holders(), 0);
        assert!(exec.stored_placement(1, &f.task.id).unwrap().is_none());
    }

    #[test]
    fn an_unread_record_neither_places_again_nor_returns_the_holdings() {
        let f = Placing::new(Some(Placing::at().status("running")));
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
        let f = Placing::new(Some(Placing::at().status("running")));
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
        let f = Placing::new(Some(Placing::at().status("running")));
        let id = f.task.id.clone();
        let mut runner = RunnerLoop::new(f.restored());
        runner
            .running
            .insert(id.clone(), polled(1, f.ticket.clone()));
        let in_store = |work: &dyn Fn(&mut TaskStore<'_>)| {
            f.ctx
                .with_store(|mem| work(&mut TaskStore::new(mem, HOST_OWNER)));
        };
        in_store(&|store| {
            store.cancel(1, &id, 1200).unwrap();
            store.retry(1, &id, 1300).unwrap();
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
                    in_store(&|store| drop(store.set_state(1, id, state.clone(), now).unwrap()));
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

    /// 회수 중에 다시 보내지 말라는 답(`refusal`)을 내는 머신. 그 답을 낸 뒤 호스트가 꺼진다.
    struct Refusing(Arc<FakeNetwork>);

    impl Refusing {
        /// `on_refusal` 은 거절을 낼 때 부른다.
        fn behind(f: &Placing, refusal: i64, on_refusal: impl Fn() + Send + 'static) -> Self {
            let gone = || Err(Failure::NotSent("the host is off".into()));
            let network = Arc::new(FakeNetwork {
                submits: answers(vec![Err(answered(refusal, None))]),
                // 이미 실행됐다는 답이면 바로 다시 찾는다. 그때는 닿지 않는다.
                finds: answers(match refusal {
                    -32064 => vec![absent(), gone(), absent()],
                    _ => vec![absent(), absent()],
                }),
                holds: answers(vec![Ok(false), Ok(false)]),
                ..Default::default()
            });
            assert!(f.ctx.network.set(ways(&network)).is_ok());
            let stopping = f.ctx.scope_stopping.clone();
            let submitted = Cell::new(false);
            *network.hook.lock().unwrap() = Some(Box::new(move |call| {
                if call.starts_with("submit") {
                    submitted.set(true);
                    stopping.store(true, Ordering::SeqCst);
                    on_refusal();
                }
                // 답을 받은 뒤의 시도다. 여기까지 왔으면 그만둔다.
                if call.starts_with("hold") && submitted.get() {
                    stopping.store(true, Ordering::SeqCst);
                }
            }));
            Self(network)
        }

        /// 저장된 handle 을 새로 읽어 회수한다. 끝났는지와 그동안의 제출 수를 돌려준다.
        fn withdraw(&self, f: &Placing) -> (bool, usize) {
            f.ctx.scope_stopping.store(false, Ordering::SeqCst);
            let exec = HostExecutor::new(f.ctx.clone());
            let (handle, stand) = exec.stored_placement(1, &f.task.id).unwrap().unwrap();
            let over = withdraw::until_over(&f.ctx, 1, &f.task.id, &handle, stand);
            let calls = self.0.calls();
            let submitted = calls.iter().filter(|call| call.starts_with("submit"));
            (over, submitted.count())
        }
    }

    #[test]
    fn a_withdrawal_started_again_does_not_resend_a_refused_submission() {
        let f = Placing::new(Some(sent().status("unreachable")));
        let machine = Refusing::behind(&f, -32064, || {});
        assert_eq!(machine.withdraw(&f), (false, 1));
        let exec = HostExecutor::new(f.ctx.clone());
        let resend = Resend::Ran;
        assert_eq!(f.stand(&exec), Stand::Maybe(Target { resend, ..sent() }));
        assert_eq!(machine.withdraw(&f), (true, 0));
    }

    /// 저장하지 못했으면 다음 시도에서 다시 저장한다.
    #[test]
    fn a_refusal_that_was_not_saved_is_saved_by_the_next_try() {
        let f = Placing::new(Some(sent().status("unreachable")));
        let (faults, stopping) = (f.faults.clone(), f.ctx.scope_stopping.clone());
        let machine = Refusing::behind(&f, -32063, move || {
            Faults::arm(&faults.key_reads, 1);
            stopping.store(false, Ordering::SeqCst);
        });
        assert_eq!(machine.withdraw(&f), (false, 1));
        assert_eq!(f.faults.key_reads.load(Ordering::SeqCst), 0);
        let exec = HostExecutor::new(f.ctx.clone());
        let resend = Resend::KeyTaken;
        assert_eq!(f.stand(&exec), Stand::Maybe(Target { resend, ..sent() }));
    }

    /// 키를 적은 handle 이 그 키를 기다릴 때만 기다리는 것이다. 다시 고르며 덧붙인 키도 같은 task 실행의 것이다.
    #[test]
    fn a_placed_key_is_awaited_only_while_the_handle_of_its_task_names_it() {
        let first = ticket_key("tr-placed#1");
        let again = format!("{first}:1700000000000");
        for key in [&first, &again] {
            assert_eq!(task_run_of(key), Some("tr-placed"));
        }
        let sent = Target {
            key: again.clone(),
            ..sent()
        };
        for state in ["placing", "unreachable"] {
            let f = Placing::new(Some(sent.status(state)));
            let read = |key: &str| f.ctx.with_store(|mem| placed_key(&*mem, key)).unwrap();
            assert_eq!(read(&again), PlacedKey::Awaited);
            assert_eq!(read(&first), PlacedKey::Abandoned);
            assert_eq!(read("placed:tr-gone#1:ab"), PlacedKey::Abandoned);
        }
        // 아직 아무 데도 보내지 않은 회차는 어느 키도 기다리지 않는다.
        let f = Placing::new(None);
        let read = |key: &str| f.ctx.with_store(|mem| placed_key(&*mem, key)).unwrap();
        assert_eq!(read(&first), PlacedKey::Abandoned);
        for foreign in [
            "k",
            "placed:k",
            "placed:#1:ab",
            "placed:tr#x:ab",
            "placed:tr#1:",
        ] {
            assert_eq!(read(foreign), PlacedKey::Foreign, "{foreign}");
        }
    }

    /// 같은 task 의 새 회차가 handle 을 바꿔 썼으면 옛 회차의 답을 적지 않는다.
    #[test]
    fn a_refusal_is_not_written_over_the_handle_of_a_later_attempt() {
        let f = Placing::new(Some(sent().status("unreachable")));
        let (ctx, id) = (f.ctx.clone(), f.task.id.clone());
        let later = Target {
            key: "placed:later".into(),
            ..sent()
        };
        let handle = serde_json::to_value(polled(1, f.ticket.clone())).unwrap();
        let handle = with_placed(handle, &later.status("placing"));
        let machine = Refusing::behind(&f, -32064, move || {
            let value = handle_value(handle.clone(), Some("a later attempt"));
            let (scope, key) = (Scope::Global, handle_key(&id));
            ctx.with_store(|mem| mem.put(HOST_OWNER, &scope, &key, &value, &PutOpts::default()))
                .unwrap();
        });
        assert_eq!(machine.withdraw(&f), (false, 1));
        let exec = HostExecutor::new(f.ctx.clone());
        assert_eq!(f.stand(&exec), Stand::Maybe(later));
    }

    /// 러너가 없는 정리도 읽지 못한 handle 을 없는 것으로 보지 않는다.
    #[test]
    fn settling_keeps_a_handle_it_could_not_read() {
        let f = Placing::new(Some(Placing::at().status("running")));
        Faults::arm(&f.faults.key_reads, 1);
        assert!(!crate::runner_thread::settle_ended_task(&f.ctx, 1, &f.task));
        assert_eq!(f.holders(), 1);
    }

    #[test]
    fn an_attempt_is_not_started_while_an_earlier_handle_is_unread_or_the_task_has_ended() {
        let f = Placing::new(Some(Placing::at().status("running")));
        let mut exec = HostExecutor::new(f.ctx.clone());
        Faults::arm(&f.faults.key_reads, 1);
        assert!(matches!(exec.dispatch(&f.task), DispatchOutcome::Deferred));
        f.ctx.with_store(|mem| {
            mem.delete(HOST_OWNER, &Scope::Global, &handle_key(&f.task.id), None)
                .unwrap();
            TaskStore::new(mem, HOST_OWNER)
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
        let f = Placing::new(Some(sent().status("placing")));
        let mut exec = f.restored();
        let reported = tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(10),
            Duration::from_millis(10),
            |_| {
                exec.poll_network(&f.task.id, 1, &f.ticket);
                assert_eq!(f.stand(&exec), Stand::Maybe(sent()));
                f.ctx.with_store(|mem| {
                    let task = TaskStore::new(mem, HOST_OWNER)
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
