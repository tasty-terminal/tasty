//! 마스터가 아닌 노드에 낸 제출이 올라가 마스터의 실행이 되는 길을 여러 노드로 돌려 본다.

use tasty_network_nodes::RELEASE_METHOD;
use tasty_network_nodes::submit::{HandError, Stand, Submission, Submissions};
use tasty_network_nodes::upward::ITEM_BYTES;

use super::handover::not_written;
use super::leave::{chain, eventually, fast};
use super::placement::Programs;
use super::results::{Hop, left, quiet, received};
use super::*;

const SUBMIT: &str = "agent.workflow_submit";

fn submission(key: &str) -> Submission {
    Submission {
        key: key.into(),
        workflow: json!({"name": "build", "jobs": []}),
        inputs: json!({"n": 1}),
    }
}

/// leaf의 제출을 한 칸씩 당겨 마스터의 받은 항목 목록까지 올린다. 처리하지는 않는다.
fn carry(master: &NetworkNodes, hub: &NetworkNodes, leaf: &NetworkNodes) {
    Hop::pull(("h", hub), ("l", leaf)).keep_at_the_hub(hub);
    Hop::pull(("m", master), ("h", hub)).keep_at_the_master(master);
}

#[test]
fn a_submission_on_the_leaf_becomes_one_run_of_the_master() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(leaf.stand(), Ok(Stand::Member));
    assert_eq!(hub.stand(), Ok(Stand::Member));
    assert_eq!(master.stand(), Ok(Stand::Master));

    let handed = leaf.hand_over(submission("k")).expect("handed over");
    assert_eq!((handed.origin.as_str(), handed.seq), ("l", 1));
    eventually("the submission is handled", || {
        received(&master, "handled").len() == 1
    });
    let first = &received(&master, "handled")[0];
    assert_eq!(first["kind"], "submission");
    assert_eq!(
        first["body"],
        json!({"key": "k", "workflow": {"name": "build"}, "run_id": "m-1"})
    );
    // 그 실행은 마스터가 자기에게 맡긴 것이 아니다.
    assert_eq!(Submissions::entrusted(&master, "k"), Ok(false));

    // 앞 항목이 이미 올라간 뒤 같은 키로 다시 내면 항목은 새로 생기지만 실행은 그대로다. 마스터가 처리한 뒤에도
    // leaf는 허브의 다음 당기기에서 확인을 받을 때까지 앞 항목을 갖고 있고, 그동안은 새 항목이 생기지 않는다.
    eventually("the first item left the leaf", || left(&leaf) == 0);
    leaf.hand_over(submission("k")).expect("handed over");
    eventually("the second item is handled", || {
        received(&master, "handled").len() == 2
    });
    assert_eq!(received(&master, "handled")[1]["body"]["run_id"], "m-1");
    // 같은 실행을 찾는 것은 프로그램이다. 마스터는 요청 키를 실어 낸다.
    let asked = programs.asked("m", SUBMIT);
    assert_eq!(asked, [Some("k".to_string()), Some("k".to_string())]);
    assert_eq!(programs.asked("h", SUBMIT), Vec::<Option<String>>::new());
    eventually("nothing is left below", || {
        left(&leaf) == 0 && left(&hub) == 0
    });
}

#[test]
fn a_master_that_goes_down_after_making_the_run_finds_it_again() {
    let (net, master, hub, leaf) = quiet();
    Programs::install(&net);
    leaf.hand_over(submission("k")).expect("handed over");
    carry(&master, &hub, &leaf);
    // 실행은 만들었지만 처리한 것으로 적기 전에 꺼진다.
    master.run_of(&submission("k")).expect("a run");
    let master = net.restart("m");
    assert_eq!(received(&master, "waiting").len(), 1);
    master.handle_submissions();
    eventually("the submission is handled", || {
        received(&master, "waiting").is_empty()
    });
    assert_eq!(received(&master, "handled")[0]["body"]["run_id"], "m-1");
}

#[test]
fn a_submission_waits_while_the_store_does_not_answer_and_is_refused_for_what_stays() {
    let (net, master, hub, leaf) = quiet();
    let programs = Programs::install(&net);
    let answer = |error| *lock(&programs.submit_error) = error;
    let asked = || programs.asked("m", SUBMIT).len();
    let settled = |times| {
        master.handle_submissions();
        eventually("the submission was tried", || asked() == times);
        eventually("the thread ended", || !master.taking_submissions());
    };
    leaf.hand_over(submission("k")).expect("handed over");
    carry(&master, &hub, &leaf);

    answer(Some(
        json!({"code": -32603, "message": "the store is busy"}),
    ));
    settled(1);
    assert_eq!(received(&master, "waiting").len(), 1);
    // 그동안 다른 항목은 처리된다.
    leaf.push_item("debug", json!({})).expect("pushed");
    carry(&master, &hub, &leaf);
    master.handle_changes();
    eventually("the other item is handled", || {
        received(&master, "handled").len() == 1
    });
    assert_eq!(received(&master, "waiting").len(), 1);

    let refused =
        json!({"code": -32602, "message": "no such pool", "data": {"location": "/jobs/0"}});
    answer(Some(refused));
    settled(2);
    assert_eq!(received(&master, "waiting"), Vec::<Value>::new());
    assert_eq!(
        received(&master, "handled")[1]["body"],
        json!({"key": "k", "workflow": {"name": "build"},
            "refused": "no such pool (at /jobs/0)"})
    );
}

