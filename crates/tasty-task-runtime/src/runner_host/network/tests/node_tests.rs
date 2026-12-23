//! 마스터가 네트워크의 머신에 맡기는 길의 기록과 판단.

use std::collections::{BTreeSet, VecDeque};

use tasty_network_nodes::placement::{Candidate, Choice as Chosen, Failure, Found, Submitted};
use tasty_network_nodes::{Needs, Progress, Report, WorkflowNodes, WorkflowResults};

use super::*;

type Answers<T> = Mutex<VecDeque<Result<T, Failure>>>;

/// 정해 둔 답을 차례로 주는 네트워크. 받은 요청을 적는다.
#[derive(Default)]
struct FakeNetwork {
    leaf: bool,
    ready: Vec<&'static str>,
    asked: Mutex<Vec<(Needs, bool)>>,
    submits: Answers<Submitted>,
    finds: Answers<Found>,
    reads: Answers<Option<Value>>,
    unreachable: Vec<&'static str>,
    expected: Mutex<BTreeSet<String>>,
    ended: Mutex<Option<Report>>,
    /// 다음 `wait` 동안 도착하는 결과.
    coming: Mutex<Option<Report>>,
    /// `done` 이 실패할 횟수.
    keeps: Mutex<u32>,
    unsettled: bool,
    on_the_way: Answers<bool>,
    calls: Mutex<Vec<String>>,
}

impl FakeNetwork {
    fn heard(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

fn next<T>(answers: &Answers<T>) -> Result<T, Failure> {
    answers
        .lock()
        .unwrap()
        .pop_front()
        .expect("an expected request")
}

fn answers<T>(all: Vec<Result<T, Failure>>) -> Answers<T> {
    Mutex::new(all.into())
}

impl WorkflowNodes for FakeNetwork {
    fn is_master(&self) -> bool {
        !self.leaf
    }

    fn choose(&self, needs: &Needs, only_here: bool) -> Result<Chosen, String> {
        self.asked.lock().unwrap().push((needs.clone(), only_here));
        Ok(Chosen {
            ready: self
                .ready
                .iter()
                .map(|name| Candidate {
                    device_id: format!("id-{name}"),
                    name: (*name).to_string(),
                })
                .collect(),
            notes: vec!["far: full".into()],
        })
    }

    fn submit(&self, node: &str, key: &str, workflow: &Value) -> Result<Submitted, Failure> {
        assert!(workflow["definition"].is_object() || workflow["workflow"].is_object());
        self.heard(format!("submit {node} {key}"));
        next(&self.submits)
    }

    fn find(&self, node: &str, key: &str) -> Result<Found, Failure> {
        self.heard(format!("find {node} {key}"));
        next(&self.finds)
    }

    fn read(&self, node: &str, key: &str) -> Result<Option<Value>, Failure> {
        self.heard(format!("read {node} {key}"));
        next(&self.reads)
    }

    fn cancel(&self, node: &str, key: &str) -> Result<(), Failure> {
        self.heard(format!("cancel {node} {key}"));
        Ok(())
    }

    fn settled(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("settled {node} {key}"));
        Ok(!self.unsettled)
    }

    fn hold_key(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("hold {node} {key}"));
        Ok(true)
    }

    fn instance(&self, node: &str) -> Result<Option<String>, Failure> {
        if self.unreachable.contains(&node) {
            return Err(Failure::NotSent("the hub is down".into()));
        }
        Ok(Some("first".into()))
    }

    fn start_runner(&self, _node: &str) -> Result<(), Failure> {
        Ok(())
    }
}

impl WorkflowResults for FakeNetwork {
    fn expect(&self, node: &str, key: &str) -> Result<(), String> {
        self.heard(format!("expect {node} {key}"));
        self.expected.lock().unwrap().insert(key.into());
        Ok(())
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        if !self.expected.lock().unwrap().contains(key) {
            return Ok(Progress::NotExpected);
        }
        let ended = self.ended.lock().unwrap().clone();
        Ok(ended.map_or(Progress::Open(None), Progress::Ended))
    }

    fn wait(&self, key: &str, _: Duration) -> Result<Progress, String> {
        self.heard(format!("wait {key}"));
        if let Some(report) = self.coming.lock().unwrap().take() {
            *self.ended.lock().unwrap() = Some(report);
        }
        self.progress(key)
    }

