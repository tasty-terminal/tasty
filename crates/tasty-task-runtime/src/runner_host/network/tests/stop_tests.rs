//! 멈춰야 하는 실행을 멈추고 확인하는 길과, 끝난 실행의 결과를 맡은 머신에서 직접 읽는 길.

use tasty_network_nodes::placement::{Failure, Found};
use tasty_network_nodes::{Report, StopCause};

use super::fake::*;
use super::*;

type Next = Result<Option<Stand>, Status>;

fn must_stop(give_up: bool, network: FakeNetwork) -> Arc<FakeNetwork> {
    network.expected.lock().unwrap().insert("k".into());
    *network.stopping.lock().unwrap() = Some(give_up);
    Arc::new(network)
}

fn stopped_first(network: &Arc<FakeNetwork>, stand: &Stand) -> Option<Next> {
    piloted(network, &params(), |pilot| pilot.stop_first(stand)).0
}

fn unconfirmed(cause: UnconfirmedCause) -> Next {
    Err(Status::Unconfirmed(UnconfirmedRun {
        device_id: "id-a".into(),
        machine: "a".into(),
        cause,
    }))
}

/// 끝난 실행의 조회 응답. `result` 는 맡긴 task 의 결과다.
fn finished(result: Value) -> Result<Option<Value>, Failure> {
    Ok(Some(json!({
        "workflow": {"state": "finished", "jobs": [
            {"id": placed::REMOTE_TASK, "state": result["state"], "result": result}]},
        "task_runs": {}
    })))
}

fn success() -> Value {
    json!({"state": "succeeded", "outputs": {"output": 7}, "output_missing": []})
}

/// 멈춰서 끝난 실행의 조회 응답.
fn stopped() -> Result<Option<Value>, Failure> {
    let result = json!({"state": "cancelled", "outputs": {}, "output_missing": []});
    let mut view = finished(result).unwrap().unwrap();
    view["workflow"]["jobs"][0]["slots"] = json!([{"id": placed::REMOTE_TASK,
        "work": {"kind": "task"}, "state": "cancelled", "cancel_cause": "stopped"}]);
    Ok(Some(view))
}

fn running() -> Result<Option<Value>, Failure> {
    view(json!({"kind": "running"}))
}

#[test]
fn a_run_that_has_to_stop_is_cancelled_and_confirmed_before_the_next_attempt() {
    let at = Stand::At(accepted_on("a"));
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), running(), running(), stopped()]),
            on_the_way: answers(vec![Ok(true)]),
            ..Default::default()
        },
    );
    // 아직 끝나지 않았으면 확인을 적지 않고 다음 차례에 다시 한다.
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at.clone()))));
    assert_eq!(
        network.calls(),
        ["read id-a k", "cancel id-a k", "read id-a k"]
    );
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at.clone()))));
    let calls = network.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        ["settled id-a k", "stopped id-a k"]
    );
    // 확인한 뒤에는 평소의 길이 새 회차를 연다.
    assert_eq!(stopped_first(&network, &at), None);
}

/// 취소가 해제보다 먼저 닿으면 맡은 머신은 멈춤 확인을 보내지 않는다.
#[test]
fn a_run_on_a_machine_that_is_being_released_is_not_cancelled_first() {
    let at = Stand::At(accepted_on("a"));
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), running(), stopped()]),
            leaving: true.into(),
            ..Default::default()
        },
    );
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at.clone()))));
    assert_eq!(network.calls(), ["read id-a k"]);
    // 해제를 보낸 뒤에도 닿는 머신이면 취소를 보낸다.
    network.leaving.store(false, Ordering::Relaxed);
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at))));
    assert_eq!(network.calls()[..2], ["read id-a k", "cancel id-a k"]);
}

