//! 멈춰야 하는 실행을 멈추고 확인하는 길과, 끝난 실행의 결과를 맡은 머신에서 직접 읽는 길.

use tasty_network_nodes::placement::{Failure, Found};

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

fn cancelled() -> Value {
    json!({"state": "cancelled", "outputs": {}, "output_missing": []})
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
            reads: answers(vec![running(), running(), running(), finished(cancelled())]),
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

#[test]
fn a_run_whose_processes_remain_is_not_confirmed() {
    let at = Stand::At(accepted_on("a"));
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), finished(cancelled())]),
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
            ..Default::default()
        },
    );
    let done = Err(Status::Done(json!(7), Remote::Gone));
    let at = Stand::At(accepted_on("a"));
    assert_eq!(stopped_first(&network, &at), Some(done));
    // 결과가 올라오는 중인지는 보지 않는다. 기다리는 사이에 멈춘 것으로 정해지면 끝난 일을 다시 한다.
    assert_eq!(network.calls(), ["read id-a k", "settled id-a k"]);
}

#[test]
fn a_run_that_ends_by_itself_before_the_cancel_reaches_it_gives_its_result() {
    let network = must_stop(
        false,
        FakeNetwork {
            reads: answers(vec![running(), finished(success()), finished(success())]),
            cancels: answers(vec![Err(answered(-32025, None))]),
            ..Default::default()
        },
    );
    let at = Stand::At(accepted_on("a"));
    assert_eq!(stopped_first(&network, &at), Some(Ok(Some(at.clone()))));
    assert!(!*network.stopped.lock().unwrap());
    let done = Err(Status::Done(json!(7), Remote::Gone));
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
        on_the_way: answers(vec![Ok(true), Err(no_answer()), Ok(false)]),
        ..Default::default()
    });
    assert_eq!(
        watched(&network, 3),
        [
            Ok(None),
            Ok(None),
            Err(Status::Done(json!(7), Remote::Gone))
        ]
    );
}

#[test]
fn a_run_cancelled_there_is_placed_again_only_when_a_second_look_sees_the_same() {
    let network = Arc::new(FakeNetwork {
        reads: answers(vec![finished(cancelled()), finished(cancelled())]),
        on_the_way: answers(vec![Ok(false), Ok(false)]),
        ..Default::default()
    });
    assert_eq!(
        watched(&network, 2),
        [Ok(None), unconfirmed(UnconfirmedCause::Stopped)]
    );
    // 그 사이에 결과가 올라오기 시작했으면 다시 센다.
    let network = Arc::new(FakeNetwork {
        reads: answers((0..3).map(|_| finished(cancelled())).collect()),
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
    let over = finished(cancelled());
    assert_eq!(told(over, true), (calls(&[read, "settled id-a k"]), 1));
    let over = finished(cancelled());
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