    fn on_the_way(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("way {node} {key}"));
        next(&self.on_the_way)
    }

    fn done(&self, key: &str) -> Result<(), String> {
        self.heard(format!("done {key}"));
        let mut keeps = self.keeps.lock().unwrap();
        if *keeps > 0 {
            *keeps -= 1;
            return Err("the disk is full".into());
        }
        self.expected.lock().unwrap().remove(key);
        Ok(())
    }
}

fn ways(network: &Arc<FakeNetwork>) -> Network {
    Network {
        nodes: network.clone(),
        results: network.clone(),
    }
}

fn params() -> Value {
    json!({
        "labels": ["os.linux"], "resources": {"cpu": "2", "memory": "1Gi"}, "pools": ["gpu"],
        "definition": {"contract_version": 2,
            "jobs": [{"id": placed::REMOTE_TASK, "graph": {"tasks": [{"id": placed::REMOTE_TASK,
                "task": {"command": {"kind": "run", "command": ["true"]}}}]}}]}
    })
}

fn placed_on(network: FakeNetwork, announce: bool) -> (Arc<FakeNetwork>, Result<Choice, String>) {
    let network = Arc::new(network);
    let ways = ways(&network);
    let choice = place("k", &params(), None, Some(&ways), &|_| announce);
    (network, choice)
}

fn stand(choice: Result<Choice, String>) -> Stand {
    match choice {
        Ok(Choice::Stand(stand, _)) => stand,
        Ok(_) => panic!("the workflow has no place"),
        Err(why) => panic!("{why}"),
    }
}

fn sent_to(name: &str) -> Target {
    Target {
        machine: name.into(),
        device: Some(format!("id-{name}")),
        key: "k".into(),
        resend: Resend::Allowed,
        runner_on: Some("first".into()),
    }
}

fn accepted_on(name: &str) -> Placed {
    sent_to(name).accepted_by(&format!("id-{name}"))
}

fn no_answer() -> Failure {
    Failure::NoAnswer("late".into())
}

#[test]
fn a_record_names_the_device_and_the_request_key_and_reads_back() {
    let sent = sent_to("a");
    let status = sent.status("placing");
    assert_eq!(status["device_id"], "id-a");
    assert_eq!(Stand::of(&status), Stand::Maybe(sent));
    let at = accepted_on("a");
    let status = at.status("running");
    assert_eq!(
        status,
        json!({"state": "running", "machine": "a", "device_id": "id-a", "request_key": "k",
               "accepted": true, "runner_instance": "first"})
    );
    assert_eq!(Stand::of(&status), Stand::At(at));
}

#[test]
fn a_machine_that_refuses_or_is_not_reached_is_followed_by_the_next() {
    let (network, choice) = placed_on(
        FakeNetwork {
            ready: vec!["down", "full", "cut", "free"],
            unreachable: vec!["id-down"],
            submits: answers(vec![
                Ok(Submitted::Busy),
                Err(Failure::NotSent("the hub is down".into())),
                Ok(Submitted::Accepted),
            ]),
            ..Default::default()
        },
        true,
    );
    assert_eq!(stand(choice), Stand::At(accepted_on("free")));
    assert_eq!(
        network.calls(),
        [
            "expect id-full k",
            "submit id-full k",
            "expect id-cut k",
            "submit id-cut k",
            "expect id-free k",
            "submit id-free k"
        ]
    );
    let asked = network.asked.lock().unwrap();
    let [(needs, false)] = &asked[..] else {
        panic!("{asked:?}");
    };
    let [task] = &needs.tasks[..] else {
        panic!("{needs:?}");
    };
    assert_eq!(task.labels, ["os.linux"]);
    assert_eq!((task.cpu_millis, task.memory_mib), (2000, 1024));
    assert_eq!(task.pools, ["gpu"]);
}

#[test]
fn a_submission_without_an_answer_keeps_its_machine() {
    let (network, choice) = placed_on(
        FakeNetwork {
            ready: vec!["a", "b"],
            submits: answers(vec![Err(no_answer())]),
            ..Default::default()
        },
        true,
    );
    assert_eq!(stand(choice), Stand::Maybe(sent_to("a")));
    assert_eq!(network.calls(), ["expect id-a k", "submit id-a k"]);
}

#[test]
fn nothing_is_submitted_before_its_place_is_recorded() {
    let (network, choice) = placed_on(
        FakeNetwork {
            ready: vec!["a"],
            ..Default::default()
        },
        false,
    );
    assert!(matches!(choice, Ok(Choice::Stopped)));
    assert!(network.calls().is_empty());
}