/// 해제를 보내는 중이어도 이미 스스로 끝난 실행의 결과는 읽는다.
#[test]
fn a_run_that_ended_before_its_machine_is_released_gives_its_result() {
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![finished(success())]),
            reports: answers(vec![Ok(Some(report(success())))]),
            leaving: true.into(),
            ..Default::default()
        },
    );
    let done = Err(Status::Done(json!(7), None, Remote::Gone));
    let at = Stand::At(accepted_on("a"));
    assert_eq!(stopped_first(&network, &at), Some(done));
}

#[test]
fn a_run_whose_processes_remain_is_not_confirmed() {
    let at = Stand::At(accepted_on("a"));
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), stopped()]),
            unsettled: true,
            ..Default::default()
        },
    );
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at))));
    assert!(!*network.stopped.lock().unwrap());
}

#[test]
fn a_submission_that_never_arrived_is_blocked_and_counts_as_stopped() {
    let network = must_stop(
        false,
        FakeNetwork {
            finds: answers(vec![Ok(Found::Absent), Ok(Found::Absent)]),
            ..Default::default()
        },
    );
    let sent = Stand::Maybe(sent_to("a"));
    assert!(matches!(stopped_first(&network, &sent), Some(Ok(_))));
    assert_eq!(
        network.calls(),
        [
            "find id-a k",
            "hold id-a k",
            "find id-a k",
            "stopped id-a k"
        ]
    );
}

#[test]
fn a_run_out_of_reach_is_placed_again_without_a_confirmation() {
    let network = must_stop(true, FakeNetwork::default());
    for stand in [Stand::At(accepted_on("a")), Stand::Maybe(sent_to("a"))] {
        assert_eq!(
            stopped_first(&network, &stand),
            Some(unconfirmed(UnconfirmedCause::StopUnconfirmed))
        );
    }
    assert!(network.calls().is_empty());
    assert_eq!(stopped_first(&network, &Stand::Nowhere), None);
}

#[test]
fn a_run_that_ended_before_it_had_to_stop_gives_its_result() {
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![finished(success())]),
            reports: answers(vec![Ok(Some(report(success())))]),
            ..Default::default()
        },
    );
    let done = Err(Status::Done(json!(7), None, Remote::Gone));
    let at = Stand::At(accepted_on("a"));
    assert_eq!(stopped_first(&network, &at), Some(done));
    // 결과가 올라오는 중인지는 보지 않는다. 기다리는 사이에 멈춘 것으로 정해지면 끝난 일을 다시 한다.
    assert_eq!(
        network.calls(),
        ["read id-a k", "report id-a k", "settled id-a k"]
    );
}

#[test]
fn a_run_that_ends_by_itself_before_the_cancel_reaches_it_gives_its_result() {
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), finished(success()), finished(success())]),
            reports: answers(vec![Ok(Some(report(success())))]),
            cancels: answers(vec![Err(answered(-32025, None))]),
            ..Default::default()
        },
    );
    let at = Stand::At(accepted_on("a"));
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at.clone()))));
    assert!(!*network.stopped.lock().unwrap());
    let done = Err(Status::Done(json!(7), None, Remote::Gone));
    assert_eq!(stopped_first(&network, &at), Some(done));
}

fn watched(network: &Arc<FakeNetwork>, looks: usize) -> Vec<Next> {
    let at = accepted_on("a");
    piloted(network, &params(), |pilot| {
        (0..looks)
            .map(|_| {
                pilot.waiting.look_at.set(None);
                pilot.wait_for_result(&at, &Stand::At(at.clone()))
            })
            .collect()
    })
    .0
}

/// 올라오던 결과가 떠난 허브와 함께 사라졌다.
#[test]
fn a_result_that_is_nowhere_on_the_way_is_read_on_its_machine() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![
            finished(success()),
            finished(success()),
            finished(success()),
        ]),
        reports: answers(vec![Ok(Some(report(success())))]),
        on_the_way: answers(vec![Ok(true), Err(no_answer()), Ok(false)]),
        ..Default::default()
    });
    assert_eq!(
        watched(&network, 3),
        [
            Ok(None),
            Ok(None),
            Err(Status::Done(json!(7), None, Remote::Gone))
        ]
    );
}

