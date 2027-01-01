//! 마스터가 네트워크의 머신에 맡기는 길의 기록과 판단.

use tasty_network_nodes::placement::{Failure, Found, Stop, Submitted};
use tasty_network_nodes::{Progress, Report, WorkflowResults};

use super::fake::*;
use super::*;

fn placed_on(network: FakeNetwork, announce: bool) -> (Arc<FakeNetwork>, Result<Choice, String>) {
    let network = Arc::new(network);
    let ways = ways(&network);
    let choice = place("k", &params(), Some(&ways), &|_| announce);
    (network, choice)
}

fn stand(choice: Result<Choice, String>) -> Stand {
    match choice {
        Ok(Choice::Stand(stand)) => stand,
        Ok(_) => panic!("the workflow has no place"),
        Err(why) => panic!("{why}"),
    }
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
            "instance id-full",
            "start id-full",
            "expect id-full k",
            "submit id-full k",
            "instance id-cut",
            "start id-cut",
            "expect id-cut k",
            "submit id-cut k",
            "instance id-free",
            "start id-free",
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

/// 이 머신의 풀 요소를 받은 task 는 이 머신에서만 돈다.
#[test]
fn a_task_that_was_given_an_element_of_this_machine_is_placed_only_here() {
    let mut holding = params();
    holding["elements"] = json!(["place"]);
    holding["input"] = json!({"place": {"pool": "trees", "id": "t1", "value": "/t1"}});
    for (params, only_here) in [(params(), false), (holding, true)] {
        let entrust = super::nodes::Entrust::read(&params).expect("the needs");
        assert_eq!(entrust.only_here, only_here, "{params}");
    }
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
    let calls = network.calls();
    assert_eq!(calls[2..], ["expect id-a k", "submit id-a k"]);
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
    assert_eq!(network.calls(), ["instance id-a", "start id-a"]);
}

/// 다른 요청이 키를 쓴다는 답이면 조회한 뒤에만 다음 머신으로 넘어간다. 이미 실행됐다는 답이면 넘어가지 않는다.
#[test]
fn a_machine_that_knows_the_key_is_left_only_when_it_has_no_run_for_it() {
    let refused = |code, finds| {
        let (network, choice) = placed_on(
            FakeNetwork {
                ready: vec!["a", "b"],
                submits: answers(vec![Err(answered(code, None)), Ok(Submitted::Accepted)]),
                finds: answers(finds),
                ..Default::default()
            },
            true,
        );
        (stand(choice), network.finds.lock().unwrap().len())
    };
    let kept = |resend| {
        Stand::Maybe(Target {
            resend,
            ..sent_to("a")
        })
    };
    let taken = -32063;
    assert_eq!(
        refused(taken, vec![Ok(Found::Absent)]),
        (Stand::At(accepted_on("b")), 0)
    );
    assert_eq!(
        refused(taken, vec![Ok(Found::Here)]),
        (Stand::At(accepted_on("a")), 0)
    );
    for unclear in [Ok(Found::Unreadable("w-1".into())), Err(no_answer())] {
        assert_eq!(refused(taken, vec![unclear]), (kept(Resend::KeyTaken), 0));
    }
    // 이어받는 쪽이 조회로 확인한다.
    assert_eq!(refused(-32064, vec![]), (kept(Resend::Ran), 0));
}

fn withdrawn(network: &Arc<FakeNetwork>) -> withdraw::Step {
    withdraw::cancel_and_wait(&node(network), &accepted_on("a"), Stop::Run, &|| true)
}

#[test]
fn a_refused_stop_does_not_release_a_running_task() {
    let network = Arc::new(FakeNetwork {
        cancels: answers(vec![Err(says(-32602, "Missing required 'slot'", None))]),
        reads: answers(vec![Ok(Some(json!({"workflow": {"state": "running"}})))]),
        ..Default::default()
    });
    assert!(matches!(withdrawn(&network), withdraw::Step::Unknown(_)));
    assert_eq!(network.calls(), ["cancel id-a k", "wait k", "read id-a k"]);
}

#[test]
fn a_withdrawal_goes_to_the_same_machine_with_the_same_key() {
    let finished = json!({"workflow": {"state": "finished", "jobs": [
        {"id": placed::REMOTE_TASK, "result": {"state": "cancelled"}, "slots": [
            {"id": placed::REMOTE_TASK, "work": {"kind": "task"},
                "state": "cancelled", "cancel_cause": "stopped"}]}]}});
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![Ok(Some(finished))]),
        finds: answers(vec![Ok(Found::Absent), Ok(Found::Absent)]),
        ..Default::default()
    });
    // 결과를 기다리는 키가 아니면 조회로 정한다.
    let over = withdrawn(&network);
    assert_eq!(over, withdraw::Step::Over);
    assert_eq!(
        network.calls(),
        ["cancel id-a k", "wait k", "read id-a k", "settled id-a k"]
    );
    let mut sent = sent_to("a");
    let none = withdraw::accepted_run(&node(&network), &mut sent, &params(), &mut |_| {});
    assert_eq!(none, Ok(None));
    assert_eq!(
        network.calls(),
        ["find id-a k", "hold id-a k", "find id-a k"]
    );
}

