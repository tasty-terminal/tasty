//! 맡기는 도중에 채널이 끊기거나, 물어본 머신이 꺼져 있거나, 이 머신이 아직 목록에 없을 때를 여러 노드로
//! 돌려 본다.

use tasty_ipc::protocol::{
    ERR_COMMAND_QUEUE_FULL, ERR_CONNECTION_LIMIT_REACHED, ERR_EXPIRED_BEFORE_RUN,
    ERR_FIRST_LINE_IDLE,
};
use tasty_network_nodes::placement::{Failure, Found};
use tasty_network_nodes::{TaskNeeds, WorkflowNodes};

use super::leave::{chain, eventually, network};
use super::placement::{Programs, needs, ready};
use super::*;
use crate::channels::CallError;

const SUBMIT: &str = "agent.workflow_submit";
/// 열어 둔 채널로 가고 멱등 키가 있는 요청(`hold_key`).
const HOLD: &str = "agent.workflow_delete";

fn fails(failure: impl Fn() -> RequestError + Send + Sync + 'static) -> Peer {
    Peer::Fails(Arc::new(failure))
}

fn refuses(code: i32, data: Value) -> Peer {
    fails(move || RequestError::Remote(json!({"code": code, "message": "not taken", "data": data})))
}

pub(super) fn not_written() -> Peer {
    fails(|| RequestError::Io(std::io::ErrorKind::BrokenPipe.into()))
}

/// 마스터가 `l`에서 키를 차지한다. `h`는 처리한 뒤 답을 잃고, 그 사이에 `broken`이 `after`로 바뀐다. 다시 보낸 요청의
/// 답을 돌려준다. `l`이 처리한 것은 한 번이다.
fn hold_with_a_lost_answer(broken: &'static str, after: Peer) -> Result<bool, Failure> {
    let net = Net::new();
    let (master, _hub, _leaf) = chain(&net);
    let programs = Programs::install(&net);
    // 채널을 열어 둔다. 끊긴 채널을 다시 여는 것은 열어 두었던 채널뿐이다.
    assert_eq!(master.instance("l"), Ok(Some("on-l".into())));
    let changing = Arc::clone(&net);
    lock(&net.lost).insert("h".into(), Box::new(move || changing.swap(broken, after)));
    let held = master.hold_key("l", "k");
    assert!(lock(&net.lost).is_empty());
    assert_eq!(programs.asked("l", HOLD), [Some("k".into())]);
    held
}

/// 제출은 채널을 따로 열므로 바로 다시 보내지 않는다. 답을 잃으면 모르는 것이고, 같은 키로 그 실행을 찾는다.
#[test]
fn a_submission_whose_answer_was_lost_is_unknown_and_found_by_its_key() {
    let net = Net::new();
    let (master, _hub, _leaf) = chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(master.instance("l"), Ok(Some("on-l".into())));
    lock(&net.lost).insert("h".into(), Box::new(|| {}));
    let sent = master.submit("l", "k", &json!({}));
    assert!(lock(&net.lost).is_empty());
    assert!(matches!(sent, Err(Failure::NoAnswer(_))), "{sent:?}");
    assert_eq!(programs.asked("l", SUBMIT), [Some("k".into())]);
    assert_eq!(master.find("l", "k"), Ok(Found::Here));
}

#[test]
fn a_request_whose_answer_was_lost_is_never_said_to_be_unsent() {
    let not_member = json!({"reason": "not_member"});
    let unsent = json!({"reason": "relay_not_sent",
        "relay": {"at": "h", "next": "l", "sent": false}});
    let cases = [
        ("the hub is gone", "h", Peer::Down),
        ("the second write fails", "h", not_written()),
        ("the hub cannot reach the leaf", "l", Peer::Down),
        (
            "the hub says it sent nothing",
            "h",
            refuses(crate::ERR_NETWORK_REFUSED, unsent),
        ),
        (
            "not taken",
            "h",
            refuses(crate::ERR_NETWORK_REFUSED, not_member),
        ),
        (
            "connection limit",
            "h",
            refuses(ERR_CONNECTION_LIMIT_REACHED, Value::Null),
        ),
        (
            "queue full",
            "h",
            refuses(ERR_COMMAND_QUEUE_FULL, Value::Null),
        ),
        ("idle", "h", refuses(ERR_FIRST_LINE_IDLE, Value::Null)),
        ("expired", "h", refuses(ERR_EXPIRED_BEFORE_RUN, Value::Null)),
        ("the store is busy", "h", refuses(-32603, Value::Null)),
    ];
    for (what, broken, after) in cases {
        let sent = hold_with_a_lost_answer(broken, after);
        assert!(
            matches!(sent, Err(Failure::NoAnswer(_))),
            "{what}: {sent:?}"
        );
    }
}

#[test]
fn the_result_of_the_request_sent_again_is_kept_after_a_lost_answer() {
    let sent = hold_with_a_lost_answer("h", refuses(-32602, Value::Null));
    assert!(
        matches!(sent, Err(Failure::Answered { code: -32602, .. })),
        "{sent:?}"
    );
}