fn reach(network: &Arc<FakeNetwork>) -> Reach {
    let ways = ways(network);
    open(("a", Some("id-a")), None, Some(&ways)).unwrap()
}

#[test]
fn a_run_is_read_by_its_key_and_only_a_missing_one_is_absent() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![
            Ok(Some(json!({"workflow": {"state": "running"}}))),
            Ok(None),
            Err(no_answer()),
            Err(Failure::NotSent("the hub is down".into())),
        ]),
        ..Default::default()
    });
    let (reach, at) = (reach(&network), accepted_on("a"));
    assert_eq!(
        read_run(&reach, &at).unwrap()["workflow"]["state"],
        "running"
    );
    let mut meanings = Vec::new();
    for _ in 0..3 {
        meanings.push(meaning(&read_run(&reach, &at).unwrap_err()));
    }
    assert_eq!(
        meanings,
        [Meaning::Absent, Meaning::Unknown, Meaning::NotTaken]
    );
    assert_eq!(network.calls(), ["read id-a k"; 4]);
}

fn withdrawn(network: &Arc<FakeNetwork>, reach: &Reach) -> withdraw::Step {
    withdraw::cancel_and_wait(&ways(network), reach, &accepted_on("a"), "k", &|| true)
}

#[test]
fn a_withdrawal_goes_to_the_same_machine_with_the_same_key() {
    let finished = json!({"workflow": {"state": "finished"}});
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![Ok(Some(finished))]),
        finds: answers(vec![Ok(Found::Absent), Ok(Found::Absent)]),
        ..Default::default()
    });
    let reach = reach(&network);
    // 결과를 기다리는 키가 아니면 조회로 정한다.
    let over = withdrawn(&network, &reach);
    assert_eq!(over, withdraw::Step::Over);
    assert_eq!(
        network.calls(),
        ["cancel id-a k", "wait k", "read id-a k", "settled id-a k"]
    );
    let mut sent = sent_to("a");
    let none = withdraw::accepted_run(&reach, &mut sent, &params(), &mut |_| {});
    assert_eq!(none, Ok(None));
    assert_eq!(
        network.calls(),
        ["find id-a k", "hold id-a k", "find id-a k"]
    );
}

/// 직접 맡긴 기록에는 기기 ID 가 없다. 그 뒤 마스터가 되어도 맡긴 길로 잇는다.
#[test]
fn a_run_handed_over_directly_does_not_move_to_the_network() {
    let ways = ways(&Arc::new(FakeNetwork::default()));
    let direct = Target {
        device: None,
        ..sent_to("no-such-machine-in-tests")
    };
    let at = direct.accepted_as("abc");
    assert_eq!(at.site(), ("no-such-machine-in-tests", None));
    assert!(!matches!(
        open(at.site(), None, Some(&ways)),
        Ok(Reach::Node(_))
    ));
}

#[test]
fn a_tasty_that_is_not_a_master_does_not_ask_the_network() {
    let _home = tasty_test_support::IsolatedHome::new();
    let (network, choice) = placed_on(
        FakeNetwork {
            leaf: true,
            ready: vec!["a"],
            ..Default::default()
        },
        true,
    );
    assert!(choice.is_err_and(|why| why.contains("no machine is registered")));
    assert!(network.asked.lock().unwrap().is_empty());
}

fn report(job: Value) -> Report {
    Report {
        key: "k".into(),
        state: "finished".into(),
        ended: true,
        jobs: [(placed::REMOTE_TASK.to_string(), job)].into(),
        too_large: None,
    }
}

fn succeeded() -> Report {
    report(json!({"state": "succeeded", "outputs": {"output": 7}, "output_missing": []}))
}

fn expecting(network: FakeNetwork) -> Arc<FakeNetwork> {
    network.expected.lock().unwrap().insert("k".into());
    Arc::new(network)
}

/// 맡은 머신에 있는 task 실행의 상태가 `state` 인 조회 응답.
fn view(state: Value) -> Result<Option<Value>, Failure> {
    Ok(Some(json!({
        "workflow": {"state": "running", "jobs": [{"state": "running"}]},
        "task_runs": {"tr-1": {"state": state}}
    })))
}

