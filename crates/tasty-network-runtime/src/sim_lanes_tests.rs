//! 맡은 노드가 제출의 접수를 정하는 동안 같은 노드로 가는 다른 요청이 막히지 않는지를 마스터 → 허브 → leaf로
//! 돌려 본다.

use tasty_network_nodes::WorkflowNodes;
use tasty_network_nodes::placement::{Failure, Stop, Submitted};

use super::leave::eventually;
use super::results::{entrust, quiet};
use super::*;

/// 제출의 시한(30초)보다 훨씬 짧다. 제출 뒤에 줄을 선 요청은 이 안에 답을 받지 못한다.
const SOON: Duration = Duration::from_secs(10);

/// leaf가 접수를 정하지 못하는 제출 하나를 띄우고, 그것이 leaf에 닿을 때까지 기다린다.
fn undecided_submission(
    net: &Net,
    master: &NetworkNodes,
) -> std::thread::JoinHandle<Result<Submitted, Failure>> {
    lock(&net.undecided).insert("l".into());
    let master = master.clone();
    let sent = std::thread::spawn(move || master.submit("l", "slow", &json!({})));
    eventually("the submission reaches the leaf", || {
        lock(&net.unanswered).get("l") == Some(&1)
    });
    sent
}

fn no_answer(sent: std::thread::JoinHandle<Result<Submitted, Failure>>) {
    let sent = sent.join().expect("the submitting thread");
    assert!(matches!(sent, Err(Failure::NoAnswer(_))), "{sent:?}");
}

#[test]
fn a_submission_the_leaf_is_deciding_does_not_hold_up_other_requests_to_it() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    let sent = undecided_submission(&net, &master);

    let asked = Instant::now();
    let view = master.read("l", "k").expect("read").expect("a view");
    assert_eq!(view["workflow"]["name"], "l");
    assert_eq!(master.start_runner("l"), Ok(()));
    assert_eq!(master.cancel("l", "k", Stop::Run), Ok(()));
    let took = asked.elapsed();
    assert!(took < SOON, "the requests waited {took:?}");
    assert!(!sent.is_finished());

    lock(&net.undecided).clear();
    no_answer(sent);
}

#[test]
fn a_submission_without_an_answer_leaves_the_held_channels_in_use() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    // 조회가 마스터 → 허브, 허브 → leaf의 채널을 열어 둔다.
    master.read("l", "k").expect("read");
    let opened = || (net.opened("m", "h"), net.opened("h", "l"));
    let before = opened();

    let sent = undecided_submission(&net, &master);
    lock(&net.undecided).clear();
    no_answer(sent);
    // 제출은 칸마다 채널을 하나씩 따로 열었다.
    assert_eq!(opened(), (before.0 + 1, before.1 + 1));

    assert!(master.read("l", "k").expect("read").is_some());
    assert_eq!(opened(), (before.0 + 1, before.1 + 1));
}