/// 함께 맡긴 task 가운데 하나가 먼저 실패했으면 job 은 실패로 끝나지만, 멈추느라 취소된 것이 있으면 멈춘 실행이다.
/// 사용자가 그 자리만 취소한 실행은 두 번 보지 않고 결과를 읽는다. 이 실행 밖에서 취소된 task 의 결과만 받은 자리는
/// 세지 않는다.
#[test]
fn only_a_run_with_a_task_cancelled_by_a_stop_is_placed_again() {
    let looked = |job: &str, work: &str, state: &str, cause: Option<&str>| {
        let job = json!({"state": job, "outputs": {}, "output_missing": []});
        let seen = || {
            let mut view = finished(job.clone()).unwrap().unwrap();
            view["workflow"]["jobs"][0]["slots"] = json!([
                {"id": "a", "work": {"kind": "task"}, "state": "failed"},
                {"id": "b", "work": {"kind": work}, "state": state, "cancel_cause": cause}]);
            Ok(Some(view))
        };
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![seen(), seen()]),
            reports: answers((0..2).map(|_| Ok(Some(report(job.clone())))).collect()),
            on_the_way: answers(vec![Ok(false), Ok(false)]),
            ..Default::default()
        });
        (watched(&network, 2), network.calls())
    };
    let (seen, calls) = looked("failed", "task", "cancelled", Some("stopped"));
    assert_eq!(seen, [Ok(None), unconfirmed(UnconfirmedCause::Stopped)]);
    assert!(!calls.contains(&"report id-a k".to_string()), "{calls:?}");
    // 밖의 실패로 건너뛴 자리만 있어도 job 은 cancelled 다. 멈춘 실행이면 멈추느라 취소된 자리가 있다.
    for (job, work, state, cause) in [
        ("failed", "task", "cancelled", Some("requested")),
        ("cancelled", "task", "cancelled", Some("requested")),
        ("cancelled", "task", "cancelled", None),
        ("failed", "given", "cancelled", Some("stopped")),
        ("cancelled", "task", "skipped", None),
    ] {
        let (seen, calls) = looked(job, work, state, cause);
        let what = format!("{job} {work} {state} {cause:?}: {seen:?}");
        assert!(matches!(&seen[0], Err(Status::Failed(..))), "{what}");
        assert!(calls.contains(&"report id-a k".to_string()), "{what}");
    }
}

#[test]
fn a_run_stopped_there_is_placed_again_only_when_a_second_look_sees_the_same() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![stopped(), stopped()]),
        on_the_way: answers(vec![Ok(false), Ok(false)]),
        ..Default::default()
    });
    assert_eq!(
        watched(&network, 2),
        [Ok(None), unconfirmed(UnconfirmedCause::Stopped)]
    );
    // 그 사이에 결과가 올라오기 시작했으면 다시 센다.
    let network = Arc::new(FakeNetwork {
        reads: answers((0..3).map(|_| stopped()).collect()),
        on_the_way: answers(vec![Ok(false), Ok(true), Ok(false)]),
        ..Default::default()
    });
    assert_eq!(watched(&network, 3), [Ok(None), Ok(None), Ok(None)]);
}

#[test]
fn a_stop_that_was_not_confirmed_is_told_again_until_the_run_is_gone() {
    let told = |read, unsettled| {
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![read]),
            stops: Mutex::new(vec![("id-a".into(), "k".into())]),
            unsettled,
            ..Default::default()
        });
        withdraw::resend_stops(&ways(&network));
        let left = network.stops.lock().unwrap().len();
        (network.calls(), left)
    };
    let calls = |all: &[&str]| all.iter().map(|call| (*call).to_string()).collect();
    let read = "read id-a k";
    assert_eq!(told(running(), false), (calls(&[read, "cancel id-a k"]), 1));
    assert_eq!(told(Err(no_answer()), false), (calls(&[read]), 1));
    let over = stopped();
    let remains = calls(&[read, "settled id-a k", "cancel id-a k"]);
    assert_eq!(told(over, true), (remains, 1));
    let over = stopped();
    assert_eq!(
        told(over, false),
        (calls(&[read, "settled id-a k", "stopped id-a k"]), 0)
    );
    let unknown = view(json!({"kind": "unknown"}));
    for nothing_more in [Ok(None), unknown] {
        let expected = (calls(&[read, "stopped id-a k"]), 0);
        assert_eq!(told(nothing_more, false), expected);
    }
}