/// 멈춘 board 라 다시 해 보기 전의 대기가 없다. 보인 상태를 함께 돌려준다.
fn piloted<T>(
    network: &Arc<FakeNetwork>,
    params: &Value,
    work: impl FnOnce(&Pilot<'_>) -> T,
) -> (T, Value) {
    let ways = ways(network);
    let board = Board::new(&Stand::Nowhere);
    board.stop.store(true, Ordering::Relaxed);
    let pilot = Pilot {
        ticket_key: "k",
        key_used: Cell::new(false),
        runner: RunnerWatch::default(),
        waiting: Waiting::default(),
        params,
        board: &board,
        here: None,
        nodes: Some(&ways),
        wake: &|| {},
    };
    let out = work(&pilot);
    let Status::Working(shown) = board.read() else {
        panic!("the board stays at work until the pilot ends");
    };
    (out, shown)
}

type Next = Result<Option<Stand>, Status>;

fn watched(network: &Arc<FakeNetwork>, params: &Value) -> (Next, Value) {
    let at = accepted_on("a");
    piloted(network, params, |pilot| {
        pilot.watch(&at, &Stand::At(at.clone()), &mut None)
    })
}

fn claimed(network: &Arc<FakeNetwork>, sent: &Target) -> (Next, Value) {
    piloted(network, &params(), |pilot| {
        pilot.claim(sent, &Stand::Maybe(sent.clone()), &mut None)
    })
}

fn unconfirmed(cause: UnconfirmedCause) -> Next {
    Err(Status::Unconfirmed(UnconfirmedRun {
        device_id: "id-a".into(),
        machine: "a".into(),
        cause,
    }))
}

/// 이미 온 결과는 맡은 머신의 상태를 묻지 않고 쓴다.
#[test]
fn a_result_that_arrived_ends_the_run_without_reading_it() {
    for (unsettled, remote) in [(false, Remote::Gone), (true, Remote::MayRemain)] {
        let network = Arc::new(FakeNetwork {
            ended: Mutex::new(Some(succeeded())),
            unsettled,
            ..Default::default()
        });
        let (next, _) = watched(&network, &params());
        assert_eq!(next, Err(Status::Done(json!(7), remote)));
        assert_eq!(network.calls(), ["expect id-a k", "settled id-a k"]);
    }
}

/// 비워져 온 출력은 null 이라는 성공이 아니다.
#[test]
fn a_result_that_was_too_large_to_send_is_a_failure_with_its_size() {
    let cut = report(json!({"state": "succeeded", "outputs": {"output": null},
        "output_missing": [{"name": "output", "reason": "too_large", "bytes": 4321}]}));
    let whole = Report {
        jobs: Default::default(),
        too_large: Some(4321),
        ..succeeded()
    };
    for sent in [cut, whole] {
        let why = keyed::reported(&sent).unwrap_err();
        assert!(why.contains("4321"), "{why}");
    }
    let null = json!({"state": "succeeded", "outputs": {"output": null}, "output_missing": []});
    assert_eq!(keyed::reported(&report(null)), Ok(Value::Null));
    let failed = keyed::reported(&report(json!({"state": "failed", "outputs": {}})));
    assert!(failed.is_err_and(|why| why.starts_with("failed: ")));
    let nothing = Report {
        jobs: Default::default(),
        ..succeeded()
    };
    assert!(keyed::reported(&nothing).is_err());
}

/// 상태는 정해진 간격으로만 묻고, 그 사이에는 이 머신에서 결과를 기다린다. 닿지 못해도 기다린다.
#[test]
fn a_run_is_waited_for_here_and_its_machine_is_asked_only_now_and_then() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![view(json!({"kind": "running"})), Err(no_answer())]),
        ..Default::default()
    });
    let at = accepted_on("a");
    let stand = Stand::At(at.clone());
    let ((), shown) = piloted(&network, &params(), |pilot| {
        let mut link = None;
        for _ in 0..3 {
            assert_eq!(pilot.watch(&at, &stand, &mut link), Ok(None));
        }
        assert_eq!(
            network.calls(),
            ["expect id-a k", "read id-a k", "wait k", "wait k", "wait k"]
        );
        pilot.waiting.look_at.set(None);
        assert_eq!(pilot.watch(&at, &stand, &mut link), Ok(None));
        assert_eq!(network.calls(), ["read id-a k", "wait k"]);
    });
    assert_eq!(shown["state"], "unreachable");
    assert_eq!(Stand::of(&shown), stand);
}