#[test]
fn a_tasty_that_is_not_a_master_waits_without_asking_the_network() {
    let (network, choice) = placed_on(
        FakeNetwork {
            leaf: true,
            ready: vec!["a"],
            ..Default::default()
        },
        true,
    );
    assert!(matches!(choice, Ok(Choice::Wait(why)) if why.contains("not the master")));
    assert!(network.asked.lock().unwrap().is_empty());
}

fn expecting(network: FakeNetwork) -> Arc<FakeNetwork> {
    network.expected.lock().unwrap().insert("k".into());
    Arc::new(network)
}

type Next = Result<Option<Stand>, Status>;

fn watched(network: &Arc<FakeNetwork>, params: &Value) -> (Next, Value) {
    let at = accepted_on("a");
    piloted(network, params, |pilot| {
        pilot.wait_for_result(&at, &Stand::At(at.clone()))
    })
}

fn claimed(network: &Arc<FakeNetwork>, sent: &Target) -> (Next, Value) {
    piloted(network, &params(), |pilot| {
        pilot.claim(sent, &Stand::Maybe(sent.clone()))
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
        assert_eq!(next, Err(Status::Done(json!(7), None, remote)));
        assert_eq!(network.calls(), ["expect id-a k", "settled id-a k"]);
    }
}

/// 실패한 까닭과 종료 코드, 출력의 끝부분은 이 머신에서 돈 것과 같게 적는다. 까닭에는 출력을 섞지 않는다.
#[test]
fn a_task_that_ended_there_keeps_its_exit_code_and_its_reason() {
    let ending = |job: Report, slot: Value| Report {
        slots: [(placed::REMOTE_TASK.to_string(), slot)].into(),
        ..job
    };
    let failed = report(json!({"state": "failed", "outputs": {"output": null},
        "output_missing": [{"name": "output", "reason": "not_succeeded"}]}));
    let error = json!({"stage": "execution", "exit_code": 3,
        "message": "Run exited with code 3\n--- stdout ---\nout\n--- stderr ---\nerr"});
    let streams = json!({"stdout": {"text": "out", "truncated": true, "dropped_bytes": 4},
        "stderr": {"text": "err", "truncated": false, "dropped_bytes": 0}});
    let slot = json!({"state": "failed", "exit_code": 3, "error": error, "streams": streams});
    let killed = json!({"state": "failed", "error": error, "streams": streams});
    let exit = |code| {
        let mut report = streams.clone();
        report["failure"] = json!({"stage": "execution", "code": null, "location": null});
        Some(Exit { code, report })
    };
    let why = "Run exited with code 3".to_string();
    let unsaid = "task on a: the run ended there as failed".to_string();
    for (sent, expected) in [
        (
            ending(succeeded(), json!({"state": "succeeded", "exit_code": 7})),
            Status::Done(json!(7), Some(7), Remote::Gone),
        ),
        (
            ending(failed.clone(), slot),
            Status::Failed(why.clone(), exit(Some(3)), Remote::Gone),
        ),
        (
            ending(failed.clone(), killed),
            Status::Failed(why, exit(None), Remote::Gone),
        ),
        (failed, Status::Failed(unsaid, None, Remote::Gone)),
    ] {
        let network = Arc::new(FakeNetwork {
            ended: Mutex::new(Some(sent)),
            ..Default::default()
        });
        assert_eq!(watched(&network, &params()).0, Err(expected));
    }
}

/// 함께 맡긴 task 의 이름은 사용자가 정한다. 혼자 맡긴 task 의 이름과 같아도 그 종료 코드는 실행 전체의 것이 아니다.
#[test]
fn a_run_of_several_tasks_has_no_exit_code_of_its_own() {
    let slots = json!({
        "task": {"state": "succeeded", "exit_code": 0},
        "bad": {"state": "failed", "exit_code": 3,
            "error": {"stage": "execution", "message": "Run exited with code 3"}}});
    let network = Arc::new(FakeNetwork {
        ended: Mutex::new(Some(Report {
            slots: serde_json::from_value(slots).unwrap(),
            ..report(json!({"state": "failed", "outputs": {}, "output_missing": []}))
        })),
        ..Default::default()
    });
    let mut bundle = params();
    bundle["inputs"] = json!({});
    let ended = Status::Done(Value::Null, None, Remote::Gone);
    assert_eq!(watched(&network, &bundle).0, Err(ended));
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
        let why = keyed::reported(&sent, false).unwrap_err();
        assert!(why.contains("4321"), "{why}");
    }
    let null = json!({"state": "succeeded", "outputs": {"output": null}, "output_missing": []});
    assert_eq!(keyed::reported(&report(null), false), Ok(Value::Null));
    let failed = keyed::reported(&report(json!({"state": "failed", "outputs": {}})), false);
    assert!(failed.is_err_and(|why| why == "the run ended there as failed"));
    let nothing = Report {
        jobs: Default::default(),
        ..succeeded()
    };
    assert!(keyed::reported(&nothing, false).is_err());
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
        for _ in 0..3 {
            assert_eq!(pilot.wait_for_result(&at, &stand), Ok(None));
        }
        assert_eq!(
            network.calls(),
            [
                "expect id-a k",
                "read id-a k",
                "instance id-a",
                "wait k",
                "wait k",
                "wait k"
            ]
        );
        pilot.waiting.look_at.set(None);
        assert_eq!(pilot.wait_for_result(&at, &stand), Ok(None));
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
        let awaited = at.awaited();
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

    // 함께 맡긴 task 가운데 하나만 모르는 때도 같다.
    let mut both = view(json!({"kind": "unknown"})).unwrap().unwrap();
    both["task_runs"]["tr-0"] = json!({"state": {"kind": "succeeded"}});
    both["task_runs"]["tr-2"] = json!({"state": {"kind": "running"}});
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![Ok(Some(both))]),
        ..Default::default()
    });
    let lost = unconfirmed(UnconfirmedCause::ResultLost);
    assert_eq!(watched(&network, &params()).0, lost);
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
            on_the_way: answers(vec![Ok(true)]),
            ..Default::default()
        })
    };
    let busy = ended("admission_busy: the machine budget is not available");
    let at = accepted_on("a");
    let ((next, key), shown) = piloted(&busy, &params(), |pilot| {
        let next = pilot.wait_for_result(&at, &Stand::At(at.clone()));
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

/// 맡은 머신이 멈췄다고 알린 실행은 묻거나 다시 멈추지 않고 새로 시작한다. 이 머신의 풀 요소를 받은 task 는
/// 아니다.
#[test]
fn a_run_its_machine_stopped_is_placed_again_without_asking() {
    let network = || {
        Arc::new(FakeNetwork {
            stopped: Mutex::new(true),
            ..Default::default()
        })
    };
    let told = network();
    assert_eq!(
        watched(&told, &params()).0,
        unconfirmed(UnconfirmedCause::Stopped)
    );
    assert_eq!(told.calls(), ["expect id-a k"]);

    let mut holding = params();
    holding["elements"] = json!(["place"]);
    let (next, _) = watched(&network(), &holding);
    assert!(matches!(next, Err(Status::Lost(_))), "{next:?}");

    let withdrawing = expecting(FakeNetwork {
        stopped: Mutex::new(true),
        ..Default::default()
    });
    assert_eq!(withdrawn(&withdrawing), withdraw::Step::Over);
    assert!(withdrawing.calls().is_empty());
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
            "instance id-a",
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
    assert_eq!(withdrawn(&network), withdraw::Step::Over);
    assert_eq!(
        network.calls(),
        ["cancel id-a k", "wait k", "settled id-a k"]
    );
    assert_eq!(withdrawn(&network), withdraw::Step::Over);
    assert_eq!(network.calls(), ["settled id-a k"]);
}

/// 결과를 보고한 실행과 같은 키의 다른 실행이 열려 있으면 취소를 보내 닫는다. 이미 온 결과는 바뀌지 않는다. 결과가
/// 회수 전에 왔든 기다리는 사이에 왔든 같다.
#[test]
fn a_withdrawal_closes_another_run_of_a_key_that_already_reported() {
    let before = FakeNetwork {
        ended: Mutex::new(Some(succeeded())),
        ..Default::default()
    };
    let meanwhile = FakeNetwork {
        coming: Mutex::new(Some(succeeded())),
        // 첫 취소는 거절돼 남은 실행이 열린 채로다.
        cancels: answers(vec![Err(answered(-32023, None))]),
        ..Default::default()
    };
    let close = ["settled id-a k", "cancel id-a k"];
    for (network, first) in [
        (before, vec![]),
        (meanwhile, vec!["cancel id-a k", "wait k"]),
    ] {
        network.open_beside.store(true, Ordering::Relaxed);
        let network = expecting(network);
        assert_eq!(withdrawn(&network), withdraw::Step::Ending);
        assert_eq!(network.calls(), [first, close.to_vec()].concat());
        assert_eq!(withdrawn(&network), withdraw::Step::Over);
        assert_eq!(network.calls(), ["settled id-a k"]);
        assert_eq!(network.progress("k"), Ok(Progress::Ended(succeeded())));
    }
}

/// 남은 실행의 취소를 전하지 못했으면 끝난 것으로 보지 않고 다시 보낸다.
#[test]
fn another_open_run_is_told_to_stop_again_when_the_cancel_did_not_arrive() {
    let network = expecting(FakeNetwork {
        ended: Mutex::new(Some(succeeded())),
        open_beside: true.into(),
        cancels: answers(vec![Err(no_answer())]),
        ..Default::default()
    });
    assert!(matches!(withdrawn(&network), withdraw::Step::Unknown(_)));
    assert_eq!(withdrawn(&network), withdraw::Step::Ending);
    assert_eq!(withdrawn(&network), withdraw::Step::Over);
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

    #[test]
    fn only_a_task_cancelled_here_allows_slot_cancellation_during_withdrawal() {
        let failed = TaskState::Failed {
            error: "failed".into(),
        };
        for (state, call) in [
            (TaskState::Cancelled, "cancelled task id-a k"),
            (TaskState::Running, "cancel id-a k"),
            (failed, "cancel id-a k"),
        ] {
            let network = expecting(FakeNetwork {
                coming: Mutex::new(Some(succeeded())),
                ..Default::default()
            });
            let stand = Stand::At(accepted_on("a"));
            let (_dir, exec, task, _) = adopted(&network, &stand);
            if state != TaskState::Running {
                exec.ctx.with_store(|mem| {
                    TaskStore::new(mem, HOST_OWNER)
                        .set_state(1, &task.id, state, 5)
                        .unwrap();
                });
            }
            let (handle, stand) = exec.stored_placement(1, &task.id).unwrap().unwrap();
            assert!(withdraw::until_over(&exec.ctx, 1, &task.id, &handle, stand));
            assert_eq!(
                network.calls(),
                [call, "wait k", "settled id-a k", "done k"]
            );
        }
    }

    /// 다시 시도해 새 회차가 열린 뒤에 도착한 앞 회차의 상태는 새 회차의 것을 덮지 않는다.
    #[test]
    fn states_of_an_attempt_that_is_over_are_not_kept() {
        use crate::runner_host::store_keys::{read_slots, write_slots};
        let network = expecting(FakeNetwork::default());
        let stand = Stand::At(accepted_on("a"));
        let (_dir, mut exec, task, ticket) = adopted(&network, &stand);
        let board = Board::new(&stand);
        let flight = Placement::Flying(Flight(board.clone()));
        exec.placements.insert(task.id.clone(), flight);
        let of = |state: &str| [("a".to_string(), json!({ "state": state }))].into();
        let kept = |exec: &HostExecutor, attempt: &str| {
            let read = |mem: &mut dyn tasty_memory::MemoryStorage| {
                read_slots(&*mem, &task.id, Some(attempt))
            };
            exec.ctx.with_store(read).unwrap()
        };
        assert!(board.hear(&of("requested")));
        // 저장된 것만 본다. 이 조회의 답은 보지 않는다.
        let _ = exec.poll_network(&task.id, 1, &ticket);
        assert_eq!(kept(&exec, "tr-placed#1"), of("requested"));

        let next = with_placed(
            serde_json::to_value(polled(1, ticket.clone())).unwrap(),
            &stand.working(),
        );
        exec.ctx.with_store(|mem| {
            let handle = handle_value(next, Some("tr-placed#2"));
            put_handle(mem, 1, &task.id, &handle).unwrap();
            write_slots(mem, &task.id, Some("tr-placed#2"), &of("pending")).unwrap();
        });
        assert!(board.hear(&of("succeeded")));
        // 저장된 것만 본다. 이 조회의 답은 보지 않는다.
        let _ = exec.poll_network(&task.id, 1, &ticket);
        assert_eq!(kept(&exec, "tr-placed#2"), of("pending"));
    }

    /// 제출은 보낼 곳을 적은 뒤에만 나간다. 끝난 실행에는 적지 않으므로 취소한 뒤에 나가지 않는다.
    #[test]
    fn no_machine_is_recorded_for_a_run_that_has_ended() {
        let network = expecting(FakeNetwork::default());
        let (_dir, exec, task, ticket) = adopted(&network, &Stand::Nowhere);
        let going = Stand::Maybe(sent_to("a")).working();
        exec.ctx.with_store(|mem| {
            let mut runs = TaskStore::new(mem, HOST_OWNER);
            runs.set_state(1, &task.id, TaskState::Cancelled, 5)
                .unwrap();
        });
        let refused = exec.record_placement(1, &task.id, &ticket, &going);
        assert!(matches!(
            refused,
            Err(tasty_agent::AgentError::AlreadyTerminal(_))
        ));
        let (_, stand) = exec.stored_placement(1, &task.id).unwrap().unwrap();
        assert!(matches!(stand, Stand::Nowhere));
    }
}