/// 두 task 를 함께 맡긴 실행의 params.
fn together() -> Value {
    let mut params = params();
    params["inputs"] = json!({});
    params
}

/// `a` 는 돌고 `b` 는 결과를 모르는 조회 응답.
fn one_unknown() -> Result<Option<Value>, Failure> {
    let mut view = view(json!({"kind": "running"})).unwrap().unwrap();
    let start = format!("{}: it exited", tasty_agent::task::RUN_START_UNKNOWN);
    view["task_runs"]["tr-2"] = json!({"state": {"kind": "unknown", "reason": start}});
    view["workflow"]["jobs"][0]["slots"] = json!([
        {"id": "a", "work": {"kind": "task"}, "state": "requested"},
        {"id": "b", "work": {"kind": "task"}, "state": "unknown"}]);
    Ok(Some(view))
}

/// 함께 맡긴 task 하나의 결과를 몰라도 나머지는 돌고 있다. 앞 실행을 멈추고 확인한 뒤에만 새 회차를 연다. 까닭은
/// 멈춘 것이 아니라 결과를 모르는 것이다.
#[test]
fn a_run_with_one_unknown_task_is_stopped_before_the_next_attempt() {
    let at = Stand::At(accepted_on("a"));
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![
            one_unknown(),
            one_unknown(),
            one_unknown(),
            one_unknown(),
            stopped(),
        ]),
        ..Default::default()
    });
    let step = |pilot: &Pilot<'_>| {
        pilot
            .stop_first(&at)
            .unwrap_or_else(|| pilot.wait_for_result(&accepted_on("a"), &at))
    };
    let (seen, _) = piloted(&network, &together(), |pilot| {
        let first = step(pilot);
        assert!(!network.calls().contains(&"cancel id-a k".to_string()));
        // 취소를 보냈지만 아직 끝나지 않았다.
        let second = step(pilot);
        assert!(network.calls().contains(&"cancel id-a k".to_string()));
        assert!(!*network.stopped.lock().unwrap());
        let third = step(pilot);
        assert!(*network.stopped.lock().unwrap());
        [first, second, third, step(pilot)]
    });
    let [first, second, third, last] = seen;
    assert_eq!(first, Ok(None));
    assert_eq!(second, Ok(Some(at.clone())));
    assert_eq!(third, Ok(Some(at)));
    assert_eq!(last, unconfirmed(UnconfirmedCause::StartUnknown));
}

/// 다른 task 가 없으면 멈출 것이 없어 바로 새 회차를 연다. 밖에서 끝난 모양만 받은 자리는 세지 않는다. 이 머신의 풀
/// 요소를 쥔 실행은 새 회차를 열지 않으므로 멈추지도 않는다.
#[test]
fn an_unknown_task_stops_nothing_when_it_is_alone_or_holds_an_element_from_here() {
    let looked = |params: &Value, view: Value| {
        let network = Arc::new(FakeNetwork {
            reads: answers(vec![Ok(Some(view))]),
            ..Default::default()
        });
        let at = Stand::At(accepted_on("a"));
        let wait = |pilot: &Pilot<'_>| pilot.wait_for_result(&accepted_on("a"), &at);
        let (next, _) = piloted(&network, params, wait);
        assert!(!network.calls().contains(&"must stop k".to_string()));
        next
    };
    let mut alone = one_unknown().unwrap().unwrap();
    alone["workflow"]["jobs"][0]["slots"][0]["work"] = json!({"kind": "given"});
    let ended = looked(&together(), alone);
    assert_eq!(ended, unconfirmed(UnconfirmedCause::StartUnknown));
    let mut holding = together();
    holding["elements"] = json!([{"pool": "p"}]);
    let ended = looked(&holding, one_unknown().unwrap().unwrap());
    assert!(matches!(ended, Err(Status::Lost(_))), "{ended:?}");
}