/// 실행이 없다는 답, 올라오는 결과가 없다는 답, 온 결과가 없음이 모두 있어야 잃은 것이다.
#[test]
fn a_missing_run_is_lost_only_when_no_result_is_on_the_way_or_here() {
    let missing = |on_the_way| {
        Arc::new(FakeNetwork {
            reads: answers(vec![Ok(None)]),
            on_the_way: answers(vec![on_the_way]),
            ..Default::default()
        })
    };
    let lost = missing(Ok(false));
    let (next, _) = watched(&lost, &params());
    assert_eq!(next, unconfirmed(UnconfirmedCause::NoRecord));
    assert_eq!(lost.calls(), ["expect id-a k", "read id-a k", "way id-a k"]);

    assert_eq!(watched(&missing(Ok(true)), &params()).0, Ok(None));
    let (next, shown) = watched(&missing(Err(no_answer())), &params());
    assert_eq!(next, Ok(None));
    assert_eq!(shown["state"], "unreachable");

    // 묻는 사이에 결과가 도착했다.
    let arrived = missing(Ok(false));
    let at = accepted_on("a");
    let (next, _) = piloted(&arrived, &params(), |pilot| {
        let awaited = at.awaited().unwrap();
        assert_eq!(pilot.has_arrived(awaited), Ok(false));
        *arrived.ended.lock().unwrap() = Some(succeeded());
        pilot.is_lost(awaited)
    });
    assert_eq!(next, Ok(false));
}

#[test]
fn a_run_whose_task_is_unknown_there_is_unconfirmed_with_its_cause() {
    let start = format!("{}: the host exited", tasty_agent::task::RUN_START_UNKNOWN);
    for (reason, cause) in [
        (json!(start), UnconfirmedCause::StartUnknown),
        (
            json!("run result lost: pid 1"),
            UnconfirmedCause::ResultLost,
        ),
        (Value::Null, UnconfirmedCause::ResultLost),
    ] {
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![view(json!({"kind": "unknown", "reason": reason}))]),
            ..Default::default()
        });
        assert_eq!(watched(&network, &params()).0, unconfirmed(cause));
    }
}

/// 맡은 머신이 접수를 정하는 중에 꺼졌다 켜지면 실행이 자원을 받지 못해 끝날 수 있다. 명령은 돈 적이 없으므로
/// 앞의 키를 놓고 다시 고른다. 다른 까닭으로 실패한 실행은 결과가 올라오기를 기다린다.
#[test]
fn a_run_that_was_not_admitted_there_is_placed_again_with_a_new_key() {
    let ended = |error: &str| {
        Arc::new(FakeNetwork {
            reads: answers(vec![Ok(Some(json!({
                "workflow": {"state": "finished", "jobs": [{"state": "failed"}]},
                "task_runs": {"tr-1": {"state": {"kind": "failed", "error": error}}}
            })))]),
            ..Default::default()
        })
    };
    let busy = ended("admission_busy: the machine budget is not available");
    let at = accepted_on("a");
    let ((next, key), shown) = piloted(&busy, &params(), |pilot| {
        let next = pilot.watch(&at, &Stand::At(at.clone()), &mut None);
        (next, pilot.next_key())
    });
    assert_eq!(next, Ok(Some(Stand::Nowhere)));
    assert_eq!(shown["state"], "waiting");
    assert_ne!(key, "k");
    assert_eq!(busy.calls(), ["expect id-a k", "read id-a k", "done k"]);

    let failed = ended("exit code 1");
    assert_eq!(watched(&failed, &params()).0, Ok(None));
    assert_eq!(failed.calls().last().unwrap(), "wait k");
}

/// 이 머신의 풀 요소를 받은 task 는 앞의 실행이 그 요소를 쓰고 있을 수 있어 다시 맡기지 않는다.
#[test]
fn an_unconfirmed_run_that_holds_elements_of_this_machine_stays_unknown() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![view(json!({"kind": "unknown"}))]),
        ..Default::default()
    });
    let mut params = params();
    params["elements"] = json!(["place"]);
    let (next, _) = watched(&network, &params);
    assert!(matches!(next, Err(Status::Lost(_))), "{next:?}");
}