#[test]
fn a_lost_answer_stays_unknown_when_the_time_runs_out_before_the_second_send() {
    let net = Net::new();
    let (master, hub, _leaf) = chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(master.instance("l"), Ok(Some("on-l".into())));
    let changing = Arc::clone(&net);
    let slow = Peer::SlowToOpen(hub, Duration::from_millis(1_200));
    lock(&net.lost).insert("h".into(), Box::new(move || changing.swap("h", slow)));
    let route = ["h".to_string(), "l".to_string()];
    let sent = master.send_down(
        "m",
        &route,
        HOLD,
        json!({"run_id": "withdrawn"}),
        Some("k"),
        Duration::from_secs(1),
    );
    assert!(matches!(sent, Err(CallError::NoAnswer(_))), "{sent:?}");
    assert_eq!(programs.asked("l", HOLD).len(), 1);
}

#[test]
fn a_hub_that_lost_the_answer_of_the_node_below_says_that_it_sent_the_request() {
    let net = Net::new();
    let (master, _hub, _leaf) = chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(master.instance("l"), Ok(Some("on-l".into())));
    let changing = Arc::clone(&net);
    lock(&net.lost).insert(
        "l".into(),
        Box::new(move || changing.swap("l", not_written())),
    );
    let sent = master.submit("l", "k", &json!({}));
    assert!(matches!(sent, Err(Failure::NoAnswer(_))), "{sent:?}");
    assert_eq!(programs.asked("l", SUBMIT).len(), 1);
}

#[test]
fn a_node_that_is_off_does_not_use_up_the_time_of_the_others_behind_the_same_hubs() {
    let net = Net::new();
    // 두 노드가 허브 둘을 함께 거친다.
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["g"]),
            ("g", NetworkRole::Hub, &["h"]),
            ("h", NetworkRole::Hub, &["a", "b"]),
            ("a", NetworkRole::Leaf, &[]),
            ("b", NetworkRole::Leaf, &[]),
        ],
    );
    let programs = Programs::install(&net);
    let master = &nodes[0];
    eventually("the master is in its own list", || {
        lock(&net.selves).contains(&"m".to_string())
    });
    // 접속이 가능 여부의 시한보다 오래 걸린다.
    net.swap("a", Peer::SlowToFail(Duration::from_secs(11)));
    // `a`가 허브의 채널을 먼저 쓰게 한다.
    let asking = {
        let master = master.clone();
        std::thread::spawn(move || master.offer("a", &needs(&[], 0)))
    };
    tasty_utils::time::sleep(Duration::from_millis(300));
    let started = Instant::now();
    let offer = master.offer("b", &needs(&[], 0));
    let took = started.elapsed();
    assert!(offer.is_ok(), "{offer:?}");
    assert!(took < Duration::from_secs(5), "it took {took:?}");
    assert_eq!(programs.asked("b", "agent.budget_list").len(), 1);
    assert_eq!(ready(master, &needs(&[], 0)), ["b", "g", "h", "m"]);
    assert!(asking.join().expect("the first question").is_err());
}

#[test]
fn the_channel_of_a_question_that_ran_out_of_time_is_not_used_again() {
    let net = Net::new();
    let (master, hub, _leaf) = chain(&net);
    Programs::install(&net);
    net.swap("h", Peer::Slow(hub, Duration::from_millis(400)));
    let route = ["h".to_string(), "l".to_string()];
    let ask = |method: &str| {
        let params = json!({"needs": {"tasks": []}});
        let wait = Duration::from_millis(200);
        let answer = master.send_down("m", &route, method, params, None, wait);
        assert!(matches!(answer, Err(CallError::NoAnswer(_))), "{answer:?}");
        master.has_open_line("h")
    };
    assert!(ask("system.info"));
    assert!(!ask(tasty_network_nodes::OFFER_METHOD));
}

#[test]
fn a_master_that_was_just_turned_on_lists_itself_before_it_chooses() {
    let net = Net::new();
    Programs::install(&net);
    *lock(&net.listing) = Some(Ok(Duration::from_millis(500)));
    let master = net.add("m", NetworkRole::Master, &[]);
    assert_eq!(ready(&master, &needs(&[], 0)), ["m"]);

    let net = Net::new();
    Programs::install(&net);
    *lock(&net.listing) = Some(Ok(Duration::from_millis(500)));
    let master = net.add("m", NetworkRole::Master, &[]);
    let here = master.choose(&needs(&[], 0), true).expect("a choice");
    assert_eq!(here.ready.len(), 1, "{here:?}");
}

#[test]
fn work_waits_with_the_reason_while_this_machine_cannot_be_listed() {
    let net = Net::new();
    Programs::install(&net);
    *lock(&net.listing) = Some(Err("the list is locked".into()));
    let master = net.add("m", NetworkRole::Master, &["l"]);
    let waits = |only_here: bool| {
        let choice = master.choose(&needs(&[], 0), only_here).expect("it waits");
        assert!(choice.ready.is_empty(), "{choice:?}");
        assert!(choice.notes[0].contains("the list is locked"), "{choice:?}");
    };
    waits(false);
    // 다른 머신이 있어도 이 머신에서만 돌 수 있는 일은 기다린다.
    net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(ready(&master, &needs(&[], 0)), ["l"]);
    waits(true);
    *lock(&net.listing) = None;
    assert_eq!(ready(&master, &needs(&[], 0)), ["l", "m"]);

    // 사용자가 목록에서 빼면 기다리지 않고 실패한다.
    lock(&net.selves).clear();
    let needs = tasty_network_nodes::Needs {
        tasks: vec![TaskNeeds::default()],
    };
    assert!(master.choose(&needs, true).is_err());
}