#[test]
fn a_program_without_a_durable_store_makes_no_run_from_a_submission() {
    let (net, master, hub, leaf) = quiet();
    let programs = Programs::install(&net);
    master.take_no_work("the store is temporary".into());
    leaf.hand_over(submission("k")).expect("handed over");
    carry(&master, &hub, &leaf);
    assert!(master.run_of(&submission("k")).is_err());
    master.handle_submissions();
    eventually("the thread ended", || !master.taking_submissions());
    assert_eq!(received(&master, "waiting").len(), 1);
    assert_eq!(programs.asked("m", SUBMIT).len(), 0);
}

#[test]
fn a_submission_outside_a_network_is_kept_and_goes_up_after_the_node_joins() {
    let net = Net::new();
    Programs::install(&net);
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(leaf.stand(), Ok(Stand::Alone));
    leaf.hand_over(submission("k")).expect("handed over");
    let leaf = {
        drop(leaf);
        net.restart("l")
    };
    assert_eq!(left(&leaf), 1);

    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    assert_eq!(configure(&master)["state"], "completed");
    master.start_polling();
    eventually("the submission is handled", || {
        received(&master, "handled").len() == 1
    });
    assert_eq!(received(&master, "handled")[0]["body"]["run_id"], "m-1");
}

#[test]
fn a_submission_that_does_not_fit_in_a_response_is_not_kept() {
    let net = Net::new();
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    let mut big = submission("k");
    big.inputs = json!("x".repeat(usize::try_from(ITEM_BYTES).expect("fits")));
    assert!(matches!(
        leaf.hand_over(big),
        Err(HandError::TooLarge { .. })
    ));
    assert_eq!(left(&leaf), 0);
}

#[test]
fn a_key_the_network_entrusted_to_this_machine_is_known_before_the_program_sees_it() {
    let (net, master, _hub, _leaf) = quiet();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (seeing, nodes) = (Arc::clone(&seen), Arc::clone(&net));
    *lock(&net.program) = Some(Arc::new(move |node, method, _, key| {
        if method == SUBMIT {
            let known = Submissions::entrusted(&nodes.node(node), key.expect("a key"));
            lock(&seeing).push((node.to_string(), known));
        }
        Ok(json!({"run_id": "r"}))
    }));
    for node in ["l", "m"] {
        use tasty_network_nodes::WorkflowNodes as _;
        master
            .submit(node, &format!("k-{node}"), &json!({}))
            .expect("submitted");
    }
    assert_eq!(
        *lock(&seen),
        [("l".to_string(), Ok(true)), ("m".to_string(), Ok(true))]
    );
}

/// 흐름에서 빠진 하위를 상태만 보려고 당긴 것은 제출을 가져간 것이 아니다. 해제가 닿기 전에 leaf가
/// 상태만 답하는 것을 보고, 그 뒤에 해제를 받게 한다.
#[test]
fn a_submission_that_only_a_watching_hub_saw_goes_to_the_next_network() {
    let net = Net::new();
    let (_master, hub, leaf) = chain(&net);
    Programs::install(&net);
    // 채널은 열리지만 요청이 닿지 않는다.
    net.swap("l", not_written());
    // 끊기 전에 시작한 당기기가 끝나야 한다. 남아 있으면 제출을 실어 간다.
    eventually("the hub cannot reach the leaf", || {
        hub.pending().expect("pending")["pulling"][0]["failures"]
            .as_u64()
            .is_some_and(|failures| failures > 0)
    });
    leaf.hand_over(submission("k")).expect("handed over");
    // 허브가 벗은 하위를 아래의 기다림보다 오래 당기게 한다.
    hub.apply(&NetworkSettings {
        leave_notice_secs: 60,
        ..hub.settings()
    });
    hub.leave().expect("left");
    // 벗은 직후의 당기기는 벗기 전에 정한 대로 제출까지 달라고 할 수 있다. 그런 요청이 leaf에 닿으면 제출은
    // 벗기 전에 실어 보낸 것과 같아진다. 상태만 묻기 시작한 뒤에 leaf를 다시 잇는다.
    eventually("the hub asks the leaf only for its status", || {
        net.pulled_for_status_only("l")
    });
    // 해제는 아직 닿지 않는다. 먼저 닿으면 leaf는 소속이 없어서 항목을 싣지 않은 것이 된다.
    net.swap("l", Peer::Without(leaf.clone(), RELEASE_METHOD));
    eventually("the leaf answers the status-only pull", || {
        net.answered_for_status_only("l").is_some()
    });
    let answer = net.answered_for_status_only("l").expect("an answer");
    assert_eq!(answer["items"], json!([]), "{answer}");
    assert_eq!(answer["status"]["master"], "m", "{answer}");
    assert_ne!(super::membership::membership(&leaf), Value::Null);
    let items = leaf.pending().expect("pending")["items"].clone();
    assert_eq!(items.as_array().map(Vec::len), Some(1), "{items}");
    assert_eq!(
        (&items[0]["master"], &items[0]["sent"], &items[0]["state"]),
        (&Value::Null, &Value::Null, &json!("not_asked"))
    );
    eventually("the hub takes the answer", || {
        hub.pending().expect("pending")["pulling"][0]["failures"] == 0
    });

    net.swap("l", Peer::Node(leaf.clone()));
    eventually("the release arrives", || {
        super::membership::membership(&leaf) == Value::Null
    });
    let item = leaf.pending().expect("pending")["items"][0].clone();
    assert_eq!(
        (&item["master"], &item["sent"]),
        (&Value::Null, &Value::Null)
    );

    let other = net.add_with("o", NetworkRole::Master, &["l"], fast());
    other.start_polling();
    assert_eq!(configure(&other)["state"], "completed");
    eventually("the other master takes it", || {
        received(&other, "handled").len() == 1
    });
}