/// 접수했는지 모르는 제출도 같은 조건으로만 잃은 것으로 본다. 그 전에는 다시 보내지 않는다.
#[test]
fn a_submission_is_sent_again_only_when_its_result_is_nowhere() {
    let absent = |on_the_way, submits| {
        Arc::new(FakeNetwork {
            finds: answers(vec![Ok(Found::Absent)]),
            on_the_way: answers(vec![on_the_way]),
            submits: answers(submits),
            ..Default::default()
        })
    };
    let at = || Ok(Some(Stand::At(accepted_on("a"))));

    let arrived = Arc::new(FakeNetwork {
        ended: Mutex::new(Some(succeeded())),
        ..Default::default()
    });
    assert_eq!(claimed(&arrived, &sent_to("a")).0, at());
    assert_eq!(arrived.calls(), ["expect id-a k"]);

    let moving = absent(Ok(true), vec![]);
    assert_eq!(claimed(&moving, &sent_to("a")).0, at());

    let (next, shown) = claimed(&absent(Err(no_answer()), vec![]), &sent_to("a"));
    assert_eq!(next, Ok(None));
    assert_eq!(shown["state"], "unreachable");

    let nowhere = absent(Ok(false), vec![Ok(Submitted::Accepted)]);
    assert_eq!(claimed(&nowhere, &sent_to("a")).0, at());
    assert_eq!(
        nowhere.calls(),
        [
            "expect id-a k",
            "find id-a k",
            "way id-a k",
            "submit id-a k"
        ]
    );

    let ran = Target {
        resend: Resend::Ran,
        ..sent_to("a")
    };
    let (next, _) = claimed(&absent(Ok(false), vec![]), &ran);
    assert_eq!(next, unconfirmed(UnconfirmedCause::NoRecord));
}

/// 다시 고르기를 기다리는 상태가 저장되면 앞의 키를 아는 기록이 없다. 그 전에 놓는다.
#[test]
fn a_refused_key_is_let_go_before_another_machine_is_chosen() {
    let network = Arc::new(FakeNetwork {
        finds: answers(vec![Ok(Found::Absent)]),
        on_the_way: answers(vec![Ok(false)]),
        submits: answers(vec![Ok(Submitted::Busy)]),
        ..Default::default()
    });
    let (next, shown) = claimed(&network, &sent_to("a"));
    assert_eq!(next, Ok(Some(Stand::Nowhere)));
    assert_eq!(shown["state"], "waiting");
    assert_eq!(network.calls().last().unwrap(), "done k");

    // 놓지 못한 채 멈추면 앞의 자리를 지운 상태를 보이지 않는다.
    let stuck = expecting(FakeNetwork {
        keeps: Mutex::new(1),
        ..Default::default()
    });
    let ((), shown) = piloted(&stuck, &params(), |pilot| pilot.wait("k", "busy".into()));
    assert_ne!(shown["state"], "waiting");
}

/// 취소는 한 번 보내고 결과를 기다린다. 끝난 결과가 있으면 보내지 않는다.
#[test]
fn a_withdrawal_sends_one_cancel_and_waits_for_the_result() {
    let network = expecting(FakeNetwork {
        coming: Mutex::new(Some(succeeded())),
        ..Default::default()
    });
    let reach = reach(&network);
    assert_eq!(withdrawn(&network, &reach), withdraw::Step::Over);
    assert_eq!(
        network.calls(),
        ["cancel id-a k", "wait k", "settled id-a k"]
    );
    assert_eq!(withdrawn(&network, &reach), withdraw::Step::Over);
    assert_eq!(network.calls(), ["settled id-a k"]);
}

mod runner {
    use tasty_agent::runner::TaskExecutor;
    use tasty_agent::{TaskState, TaskStore};

    use super::*;
    use crate::runner_host::has_stored_handle;
    use crate::runner_host::tests::fresh_ctx;
    use crate::test_runs::{run_of, started};

    /// 네트워크의 머신 `a` 에 맡긴 회차를 이어받은 executor.
    fn adopted(
        network: &Arc<FakeNetwork>,
        stand: &Stand,
    ) -> (tempfile::TempDir, HostExecutor, Task, Value) {
        let (dir, ctx) = fresh_ctx();
        assert!(ctx.network.set(ways(network)).is_ok());
        let ticket = json!({"key": "k", "params": {}, "attempt": "tr-placed#1"});
        let handle = serde_json::to_value(polled(1, ticket.clone())).unwrap();
        let handle = with_placed(handle, &stand.working());
        let task = ctx.with_store(|mem| {
            let run = run_of(
                "tr-placed",
                json!({"command": {"kind": "custom", "ipc_method": placed::RUN_METHOD,
                       "params": {}}}),
            );
            let task = started(&mut *mem, run);
            let attempt = task.attempt.as_ref().map(|a| a.id.clone());
            put_handle(mem, 1, &task.id, &handle_value(handle, attempt.as_deref())).unwrap();
            task
        });
        let mut exec = HostExecutor::new(ctx);
        exec.adopt_restored_run(1, &task);
        (dir, exec, task, ticket)
    }