/// 닿을 길이 없으면 확인 없이 새 회차를 열고, 다시 닿으면 남은 task 를 멈춘다.
#[test]
fn a_run_with_one_unknown_task_that_got_out_of_reach_is_still_told_to_stop() {
    let network = must_stop(
        true,
        FakeNetwork {
            cause: Mutex::new(Some(StopCause::ResultLost)),
            reads: answers(vec![one_unknown(), stopped()]),
            ..Default::default()
        },
    );
    let at = Stand::At(accepted_on("a"));
    let (next, _) = piloted(&network, &together(), |pilot| pilot.stop_first(&at));
    assert_eq!(next, Some(unconfirmed(UnconfirmedCause::ResultLost)));

    *network.stops.lock().unwrap() = vec![("id-a".into(), "k".into())];
    withdraw::resend_stops(&ways(&network));
    assert_eq!(network.calls(), ["read id-a k", "cancel id-a k"]);
    withdraw::resend_stops(&ways(&network));
    let calls = network.calls();
    assert_eq!(calls, ["read id-a k", "settled id-a k", "stopped id-a k"]);
}

/// 도는 중의 상태를 받아 둔 허브가 사라지면 그 상태는 다시 올라오지 않는다. 조회가 마지막으로 들은 것과 다르고
/// 올라오는 것도 없으면 맡은 머신에서 읽는다.
#[test]
fn a_state_that_got_lost_while_the_run_goes_on_is_read_on_its_machine() {
    let of = |a: &str, b: &str| -> Report {
        let slots = [("a", a), ("b", b)]
            .into_iter()
            .map(|(id, state)| (id.to_string(), json!({"state": state})));
        Report {
            key: "k".into(),
            state: "open".into(),
            slots: slots.collect(),
            ..Report::default()
        }
    };
    let seen = |a: &str, b: &str| {
        let mut view = running().unwrap().unwrap();
        view["workflow"]["jobs"][0]["slots"] = json!([
            {"id": "a", "work": {"kind": "task"}, "state": a},
            {"id": "x", "work": {"kind": "given"}, "state": "pending"},
            {"id": "b", "work": {"kind": "task"}, "state": b}]);
        Ok(Some(view))
    };
    let network = Arc::new(FakeNetwork {
        told: Mutex::new(Some(of("requested", "pending"))),
        reads: answers(vec![
            seen("requested", "pending"),
            seen("succeeded", "pending"),
            seen("succeeded", "pending"),
            seen("succeeded", "pending"),
        ]),
        on_the_way: answers(vec![Ok(true), Ok(false)]),
        reports: answers(vec![Ok(Some(of("succeeded", "pending")))]),
        ..Default::default()
    });
    let at = accepted_on("a");
    let (states, _) = piloted(&network, &together(), |pilot| {
        (0..4)
            .map(|_| {
                pilot.waiting.look_at.set(None);
                let next = pilot.wait_for_result(&at, &Stand::At(at.clone()));
                assert_eq!(next, Ok(None));
                recover(&pilot.board.slots).latest["a"]["state"].clone()
            })
            .collect::<Vec<_>>()
    });
    // 같은 상태가 마지막으로 올라온 것으로 남아 있어도 읽은 것을 되돌리지 않는다.
    assert_eq!(states, ["requested", "requested", "succeeded", "succeeded"]);
    let calls = network.calls();
    let count = |what: &str| calls.iter().filter(|call| call.starts_with(what)).count();
    assert_eq!((count("way"), count("report")), (2, 1));
}