    fn stored(exec: &HostExecutor, id: &TaskId) -> bool {
        exec.ctx.with_store(|mem| has_stored_handle(mem, id))
    }

    fn state_of(exec: &HostExecutor, id: &TaskId) -> Task {
        exec.ctx
            .with_store(|mem| TaskStore::new(mem, HOST_OWNER).get(1, id))
            .unwrap()
            .unwrap()
    }

    fn no_record() -> UnconfirmedRun {
        UnconfirmedRun {
            device_id: "id-a".into(),
            machine: "a".into(),
            cause: UnconfirmedCause::NoRecord,
        }
    }

    /// 결과를 놓지 못했으면 회차도 handle 도 그대로다. 놓은 뒤에 한 번에 바뀐다.
    #[test]
    fn an_unconfirmed_attempt_lets_its_result_go_and_leaves_the_task_ready() {
        let network = expecting(FakeNetwork {
            keeps: Mutex::new(1),
            ..Default::default()
        });
        let (_dir, mut exec, task, ticket) = adopted(&network, &Stand::At(accepted_on("a")));
        let board = Board::new(&Stand::At(accepted_on("a")));
        board.set(Status::Unconfirmed(no_record()));
        let flight = Placement::Flying(Flight(board));
        exec.placements.insert(task.id.clone(), flight);
        // 다음 회차를 열 때까지 같은 답을 낸다.
        for _ in 0..2 {
            let outcome = exec.poll_network(&task.id, 1, &ticket);
            assert!(matches!(&outcome, PollOutcome::Unconfirmed(run) if *run == no_record()));
        }

        assert!(exec.reopen_unconfirmed(&task, &no_record(), 50).is_err());
        assert_eq!(state_of(&exec, &task.id).state, TaskState::Running);
        assert!(stored(&exec, &task.id));

        exec.reopen_unconfirmed(&task, &no_record(), 60).unwrap();
        assert_eq!(network.calls(), ["done k", "done k"]);
        assert!(!stored(&exec, &task.id));
        let ready = state_of(&exec, &task.id);
        assert_eq!(ready.state, TaskState::Ready);
        assert_eq!(ready.unconfirmed.len(), 1);
        assert_eq!(dispatch_attempt(&ready), format!("{}#2", task.id));

        // 앞 실행에는 멈춤을 보내지 않고 바로 다음 회차를 시작할 수 있다.
        exec.release_permit(&task.id);
        assert!(!exec.watches(&task.id));
        assert!(exec.withdrawals.is_empty());
        assert!(network.calls().is_empty());
    }

    /// 끝난 실행의 handle 은 결과를 놓은 뒤에만 지운다.
    #[test]
    fn a_handle_is_removed_only_after_its_result_is_let_go() {
        let network = expecting(FakeNetwork {
            keeps: Mutex::new(1),
            ..Default::default()
        });
        let (_dir, mut exec, task, _) = adopted(&network, &Stand::At(accepted_on("a")));
        exec.placements.insert(task.id.clone(), Placement::Over);
        exec.release_permit(&task.id);
        assert!(stored(&exec, &task.id));
        assert!(exec.watches(&task.id));

        exec.maintain();
        assert_eq!(network.calls(), ["done k", "done k"]);
        assert!(!stored(&exec, &task.id));
        assert!(!exec.watches(&task.id));
    }

    /// 회수는 남은 실행이 없는 것을 확인한 뒤 결과를 놓는다.
    #[test]
    fn a_withdrawal_lets_the_result_go_before_it_is_over() {
        let network = expecting(FakeNetwork {
            ended: Mutex::new(Some(succeeded())),
            ..Default::default()
        });
        let stand = Stand::At(accepted_on("a"));
        let (_dir, exec, task, _) = adopted(&network, &stand);
        let (handle, stand) = exec.stored_placement(1, &task.id).unwrap().unwrap();
        assert!(withdraw::until_over(&exec.ctx, 1, &task.id, &handle, stand));
        assert_eq!(network.calls(), ["settled id-a k", "done k"]);
    }
}
